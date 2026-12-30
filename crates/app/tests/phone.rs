//! RVP's remote control page (M21) as a phone meets it: pairing, signed
//! requests, what is refused, and the page's own script (run by Node when
//! `RVP_NODE` names it, or a `node` is on the path; else that part passes
//! with a note). What a phone does is tried over HTTP and over HTTPS; there
//! the phone trusts RVP's certificate alone, so that its address, its dates,
//! its use and its signature are checked too.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rvp_app::Action;
use rvp_app::control::{Command, SeekTo, State};
use rvp_app::phone::keys::{self, Phones};
use rvp_app::phone::pair::Exchange;
use rvp_app::phone::{COMMANDS, Files, Place, Server, Signed, certificate};
use serde_json::{Value, json};

const PHONE: &str = "00112233445566778899aabbccddeeff";
/// More than a connection's buffers hold.
const LONG: usize = 24_000_000;

/// A phone's connection: TCP, or TLS on it.
enum Line {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Line {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.read(bytes),
            Self::Tls(tls) => tls.read(bytes),
        }
    }
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.write(bytes),
            Self::Tls(tls) => tls.write(bytes),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

/// How a browser leaves.
#[derive(Debug, Clone, Copy)]
enum Leaving {
    /// Closes its connection (Chromium).
    Silently,
    /// Says so first, as the standard asks.
    WithGoodbye,
}

impl Line {
    fn leave(self, leaving: Leaving) {
        if let (Self::Tls(mut tls), Leaving::WithGoodbye) = (self, leaving) {
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    }
}

/// What a phone needs that trusts the certificate in the page's folder and
/// no other.
fn trust(dir: &Path) -> Arc<ClientConfig> {
    let file = dir.join(keys::FOLDER).join(certificate::FILE);
    let kept: Value =
        serde_json::from_slice(&std::fs::read(file).expect("the certificate")).expect("JSON");
    let digits = kept["certificate"].as_str().expect("the certificate");
    let der: Vec<u8> = (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits"))
        .collect();
    let mut roots = RootCertStore::empty();
    roots.add(der.into()).expect("a certificate to trust");
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

struct Rig {
    server: Server,
    commands: Receiver<Command>,
    dir: PathBuf,
    host: String,
    /// Of a page over HTTPS.
    trust: Option<Arc<ClientConfig>>,
}

impl Rig {
    /// The page over HTTP, and then over HTTPS.
    fn both(name: &str) -> impl Iterator<Item = Self> {
        [false, true].into_iter().map(move |https| {
            let dir = std::env::temp_dir()
                .join(format!("rvp-phone-{name}-{https}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("dir");
            Self::on(dir, https)
        })
    }

    fn on(dir: PathBuf, https: bool) -> Self {
        let (sender, commands) = mpsc::channel();
        let sender = Mutex::new(sender);
        let server = Server::start(
            Place {
                address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
                prefix: 8,
                wide: false,
                https,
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
                    // A long one.
                    Command::Album { album: 9, .. } => Ok(json!("A".repeat(LONG))),
                    _ => Ok(json!({})),
                };
                sender.lock().unwrap().send(command).unwrap();
                let _ = reply.send(answer);
            }),
        )
        .expect("a server");
        let host = server.address().to_string();
        assert_eq!(server.fingerprint().is_some(), https);
        let trust = https.then(|| trust(&dir));
        Self {
            server,
            commands,
            dir,
            host,
            trust,
        }
    }

    fn origin(&self) -> String {
        self.server.url().trim_end_matches('/').to_owned()
    }

    fn connect(&self) -> Line {
        let tcp = TcpStream::connect(self.server.address()).expect("connect");
        tcp.set_read_timeout(Some(Duration::from_secs(40)))
            .expect("timeout");
        match &self.trust {
            None => Line::Plain(tcp),
            Some(trust) => {
                let name = Ipv4Addr::LOCALHOST.into();
                let tls = ClientConnection::new(Arc::clone(trust), ServerName::IpAddress(name))
                    .expect("a phone's side");
                Line::Tls(Box::new(StreamOwned::new(tls, tcp)))
            }
        }
    }

    /// One exchange: the status, the headers and the body.
    fn raw(&self, request: &str) -> (u16, String, String) {
        let mut stream = self.connect();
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
                ("Origin", &self.origin()),
                ("Authorization", &authorization),
            ],
            body,
        )
    }

    /// Sends a signed `GET` without waiting for its answer ([`finish`]).
    fn begin(&self, phone: &Known, target: &str) -> Line {
        self.begin_over(phone, &self.nonce(), target)
    }

    fn begin_over(&self, phone: &Known, nonce: &str, target: &str) -> Line {
        let signature = Signed {
            scheme: phone.scheme,
            host: &self.host,
            id: &phone.id,
            nonce,
            method: "GET",
            target,
            body: b"",
        }
        .signature(&phone.key);
        let mut stream = self.connect();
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
fn finish(mut stream: Line) -> Value {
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
    for rig in Rig::both("paired") {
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
}

#[test]
fn a_phone_removed_right_after_it_was_let_in_stays_out() {
    for rig in Rig::both("removed") {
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
}

#[test]
fn a_list_that_cannot_be_read_unpairs_no_phone() {
    for rig in Rig::both("busy") {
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
}

#[test]
fn a_page_loaded_again_and_again_is_served() {
    for rig in Rig::both("reloads") {
        let phone = rig.pair("a");
        let version = rig.signed(&phone, "GET", "/api/status", "").1["version"].clone();
        // As many waits as one phone may have, each left by its page.
        for leaving in [
            Leaving::Silently,
            Leaving::WithGoodbye,
            Leaving::Silently,
            Leaving::WithGoodbye,
            Leaving::Silently,
        ] {
            let mut wait = rig.begin(&phone, &format!("/api/status?since={version}&wait=25"));
            // As a browser, which reads all the time: what RVP sends after the
            // handshake is read, and no answer is.
            if let Line::Tls(tls) = &mut wait {
                tls.sock
                    .set_read_timeout(Some(Duration::from_millis(100)))
                    .unwrap();
                assert!(tls.read(&mut [0; 64]).is_err());
            }
            wait.leave(leaving);
        }
        std::thread::sleep(Duration::from_millis(2500));
        let held: Vec<TcpStream> = (0..5)
            .map(|_| TcpStream::connect(rig.server.address()).expect("connect"))
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(rig.signed(&phone, "GET", "/api/status", "").0, 200);
        drop(held);
    }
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
        https: false,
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
    for rig in Rig::both("code") {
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
}

#[test]
fn a_request_must_be_signed_by_its_phone_once_and_whole() {
    for rig in Rig::both("signed") {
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
        let origin = rig.origin();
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
}

#[test]
fn nonces_without_end_take_none_from_a_phone() {
    for rig in Rig::both("nonces") {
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
}

#[test]
fn other_sites_and_names_are_refused() {
    for rig in Rig::both("origin") {
        let own = rig.origin();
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
}

#[test]
fn a_phone_runs_the_listed_commands_and_no_other() {
    for rig in Rig::both("commands") {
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
}

#[test]
fn the_state_comes_as_it_changes_and_when_playback_jumps() {
    for rig in Rig::both("state") {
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
}

#[test]
fn a_device_that_holds_its_connections_leaves_the_others_theirs() {
    for rig in Rig::both("places") {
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
                    "-k",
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
}

#[test]
fn stopping_takes_no_longer_than_a_second() {
    for rig in Rig::both("stop") {
        let phone = rig.pair("a");
        let waits = rig.begin(&phone, "/api/status?since=1&wait=25");
        // One that RVP has not read by then would get no answer.
        std::thread::sleep(Duration::from_millis(500));
        let started = Instant::now();
        drop(rig);
        assert!(started.elapsed() < Duration::from_secs(3));
        finish(waits);
    }
}

/// What a connection hears that sends `first` and then a zero byte twice a
/// second, and for how long it is kept.
fn drip(address: SocketAddrV4, first: &[u8]) -> (Vec<u8>, Duration) {
    let mut tcp = TcpStream::connect(address).expect("connect");
    tcp.set_read_timeout(Some(Duration::from_millis(500)))
        .expect("timeout");
    let started = Instant::now();
    tcp.write_all(first).expect("send");
    let (mut heard, mut chunk) = (Vec::new(), [0; 512]);
    while started.elapsed() < Duration::from_secs(20) {
        match tcp.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => heard.extend_from_slice(&chunk[..count]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if tcp.write_all(&[0]).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    (heard, started.elapsed())
}

/// A request or a handshake that comes a byte at a time ends in time, over
/// HTTPS too, where one read of RVP's is several of the system's.
#[test]
fn a_slow_request_does_not_hold_its_connection() {
    for rig in Rig::both("slow") {
        let address = rig.server.address();
        std::thread::scope(|scope| {
            let slow = [
                // A record that says 16 KB come, a request, and nothing.
                scope.spawn(|| drip(address, &[0x16, 3, 1, 0x40, 0]).1),
                scope.spawn(|| drip(address, b"GET / HTTP/1.1\r\nX: ").1),
                scope.spawn(|| {
                    let mut tcp = TcpStream::connect(address).expect("connect");
                    let started = Instant::now();
                    let _ = tcp.read_to_end(&mut Vec::new());
                    started.elapsed()
                }),
            ];
            for thread in slow {
                let kept = thread.join().unwrap();
                assert!(kept < Duration::from_secs(8), "{kept:?}");
            }
        });
    }
}

/// A browser that comes over HTTP to the page over HTTPS is led there and
/// gets nothing else; one that comes over HTTPS to the page over HTTP is
/// told at once that there is no TLS.
#[test]
fn the_other_kind_of_connection_gets_nothing_of_the_page() {
    let plain = |rig: &Rig, request: String| {
        let mut tcp = TcpStream::connect(rig.server.address()).expect("connect");
        tcp.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        tcp.read_to_string(&mut answer).expect("answer");
        answer
    };
    for rig in Rig::both("astray") {
        if rig.trust.is_none() {
            let hello = [&[0x16, 3, 1, 0, 5][..], &[1, 0, 0, 1, 0]].concat();
            let (heard, kept) = drip(rig.server.address(), &hello);
            assert_eq!(heard, [21, 3, 3, 0, 2, 2, 40]);
            assert!(kept < Duration::from_secs(2), "{kept:?}");
            continue;
        }
        let head = |method: &str, target: &str, host: &str| {
            format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n\r\n")
        };
        let answer = plain(&rig, head("GET", "/", &rig.host));
        assert!(answer.starts_with("HTTP/1.1 307 "), "{answer}");
        assert!(
            answer.contains(&format!("\r\nLocation: https://{}/\r\n", rig.host)),
            "{answer}"
        );
        assert!(answer.ends_with("\r\n\r\n"), "{answer}");
        for (method, target, host, status) in [
            ("GET", "/", "evil.example", 403),
            ("GET", "/page.js", &rig.host, 401),
            ("GET", "/texts.json", &rig.host, 401),
            ("GET", "/api/nonce", &rig.host, 401),
            ("GET", "/api/status", &rig.host, 401),
            ("POST", "/", &rig.host, 401),
        ] {
            let answer = plain(&rig, head(method, target, host));
            assert!(
                answer.starts_with(&format!("HTTP/1.1 {status} ")),
                "{method} {target}: {answer}"
            );
            let word = if status == 401 { "https" } else { "refused" };
            assert!(
                answer.ends_with(&format!("\r\n\r\n{{\"error\":\"{word}\"}}")),
                "{answer}"
            );
        }
    }
}

/// Whoever listened, or stood between, while the page was on HTTP may have
/// a phone's key: it opens nothing once the user chose HTTPS, nor the other
/// way round. The phone comes back in when they change it back.
#[test]
fn a_key_serves_only_over_the_connection_it_was_paired_over() {
    for rig in Rig::both("schemes") {
        let https = rig.trust.is_some();
        let phone = rig.pair("a");
        let listed = Phones::new(&rig.dir).list(keys::now()).unwrap();
        assert_eq!(listed[0].https, https);
        let other = Rig::on(rig.dir.clone(), !https);
        let (status, answer) = other.signed(&phone, "GET", "/api/status", "");
        assert_eq!((status, &answer["error"]), (401, &json!("unpaired")));
        // It stays in the list.
        assert_eq!(rig.signed(&phone, "GET", "/api/status", "").0, 200);
        let again = other.pair("a");
        assert_eq!(other.signed(&again, "GET", "/api/status", "").0, 200);
        assert_eq!(rig.signed(&again, "GET", "/api/status", "").0, 401);
    }
}

/// A phone that reads a long playlist slowly gets all of it.
#[test]
fn a_slow_phone_gets_a_long_answer_whole() {
    for rig in Rig::both("long") {
        let phone = rig.pair("a");
        let mut stream = rig.begin(&phone, "/api/albums/9");
        let (mut read, mut chunk) = (0, vec![0; 512 * 1024]);
        let started = Instant::now();
        loop {
            // Longer in all than one write may take.
            if started.elapsed() < Duration::from_secs(7) {
                std::thread::sleep(Duration::from_millis(250));
            }
            match stream.read(&mut chunk).expect("more of the answer") {
                0 => break,
                count => read += count,
            }
        }
        assert!(read > LONG, "{read} bytes");
        assert!(started.elapsed() > Duration::from_secs(6));
    }
}

/// A request that ends after the page was turned off, or went over to the
/// other kind of connection, does nothing; a phone that waited to be let in
/// hears that its code is no longer valid, not that it was refused.
#[test]
fn a_page_that_was_stopped_carries_out_nothing() {
    for mut rig in Rig::both("stopped") {
        let phone = rig.pair("a");
        let (method, target) = ("POST", "/api/command/next");
        let nonce = rig.nonce();
        let signature = Signed {
            scheme: phone.scheme,
            host: &rig.host,
            id: &phone.id,
            nonce: &nonce,
            method,
            target,
            body: b"",
        }
        .signature(&phone.key);
        let request = format!(
            "{method} {target} HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\n\
             Authorization: RVP-PHONE phone={}, nonce={nonce}, signature={signature}\r\n\r\n",
            rig.host,
            rig.origin(),
            phone.id
        );
        let (first, rest) = request.split_at(40);
        let mut late = rig.connect();
        late.write_all(first.as_bytes()).expect("send");
        let (pairing, _, answer) = rig.ask_in("b");
        let exchange = Exchange {
            secret: &pairing.key,
            host: &rig.host,
            phone: PHONE,
            rvp: answer["rvp"].as_str().unwrap(),
        };
        let waits = Known {
            id: exchange.id(),
            key: exchange.key(),
            scheme: "RVP-PHONE",
        };
        let mut waits = rig.begin(&waits, "/api/pair?wait=20");
        std::thread::sleep(Duration::from_millis(200));
        let folder = rig.dir.join("other");
        std::fs::create_dir(&folder).unwrap();
        let mut other = Rig::on(folder, false);
        std::mem::swap(&mut rig.server, &mut other.server);
        drop(other);
        let mut heard = String::new();
        waits.read_to_string(&mut heard).expect("answer");
        assert!(heard.ends_with("{\"error\":\"code\"}"), "{heard}");
        // RVP may have closed the connection by now.
        let _ = late.write_all(rest.as_bytes());
        let mut heard = Vec::new();
        let _ = late.read_to_end(&mut heard);
        assert_eq!(heard, b"");
        let done = rig.commands.recv_timeout(Duration::from_millis(300));
        assert!(done.is_err(), "{done:?}");
    }
}

/// A phone that stops reading keeps its place until one write has waited for
/// its limit, 5 s, and no longer over HTTPS. (How much is written before
/// depends on the system: Windows takes an answer whole, Linux a part twice.)
#[test]
fn a_phone_that_stops_reading_gives_its_place_back() {
    for rig in Rig::both("stuck") {
        let phone = rig.pair("a");
        // As many as one phone may have.
        let nonces: Vec<String> = (0..6).map(|_| rig.nonce()).collect();
        std::thread::sleep(Duration::from_millis(500));
        let started = Instant::now();
        let stuck: Vec<Line> = nonces
            .iter()
            .map(|nonce| rig.begin_over(&phone, nonce, "/api/albums/9"))
            .collect();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let mut tcp = TcpStream::connect(rig.server.address()).expect("connect");
            tcp.set_read_timeout(Some(Duration::from_millis(50)))
                .expect("timeout");
            // One without a place is closed at once.
            if tcp.read(&mut [0]).is_err_and(|error| {
                matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                )
            }) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(20));
        }
        drop(stuck);
    }
}

/// Stopping does not wait for a handshake that hangs.
#[test]
fn stopping_does_not_wait_for_a_handshake() {
    for rig in Rig::both("hangs") {
        let mut tcp = TcpStream::connect(rig.server.address()).expect("connect");
        tcp.write_all(&[0x16, 3, 1, 0x40, 0]).expect("send");
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        drop(rig);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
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
