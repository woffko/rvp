//! The PC's networks and its firewall for the remote control page (M21,
//! `rvp_app::phone::service`), read on that service's thread.
//!
//! * Windows: the adapters and addresses from the IP Helper, each network's
//!   lasting ID, name and category (public or private) from the Network
//!   List Manager, and RVP's rules from Windows' firewall, all read only.
//!   The rule is made by System32's `netsh`, started with Windows' prompt
//!   for an administrator, for RVP's program, one TCP port, private
//!   networks and the local subnet.
//! * Linux: the interfaces from Qt, what they are from `/sys/class/net`,
//!   the router from `/proc/net/route` and the names from `NetworkManager`.
//!   Whether a firewall lets phones in is not known there.

use std::path::Path;

use rvp_app::phone::service::{Firewall, Network, System};

/// The system the page's service asks.
pub(crate) struct Computer {
    #[cfg(windows)]
    com: windows_part::Com,
}

impl Computer {
    pub(crate) fn new() -> Self {
        Self {
            #[cfg(windows)]
            com: windows_part::Com::default(),
        }
    }
}

impl System for Computer {
    fn networks(&mut self) -> Vec<Network> {
        #[cfg(windows)]
        {
            self.com.start();
            windows_part::networks()
        }
        #[cfg(target_os = "linux")]
        {
            linux_part::networks()
        }
    }

    fn firewall(&mut self, port: u16) -> Firewall {
        #[cfg(windows)]
        {
            self.com.start();
            windows_part::firewall(port)
        }
        #[cfg(target_os = "linux")]
        {
            let _ = port;
            Firewall::Open
        }
    }

    fn open_firewall(&mut self, port: u16, block: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            windows_part::open_firewall(port, block)
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (port, block);
            Ok(())
        }
    }

    fn keep_private(&mut self, folder: &Path) {
        super::player::keep_private(folder, "the paired phones' file");
    }
}

#[cfg(target_os = "linux")]
mod linux_part {
    use std::net::Ipv4Addr;
    use std::path::Path;

    use rvp_app::phone::service::{Kind, Network};

    /// The interfaces `/proc/net/route` has a default route for, with the
    /// router's address.
    fn routers(table: &str) -> Vec<(&str, Ipv4Addr)> {
        table
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let (interface, destination) = (fields.next()?, fields.next()?);
                // As the processor keeps it in memory.
                let router = u32::from_str_radix(fields.next()?, 16).ok()?;
                (destination == "00000000")
                    .then(|| (interface, Ipv4Addr::from(router.to_ne_bytes())))
            })
            .collect()
    }

    fn kind(interface: &str) -> Kind {
        let folder = Path::new("/sys/class/net").join(interface);
        if !folder.join("device").exists() {
            Kind::Virtual
        } else if folder.join("wireless").exists() || folder.join("phy80211").exists() {
            Kind::Wifi
        } else {
            Kind::Wired
        }
    }

    pub(super) fn networks() -> Vec<Network> {
        let connections = rvp_platform::networks::names();
        let table = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
        let routers = routers(&table);
        // A line an address: the interface, the address and its prefix.
        crate::ffi::bridge::rvp_interfaces()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let interface = fields.next()?;
                let address: Ipv4Addr = fields.next()?.parse().ok()?;
                let prefix: u8 = fields.next()?.parse().ok()?;
                let named = connections.get(interface);
                let kind = kind(interface);
                let router = routers
                    .iter()
                    .find(|(name, _)| *name == interface)
                    .map(|(_, router)| *router);
                let subnet = u32::from(address)
                    & u32::MAX
                        .checked_shl(32 - u32::from(prefix.min(32)))
                        .unwrap_or(0);
                let numbers = format!(
                    "{}/{prefix} {}",
                    Ipv4Addr::from(subnet),
                    router.map_or_else(String::new, |router| router.to_string())
                );
                Some(Network {
                    // NetworkManager has a connection for each Wi-Fi network
                    // and VPN, but one for a network card, whatever cable is
                    // in it, and none at all on other systems: there a
                    // network is also its subnet and its router, and another
                    // one with the same numbers cannot be told from it.
                    id: match named {
                        Some(named) if kind != Kind::Wired => named.uuid.clone(),
                        Some(named) => format!("{} {numbers}", named.uuid),
                        None => format!("{interface} {numbers}"),
                    },
                    name: named.map_or_else(|| interface.to_owned(), |named| named.name.clone()),
                    address,
                    prefix,
                    kind,
                    gateway: router.is_some(),
                    public: false,
                })
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_default_route_names_its_interface_and_router() {
            let table = "Iface\tDestination\tGateway \tFlags\n\
                          wlan0\t00000000\t0101A8C0\t0003\n\
                          eth1\t0001A8C0\t00000000\t0001\n";
            let router = if cfg!(target_endian = "little") {
                [192, 168, 1, 1]
            } else {
                [1, 1, 168, 192]
            };
            assert_eq!(super::routers(table), [("wlan0", router.into())]);
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_part {
    use std::net::Ipv4Addr;

    use rvp_app::phone::service::{Firewall, Kind, Network};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_BUFFER_OVERFLOW, ERROR_CANCELLED, ERROR_SUCCESS, WAIT_OBJECT_0,
    };
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, GetIfEntry2, IP_ADAPTER_ADDRESSES_LH,
        MIB_IF_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::NetworkManagement::WindowsFirewall::{
        INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_PROFILE2_PRIVATE,
        NET_FW_RULE_DIR_IN, NetFwPolicy2,
    };
    use windows::Win32::Networking::NetworkListManager::{
        INetworkListManager, NLM_NETWORK_CATEGORY_PRIVATE, NetworkListManager,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        IDispatch,
    };
    use windows::Win32::System::Ole::IEnumVARIANT;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::core::{GUID, HSTRING, Interface as _, PCWSTR, w};

    /// The rule's name in Windows' firewall.
    const RULE: &str = "RVP remote control page";

    /// COM on the service's thread, from its first use to its end.
    #[derive(Default)]
    pub(super) struct Com(bool);

    impl Com {
        pub(super) fn start(&mut self) {
            if !self.0 {
                // SAFETY: called on the service's own thread, which uses COM
                // for nothing else; `Drop` pairs it on the same thread.
                self.0 = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: pairs `start`; every interface is released by then,
                // since none outlives the functions below.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// An adapter's connection as the Network List Manager knows it.
    struct Named {
        adapter: GUID,
        id: GUID,
        name: String,
        public: bool,
    }

    fn named() -> windows::core::Result<Vec<Named>> {
        let mut all = Vec::new();
        // SAFETY: COM runs on this thread (`Com`); the interfaces are
        // counted references, and the array holds one item at a time.
        unsafe {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let connections = manager.GetNetworkConnections()?;
            loop {
                let mut item = [None];
                let mut taken = 0;
                if connections.Next(&mut item, Some(&raw mut taken)).is_err() || taken == 0 {
                    break;
                }
                let Some(connection) = item[0].take() else {
                    break;
                };
                let network = connection.GetNetwork()?;
                all.push(Named {
                    adapter: connection.GetAdapterId()?,
                    id: network.GetNetworkId()?,
                    name: network.GetName()?.to_string(),
                    // A domain's network is not the rule's private one either.
                    public: network.GetCategory()? != NLM_NETWORK_CATEGORY_PRIVATE,
                });
            }
        }
        Ok(all)
    }

    pub(super) fn networks() -> Vec<Network> {
        let named = named().unwrap_or_default();
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 16 * 1024_u32;
        // As `u64`s: the structures begin at a multiple of 8.
        let mut buffer: Vec<u64> = Vec::new();
        for _ in 0..4 {
            buffer.resize(size as usize / 8 + 1, 0);
            // SAFETY: the buffer has the size given and is aligned for the
            // structures; Windows writes no more than that.
            let answer = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_INET.0),
                    flags,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    &raw mut size,
                )
            };
            if answer == ERROR_SUCCESS.0 {
                break;
            }
            buffer.clear();
            if answer != ERROR_BUFFER_OVERFLOW.0 {
                return Vec::new();
            }
        }
        if buffer.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: Windows filled the buffer with a list of adapters, whose
        // pointers lead into the buffer, which lives to the end of this
        // function, or are null.
        while let Some(adapter) = unsafe { next.as_ref() } {
            next = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp {
                continue;
            }
            // SAFETY: a NUL-terminated text in the buffer (the adapter's
            // GUID in braces).
            let guid = unsafe { adapter.AdapterName.to_string() }.unwrap_or_default();
            let named = named
                .iter()
                .find(|named| format!("{{{:?}}}", named.adapter).eq_ignore_ascii_case(&guid));
            // SAFETY: as above.
            let friendly = unsafe { adapter.FriendlyName.to_string() }.unwrap_or_default();
            let mut entry = adapter.FirstUnicastAddress;
            // SAFETY: as for the adapters.
            while let Some(unicast) = unsafe { entry.as_ref() } {
                entry = unicast.Next;
                if unicast.Address.lpSockaddr.is_null() {
                    continue;
                }
                // SAFETY: only IPv4 was asked for, so the address, in the
                // buffer, is a `SOCKADDR_IN` (its family is checked below);
                // read as one of any alignment.
                #[allow(clippy::cast_ptr_alignment)]
                let socket = unsafe {
                    unicast
                        .Address
                        .lpSockaddr
                        .cast::<SOCKADDR_IN>()
                        .read_unaligned()
                };
                if socket.sin_family != AF_INET {
                    continue;
                }
                // SAFETY: each form of the union is the same four bytes.
                let bytes = unsafe { socket.sin_addr.S_un.S_un_b };
                let address = Ipv4Addr::new(bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4);
                if address.is_loopback() || address.is_link_local() {
                    continue;
                }
                found.push(Network {
                    id: named.map_or_else(|| guid.clone(), |named| format!("{:?}", named.id)),
                    name: named.map_or_else(|| friendly.clone(), |named| named.name.clone()),
                    address,
                    prefix: unicast.OnLinkPrefixLength,
                    kind: kind(adapter),
                    gateway: !adapter.FirstGatewayAddress.is_null(),
                    // One Windows says nothing of is no private one.
                    public: named.is_none_or(|named| named.public),
                });
                break;
            }
        }
        found
    }

    fn kind(adapter: &IP_ADAPTER_ADDRESSES_LH) -> Kind {
        /// `IF_TYPE_IEEE80211`.
        const WIFI: u32 = 71;
        let mut row = MIB_IF_ROW2 {
            InterfaceLuid: adapter.Luid,
            ..Default::default()
        };
        // SAFETY: the row names its interface by the LUID; Windows fills in
        // the rest.
        let known = unsafe { GetIfEntry2(&raw mut row) } == ERROR_SUCCESS;
        // The first flag is `HardwareInterface`.
        if !known || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0 {
            Kind::Virtual
        } else if adapter.IfType == WIFI {
            Kind::Wifi
        } else {
            Kind::Wired
        }
    }

    fn program() -> Option<String> {
        Some(std::env::current_exe().ok()?.to_str()?.to_owned())
    }

    /// System32's path.
    fn system_folder() -> Option<String> {
        let mut path = [0_u16; 260];
        // SAFETY: Windows writes at most the slice's length.
        let length = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
        String::from_utf16(path.get(..length).filter(|path| !path.is_empty())?).ok()
    }

    /// Whether a list of ports (`*`, `80`, `48000-49000`, by commas) has
    /// this one.
    fn has_port(ports: &str, port: u16) -> bool {
        ports.is_empty()
            || ports.split(',').map(str::trim).any(|range| {
                let (from, to) = range.split_once('-').unwrap_or((range, range));
                range == "*"
                    || matches!((from.parse::<u16>(), to.parse::<u16>()),
                        (Ok(from), Ok(to)) if (from..=to).contains(&port))
            })
    }

    pub(super) fn firewall(port: u16) -> Firewall {
        // A firewall that cannot be asked (another product's) is not
        // Windows' to open.
        read_firewall(port).unwrap_or(Firewall::Open)
    }

    fn read_firewall(port: u16) -> windows::core::Result<Firewall> {
        // SAFETY: COM runs on this thread (`Com`); the interface is a
        // counted reference.
        let filters = unsafe {
            let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL)?;
            policy.get_FirewallEnabled(NET_FW_PROFILE2_PRIVATE)?
        };
        if filters.as_bool() {
            rules(port)
        } else {
            Ok(Firewall::Open)
        }
    }

    /// What the rules for RVP's program say of private networks.
    fn rules(port: u16) -> windows::core::Result<Firewall> {
        const TCP: i32 = 6;
        const ANY: i32 = 256;
        let program = program().unwrap_or_default();
        let mut open = false;
        // SAFETY: COM runs on this thread (`Com`); the interfaces are
        // counted references; `Next` fills one variant, which the slice
        // owns and frees.
        unsafe {
            let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL)?;
            let rules = policy.Rules()?._NewEnum()?.cast::<IEnumVARIANT>()?;
            loop {
                let mut item = [VARIANT::default()];
                let mut taken = 0;
                if rules.Next(&mut item, &raw mut taken).is_err() || taken == 0 {
                    break;
                }
                let Ok(rule) =
                    IDispatch::try_from(&item[0]).and_then(|rule| rule.cast::<INetFwRule>())
                else {
                    continue;
                };
                let ours = rule
                    .ApplicationName()
                    .is_ok_and(|name| name.to_string().eq_ignore_ascii_case(&program));
                if !ours
                    || !rule.Enabled()?.as_bool()
                    || rule.Direction()? != NET_FW_RULE_DIR_IN
                    || rule.Profiles()? & NET_FW_PROFILE2_PRIVATE.0 == 0
                    || !matches!(rule.Protocol()?, TCP | ANY)
                    || !has_port(&rule.LocalPorts().unwrap_or_default().to_string(), port)
                {
                    continue;
                }
                if rule.Action()? == NET_FW_ACTION_ALLOW {
                    open = true;
                } else {
                    return Ok(Firewall::Blocked);
                }
            }
        }
        Ok(if open {
            Firewall::Open
        } else {
            Firewall::Closed
        })
    }

    /// Whether `cmd` would take a part of the path for its own.
    fn plain(path: &str) -> bool {
        !path.contains(['"', '%', '^', '&', '|', '<', '>', '!'])
    }

    pub(super) fn open_firewall(port: u16, block: bool) -> Result<(), String> {
        let program = program().ok_or("RVP does not know its own path")?;
        let folder = system_folder().ok_or("Windows does not say where its folder is")?;
        let netsh = format!("{folder}\\netsh.exe");
        let add = format!(
            "advfirewall firewall add rule name=\"{RULE}\" dir=in action=allow \
             program=\"{program}\" protocol=TCP localport={port} profile=private \
             remoteip=localsubnet"
        );
        let (file, parameters) = if block {
            // The rule that blocks RVP goes first; one prompt for both.
            if !plain(&program) {
                return Err(format!(
                    "remove the rule that blocks {program} in Windows' firewall yourself"
                ));
            }
            (
                format!("{folder}\\cmd.exe"),
                format!(
                    "/d /s /c \"\"{netsh}\" advfirewall firewall delete rule name=all dir=in \
                     program=\"{program}\" & \"{netsh}\" {add}\""
                ),
            )
        } else {
            (netsh, add)
        };
        let (file, parameters) = (HSTRING::from(file), HSTRING::from(parameters));
        let mut call = SHELLEXECUTEINFOW {
            cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).unwrap_or(0),
            // This thread has no message loop and waits here.
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            // SW_HIDE: a console that would flash.
            nShow: 0,
            ..Default::default()
        };
        // SAFETY: the structure and its texts live through the call.
        if let Err(error) = unsafe { ShellExecuteExW(&raw mut call) } {
            return Err(if error.code() == ERROR_CANCELLED.to_hresult() {
                "cancelled".to_owned()
            } else {
                error.message()
            });
        }
        if call.hProcess.is_invalid() {
            return Err("Windows started nothing".to_owned());
        }
        let mut code = 1;
        // SAFETY: the process handle is this function's own, closed once.
        unsafe {
            if WaitForSingleObject(call.hProcess, 60_000) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(call.hProcess, &raw mut code);
            }
            let _ = CloseHandle(call.hProcess);
        }
        if code == 0 {
            Ok(())
        } else {
            Err(format!("netsh ended with {code}"))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Makes and removes rules for the test's own program, so only
        /// where a test may (`RVP_TEST_FIREWALL=1`, an administrator's
        /// session of the test VM, where no prompt comes).
        #[test]
        fn the_rule_lets_phones_in_and_replaces_one_that_blocks() {
            if std::env::var("RVP_TEST_FIREWALL").as_deref() != Ok("1") {
                eprintln!("no RVP_TEST_FIREWALL: skipped");
                return;
            }
            let mut com = Com::default();
            com.start();
            let program = program().unwrap();
            let netsh = |rule: &str| {
                let status = std::process::Command::new("netsh")
                    .args(["advfirewall", "firewall"])
                    .args(rule.split(' '))
                    .arg(format!("program={program}"))
                    .status()
                    .unwrap();
                assert!(status.success(), "{rule}");
            };
            assert_eq!(rules(48_935).unwrap(), Firewall::Closed);
            open_firewall(48_935, false).unwrap();
            assert_eq!(rules(48_935).unwrap(), Firewall::Open);
            // Another port has no rule.
            assert_eq!(rules(48_936).unwrap(), Firewall::Closed);
            netsh("add rule name=rvp-test dir=in action=block");
            assert_eq!(rules(48_935).unwrap(), Firewall::Blocked);
            open_firewall(48_936, true).unwrap();
            assert_eq!(rules(48_936).unwrap(), Firewall::Open);
            assert_eq!(rules(48_935).unwrap(), Firewall::Closed);
            netsh("delete rule name=all dir=in");
            assert_eq!(rules(48_936).unwrap(), Firewall::Closed);
        }

        #[test]
        fn the_networks_are_read() {
            let mut com = Com::default();
            com.start();
            for network in networks() {
                eprintln!("{network:?}");
                assert!(!network.id.is_empty() && !network.name.is_empty());
                assert!((1..=32).contains(&network.prefix));
            }
        }

        #[test]
        fn a_rules_ports_are_lists_and_ranges() {
            for (ports, has) in [
                ("", true),
                ("*", true),
                ("48932", true),
                ("80, 48900-49000", true),
                ("80,443", false),
                ("RPC", false),
            ] {
                assert_eq!(has_port(ports, 48_932), has, "{ports}");
            }
        }
    }
}
