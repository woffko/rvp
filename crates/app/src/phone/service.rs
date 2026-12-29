//! When and where the remote control page listens (M21): a thread that
//! looks at the PC's networks and starts and stops [`Server`] as the user
//! chose, so that the window's thread never waits for the system.
//!
//! * The page listens only in the network the user chose from the list, by
//!   that network's own name in the system, not by its address: it stops
//!   when the PC leaves the network and starts again when it is back.
//! * On Windows it listens only while Windows calls the network private,
//!   and only once the firewall lets phones in: a program that listens
//!   without a rule makes Windows ask by itself, and a refusal there leaves
//!   a rule that blocks RVP for good.
//! * What the user chose is `page.json` in the page's folder
//!   ([`keys::FOLDER`]), for the user alone and not a setting: presets copy
//!   the settings and can change as a file loads, Export writes them out,
//!   and none of that may open RVP to a network. Several RVPs may run on
//!   one folder: each look reads the file again, and a change is made onto
//!   it as it is then, so that the page turned off in one RVP does not come
//!   up in another.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::keys::{self, Phone, Phones};
use super::{DEFAULT_PORT, Files, Place, Server};
use crate::control::{Dispatch, MIN_PORT, State};

/// The choices' file in the page's folder.
pub const FILE: &str = "page.json";

/// How often the networks are looked at while the page is on.
const LOOK: Duration = Duration::from_secs(5);

/// A network of the user's choice.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Chosen {
    /// [`Network::id`].
    pub id: String,
    /// Its name then, shown while the PC is elsewhere.
    pub name: String,
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub port: u16,
    pub network: Option<Chosen>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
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
    /// Windows does not call it private.
    pub public: bool,
}

impl From<&Network> for Chosen {
    fn from(network: &Network) -> Self {
        Self {
            id: network.id.clone(),
            name: network.name.clone(),
        }
    }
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
}

/// What the service asks of the system; the shell's or a test's.
pub trait System: Send + 'static {
    fn networks(&mut self) -> Vec<Network>;
    /// Read only when the page would listen, and after `open_firewall`.
    fn firewall(&mut self, port: u16) -> Firewall;
    /// Lets phones in, with the system's own question to the user; it
    /// returns once that is answered.
    ///
    /// # Errors
    /// Says what failed.
    fn open_firewall(&mut self, port: u16, block: bool) -> Result<(), String>;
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
    /// Windows does not call it private.
    Public,
    /// The firewall lets no phone in, or blocks RVP.
    FirewallClosed,
    FirewallBlocked,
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
    pub url: Option<String>,
    /// ID, name, and the times of its pairing and last use.
    pub phones: Vec<(String, String, u64, u64)>,
    pub problem: Option<String>,
}

#[derive(Debug)]
enum Order {
    Enable(bool),
    Choose(String),
    Port(u16),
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
    let chosen = config.network.as_ref().ok_or(Idle::NoNetwork)?;
    let network = networks
        .iter()
        .find(|network| network.id == chosen.id)
        .ok_or(Idle::Away)?;
    if network.public {
        return Err(Idle::Public);
    }
    match firewall() {
        Firewall::Open => Ok(Place {
            address: SocketAddrV4::new(network.address, config.port),
            prefix: network.prefix,
        }),
        Firewall::Closed => Err(Idle::FirewallClosed),
        Firewall::Blocked => Err(Idle::FirewallBlocked),
    }
}

/// The network to offer first: the only one that is no virtual one and
/// leads to a router. With two of them the user has to say which.
#[must_use]
pub fn likely(networks: &[Network]) -> Option<&Network> {
    let mut real = networks
        .iter()
        .filter(|network| network.kind != Kind::Virtual && network.gateway && !network.public);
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
    network: Option<Chosen>,
    /// For a page turned on with no network chosen.
    first: Option<Chosen>,
}

impl Change {
    /// This change and then `next`.
    fn and(self, next: Self) -> Self {
        Self {
            enabled: next.enabled.or(self.enabled),
            port: next.port.or(self.port),
            network: next.network.or(self.network),
            first: next.first.or(self.first),
        }
    }

    fn make(&self, config: &mut Config) {
        config.enabled = self.enabled.unwrap_or(config.enabled);
        config.port = self.port.unwrap_or(config.port);
        if let Some(network) = &self.network {
            config.network = Some(network.clone());
        }
        if config.enabled && config.network.is_none() {
            config.network.clone_from(&self.first);
        }
    }
}

/// What the file says; a missing one, or a damaged one, says off.
fn read_config(state_dir: &Path) -> std::io::Result<Config> {
    let config: Config =
        crate::storage::read_json_patiently(&config_file(state_dir))?.unwrap_or_default();
    Ok(Config {
        port: config.port.max(MIN_PORT),
        ..config
    })
}

struct Worker<S> {
    system: S,
    shown: Arc<Mutex<Shown>>,
    state_dir: PathBuf,
    dispatch: Dispatch,
    changed: Box<dyn Fn() + Send>,
    /// What the firewall said about a port and an address.
    firewall: Option<(Place, Firewall)>,
    /// The page's folder is the user's alone.
    private: bool,
    /// What could not be written yet: it holds for this RVP, whatever the
    /// file says, and each look tries again.
    unsaved: Option<Change>,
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
        let written = readable.and_then(|()| crate::storage::write_json(&file, &config));
        let mut shown = lock(&self.shown);
        shown.config = config;
        if written.is_ok() {
            self.unsaved = None;
        }
        shown.problem = written.err().map(|error| error.to_string());
    }

    /// Carries out an order; false when the service ends.
    fn carry_out(&mut self, order: Order) -> bool {
        match order {
            Order::Stop => return false,
            Order::Enable(enabled) => {
                let first = likely(&lock(&self.shown).networks).map(Chosen::from);
                self.choose(Change {
                    enabled: Some(enabled),
                    first,
                    ..Change::default()
                });
            }
            Order::Choose(id) => {
                let chosen = lock(&self.shown)
                    .networks
                    .iter()
                    .find(|network| network.id == id)
                    .map(Chosen::from);
                if chosen.is_some() {
                    self.choose(Change {
                        network: chosen,
                        ..Change::default()
                    });
                }
            }
            Order::Port(port) => self.choose(Change {
                port: Some(port.max(MIN_PORT)),
                ..Change::default()
            }),
            Order::OpenFirewall => {
                let (port, blocked) = {
                    let shown = lock(&self.shown);
                    let blocked = shown.idle == Some(Idle::FirewallBlocked);
                    (shown.config.port, blocked)
                };
                let answer = self.system.open_firewall(port, blocked);
                lock(&self.shown).problem = answer.err();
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
        } else if let Ok(config) = read_config(&self.state_dir) {
            // A file that cannot be read for a moment changes nothing.
            lock(&self.shown).config = config;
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
        let decided = {
            let system = &mut self.system;
            let place = config.network.as_ref().and_then(|chosen| {
                let network = networks.iter().find(|network| network.id == chosen.id)?;
                Some(Place {
                    address: SocketAddrV4::new(network.address, config.port),
                    prefix: network.prefix,
                })
            });
            decide(&config, &networks, || {
                if let (Some((at, firewall)), Some(place)) = (known, place)
                    && at == place
                {
                    return firewall;
                }
                let firewall = system.firewall(config.port);
                asked = place.map(|place| (place, firewall));
                firewall
            })
        };
        if asked.is_some() {
            self.firewall = asked;
        }
        let was = running.as_deref().map(Server::place);
        let (server, idle) = match decided {
            Ok(place) if was == Some(place) => (running, None),
            Ok(place) => {
                // The old one lets its port go first.
                lock(&self.shown).server = None;
                drop(running);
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
            let on = lock(&self.shown).config.enabled || self.unsaved.is_some();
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
        url: shown.server.as_ref().map(|server| server.url()),
        phones: shown
            .phones
            .iter()
            .map(|phone| {
                (
                    phone.id.clone(),
                    phone.name.clone(),
                    phone.paired,
                    phone.used,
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

    /// Whether the user turned the page on, for a start without the thread.
    #[must_use]
    pub fn wanted(state_dir: &Path) -> bool {
        read_config(state_dir).is_ok_and(|config| config.enabled)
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

    pub fn set_port(&self, port: u16) {
        self.order(Order::Port(port));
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
            public: false,
        }
    }

    #[test]
    fn the_page_listens_only_where_and_when_the_user_said() {
        let mut home = network("home", 1);
        let mut config = Config {
            enabled: true,
            port: 50_000,
            network: Some(Chosen {
                id: "home".to_owned(),
                name: "home net".to_owned(),
            }),
        };
        let open = || Firewall::Open;
        let place = decide(&config, &[network("other", 2), home.clone()], open).unwrap();
        assert_eq!(place.address.to_string(), "127.0.0.1:50000");
        assert_eq!(place.prefix, 8);
        for (firewall, idle) in [
            (Firewall::Closed, Idle::FirewallClosed),
            (Firewall::Blocked, Idle::FirewallBlocked),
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
        home.public = true;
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
        cafe.public = true;
        assert_eq!(likely(&[cafe]), None);
    }

    /// The system as a test sets it.
    struct Fake(Arc<Mutex<(Vec<Network>, Firewall)>>);

    impl System for Fake {
        fn networks(&mut self) -> Vec<Network> {
            self.0.lock().unwrap().0.clone()
        }
        fn firewall(&mut self, _: u16) -> Firewall {
            self.0.lock().unwrap().1
        }
        fn open_firewall(&mut self, _: u16, block: bool) -> Result<(), String> {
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
        service.choose("cafe");
        until(&service, |view| {
            view.url == Some(format!("http://127.0.0.1:{port}/"))
        });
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
        let view = until(&service, |view| view.problem.is_some());
        assert_eq!(view.idle, Some(Idle::Off));
        // Another RVP changes the port meanwhile.
        std::fs::remove_dir(&file).unwrap();
        let other = Config {
            enabled: true,
            port: 50_123,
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
