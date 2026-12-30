//! When and where the remote control page listens (M21): a thread that
//! looks at the PC's networks and starts and stops [`Server`] as the user
//! chose, so that the window's thread never waits for the system.
//!
//! * The page listens only in the network the user chose from the list, by
//!   that network's own name in the system, not by its address: it stops
//!   when the PC leaves the network and starts again when it is back.
//! * In a network Windows does not call private it listens only once the
//!   user said that this one is their own ([`Chosen::own`]), and only when
//!   the network has local addresses and can be told from every other
//!   ([`Network::may_be_own`]). Local addresses alone say nothing: a café
//!   has the same ones as a home.
//! * It serves the PC's subnet, or every local address when the user lets
//!   in the phones of other subnets ([`Chosen::wide`]).
//! * On Windows it listens only once the firewall lets phones in: a program
//!   that listens without a rule makes Windows ask by itself, and a refusal
//!   there leaves a rule that blocks RVP for good.
//! * It is the page over HTTP or, when the user chose that, over HTTPS
//!   ([`Config::https`]), never both: whoever can change the network's
//!   traffic could else lead a phone back to HTTP. Nothing but the user's
//!   own order changes it, and a page over HTTPS that cannot have its
//!   certificate does not listen at all. One that runs keeps the one it
//!   has until another is made.
//! * What the user chose is `page.json` in the page's folder
//!   ([`keys::FOLDER`]), for the user alone and not a setting: presets copy
//!   the settings and can change as a file loads, Export writes them out,
//!   and none of that may open RVP to a network. Several RVPs may run on
//!   one folder: each look reads the file again, and a change is made onto
//!   it as it is then, so that the page turned off in one RVP does not come
//!   up in another. Until it was read once nobody knows whether the user
//!   had chosen HTTPS, and the page waits for that; a damaged one is lost,
//!   and the user is told to choose again.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::keys::{self, Phone, Phones};
use super::{DEFAULT_PORT, Files, Place, Server, subnet};
use crate::control::{Dispatch, MIN_PORT, State};

/// The choices' file in the page's folder.
pub const FILE: &str = "page.json";

/// How often the networks are looked at while the page is on.
const LOOK: Duration = Duration::from_secs(5);
/// How long a page that moves waits for others to be done with the one
/// before.
const LET_GO: Duration = Duration::from_millis(200);

/// A network of the user's choice.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Chosen {
    /// [`Network::id`].
    pub id: String,
    /// Its name then, shown while the PC is elsewhere.
    pub name: String,
    /// The user said it is their own, for a system that does not call it
    /// private.
    #[serde(default)]
    pub own: bool,
    /// Phones in other subnets are let in too, by their local addresses.
    #[serde(default)]
    pub wide: bool,
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub port: u16,
    /// Over HTTPS, with a certificate RVP makes ([`super::certificate`]);
    /// else over HTTP.
    pub https: bool,
    pub network: Option<Chosen>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            https: false,
            network: None,
        }
    }
}

/// What a network is reached through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Wired,
    Wifi,
    /// A VPN, or a network of virtual machines.
    Virtual,
}

/// What the system calls a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// Also on Linux, where the user's choice of the network decides.
    Private,
    Public,
    /// A company's, on Windows.
    Domain,
}

/// One of the PC's networks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Network {
    /// The system's own name for it, which stays when the address changes.
    pub id: String,
    /// The name the user knows it by.
    pub name: String,
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub kind: Kind,
    /// It leads to a router.
    pub gateway: bool,
    pub category: Category,
    /// Its ID is no other network's; of a wired one Windows cannot identify,
    /// no other network card's or subnet's.
    pub known: bool,
}

impl Network {
    /// Whether the user may call it their own where the system does not
    /// call it private: its addresses are local ones (RFC 1918) and another
    /// network is not taken for it.
    #[must_use]
    pub fn may_be_own(&self) -> bool {
        let last = u32::from(subnet(self.address, self.prefix))
            | u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0);
        self.known
            && subnet(self.address, self.prefix).is_private()
            && Ipv4Addr::from(last).is_private()
    }

    /// Where the page listens in it.
    fn place(&self, config: &Config, wide: bool) -> Place {
        Place {
            address: SocketAddrV4::new(self.address, config.port),
            prefix: self.prefix,
            wide,
            https: config.https,
        }
    }
}

impl From<&Network> for Chosen {
    fn from(network: &Network) -> Self {
        Self {
            id: network.id.clone(),
            name: network.name.clone(),
            ..Self::default()
        }
    }
}

/// Whom the firewall has to let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reach {
    pub port: u16,
    pub category: Category,
    /// [`Chosen::wide`].
    pub wide: bool,
}

/// Whether the system's firewall lets phones in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Firewall {
    /// RVP's rule is there, or the system has no firewall RVP knows of.
    Open,
    /// No rule lets them in.
    Closed,
    /// A rule blocks RVP, which wins over one that lets it in.
    Blocked,
    /// It is set to block all that comes in, whatever the rules say.
    Shut,
}

/// What the service asks of the system; the shell's or a test's.
pub trait System: Send + 'static {
    fn networks(&mut self) -> Vec<Network>;
    /// Read only when the page would listen, and after `open_firewall`.
    fn firewall(&mut self, reach: Reach) -> Firewall;
    /// Lets phones in, with the system's own question to the user; it
    /// returns once that is answered.
    ///
    /// # Errors
    /// Says what failed.
    fn open_firewall(&mut self, reach: Reach, block: bool) -> Result<(), String>;
    /// Makes the page's folder, which holds the phones' keys, the user's
    /// alone where that is no matter of a file's own mode (Windows: a
    /// portable RVP's state folder is beside the program, where others may
    /// read).
    fn keep_private(&mut self, folder: &Path);
}

/// Why the page does not listen.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Idle {
    #[default]
    Off,
    /// The user has chosen no network yet.
    NoNetwork,
    /// The PC is not in the chosen one.
    Away,
    /// The system does not call it private, and the user has not said that
    /// it is their own.
    Unconfirmed,
    /// The same of one the user cannot call their own.
    Public,
    /// The firewall lets no phone in, blocks RVP, or blocks everything.
    FirewallClosed,
    FirewallBlocked,
    FirewallShut,
    /// The system's message.
    Failed(String),
}

/// What the window shows and uses.
#[derive(Default)]
struct Shown {
    config: Config,
    networks: Vec<Network>,
    idle: Option<Idle>,
    server: Option<Arc<Server>>,
    phones: Vec<Phone>,
    /// The last question to the system failed (a refused prompt).
    problem: Option<String>,
    files: Files,
}

/// What the Remote Control page shows of the service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub config: Config,
    pub networks: Vec<Network>,
    /// Why it does not listen, else `None`.
    pub idle: Option<Idle>,
    /// The user is asked whether the network is their own.
    pub ask_own: bool,
    /// The subnet the page serves (`10.0.0.0/24`), while it listens and
    /// serves no other.
    pub subnet: Option<String>,
    pub url: Option<String>,
    /// The fingerprint of its certificate, while it listens over HTTPS.
    pub fingerprint: Option<String>,
    /// ID, name, the times of its pairing and last use, and whether it was
    /// paired over HTTPS ([`Phone::https`]).
    pub phones: Vec<(String, String, u64, u64, bool)>,
    pub problem: Option<String>,
}

#[derive(Debug)]
enum Order {
    Enable(bool),
    Choose(String),
    /// Of the network with this ID, while it is the chosen one.
    Own(String, bool),
    Wide(String, bool),
    Port(u16),
    Https(bool),
    OpenFirewall,
    Remove(String),
    /// Reads the paired phones again: one was let in.
    Phones,
    /// Reads all again: the user looks at the page.
    Look,
    Stop,
}

/// The running service. Dropping it stops the page without waiting for the
/// thread.
pub struct Service {
    shown: Arc<Mutex<Shown>>,
    orders: Sender<Order>,
    thread: Option<JoinHandle<()>>,
}

fn lock(shown: &Mutex<Shown>) -> MutexGuard<'_, Shown> {
    shown.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The chosen network, while the PC is in it.
fn found<'a>(config: &'a Config, networks: &'a [Network]) -> Option<(&'a Chosen, &'a Network)> {
    let chosen = config.network.as_ref()?;
    let network = networks.iter().find(|network| network.id == chosen.id)?;
    Some((chosen, network))
}

fn reach(config: &Config, networks: &[Network]) -> Option<Reach> {
    found(config, networks).map(|(chosen, network)| Reach {
        port: config.port,
        category: network.category,
        wide: chosen.wide,
    })
}

/// Where the page listens as things are, or why it does not. The firewall
/// is asked about only when all else would let it listen.
fn decide(
    config: &Config,
    networks: &[Network],
    firewall: impl FnOnce() -> Firewall,
) -> Result<Place, Idle> {
    if !config.enabled {
        return Err(Idle::Off);
    }
    if config.network.is_none() {
        return Err(Idle::NoNetwork);
    }
    let (chosen, network) = found(config, networks).ok_or(Idle::Away)?;
    if network.category != Category::Private {
        if !network.may_be_own() {
            return Err(Idle::Public);
        }
        if !chosen.own {
            return Err(Idle::Unconfirmed);
        }
    }
    match firewall() {
        Firewall::Open => Ok(network.place(config, chosen.wide)),
        Firewall::Closed => Err(Idle::FirewallClosed),
        Firewall::Blocked => Err(Idle::FirewallBlocked),
        Firewall::Shut => Err(Idle::FirewallShut),
    }
}

/// The network to offer first: the only one that is no virtual one and
/// leads to a router. With two of them the user has to say which. Offering
/// one the system does not call private opens nothing: the user is asked.
#[must_use]
pub fn likely(networks: &[Network]) -> Option<&Network> {
    let mut real = networks.iter().filter(|network| {
        network.kind != Kind::Virtual
            && network.gateway
            && (network.category == Category::Private || network.may_be_own())
    });
    match (real.next(), real.next()) {
        (Some(network), None) => Some(network),
        _ => None,
    }
}

fn config_file(state_dir: &Path) -> PathBuf {
    keys::folder(state_dir).join(FILE)
}

/// What the user changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Change {
    enabled: Option<bool>,
    port: Option<u16>,
    https: Option<bool>,
    network: Option<Chosen>,
    /// For a page turned on with no network chosen.
    first: Option<Chosen>,
    /// [`Chosen::own`] and [`Chosen::wide`], of the network with this ID.
    own: Option<(String, bool)>,
    wide: Option<(String, bool)>,
}

impl Change {
    /// This change and then `next`.
    fn and(self, next: Self) -> Self {
        Self {
            enabled: next.enabled.or(self.enabled),
            port: next.port.or(self.port),
            https: next.https.or(self.https),
            network: next.network.or(self.network),
            first: next.first.or(self.first),
            own: next.own.or(self.own),
            wide: next.wide.or(self.wide),
        }
    }

    fn make(&self, config: &mut Config) {
        config.enabled = self.enabled.unwrap_or(config.enabled);
        config.port = self.port.unwrap_or(config.port);
        config.https = self.https.unwrap_or(config.https);
        if let Some(network) = &self.network {
            match &mut config.network {
                // The same again: what the user said of it holds.
                Some(chosen) if chosen.id == network.id => chosen.name.clone_from(&network.name),
                chosen => *chosen = Some(network.clone()),
            }
        }
        if config.enabled && config.network.is_none() {
            config.network.clone_from(&self.first);
        }
        if let Some(chosen) = &mut config.network {
            for (said, flag) in [(&self.own, &mut chosen.own), (&self.wide, &mut chosen.wide)] {
                if let Some((_, said)) = said.as_ref().filter(|(id, _)| *id == chosen.id) {
                    *flag = *said;
                }
            }
        }
    }
}

/// An error about the file, with its name.
fn about(file: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", file.display())
}

/// What the file says; a missing one, or a damaged one, says off.
fn read_config(state_dir: &Path) -> Result<Config, String> {
    let file = config_file(state_dir);
    let config: Option<Config> =
        crate::storage::read_json_patiently(&file).map_err(|error| about(&file, error))?;
    let config = config.unwrap_or_default();
    Ok(Config {
        port: config.port.max(MIN_PORT),
        ..config
    })
}

/// Says that the file was damaged, until the user has chosen again:
/// reading it moved it aside (`page.json.bad`).
fn damaged(state_dir: &Path) -> Option<String> {
    let file = config_file(state_dir);
    let aside = file.with_extension("json.bad");
    (aside.exists() && !file.exists()).then(|| {
        about(
            &file,
            "it was damaged; what was chosen here has to be chosen again",
        )
    })
}

struct Worker<S> {
    system: S,
    shown: Arc<Mutex<Shown>>,
    state_dir: PathBuf,
    dispatch: Dispatch,
    changed: Box<dyn Fn() + Send>,
    /// What the firewall said, and what of.
    firewall: Option<((Place, Category), Firewall)>,
    /// The page's folder is the user's alone.
    private: bool,
    /// What could not be written yet: it holds for this RVP, whatever the
    /// file says, and each look tries again.
    unsaved: Option<Change>,
    /// Why `page.json` could not be read yet, not once. Before that nobody
    /// knows whether the user had chosen HTTPS, and the page does not listen.
    unread: Option<String>,
    /// The problem shown is [`damaged`]'s.
    damaged: bool,
}

impl<S: System> Worker<S> {
    fn make_private(&mut self) {
        if !self.private {
            let folder = keys::folder(&self.state_dir);
            // A folder that cannot be made shows when it is written to.
            let _ = crate::storage::create_private_dir(&folder);
            self.system.keep_private(&folder);
            self.private = true;
        }
    }

    /// Changes what the user chose, as the file has it now, and writes it.
    fn choose(&mut self, change: Change) {
        self.firewall = None;
        self.unsaved = Some(self.unsaved.take().unwrap_or_default().and(change));
        self.save();
    }

    /// Writes what is not written yet.
    fn save(&mut self) {
        let Some(change) = self.unsaved.clone() else {
            return;
        };
        self.make_private();
        let file = config_file(&self.state_dir);
        let _lock = crate::storage::take_lock(&file);
        // An order to stop holds also when the file cannot be read.
        let (mut config, readable) = match read_config(&self.state_dir) {
            Ok(config) => (config, Ok(())),
            Err(error) => (lock(&self.shown).config.clone(), Err(error)),
        };
        change.make(&mut config);
        if readable.is_ok() {
            self.unread = None;
        }
        let written = readable.and_then(|()| {
            crate::storage::write_json(&file, &config).map_err(|error| about(&file, error))
        });
        let mut shown = lock(&self.shown);
        shown.config = config;
        if written.is_ok() {
            self.unsaved = None;
        }
        self.damaged = false;
        shown.problem = written.err();
    }

    /// Carries out an order; false when the service ends.
    fn carry_out(&mut self, order: Order) -> bool {
        match order {
            Order::Stop => return false,
            Order::Enable(enabled) => {
                // While the page is off nothing looks at them.
                let networks = self.system.networks();
                lock(&self.shown).networks = networks;
                let first = likely(&lock(&self.shown).networks).map(Chosen::from);
                self.choose(Change {
                    enabled: Some(enabled),
                    first,
                    ..Change::default()
                });
            }
            Order::Choose(id) => {
                let (chosen, other) = {
                    let shown = lock(&self.shown);
                    let chosen = shown.networks.iter().find(|network| network.id == id);
                    let before = shown.config.network.as_ref();
                    (
                        chosen.map(Chosen::from),
                        before.is_none_or(|before| before.id != id),
                    )
                };
                if chosen.is_some() {
                    // Another network begins without a word of the user's,
                    // also when an earlier one of it is still in the file.
                    let nothing = other.then_some((id, false));
                    self.choose(Change {
                        network: chosen,
                        own: nothing.clone(),
                        wide: nothing,
                        ..Change::default()
                    });
                }
            }
            Order::Own(id, own) => self.choose(Change {
                own: Some((id, own)),
                ..Change::default()
            }),
            Order::Wide(id, wide) => self.choose(Change {
                wide: Some((id, wide)),
                ..Change::default()
            }),
            Order::Port(port) => self.choose(Change {
                port: Some(port.max(MIN_PORT)),
                ..Change::default()
            }),
            Order::Https(https) => self.choose(Change {
                https: Some(https),
                ..Change::default()
            }),
            Order::OpenFirewall => {
                let (reach, blocked) = {
                    let shown = lock(&self.shown);
                    let blocked = shown.idle == Some(Idle::FirewallBlocked);
                    (reach(&shown.config, &shown.networks), blocked)
                };
                if let Some(reach) = reach {
                    let answer = self.system.open_firewall(reach, blocked);
                    lock(&self.shown).problem = answer.err();
                }
                self.firewall = None;
            }
            Order::Remove(id) => {
                let phones = Phones::new(&self.state_dir);
                let removed = phones.remove(&id, keys::now());
                let mut shown = lock(&self.shown);
                shown.problem = removed.err().map(|error| error.to_string());
                if let Some(server) = &shown.server {
                    server.phones_changed();
                }
            }
            // Each look reads the phones.
            Order::Phones => {}
            Order::Look => self.firewall = None,
        }
        true
    }

    /// Looks at the networks and starts, moves or stops the page.
    fn look(&mut self) {
        let networks = self.system.networks();
        if self.unsaved.is_some() {
            self.save();
        } else {
            let read = read_config(&self.state_dir);
            let damaged = damaged(&self.state_dir);
            let mut shown = lock(&self.shown);
            match read {
                Ok(config) => {
                    shown.config = config;
                    if self.unread.take().is_some() || self.damaged || damaged.is_some() {
                        self.damaged = damaged.is_some();
                        shown.problem = damaged;
                    }
                }
                // For a moment that changes nothing.
                Err(_) if self.unread.is_none() => {}
                Err(error) => {
                    shown.problem = Some(error.clone());
                    self.unread = Some(error);
                }
            }
        }
        if lock(&self.shown).config.enabled {
            self.make_private();
        }
        let (config, files, running) = {
            let shown = lock(&self.shown);
            (
                shown.config.clone(),
                shown.files.clone(),
                shown.server.clone(),
            )
        };
        let known = self.firewall;
        let mut asked = None;
        let decided = if let Some(error) = self.unread.clone().filter(|_| config.enabled) {
            Err(Idle::Failed(error))
        } else {
            let system = &mut self.system;
            decide(&config, &networks, || {
                let (Some((chosen, network)), Some(reach)) =
                    (found(&config, &networks), reach(&config, &networks))
                else {
                    return Firewall::Closed;
                };
                let of = (network.place(&config, chosen.wide), network.category);
                if let Some((before, firewall)) = known
                    && before == of
                {
                    return firewall;
                }
                let firewall = system.firewall(reach);
                asked = Some((of, firewall));
                firewall
            })
        };
        if asked.is_some() {
            // One that is shut only the user can open, in Windows' settings,
            // and RVP is told nothing of it: each look asks again.
            self.firewall = asked.filter(|(_, firewall)| *firewall != Firewall::Shut);
        }
        let was = running.as_deref().map(Server::place);
        let same = decided.as_ref().ok() == was.as_ref();
        let goes_on = running
            .as_ref()
            .is_some_and(|server| same && server.goes_on(&self.state_dir, keys::now()));
        let (server, idle) = match decided {
            Ok(_) if goes_on => (running, None),
            Ok(place) => {
                // The old one lets its port go first, once the window's
                // thread, which may be reading it, is done with it.
                lock(&self.shown).server = None;
                if let Some(running) = running {
                    let patience = Instant::now() + LET_GO;
                    while Arc::strong_count(&running) > 1 && Instant::now() < patience {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                match Server::start(place, &self.state_dir, files, Arc::clone(&self.dispatch)) {
                    Ok(server) => (Some(Arc::new(server)), None),
                    Err(error) => (None, Some(Idle::Failed(error.to_string()))),
                }
            }
            Err(idle) => {
                lock(&self.shown).server = None;
                drop(running);
                (None, Some(idle))
            }
        };
        let phones = Phones::new(&self.state_dir).list(keys::now());
        let mut shown = lock(&self.shown);
        shown.networks = networks;
        shown.server = server;
        shown.idle = idle;
        if let Ok(phones) = phones {
            shown.phones = phones;
        }
    }

    fn run(&mut self, orders: &mpsc::Receiver<Order>) {
        let mut last = None;
        loop {
            self.look();
            let now = Some(view(&lock(&self.shown)));
            if now != last {
                last = now;
                (self.changed)();
            }
            let on =
                lock(&self.shown).config.enabled || self.unsaved.is_some() || self.unread.is_some();
            let order = if on {
                match orders.recv_timeout(LOOK) {
                    Ok(order) => order,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match orders.recv() {
                    Ok(order) => order,
                    Err(_) => return,
                }
            };
            if !self.carry_out(order) {
                return;
            }
            // What came meanwhile belongs to the same look.
            while let Ok(order) = orders.try_recv() {
                if !self.carry_out(order) {
                    return;
                }
            }
        }
    }
}

fn view(shown: &Shown) -> View {
    View {
        config: shown.config.clone(),
        networks: shown.networks.clone(),
        idle: shown.idle.clone(),
        ask_own: found(&shown.config, &shown.networks).is_some_and(|(_, network)| {
            network.category != Category::Private && network.may_be_own()
        }),
        subnet: shown
            .server
            .as_ref()
            .map(|server| server.place())
            .filter(|place| !place.wide)
            .map(|place| {
                let first = subnet(*place.address.ip(), place.prefix);
                format!("{first}/{}", place.prefix)
            }),
        url: shown.server.as_ref().map(|server| server.url()),
        fingerprint: shown
            .server
            .as_ref()
            .and_then(|server| server.fingerprint())
            .map(str::to_owned),
        phones: shown
            .phones
            .iter()
            .map(|phone| {
                (
                    phone.id.clone(),
                    phone.name.clone(),
                    phone.paired,
                    phone.used,
                    phone.https,
                )
            })
            .collect(),
        problem: shown.problem.clone().or_else(|| {
            let server = shown.server.as_ref()?;
            server.trouble()
        }),
    }
}

impl Service {
    /// Starts the thread, which reads what the user chose and listens if
    /// that says so. `changed` is called from it when the view changed.
    ///
    /// # Errors
    /// Fails when the thread does not start.
    pub fn start(
        state_dir: &Path,
        files: Files,
        system: impl System,
        dispatch: Dispatch,
        changed: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let shown = Arc::new(Mutex::new(Shown {
            files,
            ..Shown::default()
        }));
        let (orders, taken) = mpsc::channel();
        let mut worker = Worker {
            system,
            shown: Arc::clone(&shown),
            state_dir: state_dir.to_owned(),
            dispatch,
            changed: Box::new(changed),
            firewall: None,
            private: false,
            unsaved: None,
            // The thread reads it first of all.
            unread: Some(String::new()),
            damaged: false,
        };
        let thread = std::thread::Builder::new()
            .name("rvp-phone-page".to_owned())
            .spawn(move || {
                worker.run(&taken);
                // The page stops with the thread.
                let server = lock(&worker.shown).server.take();
                drop(server);
            })?;
        Ok(Self {
            shown,
            orders,
            thread: Some(thread),
        })
    }

    /// Whether the user turned the page on, for a start without the thread;
    /// also when that cannot be read now, for the thread to read it later.
    #[must_use]
    pub fn wanted(state_dir: &Path) -> bool {
        read_config(state_dir).map_or(true, |config| config.enabled)
    }

    fn order(&self, order: Order) {
        // Fails only when the thread has ended by a panic.
        let _ = self.orders.send(order);
    }

    pub fn enable(&self, enabled: bool) {
        self.order(Order::Enable(enabled));
    }

    /// The network with this [`Network::id`].
    pub fn choose(&self, id: &str) {
        self.order(Order::Choose(id.to_owned()));
    }

    /// Whether the network `id`, the chosen one the user saw, is their own.
    pub fn set_own(&self, id: &str, own: bool) {
        self.order(Order::Own(id.to_owned(), own));
    }

    /// Whether phones in other subnets of that network are let in.
    pub fn set_wide(&self, id: &str, wide: bool) {
        self.order(Order::Wide(id.to_owned(), wide));
    }

    pub fn set_port(&self, port: u16) {
        self.order(Order::Port(port));
    }

    /// Whether phones reach the page over HTTPS instead of HTTP. Those that
    /// were paired over the other have to be paired again, or wait until it
    /// is changed back.
    pub fn set_https(&self, https: bool) {
        self.order(Order::Https(https));
    }

    /// Asks the system to let phones in.
    pub fn open_firewall(&self) {
        self.order(Order::OpenFirewall);
    }

    pub fn remove(&self, id: &str) {
        self.order(Order::Remove(id.to_owned()));
    }

    /// A phone was let in: the view lists it.
    pub fn phone_added(&self) {
        self.order(Order::Phones);
    }

    /// The user looks at the page, or did something outside RVP.
    pub fn look(&self) {
        self.order(Order::Look);
    }

    #[must_use]
    pub fn view(&self) -> View {
        view(&lock(&self.shown))
    }

    /// The server, while it listens.
    #[must_use]
    pub fn server(&self) -> Option<Arc<Server>> {
        lock(&self.shown).server.clone()
    }

    /// The page in another language.
    pub fn set_files(&self, files: Files) {
        let mut shown = lock(&self.shown);
        if let Some(server) = &shown.server {
            server.set_files(files.clone());
        }
        shown.files = files;
    }

    /// See [`Server::publish`].
    pub fn publish(&self, position: f64, state: State) {
        if let Some(server) = self.server() {
            server.publish(position, state);
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.order(Order::Stop);
        if let Some(thread) = self.thread.take()
            && thread.is_finished()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::time::Instant;

    fn network(id: &str, last: u8) -> Network {
        Network {
            id: id.to_owned(),
            name: format!("{id} net"),
            address: Ipv4Addr::new(127, 0, 0, last),
            prefix: 8,
            kind: Kind::Wifi,
            gateway: true,
            category: Category::Private,
            known: true,
        }
    }

    /// One at home that Windows calls public.
    fn unconfirmed(id: &str) -> Network {
        Network {
            address: Ipv4Addr::new(10, 0, 0, 3),
            prefix: 24,
            category: Category::Public,
            ..network(id, 1)
        }
    }

    #[test]
    fn the_page_listens_only_where_and_when_the_user_said() {
        let mut home = network("home", 1);
        let mut config = Config {
            enabled: true,
            port: 50_000,
            https: false,
            network: Some(Chosen {
                id: "home".to_owned(),
                name: "home net".to_owned(),
                ..Chosen::default()
            }),
        };
        let open = || Firewall::Open;
        let place = decide(&config, &[network("other", 2), home.clone()], open).unwrap();
        assert_eq!(place.address.to_string(), "127.0.0.1:50000");
        assert_eq!(place.prefix, 8);
        for (firewall, idle) in [
            (Firewall::Closed, Idle::FirewallClosed),
            (Firewall::Blocked, Idle::FirewallBlocked),
            (Firewall::Shut, Idle::FirewallShut),
        ] {
            assert_eq!(decide(&config, &[home.clone()], || firewall), Err(idle));
        }
        // Nothing asks about the firewall while something else keeps it
        // from listening.
        let never = || panic!("asked");
        assert_eq!(
            decide(&config, &[network("other", 2)], never),
            Err(Idle::Away)
        );
        // One with other addresses than local ones cannot be the user's.
        home.category = Category::Public;
        config.network.as_mut().unwrap().own = true;
        assert_eq!(decide(&config, &[home.clone()], never), Err(Idle::Public));
        config.network = None;
        assert_eq!(
            decide(&config, &[home.clone()], never),
            Err(Idle::NoNetwork)
        );
        config.enabled = false;
        assert_eq!(decide(&config, &[home], never), Err(Idle::Off));
    }

    #[test]
    fn a_public_network_is_the_users_own_only_by_their_word() {
        let mut config = Config {
            enabled: true,
            port: 50_000,
            https: false,
            network: Some(Chosen::from(&unconfirmed("home"))),
        };
        let never = || panic!("asked");
        for category in [Category::Public, Category::Domain] {
            let home = Network {
                category,
                ..unconfirmed("home")
            };
            config.network.as_mut().unwrap().own = false;
            assert_eq!(
                decide(&config, std::slice::from_ref(&home), never),
                Err(Idle::Unconfirmed)
            );
            config.network.as_mut().unwrap().own = true;
            let place = decide(&config, &[home], || Firewall::Open).unwrap();
            assert_eq!(place.address.to_string(), "10.0.0.3:50000");
            assert!(!place.wide);
        }
        // The word is for that network alone.
        assert_eq!(
            decide(&config, &[unconfirmed("cafe")], never),
            Err(Idle::Away)
        );
        // One that another could be taken for, or not all local.
        let mut unsure = unconfirmed("home");
        unsure.known = false;
        assert_eq!(decide(&config, &[unsure], never), Err(Idle::Public));
        for (address, prefix, local) in [
            ([10, 1, 2, 3], 8, true),
            ([10, 1, 2, 3], 7, false),
            ([172, 31, 0, 9], 12, true),
            ([172, 32, 0, 9], 16, false),
            ([192, 168, 1, 5], 16, true),
            ([192, 168, 1, 5], 15, false),
            ([192, 168, 1, 5], 32, true),
            ([192, 168, 1, 5], 0, false),
            ([100, 64, 0, 1], 10, false),
            ([203, 0, 113, 5], 24, false),
        ] {
            let network = Network {
                address: address.into(),
                prefix,
                ..unconfirmed("home")
            };
            assert_eq!(network.may_be_own(), local, "{address:?}/{prefix}");
        }
    }

    /// What the user said of a network goes with that network.
    #[test]
    fn a_word_holds_for_one_network() {
        let (home, other) = (unconfirmed("home"), unconfirmed("other"));
        let said = |id: &str| Some((id.to_owned(), true));
        let mut config = Config::default();
        Change {
            enabled: Some(true),
            first: Some(Chosen::from(&home)),
            ..Change::default()
        }
        .and(Change {
            own: said("home"),
            ..Change::default()
        })
        .and(Change {
            wide: said("home"),
            ..Change::default()
        })
        .make(&mut config);
        let flags = |config: &Config| {
            let chosen = config.network.clone().unwrap();
            (chosen.id, chosen.own, chosen.wide)
        };
        assert_eq!(flags(&config), ("home".to_owned(), true, true));
        let choose = |network: &Network| Change {
            network: Some(Chosen::from(network)),
            ..Change::default()
        };
        choose(&home).make(&mut config);
        assert_eq!(flags(&config), ("home".to_owned(), true, true));
        // Said of a network that is not the chosen one (any more).
        choose(&other)
            .and(Change {
                own: said("home"),
                ..Change::default()
            })
            .make(&mut config);
        assert_eq!(flags(&config), ("other".to_owned(), false, false));
        // A file of an earlier RVP.
        let before: Config = serde_json::from_str(
            r#"{"enabled":true,"port":50000,"network":{"id":"a","name":"b"}}"#,
        )
        .unwrap();
        assert_eq!(flags(&before), ("a".to_owned(), false, false));
    }

    #[test]
    fn a_network_is_offered_only_when_there_is_no_doubt() {
        let (home, mut vpn, mut virtual_machines) =
            (network("home", 1), network("vpn", 2), network("vm", 3));
        vpn.kind = Kind::Virtual;
        virtual_machines.gateway = false;
        let mut all = vec![vpn, virtual_machines, home];
        assert_eq!(
            likely(&all).map(|network| network.id.as_str()),
            Some("home")
        );
        all.push(network("office", 4));
        assert_eq!(likely(&all), None);
        all.retain(|network| network.id != "home" && network.id != "office");
        assert_eq!(likely(&all), None);
        let mut cafe = network("cafe", 5);
        cafe.category = Category::Public;
        assert_eq!(likely(&[cafe]), None);
        // The user is asked whether it is their own.
        assert!(likely(&[unconfirmed("home")]).is_some());
    }

    /// The system as a test sets it.
    struct Fake(Arc<Mutex<(Vec<Network>, Firewall)>>);

    impl System for Fake {
        fn networks(&mut self) -> Vec<Network> {
            self.0.lock().unwrap().0.clone()
        }
        fn firewall(&mut self, _: Reach) -> Firewall {
            self.0.lock().unwrap().1
        }
        fn open_firewall(&mut self, _: Reach, block: bool) -> Result<(), String> {
            let mut system = self.0.lock().unwrap();
            assert_eq!(block, system.1 == Firewall::Blocked);
            system.1 = Firewall::Open;
            Ok(())
        }
        fn keep_private(&mut self, folder: &Path) {
            assert!(folder.is_dir());
        }
    }

    fn until(service: &Service, what: impl Fn(&View) -> bool) -> View {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let view = service.view();
            if what(&view) {
                return view;
            }
            assert!(Instant::now() < end, "{view:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_page_follows_the_pc_between_networks() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-service-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let system = Arc::new(Mutex::new((vec![network("home", 1)], Firewall::Closed)));
        let start = || {
            Service::start(
                &dir,
                Files::default(),
                Fake(Arc::clone(&system)),
                Arc::new(|_, _| {}),
                || {},
            )
            .unwrap()
        };
        let service = start();
        until(&service, |view| view.idle == Some(Idle::Off));
        assert!(!Service::wanted(&dir));
        // A port no other test takes (`DEFAULT_PORT` is the user's RVP's).
        let port = 40_000 + u16::try_from(std::process::id() % 20_000).unwrap();
        service.set_port(port);
        service.enable(true);
        // The only network is chosen by itself; the firewall is closed.
        let view = until(&service, |view| view.idle == Some(Idle::FirewallClosed));
        assert_eq!(view.config.network.unwrap().name, "home net");
        assert!(Service::wanted(&dir));
        service.open_firewall();
        let view = until(&service, |view| view.url.is_some());
        assert_eq!(view.url, Some(format!("http://127.0.0.1:{port}/")));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
        // The PC goes elsewhere, comes back with another address.
        system.lock().unwrap().0 = vec![network("cafe", 1)];
        service.look();
        until(&service, |view| view.idle == Some(Idle::Away));
        assert!(service.server().is_none());
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        system.lock().unwrap().0 = vec![network("cafe", 1), network("home", 3)];
        service.look();
        let view = until(&service, |view| view.url.is_some());
        assert_eq!(view.url, Some(format!("http://127.0.0.3:{port}/")));
        assert_eq!(view.subnet.as_deref(), Some("127.0.0.0/8"));
        // Phones of other subnets, by the user's word.
        service.set_wide("cafe", true);
        service.set_wide("home", true);
        let view = until(&service, |view| view.url.is_some() && view.subnet.is_none());
        assert_eq!(view.idle, None);
        assert!(view.config.network.unwrap().wide);
        service.choose("cafe");
        let view = until(&service, |view| {
            view.url == Some(format!("http://127.0.0.1:{port}/"))
        });
        assert_eq!(view.subnet.as_deref(), Some("127.0.0.0/8"));
        // What was chosen holds after a restart.
        drop(service);
        let service = start();
        until(&service, |view| view.url.is_some());
        // A second RVP on the folder finds the port taken, and does not
        // take the page over once the first turned it off.
        let second = start();
        until(&second, |view| matches!(view.idle, Some(Idle::Failed(_))));
        service.enable(false);
        until(&service, |view| view.idle == Some(Idle::Off));
        assert!(!Service::wanted(&dir));
        second.look();
        until(&second, |view| view.idle == Some(Idle::Off));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        // The first follows what the second changes.
        service.enable(true);
        until(&service, |view| view.url.is_some());
        second.enable(false);
        let view = until(&second, |view| view.idle == Some(Idle::Off));
        assert_eq!(view.config.port, port);
        service.look();
        until(&service, |view| view.idle == Some(Idle::Off));
        drop(second);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// RVP is told nothing of a firewall the user opens in Windows.
    #[test]
    fn a_firewall_that_was_shut_is_asked_again() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-shut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let system = Arc::new(Mutex::new((vec![network("home", 7)], Firewall::Shut)));
        let service = Service::start(
            &dir,
            Files::default(),
            Fake(Arc::clone(&system)),
            Arc::new(|_, _| {}),
            || {},
        )
        .unwrap();
        service.set_port(60_000 + u16::try_from(std::process::id() % 5_000).unwrap());
        service.enable(true);
        until(&service, |view| view.idle == Some(Idle::FirewallShut));
        system.lock().unwrap().1 = Firewall::Open;
        until(&service, |view| view.url.is_some());
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the user took back does not come back with the file.
    #[test]
    fn a_word_taken_back_stays_so() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-word-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let networks = vec![unconfirmed("home"), unconfirmed("other")];
        let system = Arc::new(Mutex::new((networks, Firewall::Closed)));
        let service = Service::start(
            &dir,
            Files::default(),
            Fake(system),
            Arc::new(|_, _| {}),
            || {},
        )
        .unwrap();
        service.enable(true);
        service.choose("home");
        service.set_own("home", true);
        service.set_wide("home", true);
        until(&service, |view| view.idle == Some(Idle::FirewallClosed));
        let file = config_file(&dir);
        let written = std::fs::read(&file).unwrap();
        // Neither read nor written for a while.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        service.choose("other");
        service.set_own("other", true);
        service.choose("home");
        let back = |view: &View| {
            let chosen = view.config.network.as_ref().unwrap();
            chosen.id == "home" && !chosen.own && !chosen.wide
        };
        until(&service, |view| {
            view.problem.is_some() && back(view) && view.idle == Some(Idle::Unconfirmed)
        });
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, written).unwrap();
        service.look();
        let view = until(&service, |view| view.problem.is_none());
        assert!(back(&view), "{view:?}");
        assert_eq!(read_config(&dir).unwrap(), view.config);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Over HTTPS the page listens with its certificate or not at all.
    #[test]
    fn the_page_goes_over_to_https_and_never_back_by_itself() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-https-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let system = Arc::new(Mutex::new((vec![network("home", 1)], Firewall::Open)));
        let start = || {
            Service::start(
                &dir,
                Files::default(),
                Fake(Arc::clone(&system)),
                Arc::new(|_, _| {}),
                || {},
            )
            .unwrap()
        };
        let service = start();
        let port = 20_000 + u16::try_from(std::process::id() % 10_000).unwrap();
        service.set_port(port);
        service.enable(true);
        let plain = format!("http://127.0.0.1:{port}/");
        let view = until(&service, |view| view.url.is_some());
        assert_eq!((view.url.as_ref(), view.fingerprint), (Some(&plain), None));
        service.set_https(true);
        let encrypted = format!("https://127.0.0.1:{port}/");
        let view = until(&service, |view| view.url.as_ref() == Some(&encrypted));
        let fingerprint = view.fingerprint.unwrap();
        // The choice and the certificate hold after a restart.
        drop(service);
        let service = start();
        let view = until(&service, |view| view.url.is_some());
        assert_eq!(view.url.as_ref(), Some(&encrypted));
        assert_eq!(view.fingerprint, Some(fingerprint));
        // A folder in the certificate's place: neither read nor written.
        service.enable(false);
        until(&service, |view| view.idle == Some(Idle::Off));
        let file = keys::folder(&dir).join(crate::phone::certificate::FILE);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        service.enable(true);
        let view = until(&service, |view| matches!(view.idle, Some(Idle::Failed(_))));
        assert_eq!((view.url, view.fingerprint), (None, None));
        assert!(view.config.https);
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        let error = view.idle;
        assert!(format!("{error:?}").contains("certificate"), "{error:?}");
        std::fs::remove_dir(&file).unwrap();
        service.look();
        until(&service, |view| view.url.as_ref() == Some(&encrypted));
        service.enable(false);
        until(&service, |view| view.idle == Some(Idle::Off));
        drop(service);
        let service = start();
        service.enable(true);
        until(&service, |view| view.url.as_ref() == Some(&encrypted));
        service.set_https(false);
        until(&service, |view| view.url.as_ref() == Some(&plain));
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An RVP that starts and cannot read what the user chose does not know
    /// whether that was HTTPS.
    #[test]
    fn a_choice_that_cannot_be_read_is_waited_for() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(keys::folder(&dir)).unwrap();
        let home = network("home", 1);
        let config = Config {
            enabled: true,
            port: 30_000 + u16::try_from(std::process::id() % 10_000).unwrap(),
            https: true,
            network: Some(Chosen::from(&home)),
        };
        let encrypted = format!("https://127.0.0.1:{}/", config.port);
        let file = config_file(&dir);
        let aside = file.with_extension("aside");
        crate::storage::write_json(&file, &config).unwrap();
        let system = Arc::new(Mutex::new((vec![home], Firewall::Open)));
        let start = || {
            Service::start(
                &dir,
                Files::default(),
                Fake(Arc::clone(&system)),
                Arc::new(|_, _| {}),
                || {},
            )
            .unwrap()
        };
        // A folder in the file's place.
        let hide = || {
            std::fs::rename(&file, &aside).unwrap();
            std::fs::create_dir(&file).unwrap();
        };
        let show = || {
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(&aside, &file).unwrap();
        };
        let named = |problem: &Option<String>| {
            problem
                .as_ref()
                .is_some_and(|text| text.contains("page.json"))
        };

        // It comes up as soon as the file can be read, without an order.
        hide();
        assert!(Service::wanted(&dir));
        let service = start();
        let view = until(&service, |view| named(&view.problem));
        assert_eq!(view.url, None);
        show();
        let view = until(&service, |view| view.url.is_some());
        assert_eq!((view.url.as_ref(), view.problem), (Some(&encrypted), None));
        drop(service);

        // Turned on meanwhile it says what it waits for, and can be turned
        // off again.
        hide();
        let service = start();
        service.enable(true);
        let view = until(&service, |view| matches!(view.idle, Some(Idle::Failed(_))));
        assert!(format!("{:?}", view.idle).contains("page.json"));
        assert_eq!((view.config.enabled, view.url), (true, None));
        service.enable(false);
        let view = until(&service, |view| view.idle == Some(Idle::Off));
        assert!(!view.config.enabled);
        show();
        service.look();
        let view = until(&service, |view| view.problem.is_none());
        assert_eq!((view.idle, view.url), (Some(Idle::Off), None));
        let off = Config {
            enabled: false,
            ..config
        };
        assert_eq!(read_config(&dir).unwrap(), off);
        drop(service);

        // A damaged one is lost, which the user hears until they choose.
        std::fs::write(&file, b"{\"enabled\":true,\"htt").unwrap();
        assert!(!Service::wanted(&dir));
        let service = start();
        let view = until(&service, |view| named(&view.problem));
        assert_eq!((view.idle, view.url), (Some(Idle::Off), None));
        service.look();
        std::thread::sleep(Duration::from_millis(300));
        assert!(named(&service.view().problem));
        service.set_https(true);
        let view = until(&service, |view| view.problem.is_none());
        assert!(view.config.https);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The certificate of a page that runs is made anew in time, and the page
    /// goes on with the old one while that fails.
    #[test]
    fn a_certificate_that_ends_is_replaced_while_the_page_runs() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-renewal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let system = Arc::new(Mutex::new((vec![network("home", 1)], Firewall::Open)));
        let start = || {
            Service::start(
                &dir,
                Files::default(),
                Fake(Arc::clone(&system)),
                Arc::new(|_, _| {}),
                || {},
            )
            .unwrap()
        };
        let service = start();
        let port = 10_000 + u16::try_from(std::process::id() % 10_000).unwrap();
        service.set_port(port);
        service.set_https(true);
        service.enable(true);
        let first = until(&service, |view| view.url.is_some()).fingerprint;
        drop(service);
        // The next one gets the port at once, while the certificate holds.
        while TcpStream::connect(("127.0.0.1", port)).is_ok() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let file = keys::folder(&dir).join(crate::phone::certificate::FILE);
        crate::phone::certificate::age(&file, keys::now(), 3);
        let service = start();
        let view = until(&service, |view| view.url.is_some());
        assert_eq!(view.fingerprint, first);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        std::thread::sleep(Duration::from_secs(4));
        service.look();
        let view = until(&service, |view| view.problem.is_some());
        assert!(view.problem.unwrap().contains("certificate"));
        assert_eq!((view.fingerprint, view.idle), (first.clone(), None));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
        std::fs::remove_dir(&file).unwrap();
        service.look();
        let view = until(&service, |view| {
            view.url.is_some() && view.fingerprint != first
        });
        assert_eq!((view.idle, view.problem), (None, None));
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write that fails for a moment is made up for, and only what the
    /// user changed in this RVP.
    #[test]
    fn a_choice_that_could_not_be_written_is_written_later() {
        let dir = std::env::temp_dir().join(format!("rvp-phone-unsaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let system = Arc::new(Mutex::new((vec![network("home", 9)], Firewall::Closed)));
        let service = Service::start(
            &dir,
            Files::default(),
            Fake(system),
            Arc::new(|_, _| {}),
            || {},
        )
        .unwrap();
        service.enable(true);
        until(&service, |view| view.idle == Some(Idle::FirewallClosed));
        // A folder in the file's place: neither read nor written.
        let file = config_file(&dir);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        service.enable(false);
        until(&service, |view| {
            view.problem.is_some() && view.idle == Some(Idle::Off)
        });
        // Another RVP changes the port meanwhile.
        std::fs::remove_dir(&file).unwrap();
        let other = Config {
            enabled: true,
            port: 50_123,
            https: true,
            network: None,
        };
        crate::storage::write_json(&file, &other).unwrap();
        service.look();
        let view = until(&service, |view| view.problem.is_none());
        assert_eq!((view.config.enabled, view.config.port), (false, 50_123));
        assert_eq!(read_config(&dir).unwrap(), view.config);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
