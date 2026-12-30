//! M21's part of `Player`: the remote control page for a phone's browser
//! (`rvp_app::phone`). Its service runs on a thread of its own from the
//! moment the window hands over the page's texts (`PhoneTexts.qml`): at the
//! start when the user turned the page on, else once they look at the
//! Remote Control page. Commands come as the control API's do
//! ([`super::m15`]).

use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use cxx_qt::Threading;
use cxx_qt_lib::QString;
use rvp_app::control::{self, Command, Reply};
use rvp_app::phone::service::{Service, likely};
use rvp_app::phone::{Files, Server, qr};
use serde_json::json;

use crate::networks::Computer;
use crate::player_qobject::qobject;

/// The page's icon on the phone (RVP's own, `crates/look`).
const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/look/icons/rvp-256.png"));

/// The page's part of the player's core.
#[derive(Default)]
pub(super) struct Phone {
    service: Option<Service>,
    /// The QR code that shows: its address, with the secret, and its rows.
    code: Option<(String, Vec<String>)>,
    /// A pairing ended with a phone let in, and the list has it.
    listed: bool,
}

impl Phone {
    /// Whether a phone could be listening.
    pub(super) fn listens(&self) -> bool {
        self.server().is_some()
    }

    fn server(&self) -> Option<Arc<Server>> {
        self.service.as_ref()?.server()
    }

    pub(super) fn publish(&self, position: f64, state: control::State) {
        if let Some(service) = &self.service {
            service.publish(position, state);
        }
    }

    /// Ends the service, as RVP closes.
    pub(super) fn stop(&mut self) {
        self.service = None;
        self.code = None;
    }
}

impl qobject::Player {
    /// Whether the user turned the page on, so that the window hands over
    /// its texts at the start.
    pub(crate) fn phone_wanted(&self) -> bool {
        self.core()
            .is_some_and(|core| Service::wanted(core.app.state_dir()))
    }

    /// The page's texts as JSON, in the interface's language; the first
    /// ones start the service.
    pub(crate) fn phone_texts(mut self: Pin<&mut Self>, texts: &QString) {
        let thread = self.qt_thread();
        let changed = self.qt_thread();
        let option = |name: &str| self.has_option(&QString::from(name));
        let all_public = option("selftest") && option("phone-public");
        let Some(core) = self.as_mut().core_mut() else {
            return;
        };
        let files = Files {
            texts: texts.to_string(),
            icon: ICON,
        };
        if let Some(service) = &core.remote.phone.service {
            service.set_files(files);
            return;
        }
        let dispatch: control::Dispatch = Arc::new(move |command: Command, reply: Reply| {
            // Fails only once the window is gone: the phone hears that RVP
            // did not answer.
            let _ = thread.queue(move |player| player.control_command(command, &reply));
        });
        let service = Service::start(
            core.app.state_dir(),
            files,
            Computer::new(all_public),
            dispatch,
            move || {
                // A page that has just begun to listen needs its first state.
                let _ = changed.queue(|mut player| {
                    if let Some(core) = player.as_mut().core_mut() {
                        core.remote.tracks_stale = true;
                    }
                    player.publish_remote();
                });
            },
        );
        match service {
            Ok(service) => core.remote.phone.service = Some(service),
            Err(error) => rvp_app::log::report(
                rvp_app::log::Level::Warning,
                &format!("the phone page's service does not start: {error}"),
            ),
        }
    }

    /// What the Remote Control page shows of the phone page, as JSON: the
    /// service's `View` (`rvp_app::phone::service`), the `pairing`, the QR
    /// code's `rows` while it waits for a phone, the network RVP would
    /// choose (`likely`) and the requests counted for the self-test.
    pub(crate) fn phone_info(mut self: Pin<&mut Self>) -> QString {
        let Some(core) = self.as_mut().core_mut() else {
            return QString::from("{}");
        };
        let phone = &mut core.remote.phone;
        let Some(service) = &phone.service else {
            return QString::from("{}");
        };
        let view = service.view();
        let server = service.server();
        let pairing = server
            .as_ref()
            .map(|server| server.pairing().view(Instant::now()))
            .unwrap_or_default();
        // Used, run out, or its server gone.
        if pairing.step != "shown" {
            phone.code = None;
        }
        let done = pairing.step == "done";
        if done && !phone.listed {
            service.phone_added();
        }
        phone.listed = done;
        let counts = server.map(|server| server.counts()).unwrap_or_default();
        let mut info = json!(view);
        info["likely"] = json!(likely(&view.networks).map(|network| &network.id));
        info["pairing"] = json!({
            "step": pairing.step,
            "left": pairing.left,
            "id": pairing.id,
            "name": pairing.name,
            "code": pairing.code,
        });
        info["rows"] = json!(phone.code.as_ref().map(|(_, rows)| rows));
        info["signed"] = json!(counts.signed);
        info["refused"] = json!(counts.refused);
        QString::from(&info.to_string())
    }

    /// The Remote Control page's orders: `enable` ("1" or "0"), `network`
    /// (its ID), `own` and `wide` ("1" or "0": the chosen network is the
    /// user's own, phones of other subnets are let in), `port`, `https` ("1"
    /// or "0": over HTTPS or over HTTP), `firewall`
    /// (lets phones in, with the system's question), `look` (reads the
    /// networks again), `code` (a new QR code), `hide` (takes it back),
    /// `allow` and `refuse` (a phone's ID) and `remove` (the same of a
    /// paired one).
    pub(crate) fn phone_order(mut self: Pin<&mut Self>, order: &QString, value: &QString) {
        let Some(core) = self.as_mut().core_mut() else {
            return;
        };
        let phone = &mut core.remote.phone;
        let Some(service) = &phone.service else {
            return;
        };
        let value = value.to_string();
        match order.to_string().as_str() {
            "enable" => service.enable(value == "1"),
            "network" => service.choose(&value),
            // `1` or `0` and the network the user saw.
            "own" | "wide" => {
                if let Some((on, id)) = value.split_once(' ') {
                    let set = if order.to_string() == "own" {
                        Service::set_own
                    } else {
                        Service::set_wide
                    };
                    set(service, id, on == "1");
                }
            }
            "port" => {
                if let Ok(port) = value.parse() {
                    service.set_port(port);
                }
            }
            "https" => service.set_https(value == "1"),
            "firewall" => service.open_firewall(),
            "look" => service.look(),
            "remove" => service.remove(&value),
            order => {
                let Some(server) = service.server() else {
                    return;
                };
                let now = Instant::now();
                match order {
                    "code" => {
                        phone.code = server
                            .offer()
                            .and_then(|url| qr::rows(&url).map(|rows| (url, rows)));
                    }
                    "hide" => {
                        server.pairing().withdraw(now);
                        phone.code = None;
                    }
                    "allow" | "refuse" => {
                        server.pairing().answer(now, &value, order == "allow");
                    }
                    _ => {}
                }
            }
        }
    }

    /// The QR code's address, for the self-test alone: it holds the
    /// pairing's secret.
    pub(crate) fn phone_code(&self) -> QString {
        if !self.has_option(&QString::from("selftest")) {
            return QString::default();
        }
        self.core()
            .and_then(|core| core.remote.phone.code.as_ref())
            .map(|(url, _)| QString::from(url))
            .unwrap_or_default()
    }
}
