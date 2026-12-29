//! The PC's networks and its firewall for the remote control page (M21,
//! `rvp_app::phone::service`), read on that service's thread.
//!
//! * Windows: the adapters and addresses from the IP Helper, each network's
//!   lasting ID, name and category (public or private) from the Network
//!   List Manager, and RVP's rules from Windows' firewall, all read only.
//!   Windows gives every network it cannot identify (one without a router)
//!   one and the same ID: such a one is its adapter, subnet and router. One
//!   it is still identifying is left out, since its ID comes only then.
//!   The rule is made by System32's `netsh`, started with Windows' prompt
//!   for an administrator, for RVP's program, one TCP port, private
//!   networks and those of the chosen one's category, and the local subnet
//!   or, by the user's word, every local address.
//! * Linux: the interfaces from Qt, what they are from `/sys/class/net`,
//!   the router from `/proc/net/route` and the names from `NetworkManager`.
//!   Whether a firewall lets phones in is not known there.

use std::net::Ipv4Addr;
use std::path::Path;

use rvp_app::phone::service::{Category, Firewall, Network, Reach, System};
use rvp_app::phone::subnet;

/// The system the page's service asks.
pub(crate) struct Computer {
    /// Every network is called public (the self-test: the user then has to
    /// say that one is their own).
    all_public: bool,
    #[cfg(windows)]
    com: windows_part::Com,
}

/// A network by its numbers, where the system has no lasting ID for it:
/// another one with the same numbers cannot be told from it.
fn numbers(address: Ipv4Addr, prefix: u8, router: Option<Ipv4Addr>) -> String {
    let router = router.map_or_else(String::new, |router| router.to_string());
    format!("{}/{prefix} {router}", subnet(address, prefix))
}

impl Computer {
    pub(crate) fn new(all_public: bool) -> Self {
        Self {
            all_public,
            #[cfg(windows)]
            com: windows_part::Com::default(),
        }
    }
}

impl System for Computer {
    fn networks(&mut self) -> Vec<Network> {
        #[cfg(windows)]
        let mut networks = {
            self.com.start();
            windows_part::networks()
        };
        #[cfg(target_os = "linux")]
        let mut networks = linux_part::networks();
        if self.all_public {
            for network in &mut networks {
                network.category = Category::Public;
            }
        }
        networks
    }

    fn firewall(&mut self, reach: Reach) -> Firewall {
        #[cfg(windows)]
        {
            self.com.start();
            windows_part::firewall(reach)
        }
        #[cfg(target_os = "linux")]
        {
            let _ = reach;
            Firewall::Open
        }
    }

    fn open_firewall(&mut self, reach: Reach, block: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            windows_part::open_firewall(reach, block)
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (reach, block);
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

    use rvp_app::phone::service::{Category, Kind, Network};

    use super::numbers;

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
                let numbers = numbers(address, prefix, router);
                Some(Network {
                    // NetworkManager has a connection for each Wi-Fi network
                    // and VPN, but one for a network card, whatever cable is
                    // in it, and none at all on other systems: there a
                    // network is also its numbers.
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
                    category: Category::Private,
                    known: true,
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

    use rvp_app::phone::service::{Category, Firewall, Kind, Network, Reach};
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
        INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_PROFILE_TYPE2,
        NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC,
        NET_FW_RULE_DIR_IN, NetFwPolicy2,
    };
    use windows::Win32::Networking::NetworkListManager::{
        INetwork, INetworkListManager, NA_NetworkClass, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED,
        NLM_NETWORK_CATEGORY_PRIVATE, NLM_NETWORK_CLASS, NLM_NETWORK_IDENTIFIED,
        NLM_NETWORK_IDENTIFYING, NLM_NETWORK_UNIDENTIFIED, NetworkListManager,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR, SOCKADDR_IN};
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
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

    use super::numbers;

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
        class: NLM_NETWORK_CLASS,
        /// The lasting ID of one Windows has identified.
        id: Option<GUID>,
        name: String,
        category: Category,
    }

    /// Whether Windows tells the network from every other one.
    fn class(network: &INetwork) -> windows::core::Result<NLM_NETWORK_CLASS> {
        let mut class = VARIANT::default();
        // SAFETY: COM runs on this thread (`Com`); the name is a constant
        // text, and the variant is this function's own, which frees it.
        unsafe {
            network
                .cast::<IPropertyBag>()?
                .Read(NA_NetworkClass, &raw mut class, None)?;
        }
        Ok(NLM_NETWORK_CLASS(i32::try_from(&class)?))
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
                // One whose class cannot be read is no known one.
                let class = class(&network).unwrap_or_default();
                all.push(Named {
                    adapter: connection.GetAdapterId()?,
                    class,
                    id: if class == NLM_NETWORK_IDENTIFIED {
                        Some(network.GetNetworkId()?)
                    } else {
                        None
                    },
                    name: network.GetName()?.to_string(),
                    category: match network.GetCategory()? {
                        NLM_NETWORK_CATEGORY_PRIVATE => Category::Private,
                        NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => Category::Domain,
                        _ => Category::Public,
                    },
                });
            }
        }
        Ok(all)
    }

    /// An address of the IP Helper's lists; `None` for none and for any but
    /// an IPv4 one.
    ///
    /// # Safety
    /// `address` is null or leads to a socket address, as Windows wrote it.
    unsafe fn ipv4(address: *const SOCKADDR) -> Option<Ipv4Addr> {
        if address.is_null() {
            return None;
        }
        // SAFETY: only IPv4 was asked for, so it is a `SOCKADDR_IN` (its
        // family is checked below); read as one of any alignment.
        #[allow(clippy::cast_ptr_alignment)]
        let socket = unsafe { address.cast::<SOCKADDR_IN>().read_unaligned() };
        if socket.sin_family != AF_INET {
            return None;
        }
        // SAFETY: each form of the union is the same four bytes.
        let bytes = unsafe { socket.sin_addr.S_un.S_un_b };
        Some(Ipv4Addr::new(
            bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4,
        ))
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
            if named.is_some_and(|named| named.class == NLM_NETWORK_IDENTIFYING) {
                continue;
            }
            // SAFETY: as above.
            let friendly = unsafe { adapter.FriendlyName.to_string() }.unwrap_or_default();
            // SAFETY: as for the adapters.
            let gateway = unsafe { adapter.FirstGatewayAddress.as_ref() };
            // SAFETY: the address is in the buffer, or null.
            let router = gateway.and_then(|gateway| unsafe { ipv4(gateway.Address.lpSockaddr) });
            let kind = kind(adapter);
            let mut entry = adapter.FirstUnicastAddress;
            // SAFETY: as for the adapters.
            while let Some(unicast) = unsafe { entry.as_ref() } {
                entry = unicast.Next;
                // SAFETY: the address is in the buffer, or null.
                let Some(address) = (unsafe { ipv4(unicast.Address.lpSockaddr) }) else {
                    continue;
                };
                if address.is_loopback() || address.is_link_local() {
                    continue;
                }
                let prefix = unicast.OnLinkPrefixLength;
                let lasting = named.and_then(|named| named.id);
                found.push(Network {
                    id: lasting.map_or_else(
                        || format!("{guid} {}", numbers(address, prefix, router)),
                        |id| format!("{id:?}"),
                    ),
                    name: named.map_or_else(|| friendly.clone(), |named| named.name.clone()),
                    address,
                    prefix,
                    kind,
                    gateway: gateway.is_some(),
                    // One Windows says nothing of is no private one.
                    category: named.map_or(Category::Public, |named| named.category),
                    // A cable mostly stays where it is: what the user says
                    // is of this card with these numbers. A Wi-Fi adapter
                    // finds the same ones elsewhere.
                    known: lasting.is_some()
                        || kind == Kind::Wired
                            && named.is_some_and(|named| named.class == NLM_NETWORK_UNIDENTIFIED),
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

    /// The local addresses (RFC 1918) as the firewall's rules name them:
    /// each block's first and last one.
    const LOCAL: [(Ipv4Addr, Ipv4Addr); 3] = [
        (Ipv4Addr::new(10, 0, 0, 0), Ipv4Addr::new(10, 255, 255, 255)),
        (
            Ipv4Addr::new(172, 16, 0, 0),
            Ipv4Addr::new(172, 31, 255, 255),
        ),
        (
            Ipv4Addr::new(192, 168, 0, 0),
            Ipv4Addr::new(192, 168, 255, 255),
        ),
    ];

    /// Whether a rule's remote addresses (`*`, `LocalSubnet`, `10.0.0.1`,
    /// `10.0.0.0/255.0.0.0`, `10.0.0.0/8`, `10.0.0.0-10.0.0.9`, by commas)
    /// have every local one.
    fn has_local(remote: &str) -> bool {
        let span = |text: &str| -> Option<(Ipv4Addr, Ipv4Addr)> {
            if let Some((first, last)) = text.split_once('-') {
                return Some((first.parse().ok()?, last.parse().ok()?));
            }
            let (address, mask) = text.split_once('/').unwrap_or((text, "32"));
            let address = u32::from(address.parse::<Ipv4Addr>().ok()?);
            let mask = match mask.parse::<u32>() {
                Ok(prefix @ 0..=32) => u32::MAX.checked_shl(32 - prefix).unwrap_or(0),
                Ok(_) => return None,
                Err(_) => u32::from(mask.parse::<Ipv4Addr>().ok()?),
            };
            Some(((address & mask).into(), (address | !mask).into()))
        };
        let spans: Vec<_> = remote.split(',').map(str::trim).filter_map(span).collect();
        remote.is_empty()
            || remote.split(',').any(|part| part.trim() == "*")
            || LOCAL
                .iter()
                .all(|(first, last)| spans.iter().any(|(from, to)| from <= first && last <= to))
    }

    fn profile(category: Category) -> NET_FW_PROFILE_TYPE2 {
        match category {
            Category::Private => NET_FW_PROFILE2_PRIVATE,
            Category::Public => NET_FW_PROFILE2_PUBLIC,
            Category::Domain => NET_FW_PROFILE2_DOMAIN,
        }
    }

    pub(super) fn firewall(reach: Reach) -> Firewall {
        // A firewall that cannot be asked (another product's) is not
        // Windows' to open.
        read_firewall(reach).unwrap_or(Firewall::Open)
    }

    fn read_firewall(reach: Reach) -> windows::core::Result<Firewall> {
        let profile = profile(reach.category);
        // SAFETY: COM runs on this thread (`Com`); the interface is a
        // counted reference.
        let (filters, shut) = unsafe {
            let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL)?;
            (
                policy.get_FirewallEnabled(profile)?,
                policy.get_BlockAllInboundTraffic(profile)?,
            )
        };
        if !filters.as_bool() {
            Ok(Firewall::Open)
        } else if shut.as_bool() {
            Ok(Firewall::Shut)
        } else {
            rules(reach)
        }
    }

    /// What the rules for RVP's program say of networks of this category.
    fn rules(reach: Reach) -> windows::core::Result<Firewall> {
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
                    || rule.Profiles()? & profile(reach.category).0 == 0
                    || !matches!(rule.Protocol()?, TCP | ANY)
                    || !has_port(
                        &rule.LocalPorts().unwrap_or_default().to_string(),
                        reach.port,
                    )
                {
                    continue;
                }
                if rule.Action()? == NET_FW_ACTION_ALLOW {
                    open |= !reach.wide
                        || has_local(&rule.RemoteAddresses().unwrap_or_default().to_string());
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

    pub(super) fn open_firewall(reach: Reach, block: bool) -> Result<(), String> {
        // Private networks always: the user may call this one so later.
        let profiles = match reach.category {
            Category::Private => "private",
            Category::Public => "private,public",
            Category::Domain => "private,domain",
        };
        let remote = if reach.wide {
            "localsubnet,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16"
        } else {
            "localsubnet"
        };
        let port = reach.port;
        let program = program().ok_or("RVP does not know its own path")?;
        let folder = system_folder().ok_or("Windows does not say where its folder is")?;
        let netsh = format!("{folder}\\netsh.exe");
        let add = format!(
            "advfirewall firewall add rule name=\"{RULE}\" dir=in action=allow \
             program=\"{program}\" protocol=TCP localport={port} profile={profiles} \
             remoteip={remote}"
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
            let reach = |port, category, wide| Reach {
                port,
                category,
                wide,
            };
            let home = |port| reach(port, Category::Private, false);
            assert_eq!(rules(home(48_935)).unwrap(), Firewall::Closed);
            open_firewall(home(48_935), false).unwrap();
            assert_eq!(rules(home(48_935)).unwrap(), Firewall::Open);
            // Another port has no rule, nor has a public network, nor the
            // other subnets.
            for other in [
                home(48_936),
                reach(48_935, Category::Public, false),
                reach(48_935, Category::Domain, false),
                reach(48_935, Category::Private, true),
            ] {
                assert_eq!(rules(other).unwrap(), Firewall::Closed, "{other:?}");
            }
            for asked in [
                reach(48_935, Category::Private, true),
                reach(48_935, Category::Public, false),
                reach(48_937, Category::Public, true),
                reach(48_938, Category::Domain, true),
            ] {
                open_firewall(asked, false).unwrap();
                assert_eq!(rules(asked).unwrap(), Firewall::Open, "{asked:?}");
                let at_home = Reach {
                    category: Category::Private,
                    ..asked
                };
                assert_eq!(rules(at_home).unwrap(), Firewall::Open, "{asked:?}");
            }
            // The first of them opened no other subnet to public networks.
            assert_eq!(
                rules(reach(48_935, Category::Public, true)).unwrap(),
                Firewall::Closed
            );
            netsh("add rule name=rvp-test dir=in action=block");
            assert_eq!(rules(home(48_935)).unwrap(), Firewall::Blocked);
            open_firewall(home(48_936), true).unwrap();
            assert_eq!(rules(home(48_936)).unwrap(), Firewall::Open);
            assert_eq!(rules(home(48_935)).unwrap(), Firewall::Closed);
            netsh("delete rule name=all dir=in");
            assert_eq!(rules(home(48_936)).unwrap(), Firewall::Closed);
        }

        #[test]
        fn a_rules_addresses_have_every_local_one_or_not() {
            for (remote, has) in [
                ("", true),
                ("*", true),
                ("LocalSubnet", false),
                ("10.0.0.0/255.0.0.0", false),
                (
                    "LocalSubnet,10.0.0.0/255.0.0.0,172.16.0.0/255.240.0.0,192.168.0.0/255.255.0.0",
                    true,
                ),
                ("10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16", true),
                ("10.0.0.0/8,172.16.0.0/16,192.168.0.0/16", false),
                (
                    "10.0.0.0-10.255.255.255,172.0.0.0-172.255.255.255,192.168.0.0/16",
                    true,
                ),
                ("0.0.0.0/0", true),
                ("10.0.0.0/40,LocalSubnet", false),
            ] {
                assert_eq!(has_local(remote), has, "{remote}");
            }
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
