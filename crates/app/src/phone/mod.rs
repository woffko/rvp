//! RVP's own remote control page (M21, D25): the page and the service a
//! phone's browser controls RVP through, on the local network.
//!
//! * Off by default, on a listener of its own: the control API
//!   ([`crate::control`]) stays on 127.0.0.1. It listens on the PC's IPv4
//!   address in the network the user chose and serves that subnet only, or
//!   every local address (RFC 1918) when the user lets in phones of other
//!   subnets: a home with several has a router between them. Those are
//!   any local addresses, whatever way they come: also those of another
//!   network the PC is in, where the system lets them through (Linux).
//! * Its threads never call mpv and never touch [`App`]: commands go to
//!   the window's thread as the control API's do ([`Dispatch`]), and the
//!   status is a snapshot that thread publishes ([`Server::publish`]).
//! * What anyone in the network gets without a signature: the page's own
//!   files, the same for everyone, and a nonce.
//! * `Host` must be the address and port RVP gave out. An `Origin` must be
//!   RVP's own; a request without one may only be a `GET`, since browsers
//!   leave it out there. This is against the pages of other sites and
//!   DNS rebinding.
//! * A phone may do what [`COMMANDS`] and [`route`] name and nothing else:
//!   no exit, no power actions, no deleting, no clipboard, no opening of
//!   paths or addresses.
//! * Nothing sent to a phone has a file's path or an address's user name,
//!   password or query; an error is a word the page has a text for, never
//!   RVP's own message, which can name a file.
//! * Connections are limited per address and in all, and phones that have
//!   shown their key keep places of their own ([`Places`]).
//!
//! # Pairing
//!
//! 1. RVP's window shows a QR code with `http://HOST/#SECRET`, or
//!    `https://HOST/#SECRET` when the user chose HTTPS, SECRET being
//!    16 random bytes in hex digits, HOST the address and port. A browser
//!    does not send what follows `#`; the page takes it out of the address
//!    at once, though a browser's own history may keep it.
//! 2. The page makes 16 random bytes of its own, PHONE, and sends
//!    `POST /api/pair` with `{"phone": PHONE, "name": "..."}`, signed (as
//!    below) with the secret as the key and the scheme `RVP-PAIR`. The
//!    first request whose signature holds uses the code up.
//! 3. RVP answers `{"rvp": RVP, "proof": P}` with its own 16 random bytes.
//!    Both sides derive from HMAC-SHA-256 with the secret's text as the key
//!    over the lines WHAT, HOST, PHONE and RVP, each ended by `\n`: the
//!    phone's key (`RVP-PHONE-KEY`, 64 hex digits), its ID
//!    (`RVP-PHONE-ID`, the first 16), the proof (`RVP-PHONE-PROOF`), which
//!    the page checks, and four digits both screens show
//!    (`RVP-PHONE-CODE`). Neither the secret nor the key ever crosses the
//!    network.
//! 4. RVP asks the user on the PC. The phone waits with
//!    `GET /api/pair?wait=S`, signed with its key, for `{"pair": "waiting"}`,
//!    `"allowed"` or `"refused"`, and keeps its key once it is let in. RVP
//!    writes the phone to its list then ([`keys`]), once: a phone the user
//!    removes right after hears `"refused"`.
//!
//! A code lives [`pair::CODE_LIFE`], the question [`pair::ASK_LIFE`], a key
//! [`keys::KEY_LIFE`] after its last use.
//!
//! # Signed requests
//!
//! `Authorization: RVP-PHONE phone=ID, nonce=N, signature=S`, S being the
//! HMAC-SHA-256 in 64 lower-case hex digits, keyed with the phone's key's
//! text, of the lines `RVP-PHONE`, HOST, ID, N, METHOD and TARGET, each
//! ended by `\n`, followed by the body's bytes. A pairing request has the
//! scheme `RVP-PAIR`, the ID `new` and the secret as the key. METHOD and
//! TARGET are the request line's as sent. N comes from `GET /api/nonce` or
//! from the `RVP-Nonce` header of an answer to a signed request; it serves
//! one request within [`nonce::LIFE`].
//!
//! | Request | Body or query | Answer |
//! |---|---|---|
//! | `GET /`, `/page.css`, `/page.js`, `/texts.json`, `/icon.png` | (not signed) | the page |
//! | `GET /api/nonce` | (not signed) | `{"nonce": N}` |
//! | `POST /api/pair`, `GET /api/pair?wait=S` | above | above |
//! | `GET /api/status` | `?since=V&wait=S`: waits up to S seconds for a version other than V | the control API's status without the file |
//! | `POST /api/command/NAME` | | a command of [`COMMANDS`] |
//! | `POST /api/seek`, `/api/volume`, `/api/track` | as the control API's | |
//! | `GET /api/albums`, `/api/albums/A` | | as the control API's |
//! | `POST /api/albums/A/play/E` | `{"tag": T}`, which the entry came with (a playlist may hold two of one name) | 409 when the entry there is another by now |
//!
//! Errors answer `{"error": WORD}`: `unpaired` (401: this phone is not in
//! the list, its key has ended or its signature is wrong), `https` (401:
//! the page is on HTTPS now, and this came without), `code` (401: the code
//! this phone was being let in with went with its page), `nonce` (401:
//! ask for another), `refused` (403), `unknown` (404), `cannot` (409: not
//! now), `busy` (503: also while the list of phones cannot be read) and
//! `request` (any other).
//!
//! # HTTP or HTTPS
//!
//! The user chooses (D26); the page is on one port and speaks one of them
//! ([`Place::https`]). All of the above is the same over both.
//!
//! * Over plain HTTP others in the network can read the titles and the
//!   playlists. Someone who can change the traffic can replace the page
//!   and take the phone's key with it; the Remote Control page says so.
//!   Someone who only listened while a phone was paired and later sees its
//!   code (a photo, the browser's history) can work out the key. Such a
//!   key does what the list above has until it ends or is removed.
//! * Over HTTPS nobody reads along. RVP's certificate is its own
//!   ([`certificate`]), so the browser warns of it, and someone in between
//!   whose certificate the user takes for RVP's can still do all of that:
//!   only the fingerprint tells the two apart.
//! * A key serves only over the kind of connection its phone was paired
//!   over ([`keys::Phone::https`]): one that leaked over HTTP opens
//!   nothing once the page is on HTTPS. The phone stays in the list, for
//!   the day the user changes back.
//! * A page over HTTPS answers a request without TLS with the way to
//!   itself (`GET /`: a redirect) or a refusal, and nothing else; the QR
//!   code names HTTPS from the start. One over HTTP tells a browser that
//!   begins with TLS that there is none.

pub mod certificate;
pub mod keys;
mod nonce;
pub mod pair;
pub mod qr;
pub mod service;
mod wire;

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::action::Action;
use crate::app::App;
use crate::control::http::{self, Request};
use crate::control::sign::{hex, hmac_sha256};
use crate::control::{Command, Dispatch, LIMITS, State, Status, Track, token};
use crate::media::published_text;

use certificate::Identity;
use keys::{Phone, Phones};
use nonce::Nonces;
use pair::{Heard, Pairing};
use wire::Wire;

/// The port the page starts with, beside the control API's.
pub const DEFAULT_PORT: u16 = 48_933;

/// The actions a phone may run, by their settings names.
pub const COMMANDS: [&str; 24] = [
    "play-pause",
    "close-media",
    "previous",
    "next",
    "previous-chapter",
    "next-chapter",
    "toggle-mute",
    "toggle-fullscreen",
    "shuffle",
    "repeat-off",
    "repeat-album",
    "repeat-item",
    "speed-default",
    "speed-down",
    "speed-up",
    "toggle-subtitles",
    "audio-delay-down",
    "audio-delay-up",
    "audio-delay-reset",
    "subtitle-delay-down",
    "subtitle-delay-up",
    "subtitle-delay-reset",
    "frame-back",
    "frame-forward",
];

/// The scheme of a phone's requests, and of the one that pairs it.
const SCHEME: &str = "RVP-PHONE";
const PAIR_SCHEME: &str = "RVP-PAIR";

/// The longest wait of a long poll.
const LONG_POLL: Duration = Duration::from_secs(25);

/// How often a waiting request looks whether its phone still listens: a
/// page that was closed or loaded again must not keep its connections'
/// places until the wait ends.
const LISTEN: Duration = Duration::from_secs(1);

/// Playback that is this far from where it should be by now has jumped.
const JUMP: f64 = 1.5;

/// How long [`Server`]'s `drop` waits for the accepting thread to end, and
/// a new server for the port of one that is ending.
const STOP_WAIT: Duration = Duration::from_millis(800);

/// The headers of every answer: the page runs and loads its own files only
/// and shows in no other page.
const HEADERS: [(&str, &str); 5] = [
    (
        "Content-Security-Policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
         connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
    ("X-Content-Type-Options", "nosniff"),
    ("X-Frame-Options", "DENY"),
    // Not "no-referrer": with it a browser may send `Origin: null` with the
    // page's own requests.
    ("Referrer-Policy", "same-origin"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
];

/// The first address of a subnet, by one of its addresses.
#[must_use]
pub fn subnet(address: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    let mask = u32::MAX
        .checked_shl(32 - u32::from(prefix.min(32)))
        .unwrap_or(0);
    Ipv4Addr::from(u32::from(address) & mask)
}

/// The network RVP serves: the PC's address in it and its prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub address: SocketAddrV4,
    pub prefix: u8,
    /// Other subnets' local addresses (RFC 1918) are served too.
    pub wide: bool,
    /// Over HTTPS, and over that alone.
    pub https: bool,
}

impl Place {
    fn holds(self, address: Ipv4Addr) -> bool {
        subnet(address, self.prefix) == subnet(*self.address.ip(), self.prefix)
            || self.wide && address.is_private()
    }
}

/// The page's own files.
#[derive(Debug, Clone, Default)]
pub struct Files {
    /// The texts in the interface's language, as JSON.
    pub texts: String,
    pub icon: &'static [u8],
}

/// The connections served, by address.
#[derive(Debug, Default)]
struct Places {
    /// Addresses that sent a correctly signed request, the newest last.
    known: Vec<Ipv4Addr>,
    open: BTreeMap<Ipv4Addr, usize>,
}

impl Places {
    /// The connections of one address: a browser opens six at most.
    const EACH: usize = 6;
    /// Those of all addresses that have shown no key, and of all that have.
    const STRANGERS: usize = 12;
    const KNOWN: usize = 24;
    /// The addresses remembered.
    const NAMES: usize = 16;

    fn take(&mut self, address: Ipv4Addr) -> bool {
        let known = self.known.contains(&address);
        let taken: usize = self
            .open
            .iter()
            .filter(|(other, _)| self.known.contains(other) == known)
            .map(|(_, count)| count)
            .sum();
        let most = if known { Self::KNOWN } else { Self::STRANGERS };
        let mine = self.open.get(&address).copied().unwrap_or(0);
        if taken >= most || mine >= Self::EACH {
            return false;
        }
        self.open.insert(address, mine + 1);
        true
    }

    fn give_back(&mut self, address: Ipv4Addr) {
        if let Some(count) = self.open.get_mut(&address) {
            *count -= 1;
            if *count == 0 {
                self.open.remove(&address);
            }
        }
    }

    fn know(&mut self, address: Ipv4Addr) {
        if self.known.last() != Some(&address) {
            self.known.retain(|other| *other != address);
            if self.known.len() >= Self::NAMES {
                self.known.remove(0);
            }
            self.known.push(address);
        }
    }
}

struct Published {
    version: u64,
    position: f64,
    /// The position the version came with, and when: the phones run on
    /// from there.
    told: f64,
    told_at: Instant,
    state: State,
}

/// The requests so far (the self-test counts them).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Correctly signed.
    pub signed: u64,
    /// Answered 401 or 403.
    pub refused: u64,
}

struct Shared {
    place: Place,
    /// Of a page over HTTPS ([`Place::https`]).
    identity: Option<Identity>,
    /// The address and port as the `Host` header has them.
    host: String,
    origin: String,
    published: Mutex<Published>,
    changed: Condvar,
    stop: AtomicBool,
    places: Mutex<Places>,
    nonces: Nonces,
    phones: Phones,
    pairing: Pairing,
    files: Mutex<Arc<Files>>,
    signed: AtomicU64,
    refused: AtomicU64,
    /// Why the phone the user let in could not be written to the list, or no
    /// new certificate be made.
    trouble: Mutex<Option<String>>,
    dispatch: Dispatch,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The running service; dropping it stops it.
pub struct Server {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
    /// Disconnected once the accepting thread let the port go.
    accept_ended: Mutex<Receiver<()>>,
}

impl Server {
    /// Listens at `place` (port 0: a free one, for tests), with the phones
    /// of `state_dir`.
    ///
    /// # Errors
    /// Fails when the address is not this computer's (any more), the port
    /// is taken, the system gives no random bytes, the thread does not
    /// start or the certificate of a page over HTTPS cannot be had.
    pub fn start(
        place: Place,
        state_dir: &Path,
        files: Files,
        dispatch: Dispatch,
    ) -> std::io::Result<Self> {
        let listener = bind(place.address)?;
        let address = SocketAddrV4::new(*place.address.ip(), listener.local_addr()?.port());
        let nonces = Nonces::new()
            .ok_or_else(|| std::io::Error::other("the system gave no random bytes"))?;
        let identity = place
            .https
            .then(|| certificate::identity(state_dir, *address.ip(), keys::now()))
            .transpose()?;
        let scheme = if place.https { "https" } else { "http" };
        let shared = Arc::new(Shared {
            place: Place { address, ..place },
            identity,
            host: address.to_string(),
            origin: format!("{scheme}://{address}"),
            published: Mutex::new(Published {
                version: 1,
                position: 0.0,
                told: 0.0,
                told_at: Instant::now(),
                state: State::default(),
            }),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
            places: Mutex::default(),
            nonces,
            phones: Phones::new(state_dir),
            pairing: Pairing::default(),
            files: Mutex::new(Arc::new(files)),
            signed: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            trouble: Mutex::default(),
            dispatch,
        });
        let (ended, accept_ended) = mpsc::channel::<()>();
        let accept = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("rvp-phone".to_owned())
                .spawn(move || {
                    accept_loop(&listener, &shared);
                    // While the port is still this one's: whoever has it
                    // next is not to be woken.
                    lock(&LEFT_WAITING).remove(&address);
                    // The port goes before `drop` hears of the end.
                    drop(listener);
                    drop(ended);
                })?
        };
        Ok(Self {
            shared,
            accept: Some(accept),
            accept_ended: Mutex::new(accept_ended),
        })
    }

    #[must_use]
    pub fn address(&self) -> SocketAddrV4 {
        self.shared.place.address
    }

    #[must_use]
    pub fn place(&self) -> Place {
        self.shared.place
    }

    /// The fingerprint of the certificate of a page over HTTPS.
    #[must_use]
    pub fn fingerprint(&self) -> Option<&str> {
        let identity = self.shared.identity.as_ref()?;
        Some(&identity.fingerprint)
    }

    /// False when a page over HTTPS needs another certificate: that one is
    /// in its file by then, and a new server takes it. When it could not be
    /// made this one goes on, and [`Self::trouble`] says why.
    #[must_use]
    pub fn goes_on(&self, state_dir: &Path, now: u64) -> bool {
        let identity = self.shared.identity.as_ref();
        if identity.is_none_or(|identity| identity.holds(now)) {
            return true;
        }
        let address = *self.shared.place.address.ip();
        let failed = certificate::identity(state_dir, address, now).err();
        *lock(&self.shared.trouble) = failed.as_ref().map(ToString::to_string);
        failed.is_some()
    }

    /// The page's address (`http://HOST/` or `https://HOST/`).
    #[must_use]
    pub fn url(&self) -> String {
        format!("{}/", self.shared.origin)
    }

    #[must_use]
    pub fn pairing(&self) -> &Pairing {
        &self.shared.pairing
    }

    /// The QR code's address with a new secret; `None` when the system
    /// gives no random bytes. Never log it.
    #[must_use]
    pub fn offer(&self) -> Option<String> {
        let secret = self.shared.pairing.offer(Instant::now())?;
        Some(format!("{}/#{secret}", self.shared.origin))
    }

    /// Why the phone the user let in could not be written to the list, or no
    /// new certificate be made.
    #[must_use]
    pub fn trouble(&self) -> Option<String> {
        lock(&self.shared.trouble).clone()
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        Counts {
            signed: self.shared.signed.load(Ordering::Acquire),
            refused: self.shared.refused.load(Ordering::Acquire),
        }
    }

    /// The page's texts in another language.
    pub fn set_files(&self, files: Files) {
        *lock(&self.shared.files) = Arc::new(files);
    }

    /// A phone was removed: one that waits for news hears at once that it
    /// is no longer known.
    pub fn phones_changed(&self) {
        lock(&self.shared.published).version += 1;
        self.shared.changed.notify_all();
    }

    /// The window's thread shows its state ([`App::phone_state`]). A change
    /// raises the version and wakes the long polls, and so does a position
    /// playback did not run to by itself since the phones last heard one.
    pub fn publish(&self, position: f64, state: State) {
        let now = Instant::now();
        let mut published = lock(&self.shared.published);
        let ran = if published.state.state == "playing" {
            now.duration_since(published.told_at).as_secs_f64() * published.state.speed
        } else {
            0.0
        };
        let jumped = (position - published.told - ran).abs() > JUMP;
        published.position = position;
        if jumped || published.state != state {
            published.state = state;
            published.told = position;
            published.told_at = now;
            published.version += 1;
            drop(published);
            self.shared.changed.notify_all();
        }
    }
}

impl Drop for Server {
    /// Stops the service within a second whatever the phones do. When the
    /// PC has left the network, nothing wakes the accepting thread: it is
    /// left waiting, and [`bind`] ends it when the address is back.
    fn drop(&mut self) {
        // Before the thread may end, which takes it out again.
        lock(&LEFT_WAITING).insert(self.shared.place.address);
        self.shared.stop.store(true, Ordering::Release);
        self.shared.changed.notify_all();
        self.shared.pairing.stop();
        wake(self.shared.place.address);
        let Some(accept) = self.accept.take() else {
            return;
        };
        let ended = lock(&self.accept_ended).recv_timeout(STOP_WAIT);
        if ended == Err(mpsc::RecvTimeoutError::Disconnected) {
            let _ = accept.join();
        }
    }
}

/// Where this process's accepting threads were told to stop and have not
/// yet (`Server`'s `drop`); each takes itself out.
static LEFT_WAITING: Mutex<BTreeSet<SocketAddrV4>> = Mutex::new(BTreeSet::new());

/// Wakes a thread that accepts at `address`.
fn wake(address: SocketAddrV4) {
    drop(TcpStream::connect_timeout(
        &address.into(),
        Duration::from_millis(200),
    ));
}

/// Binds; a server of this process that could not be woken when the PC
/// left the network still has the port once the PC is back. A port another
/// program has is left alone.
fn bind(address: SocketAddrV4) -> std::io::Result<TcpListener> {
    let deadline = Instant::now() + STOP_WAIT;
    // A thread that ended just now lets the port go a moment later.
    let mut was_ours = false;
    loop {
        let ours = lock(&LEFT_WAITING).contains(&address);
        match TcpListener::bind(address) {
            Err(error)
                if (ours || was_ours)
                    && error.kind() == std::io::ErrorKind::AddrInUse
                    && Instant::now() < deadline =>
            {
                if ours {
                    wake(address);
                }
                was_ours = ours;
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// A connection's place, given back when its thread ends, also by a panic,
/// and when the thread does not start.
struct Slot {
    shared: Arc<Shared>,
    address: Ipv4Addr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        lock(&self.shared.places).give_back(self.address);
    }
}

/// Hands each connection to a thread of its own. One from an address the
/// place does not hold, or over the limits, closes without an answer.
fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            // The network is gone, or the system is short of handles.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let address = match stream.peer_addr() {
            Ok(peer) => match peer.ip() {
                IpAddr::V4(address) if shared.place.holds(address) => address,
                _ => continue,
            },
            Err(_) => continue,
        };
        if !lock(&shared.places).take(address) {
            continue;
        }
        let slot = Slot {
            shared: Arc::clone(shared),
            address,
        };
        // A thread that does not start drops its closure, and the slot
        // with it.
        let _ = std::thread::Builder::new()
            .name("rvp-phone-client".to_owned())
            .spawn(move || {
                serve(stream, &slot.shared, slot.address);
                drop(slot);
            });
    }
}

/// An answer: its status, what it is, the next nonce, and where the browser
/// is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answer {
    status: u16,
    content: &'static str,
    body: Vec<u8>,
    nonce: Option<String>,
    location: Option<String>,
}

impl Answer {
    fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            content: http::JSON,
            body: value.to_string().into_bytes(),
            nonce: None,
            location: None,
        }
    }

    fn error(status: u16, word: &str) -> Self {
        Self::json(status, &json!({ "error": word }))
    }

    fn file(content: &'static str, body: &[u8]) -> Self {
        Self {
            status: 200,
            content,
            body: body.to_vec(),
            nonce: None,
            location: None,
        }
    }
}

fn serve(stream: TcpStream, shared: &Shared, address: Ipv4Addr) {
    // Each answer goes out at once.
    let _ = stream.set_nodelay(true);
    let tcp = http::Timed::new(stream, &LIMITS);
    let first = tcp.first();
    let tls = first == Some(wire::HANDSHAKE);
    let (mut wire, astray) = match &shared.identity {
        Some(identity) if tls => match Wire::secure(tcp, &identity.config) {
            Some(wire) => (wire, false),
            None => return,
        },
        // Nothing came in time.
        Some(_) if first.is_none() => return,
        Some(_) => (Wire::plain(tcp), true),
        None if tls => {
            let mut wire = Wire::plain(tcp);
            let _ = std::io::Write::write_all(&mut wire, &wire::NO_TLS);
            wire.close(Some(crate::control::LINGER));
            return;
        }
        None => (Wire::plain(tcp), false),
    };
    let read = http::read_request(&mut wire, &LIMITS);
    // Turned off, or over to the other kind of connection, since it came.
    if shared.stop.load(Ordering::Acquire) {
        return;
    }
    let answer = match read {
        Ok(request) if astray => lead_to_https(shared, &request),
        Ok(request) => route(shared, &request, address, &mut wire),
        Err(failure) => match failure.status() {
            Some(status) => Answer::error(status, "request"),
            None => return,
        },
    };
    if matches!(answer.status, 401 | 403) {
        shared.refused.fetch_add(1, Ordering::AcqRel);
    }
    let mut headers = HEADERS.to_vec();
    if let Some(nonce) = &answer.nonce {
        headers.push(("RVP-Nonce", nonce));
    }
    if let Some(location) = &answer.location {
        headers.push(("Location", location));
    }
    let _ = http::respond_with(
        &mut wire,
        answer.status,
        answer.content,
        &headers,
        &answer.body,
    );
    wire.close((answer.status >= 400).then_some(crate::control::LINGER));
}

/// The answer to a request without encryption where the page has it: the
/// way there, and nothing of the page or of RVP. A page that was open when
/// the user changed the connection hears that, and keeps its key for the
/// day they change back.
fn lead_to_https(shared: &Shared, request: &Request) -> Answer {
    if request.header("host") != Some(shared.host.as_str()) {
        return Answer::error(403, "refused");
    }
    if request.method != "GET" || request.path != "/" {
        return denied("https");
    }
    Answer {
        status: 307,
        location: Some(format!("{}/", shared.origin)),
        ..Answer::file("text/plain; charset=utf-8", b"")
    }
}

fn route(shared: &Shared, request: &Request, address: Ipv4Addr, stream: &mut Wire) -> Answer {
    if request.header("host") != Some(shared.host.as_str()) {
        return Answer::error(403, "refused");
    }
    let get = request.method == "GET";
    match request.header("origin") {
        Some(origin) if origin == shared.origin => {}
        None if get => {}
        _ => return Answer::error(403, "refused"),
    }
    if get && let Some(file) = page_file(shared, &request.path) {
        return file;
    }
    let segments: Vec<&str> = request.path.split('/').skip(1).collect();
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", ["api", "nonce"]) => match shared.nonces.issue(Instant::now()) {
            Some(nonce) => Answer::json(200, &json!({ "nonce": nonce })),
            None => Answer::error(503, "busy"),
        },
        ("POST", ["api", "pair"]) => pair(shared, request),
        ("GET", ["api", "pair"]) => hear(shared, request, stream),
        ("GET" | "POST", ["api", ..]) => match known_phone(shared, request) {
            Ok(phone) => {
                shared.signed.fetch_add(1, Ordering::AcqRel);
                lock(&shared.places).know(address);
                shared.phones.used(&phone, keys::now());
                let mut answer = command(shared, request, &segments, stream);
                // Removed while it waited.
                if !wait(request).is_zero()
                    && matches!(shared.phones.find(&phone.id, keys::now()), Ok(None))
                {
                    return denied("unpaired");
                }
                answer.nonce = shared.nonces.issue(Instant::now());
                answer
            }
            Err(word) => denied(word),
        },
        _ => Answer::error(404, "unknown"),
    }
}

/// The answer to a request [`signed`] did not let in.
fn denied(word: &str) -> Answer {
    Answer::error(if word == "busy" { 503 } else { 401 }, word)
}

/// The page's own files.
fn page_file(shared: &Shared, path: &str) -> Option<Answer> {
    Some(match path {
        "/" => Answer::file("text/html; charset=utf-8", include_bytes!("page/page.html")),
        "/page.css" => Answer::file("text/css; charset=utf-8", include_bytes!("page/page.css")),
        "/page.js" => Answer::file(
            "text/javascript; charset=utf-8",
            include_bytes!("page/page.js"),
        ),
        "/texts.json" => {
            let files = Arc::clone(&lock(&shared.files));
            Answer::file(http::JSON, files.texts.as_bytes())
        }
        "/icon.png" => {
            let files = Arc::clone(&lock(&shared.files));
            Answer::file("image/png", files.icon)
        }
        _ => return None,
    })
}

/// `SCHEME phone=ID, nonce=N, signature=S`: each once, nothing else.
fn credentials<'a>(request: &'a Request, scheme: &str) -> Option<[&'a str; 3]> {
    let value = request.header("authorization")?;
    let rest = value.strip_prefix(scheme)?.strip_prefix(' ')?;
    let mut found = [None; 3];
    for part in rest.split(',') {
        let (key, value) = part.trim().split_once('=')?;
        let at = ["phone", "nonce", "signature"]
            .iter()
            .position(|name| *name == key)?;
        if found[at].replace(value).is_some() {
            return None;
        }
    }
    Some([found[0]?, found[1]?, found[2]?])
}

/// What a request's signature covers (the module comment).
#[derive(Debug, Clone, Copy)]
pub struct Signed<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub id: &'a str,
    pub nonce: &'a str,
    pub method: &'a str,
    /// As the request line has it.
    pub target: &'a str,
    pub body: &'a [u8],
}

impl Signed<'_> {
    /// The signature in lower-case hex digits.
    #[must_use]
    pub fn signature(&self, key: &str) -> String {
        let mut text = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            self.scheme, self.host, self.id, self.nonce, self.method, self.target
        )
        .into_bytes();
        text.extend_from_slice(self.body);
        hex(&hmac_sha256(key.as_bytes(), &text))
    }
}

/// Whether the request is signed with the key `key_of` gives for its ID,
/// over a nonce no other request had: what goes with that key, or the
/// error's word ([`denied`]). The nonce is spent only once the signature
/// held.
fn signed<T>(
    shared: &Shared,
    request: &Request,
    scheme: &str,
    key_of: impl FnOnce(&str) -> Result<Option<(String, T)>, &'static str>,
) -> Result<T, &'static str> {
    let [id, nonce, presented] = credentials(request, scheme).ok_or("unpaired")?;
    let now = Instant::now();
    let fresh = shared.nonces.read(nonce, now).ok_or("nonce")?;
    let (key, found) = key_of(id)?.ok_or("unpaired")?;
    let expected = Signed {
        scheme,
        host: &shared.host,
        id,
        nonce,
        method: &request.method,
        target: &request.target,
        body: &request.body,
    }
    .signature(&key);
    if !token::matches(presented, &expected) {
        return Err("unpaired");
    }
    if !shared.nonces.spend(fresh, now) {
        return Err("nonce");
    }
    Ok(found)
}

/// The phone of the list that signed the request, over the connection it
/// was paired over ([`Phone::https`]).
fn known_phone(shared: &Shared, request: &Request) -> Result<Phone, &'static str> {
    signed(shared, request, SCHEME, |id| {
        let phone = shared.phones.find(id, keys::now()).map_err(|_| "busy")?;
        Ok(phone
            .filter(|phone| phone.https == shared.place.https)
            .map(|phone| (phone.key.clone(), phone)))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairBody {
    phone: String,
    name: String,
}

/// `POST /api/pair`: a phone that knows the QR code's secret.
fn pair(shared: &Shared, request: &Request) -> Answer {
    let secret = match signed(shared, request, PAIR_SCHEME, |id| {
        let secret = shared.pairing.secret(Instant::now());
        Ok(secret
            .filter(|_| id == "new")
            .map(|secret| (secret.clone(), secret)))
    }) {
        Ok(secret) => secret,
        Err(word) => return denied(word),
    };
    let Ok(body) = serde_json::from_slice::<PairBody>(&request.body) else {
        return Answer::error(400, "request");
    };
    let asked = shared.pairing.ask(
        Instant::now(),
        &secret,
        &shared.host,
        &body.phone,
        &body.name,
    );
    let Some(rvp) = asked else {
        return Answer::error(409, "cannot");
    };
    let proof = pair::Exchange {
        secret: &secret,
        host: &shared.host,
        phone: &body.phone,
        rvp: &rvp,
    }
    .proof();
    let mut answer = Answer::json(200, &json!({ "rvp": rvp, "proof": proof }));
    answer.nonce = shared.nonces.issue(Instant::now());
    answer
}

/// `GET /api/pair`: what the user said to the phone that asks.
fn hear(shared: &Shared, request: &Request, stream: &mut Wire) -> Answer {
    let phone = match signed(shared, request, SCHEME, |id| {
        let phone = shared.pairing.phone(Instant::now(), id);
        Ok(phone.map(|phone| (phone.key.clone(), phone)))
    }) {
        Ok(phone) => phone,
        Err(word) => return denied(word),
    };
    let heard = shared
        .pairing
        .hear(&phone.id, wait(request), || stream.gone());
    let word = match heard {
        Heard::Waiting => "waiting",
        // Nobody refused it: the page went off or to another address, and
        // its code with it.
        Heard::Refused if shared.stop.load(Ordering::Acquire) => return denied("code"),
        Heard::Refused => "refused",
        Heard::Allowed(phone) => {
            let id = phone.id.clone();
            let phone = Phone {
                https: shared.place.https,
                ..phone
            };
            let added = shared.phones.add(phone, keys::now());
            let written = added.is_ok();
            *lock(&shared.trouble) = added.err().map(|error| error.to_string());
            shared.pairing.listed(Instant::now(), &id, written);
            if !written {
                return denied("busy");
            }
            "allowed"
        }
        // It asks again: the first answer did not reach it, or the user
        // removed it since.
        Heard::Done => match shared.phones.find(&phone.id, keys::now()) {
            Ok(Some(_)) => "allowed",
            Ok(None) => "refused",
            Err(_) => return denied("busy"),
        },
    };
    let mut answer = Answer::json(200, &json!({ "pair": word }));
    answer.nonce = shared.nonces.issue(Instant::now());
    answer
}

/// The seconds a long poll may wait.
fn wait(request: &Request) -> Duration {
    request
        .query("wait")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map_or(Duration::ZERO, |value| {
            Duration::from_secs_f64(value.min(LONG_POLL.as_secs_f64()))
        })
}

/// What a paired phone asked for.
fn command(shared: &Shared, request: &Request, segments: &[&str], stream: &mut Wire) -> Answer {
    let bad = || Answer::error(400, "request");
    let get = request.method == "GET";
    match segments {
        ["api", "status"] if get => status(shared, request, stream),
        ["api", "command", name] if !get => match allowed(name) {
            Some(action) => ask(shared, Command::Action(action)),
            None => Answer::error(404, "unknown"),
        },
        ["api", "seek"] if !get => crate::control::seek_body(&request.body)
            .map_or_else(|_| bad(), |to| ask(shared, Command::Seek(to))),
        ["api", "volume"] if !get => crate::control::volume_body(&request.body).map_or_else(
            |_| bad(),
            |(percent, mute)| ask(shared, Command::Volume { percent, mute }),
        ),
        ["api", "track"] if !get => crate::control::track_body(&request.body).map_or_else(
            |_| bad(),
            |(kind, id)| ask(shared, Command::Track(kind, id)),
        ),
        ["api", "albums"] if get => ask(shared, Command::Albums { published: true }),
        ["api", "albums", album] if get => album.parse().map_or_else(
            |_| bad(),
            |album| {
                ask(
                    shared,
                    Command::Album {
                        album,
                        published: true,
                    },
                )
            },
        ),
        ["api", "albums", album, "play", entry] if !get => {
            let shown = serde_json::from_slice::<PlayBody>(&request.body);
            match (album.parse(), entry.parse(), shown) {
                (Ok(album), Ok(entry), Ok(PlayBody { tag })) => ask(
                    shared,
                    Command::Play {
                        album,
                        entry,
                        tag: Some(tag),
                    },
                ),
                _ => bad(),
            }
        }
        _ => Answer::error(404, "unknown"),
    }
}

/// What the phone shows for the entry it asks for: the playlist may have
/// changed on the PC since.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayBody {
    tag: String,
}

/// The action of a command a phone may run.
fn allowed(name: &str) -> Option<Action> {
    COMMANDS
        .contains(&name)
        .then(|| Action::from_name(name))
        .flatten()
}

/// Hands a command to the window's thread and waits for its answer.
fn ask(shared: &Shared, command: Command) -> Answer {
    if shared.stop.load(Ordering::Acquire) {
        return Answer::error(503, "busy");
    }
    let (reply, answer) = mpsc::sync_channel(1);
    (shared.dispatch)(command, reply);
    match answer.recv_timeout(LIMITS.command) {
        Ok(Ok(value)) => Answer::json(200, &crate::control::without_nulls(value)),
        // The message can name a file.
        Ok(Err((404, _))) => Answer::error(404, "unknown"),
        Ok(Err((503, _))) | Err(_) => Answer::error(503, "busy"),
        Ok(Err(_)) => Answer::error(409, "cannot"),
    }
}

/// The status now, or after the next change (a long poll).
fn status(shared: &Shared, request: &Request, stream: &mut Wire) -> Answer {
    let since = request.query("since").and_then(|v| v.parse::<u64>().ok());
    let deadline = Instant::now() + wait(request);
    let mut published = lock(&shared.published);
    while since == Some(published.version) && !shared.stop.load(Ordering::Acquire) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.gone() {
            break;
        }
        published = shared
            .changed
            .wait_timeout(published, left.min(LISTEN))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    let status = Status {
        version: published.version,
        position: published.position,
        state: published.state.clone(),
    };
    drop(published);
    match serde_json::to_value(&status) {
        Ok(value) => Answer::json(200, &crate::control::without_nulls(value)),
        Err(_) => Answer::error(503, "busy"),
    }
}

impl App {
    /// The status a phone gets, apart from the position: the control API's
    /// without the file, its titles as they leave this computer.
    #[must_use]
    pub fn phone_state(&self, fullscreen: bool, audio: &[Track], subtitles: &[Track]) -> State {
        let named = |tracks: &[Track]| -> Vec<Track> {
            tracks
                .iter()
                .map(|track| Track {
                    title: track.published.clone(),
                    ..track.clone()
                })
                .collect()
        };
        let mut state = self.control_state(fullscreen, &named(audio), &named(subtitles));
        state.file = None;
        state.title = if self.model.media_loaded() {
            crate::view::published_title(&self.model, self.library().lists())
        } else {
            String::new()
        };
        state.album_name = state.album_name.as_deref().map(published_text);
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_holds_its_subnet_and_by_the_users_word_local_addresses() {
        let place = |wide| Place {
            address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 3), 50_000),
            prefix: 24,
            wide,
            https: false,
        };
        for (address, near, wide) in [
            ([10, 0, 0, 200], true, true),
            ([10, 0, 1, 5], false, true),
            ([172, 16, 0, 1], false, true),
            ([172, 32, 0, 1], false, false),
            ([192, 168, 1, 1], false, true),
            ([169, 254, 1, 1], false, false),
            ([100, 64, 0, 1], false, false),
            ([127, 0, 0, 1], false, false),
            ([203, 0, 113, 9], false, false),
        ] {
            let address = Ipv4Addr::from(address);
            assert_eq!(place(false).holds(address), near, "{address}");
            assert_eq!(place(true).holds(address), wide, "{address}");
        }
    }
}
