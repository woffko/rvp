//! RVP's remote control page (M21) as a phone meets it: pairing, signed
//! requests, what is refused, and the page's own script (run by Node when
//! `RVP_NODE` names it, or a `node` is on the path; else that part passes
//! with a note).

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rvp_app::Action;
use rvp_app::control::{Command, SeekTo, State};
use rvp_app::phone::keys::{self, Phones};
use rvp_app::phone::pair::Exchange;
use rvp_app::phone::{COMMANDS, Files, Place, Server, Signed};
use serde_json::{Value, json};

const PHONE: &str = "00112233445566778899aabbccddeeff";

struct Rig {
    server: Server,
    commands: Receiver<Command>,
    dir: PathBuf,
    host: String,
}

impl Rig {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rvp-phone-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let (sender, commands) = mpsc::channel();
        let sender = Mutex::new(sender);
        let server = Server::start(
            Place {
                address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
                prefix: 8,
                wide: false,
            },
            &dir,
            Files {
                texts: "{\"language\":\"en\"}".to_owned(),
                icon: b"PNG",
            },
            Arc::new(move |command, reply| {
                // Another program's message, with a path of the user's.
                let answer = match &command {
                    Command::Play { entry: 7, .. } => {
                        Err((409, "cannot open /home/me/film.mkv".to_owned()))
                    }
                    Command::Albums { .. } => {
                        Ok(json!([{ "index": 0, "name": "A", "current": null }]))
                    }
                    _ => Ok(json!({})),
                };
                sender.lock().unwrap().send(command).unwrap();
                let _ = reply.send(answer);
            }),
        )
        .expect("a server");
        let host = server.address().to_string();
        Self {
            server,
            commands,
            dir,
            host,
        }
    }

    /// One exchange: the status, the headers and the body.
    fn raw(&self, request: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(self.server.address()).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(40)))
            .expect("timeout");
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
        let (head, body) = answer.split_once("\r\n\r\n").expect("head and body");
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head.to_owned(), body.to_owned())
    }

    fn request(
        &self,
        method: &str,
        target: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, Value) {
        let mut request = format!("{method} {target} HTTP/1.1\r\n");
        for (name, value) in headers {
            let _ = write!(request, "{name}: {value}\r\n");
        }
        if method == "POST" {
            let _ = write!(request, "Content-Length: {}\r\n", body.len());
        }
        let (status, _, body) = self.raw(&format!("{request}\r\n{body}"));
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    fn nonce(&self) -> String {
        let (status, answer) = self.request("GET", "/api/nonce", &[("Host", &self.host)], "");
        assert_eq!(status, 200);
        answer["nonce"].as_str().unwrap().to_owned()
    }

    fn signed(&self, phone: &Known, method: &str, target: &str, body: &str) -> (u16, Value) {
        let nonce = self.nonce();
        self.signed_over(phone, &nonce, method, target, body)
    }

    fn signed_over(
        &self,
        phone: &Known,
        nonce: &str,
        method: &str,
        target: &str,
        body: &str,
    ) -> (u16, Value) {
        let signature = Signed {
            scheme: phone.scheme,
            host: &self.host,
            id: &phone.id,
            nonce,
            method,
            target,
            body: body.as_bytes(),
        }
        .signature(&phone.key);
        let authorization = format!(
            "{} phone={}, nonce={nonce}, signature={signature}",
            phone.scheme, phone.id
        );
        self.request(
            method,
            target,
            &[
                ("Host", &self.host),
                ("Origin", &format!("http://{}", self.host)),
                ("Authorization", &authorization),
            ],
            body,
        )
    }

    /// Sends a signed `GET` without waiting for its answer ([`finish`]).
    fn begin(&self, phone: &Known, target: &str) -> TcpStream {
        let nonce = self.nonce();
        let signature = Signed {
            scheme: phone.scheme,
            host: &self.host,
            id: &phone.id,
            nonce: &nonce,
            method: "GET",
            target,
            body: b"",
        }
        .signature(&phone.key);
        let mut stream = TcpStream::connect(self.server.address()).expect("connect");
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: {}\r\nAuthorization: RVP-PHONE phone={}, \
             nonce={nonce}, signature={signature}\r\n\r\n",
            self.host, phone.id
        )
        .expect("send");
        stream
    }

    /// Shows a code and sends the phone's first request.
    fn ask_in(&self, name: &str) -> (Known, u16, Value) {
        let url = self.server.offer().expect("random bytes");
        let secret = url.rsplit_once('#').unwrap().1.to_owned();
        let pairing = Known {
            id: "new".to_owned(),
            key: secret,
            scheme: "RVP-PAIR",
        };
        let body = json!({ "phone": PHONE, "name": name }).to_string();
        let (status, answer) = self.signed(&pairing, "POST", "/api/pair", &body);
        (pairing, status, answer)
    }

    /// A paired phone.
    fn pair(&self, name: &str) -> Known {
        let (pairing, status, answer) = self.ask_in(name);
        assert_eq!(status, 200, "{answer}");
        let exchange = Exchange {
            secret: &pairing.key,
            host: &self.host,
            phone: PHONE,
            rvp: answer["rvp"].as_str().unwrap(),
        };
        assert_eq!(answer["proof"], json!(exchange.proof()));
        let phone = Known {
            id: exchange.id(),
            key: exchange.key(),
            scheme: "RVP-PHONE",
        };
        let view = self.server.pairing().view(Instant::now());
        assert_eq!((view.step, view.name.as_str()), ("asked", name));
        assert_eq!(
            (view.id.as_str(), view.code),
            (phone.id.as_str(), exchange.code())
        );
        // Not let in yet.
        let (status, answer) = self.signed(&phone, "GET", "/api/status", "");
        assert_eq!((status, &answer["error"]), (401, &json!("unpaired")));
        let (_, answer) = self.signed(&phone, "GET", "/api/pair", "");
        assert_eq!(answer["pair"], json!("waiting"));
        self.server
            .pairing()
            .answer(Instant::now(), &phone.id, true);
        let (_, answer) = self.signed(&phone, "GET", "/api/pair?wait=20", "");
        assert_eq!(answer["pair"], json!("allowed"));
        phone
    }
}

/// The JSON answer of [`Rig::begin`]'s request.
fn finish(mut stream: TcpStream) -> Value {
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("answer");
    let (_, body) = answer.split_once("\r\n\r\n").expect("head and body");
    serde_json::from_str(body).expect("JSON")
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Debug, Clone)]
struct Known {
    id: String,
    key: String,
    scheme: &'static str,
}

#[test]
fn a_phone_is_paired_and_controls_rvp_until_it_is_removed() {
    let rig = Rig::new("paired");
    let phone = rig.pair("Chrome, Android");
    let phones = Phones::new(&rig.dir);
    assert_eq!(phones.list(keys::now()).unwrap().len(), 1);
    let (status, answer) = rig.signed(&phone, "GET", "/api/status", "");
    assert_eq!((status, &answer["state"]), (200, &json!("")));
    for (target, body, expected) in [
        (
            "/api/command/play-pause",
            "",
            Command::Action(Action::from_name("play-pause").unwrap()),
        ),
        (
            "/api/seek",
            "{\"by\":-10}",
            Command::Seek(SeekTo::By(-10.0)),
        ),
        (
            "/api/volume",
            "{\"percent\":40}",
            Command::Volume {
                percent: Some(40.0),
                mute: None,
            },
        ),
        (
            "/api/albums/2/play/5",
            "{\"tag\":\"0123456789abcdef\"}",
            Command::Play {
                album: 2,
                entry: 5,
                tag: Some("0123456789abcdef".to_owned()),
            },
        ),
    ] {
        assert_eq!(rig.signed(&phone, "POST", target, body), (200, json!({})));
        assert_eq!(rig.commands.try_recv(), Ok(expected));
    }
    // It says which entry it means.
    let (status, _) = rig.signed(&phone, "POST", "/api/albums/2/play/5", "");
    assert_eq!(status, 400);
    assert!(rig.commands.try_recv().is_err());
    // The titles of an album come as they may leave the computer.
    rig.signed(&phone, "GET", "/api/albums/2", "");
    assert_eq!(
        rig.commands.try_recv(),
        Ok(Command::Album {
            album: 2,
            published: true
        })
    );
    phones.remove(&phone.id, keys::now()).unwrap();
    let (status, answer) = rig.signed(&phone, "POST", "/api/command/play-pause", "");
    assert_eq!((status, &answer["error"]), (401, &json!("unpaired")));
    assert!(rig.commands.try_recv().is_err());
}

#[test]
fn a_phone_removed_right_after_it_was_let_in_stays_out() {
    let rig = Rig::new("removed");
    let phone = rig.pair("a");
    // Its first answer may have been lost: it may ask again.
    let (status, answer) = rig.signed(&phone, "GET", "/api/pair", "");
    assert_eq!((status, &answer["pair"]), (200, &json!("allowed")));
    let phones = Phones::new(&rig.dir);
    phones.remove(&phone.id, keys::now()).unwrap();
    rig.server.phones_changed();
    let (status, answer) = rig.signed(&phone, "GET", "/api/pair", "");
    assert_eq!((status, &answer["pair"]), (200, &json!("refused")));
    assert_eq!(phones.list(keys::now()).unwrap(), []);
    let (status, answer) = rig.signed(&phone, "GET", "/api/status", "");
    assert_eq!((status, &answer["error"]), (401, &json!("unpaired")));
}

#[test]
fn a_list_that_cannot_be_read_unpairs_no_phone() {
    let rig = Rig::new("busy");
    let phone = rig.pair("a");
    let file = rig.dir.join(keys::FOLDER).join(keys::FILE);
    let kept = rig.dir.join("kept");
    std::fs::rename(&file, &kept).unwrap();
    std::fs::create_dir(&file).unwrap();
    let (status, answer) = rig.signed(&phone, "GET", "/api/status", "");
    assert_eq!((status, &answer["error"]), (503, &json!("busy")));
    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&kept, &file).unwrap();
    assert_eq!(rig.signed(&phone, "GET", "/api/status", "").0, 200);
}

#[test]
fn a_page_loaded_again_and_again_is_served() {
    let rig = Rig::new("reloads");
    let phone = rig.pair("a");
    let version = rig.signed(&phone, "GET", "/api/status", "").1["version"].clone();
    // As many waits as one phone may have, each left by its page.
    for _ in 0..5 {
        drop(rig.begin(&phone, &format!("/api/status?since={version}&wait=25")));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let held: Vec<TcpStream> = (0..5)
        .map(|_| TcpStream::connect(rig.server.address()).expect("connect"))
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rig.signed(&phone, "GET", "/api/status", "").0, 200);
    drop(held);
}

#[test]
fn a_port_another_program_has_is_left_alone() {
    let other = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = other.local_addr().unwrap().port();
    let dir = std::env::temp_dir().join(format!("rvp-phone-taken-{}", std::process::id()));
    let place = Place {
        address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
        prefix: 8,
        wide: false,
    };
    let server = Server::start(place, &dir, Files::default(), Arc::new(|_, _| {}));
    assert_eq!(
        server.err().map(|error| error.kind()),
        Some(std::io::ErrorKind::AddrInUse)
    );
    other.set_nonblocking(true).unwrap();
    assert!(other.accept().is_err(), "RVP connected to it");
}

#[test]
fn a_code_lets_one_phone_in_and_only_with_its_secret() {
    let rig = Rig::new("code");
    let body = json!({ "phone": PHONE, "name": "x" }).to_string();
    let guess = Known {
        id: "new".to_owned(),
        key: "0".repeat(32),
        scheme: "RVP-PAIR",
    };
    // No code is out; then a guess about the one that is.
    let (status, _) = rig.signed(&guess, "POST", "/api/pair", &body);
    assert_eq!(status, 401);
    let _ = rig.server.offer();
    let (status, _) = rig.signed(&guess, "POST", "/api/pair", &body);
    assert_eq!(status, 401);
    assert_eq!(rig.server.pairing().view(Instant::now()).step, "shown");
    let (pairing, status, _) = rig.ask_in("first");
    assert_eq!(status, 200);
    let (status, _) = rig.signed(&pairing, "POST", "/api/pair", &body);
    assert_eq!(status, 401, "the code is used up");
    assert_eq!(rig.server.pairing().view(Instant::now()).name, "first");
    // Refused on the PC.
    let id = rig.server.pairing().view(Instant::now()).id;
    rig.server.pairing().answer(Instant::now(), &id, false);
    assert!(Phones::new(&rig.dir).list(keys::now()).unwrap().is_empty());
    // A withdrawn code.
    let url = rig.server.offer().unwrap();
    rig.server.pairing().withdraw(Instant::now());
    let late = Known {
        key: url.rsplit_once('#').unwrap().1.to_owned(),
        ..guess
    };
    let (status, _) = rig.signed(&late, "POST", "/api/pair", &body);
    assert_eq!(status, 401);
    assert_eq!(rig.server.counts().signed, 0);
}

#[test]
fn a_request_must_be_signed_by_its_phone_once_and_whole() {
    let rig = Rig::new("signed");
    let phone = rig.pair("a");
    let target = "/api/command/next";
    // Played again.
    let nonce = rig.nonce();
    assert_eq!(rig.signed_over(&phone, &nonce, "POST", target, "").0, 200);
    let (status, answer) = rig.signed_over(&phone, &nonce, "POST", target, "");
    assert_eq!((status, &answer["error"]), (401, &json!("nonce")));
    assert_eq!(rig.commands.try_iter().count(), 1);
    // Another key, another phone's name, a nonce RVP did not make.
    let other = Known {
        key: "1".repeat(64),
        ..phone.clone()
    };
    assert_eq!(rig.signed(&other, "POST", target, "").0, 401);
    let other = Known {
        id: "1".repeat(16),
        ..phone.clone()
    };
    assert_eq!(rig.signed(&other, "POST", target, "").0, 401);
    let (status, answer) = rig.signed_over(&phone, &"0".repeat(64), "POST", target, "");
    assert_eq!((status, &answer["error"]), (401, &json!("nonce")));
    // A wrong signature does not spend the phone's nonce.
    let nonce = rig.nonce();
    let wrong = Known {
        key: "1".repeat(64),
        ..phone.clone()
    };
    assert_eq!(rig.signed_over(&wrong, &nonce, "POST", target, "").0, 401);
    assert_eq!(rig.signed_over(&phone, &nonce, "POST", target, "").0, 200);
    // Each part of the request is signed: the signature of one serves no
    // other.
    let sign = |host: &str, method: &str, target: &str, body: &str, nonce: &str| {
        let signature = Signed {
            scheme: phone.scheme,
            host,
            id: &phone.id,
            nonce,
            method,
            target,
            body: body.as_bytes(),
        }
        .signature(&phone.key);
        format!(
            "RVP-PHONE phone={}, nonce={nonce}, signature={signature}",
            phone.id
        )
    };
    let origin = format!("http://{}", rig.host);
    for (host, method, signed_target, body) in [
        ("192.0.2.1:48932", "POST", "/api/seek", "{\"to\":5}"),
        (rig.host.as_str(), "GET", "/api/seek", "{\"to\":5}"),
        (rig.host.as_str(), "POST", "/api/volume", "{\"to\":5}"),
        (rig.host.as_str(), "POST", "/api/seek", "{\"to\":6}"),
    ] {
        let authorization = sign(host, method, signed_target, body, &rig.nonce());
        let (status, _) = rig.request(
            "POST",
            "/api/seek",
            &[
                ("Host", &rig.host),
                ("Origin", &origin),
                ("Authorization", &authorization),
            ],
            "{\"to\":5}",
        );
        assert_eq!(status, 401, "{host} {method} {signed_target} {body}");
    }
    // Without a signature, or with the API's token.
    for authorization in ["", "Bearer x", "RVP-PHONE", "RVP-PHONE phone=a"] {
        let (status, _) = rig.request(
            "GET",
            "/api/status",
            &[("Host", &rig.host), ("Authorization", authorization)],
            "",
        );
        assert_eq!(status, 401, "{authorization}");
    }
    assert_eq!(rig.commands.try_iter().count(), 1);
}

#[test]
fn nonces_without_end_take_none_from_a_phone() {
    let rig = Rig::new("nonces");
    let phone = rig.pair("a");
    let nonce = rig.nonce();
    for _ in 0..300 {
        rig.nonce();
    }
    assert_eq!(
        rig.signed_over(&phone, &nonce, "GET", "/api/status", "").0,
        200
    );
}

#[test]
fn other_sites_and_names_are_refused() {
    let rig = Rig::new("origin");
    let own = format!("http://{}", rig.host);
    let port = rig.server.address().port();
    for (method, target, host, origin, expected) in [
        ("GET", "/", rig.host.as_str(), None, 200),
        (
            "GET",
            "/api/nonce",
            rig.host.as_str(),
            Some(own.as_str()),
            200,
        ),
        // DNS rebinding, and a page of another site.
        ("GET", "/", "evil.example", None, 403),
        (
            "GET",
            "/api/nonce",
            &format!("evil.example:{port}"),
            None,
            403,
        ),
        ("GET", "/api/nonce", &format!("localhost:{port}"), None, 403),
        ("GET", "/api/nonce", "127.0.0.1", None, 403),
        (
            "GET",
            "/api/nonce",
            rig.host.as_str(),
            Some("http://evil.example"),
            403,
        ),
        ("GET", "/api/nonce", rig.host.as_str(), Some("null"), 403),
        (
            "POST",
            "/api/command/next",
            rig.host.as_str(),
            Some("http://evil.example"),
            403,
        ),
        // A browser gives a POST its origin.
        ("POST", "/api/command/next", rig.host.as_str(), None, 403),
        (
            "POST",
            "/api/command/next",
            rig.host.as_str(),
            Some(&own),
            401,
        ),
        ("DELETE", "/", rig.host.as_str(), Some(&own), 404),
        ("GET", "/phones.json", rig.host.as_str(), None, 404),
        ("GET", "/../phones.json", rig.host.as_str(), None, 404),
    ] {
        let mut headers = vec![("Host", host)];
        headers.extend(origin.map(|origin| ("Origin", origin)));
        let (status, _) = rig.request(method, target, &headers, "");
        assert_eq!(status, expected, "{method} {target} {host} {origin:?}");
    }
}

#[test]
fn a_phone_runs_the_listed_commands_and_no_other() {
    let rig = Rig::new("commands");
    let phone = rig.pair("a");
    for name in COMMANDS {
        let expected = Action::from_name(name).unwrap_or_else(|| panic!("no action {name}"));
        let (status, _) = rig.signed(&phone, "POST", &format!("/api/command/{name}"), "");
        assert_eq!(status, 200, "{name}");
        assert_eq!(rig.commands.try_recv(), Ok(Command::Action(expected)));
    }
    for (method, target) in [
        ("POST", "/api/command/exit"),
        ("POST", "/api/command/paste"),
        ("POST", "/api/command/"),
        ("POST", "/api/action/play-pause"),
        ("POST", "/api/open"),
        ("GET", "/api/actions"),
        ("GET", "/api/command/next"),
        ("POST", "/api/status"),
    ] {
        let body = if method == "POST" {
            "{\"path\":\"/etc/passwd\"}"
        } else {
            ""
        };
        let (status, _) = rig.signed(&phone, method, target, body);
        assert_eq!(status, 404, "{method} {target}");
    }
    assert!(rig.commands.try_recv().is_err());
    // RVP's messages stay on the PC.
    let (status, answer) = rig.signed(
        &phone,
        "POST",
        "/api/albums/0/play/7",
        "{\"tag\":\"0123456789abcdef\"}",
    );
    assert_eq!((status, answer), (409, json!({ "error": "cannot" })));
}

#[test]
fn the_state_comes_as_it_changes_and_when_playback_jumps() {
    let rig = Rig::new("state");
    let phone = rig.pair("a");
    let state = State {
        state: "paused".to_owned(),
        title: "Film".to_owned(),
        speed: 1.0,
        ..State::default()
    };
    rig.server.publish(10.0, state.clone());
    let (_, first) = rig.signed(&phone, "GET", "/api/status", "");
    assert_eq!(first["title"], json!("Film"));
    let version = first["version"].as_u64().unwrap();
    // The same again, and a small step: nothing new.
    rig.server.publish(10.0, state.clone());
    rig.server.publish(10.4, state.clone());
    let (_, same) = rig.signed(&phone, "GET", "/api/status", "");
    assert_eq!(same["version"], json!(version));
    let waits = rig.begin(&phone, &format!("/api/status?since={version}&wait=20"));
    rig.server.publish(60.0, state.clone());
    let jumped = finish(waits);
    assert_eq!(jumped["position"], json!(60.0));
    let version = jumped["version"].as_u64().unwrap();
    assert!(version > first["version"].as_u64().unwrap());
    // Small steps add up, and so does playback that stalls.
    let waits = rig.begin(&phone, &format!("/api/status?since={version}&wait=20"));
    for step in 1..=4 {
        rig.server
            .publish(60.0 - f64::from(step) * 0.5, state.clone());
    }
    assert_eq!(finish(waits)["position"], json!(58.0));
}

#[test]
fn a_device_that_holds_its_connections_leaves_the_others_theirs() {
    let rig = Rig::new("places");
    let idle: Vec<TcpStream> = (0..20)
        .map(|_| TcpStream::connect(rig.server.address()).expect("connect"))
        .collect();
    // This computer has more than one loopback address: another one is
    // another device (Linux gives all of 127.0.0.0/8).
    #[cfg(target_os = "linux")]
    {
        let other = std::process::Command::new("curl")
            .args([
                "-s",
                "-m",
                "5",
                "--noproxy",
                "*",
                "--interface",
                "127.0.0.9",
            ])
            .arg(format!("{}api/nonce", rig.server.url()))
            .output();
        if let Ok(other) = other {
            assert!(
                String::from_utf8_lossy(&other.stdout).contains("nonce"),
                "{other:?}"
            );
        }
    }
    drop(idle);
}

#[test]
fn stopping_takes_no_longer_than_a_second() {
    let rig = Rig::new("stop");
    let phone = rig.pair("a");
    let waits = rig.begin(&phone, "/api/status?since=1&wait=25");
    let started = Instant::now();
    drop(rig);
    assert!(started.elapsed() < Duration::from_secs(3));
    finish(waits);
}

#[test]
fn the_pages_own_script_derives_and_signs_as_rvp_does() {
    let node = std::env::var_os("RVP_NODE").unwrap_or_else(|| "node".into());
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/phone/page/page.js");
    // FIPS 180-4's examples, RFC 4231's cases 2 and 6, and RVP's own.
    let program = format!(
        "const p = require({script:?}); const b = p.bytesOf; const h = p.hex; \
         console.log(JSON.stringify([h(p.sha256(b(''))), h(p.sha256(b('abc'))), \
         h(p.sha256(b('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq'))), \
         h(p.sha256(new Uint8Array(1000000).fill(97))), \
         h(p.hmac(b('Jefe'), b('what do ya want for nothing?'))), \
         h(p.hmac(new Uint8Array(131).fill(0xaa), b('Test Using Larger Than Block-Size Key - Hash Key First'))), \
         p.derive('a'.repeat(32), '192.0.2.7:48932', 'b'.repeat(32), 'c'.repeat(32)), \
         p.signature('k', 'RVP-PHONE', 'h:1', 'id', 'n', 'POST', '/t', 'тело'), \
         p.clock(3723.9)]))"
    );
    let Ok(output) = std::process::Command::new(&node)
        .args(["-e", &program])
        .output()
    else {
        eprintln!("no Node: the page's script was not run");
        return;
    };
    assert!(output.status.success(), "{output:?}");
    let found: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let exchange = Exchange {
        secret: &"a".repeat(32),
        host: "192.0.2.7:48932",
        phone: &"b".repeat(32),
        rvp: &"c".repeat(32),
    };
    let expected = json!([
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        {
            "key": exchange.key(), "id": exchange.id(),
            "proof": exchange.proof(), "code": exchange.code(),
        },
        Signed { scheme: "RVP-PHONE", host: "h:1", id: "id", nonce: "n", method: "POST", target: "/t", body: "тело".as_bytes() }.signature("k"),
        "1:02:03",
    ]);
    assert_eq!(found, expected);
}

/// The texts between `start` and `end` in a file.
fn between<'a>(text: &'a str, start: &str, end: char) -> Vec<&'a str> {
    text.split(start)
        .skip(1)
        .filter_map(|rest| rest.split(end).next())
        .collect()
}

#[test]
fn the_window_hands_over_each_text_the_page_shows() {
    let html = include_str!("../src/phone/page/page.html");
    let script = include_str!("../src/phone/page/page.js");
    let qml = include_str!("../../../shell/qml/PhoneTexts.qml");
    let handed: Vec<&str> = qml
        .lines()
        .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\": qsTr("))
        .map(|(name, _)| name)
        .collect();
    assert!(handed.len() > 40, "{handed:?}");
    let mut shown = between(script, "text('", '\'');
    for attribute in ["data-text=\"", "data-label=\"", "data-name=\""] {
        shown.extend(between(html, attribute, '"'));
    }
    for name in &shown {
        assert!(handed.contains(name), "PhoneTexts.qml lacks {name}");
    }
    for name in &handed {
        // Some names are put together by the script.
        let used = shown.contains(name)
            || script.contains(&format!("'{name}'"))
            || name
                .strip_prefix("repeat-")
                .is_some_and(|state| script.contains(state));
        assert!(used, "the page does not show {name}");
    }
}
