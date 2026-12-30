//! LAN-only policy. Pure logic: Windows facts come in as plain data, missing facts deny.

use serde::Serialize;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Private,
    Public,
    Domain,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Ethernet,
    Wifi,
}

/// What Windows reports about one adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub luid: u64,
    pub guid: String,
    pub name: String,
    pub if_type: u32,
    /// NDIS says a physical device backs this interface.
    pub hardware: bool,
    pub up: bool,
    pub profile: Profile,
    /// Windows' identity of the connected network; differs between two Wi-Fis using the same IP range.
    pub network_id: String,
    pub addrs: Vec<(Ipv4Addr, u8)>,
    pub gateways: Vec<Ipv4Addr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub luid: u64,
    pub source: Ipv4Addr,
    /// The next hop is unspecified, so the destination is reached without a gateway.
    pub on_link: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Deny {
    AdapterType,
    AdapterVirtual,
    AdapterDown,
    ProfileNotPrivate,
    ProfileUnknown,
    AddressNotPrivate,
    LocalMismatch,
    PeerNotPrivate,
    PeerIsSelf,
    PeerOtherSubnet,
    RouteUnknown,
    RouteOtherInterface,
    RouteViaGateway,
    NetworkChanged,
}

/// The one interface and address a share is bound to, with everything needed to notice a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub adapter: Adapter,
    pub kind: Kind,
    pub ip: Ipv4Addr,
    pub prefix: u8,
}

impl Binding {
    pub fn id(&self) -> String {
        format!("{:x}-{}", self.adapter.luid, self.ip)
    }
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

/// RFC 1918 unicast host address, not the network or broadcast address of its real prefix.
fn is_lan_host(ip: Ipv4Addr, prefix: u8) -> bool {
    let host = u32::from(ip) & !mask(prefix);
    ip.is_private() && (8..=30).contains(&prefix) && host != 0 && host != !mask(prefix)
}

fn adapter_kind(a: &Adapter) -> Result<Kind, Deny> {
    let kind = match a.if_type {
        6 => Kind::Ethernet,
        71 => Kind::Wifi,
        _ => return Err(Deny::AdapterType),
    };
    if !a.hardware {
        return Err(Deny::AdapterVirtual);
    }
    if !a.up {
        return Err(Deny::AdapterDown);
    }
    match a.profile {
        Profile::Private => Ok(kind),
        Profile::Unknown => Err(Deny::ProfileUnknown),
        Profile::Public | Profile::Domain => Err(Deny::ProfileNotPrivate),
    }
}

/// Every address the user may pick, and why each other adapter is refused.
pub fn evaluate(adapters: &[Adapter]) -> (Vec<Binding>, Vec<(String, Deny)>) {
    let (mut ok, mut refused) = (Vec::new(), Vec::new());
    for a in adapters {
        match adapter_kind(a) {
            Err(why) => refused.push((a.name.clone(), why)),
            Ok(kind) => {
                let before = ok.len();
                ok.extend(a.addrs.iter().filter(|(ip, p)| is_lan_host(*ip, *p)).map(
                    |&(ip, prefix)| Binding {
                        adapter: a.clone(),
                        kind,
                        ip,
                        prefix,
                    },
                ));
                if ok.len() == before {
                    refused.push((a.name.clone(), Deny::AddressNotPrivate));
                }
            }
        }
    }
    (ok, refused)
}

/// Decides whether `peer`, as seen on the TCP socket, is a direct neighbour on the bound LAN.
pub fn check_peer(
    b: &Binding,
    local: Ipv4Addr,
    peer: Ipv4Addr,
    route: Option<Route>,
) -> Result<(), Deny> {
    if local != b.ip {
        return Err(Deny::LocalMismatch);
    }
    if peer == b.ip {
        return Err(Deny::PeerIsSelf);
    }
    if !peer.is_private() {
        return Err(Deny::PeerNotPrivate);
    }
    if u32::from(peer) & mask(b.prefix) != u32::from(b.ip) & mask(b.prefix)
        || !is_lan_host(peer, b.prefix)
    {
        return Err(Deny::PeerOtherSubnet);
    }
    let route = route.ok_or(Deny::RouteUnknown)?;
    if route.luid != b.adapter.luid || route.source != b.ip {
        return Err(Deny::RouteOtherInterface);
    }
    if !route.on_link {
        return Err(Deny::RouteViaGateway);
    }
    Ok(())
}

/// Raised by OS callbacks on any address, route or interface change.
pub struct Signal {
    raised: AtomicU64,
    checked: AtomicU64,
    notify: Notify,
}

impl Signal {
    pub const fn new() -> Self {
        Self {
            raised: AtomicU64::new(0),
            checked: AtomicU64::new(0),
            notify: Notify::const_new(),
        }
    }
    pub fn raise(&self) {
        self.raised.fetch_add(1, SeqCst);
        self.notify.notify_one();
    }
    pub fn is_dirty(&self) -> bool {
        self.raised.load(SeqCst) != self.checked.load(SeqCst)
    }
    /// Taken before reading the network state and passed to `clear` afterwards, so a change in between stays visible.
    pub fn mark(&self) -> u64 {
        self.raised.load(SeqCst)
    }
    pub fn clear(&self, mark: u64) {
        self.checked.fetch_max(mark, SeqCst);
    }
    pub async fn raised(&self) {
        self.notify.notified().await;
    }
}

impl Default for Signal {
    fn default() -> Self {
        Self::new()
    }
}

/// Source of network facts. The desktop app only ever uses the Windows implementation;
/// tests supply their own to run over loopback.
pub trait Net: Send + Sync + 'static {
    fn adapters(&self) -> Vec<Adapter>;
    fn route(&self, from: Ipv4Addr, to: Ipv4Addr) -> Option<Route>;
    fn signal(&self) -> &Signal;

    fn bindings(&self) -> (Vec<Binding>, Vec<(String, Deny)>) {
        evaluate(&self.adapters())
    }
    /// The binding is still exactly what the user chose: same network, address, prefix, gateways, profile.
    fn still_valid(&self, b: &Binding) -> bool {
        self.bindings().0.contains(b)
    }
    fn admit(&self, b: &Binding, local: Ipv4Addr, peer: Ipv4Addr) -> Result<(), Deny> {
        check_peer(b, local, peer, self.route(b.ip, peer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }
    fn adapter() -> Adapter {
        Adapter {
            luid: 7,
            guid: "g".into(),
            name: "Wi-Fi".into(),
            if_type: 71,
            hardware: true,
            up: true,
            profile: Profile::Private,
            network_id: "n1".into(),
            addrs: vec![(ip("192.168.1.10"), 24)],
            gateways: vec![ip("192.168.1.1")],
        }
    }
    fn bind(addr: &str, prefix: u8) -> Binding {
        let a = Adapter {
            addrs: vec![(ip(addr), prefix)],
            ..adapter()
        };
        evaluate(&[a]).0.remove(0)
    }
    fn direct(b: &Binding) -> Option<Route> {
        Some(Route {
            luid: 7,
            source: b.ip,
            on_link: true,
        })
    }
    fn peer(b: &Binding, p: &str) -> Result<(), Deny> {
        check_peer(b, b.ip, ip(p), direct(b))
    }

    #[test]
    fn real_prefix_is_used_not_slash_24() {
        let b = bind("192.168.1.10", 24);
        assert_eq!(peer(&b, "192.168.1.20"), Ok(()));
        assert_eq!(peer(&b, "192.168.2.20"), Err(Deny::PeerOtherSubnet));
        let b = bind("192.168.0.10", 23);
        assert_eq!(peer(&b, "192.168.1.200"), Ok(()));
        assert_eq!(peer(&b, "192.168.2.1"), Err(Deny::PeerOtherSubnet));
        let b = bind("192.168.1.10", 26);
        assert_eq!(peer(&b, "192.168.1.62"), Ok(()));
        assert_eq!(peer(&b, "192.168.1.100"), Err(Deny::PeerOtherSubnet));
        assert_eq!(peer(&b, "192.168.1.63"), Err(Deny::PeerOtherSubnet)); // broadcast
        assert_eq!(peer(&b, "192.168.1.0"), Err(Deny::PeerOtherSubnet)); // network
    }

    #[test]
    fn foreign_peers_are_refused() {
        let b = bind("192.168.1.10", 24);
        assert_eq!(peer(&b, "8.8.8.8"), Err(Deny::PeerNotPrivate));
        assert_eq!(peer(&b, "127.0.0.1"), Err(Deny::PeerNotPrivate));
        assert_eq!(peer(&b, "169.254.3.4"), Err(Deny::PeerNotPrivate));
        assert_eq!(peer(&b, "100.64.0.9"), Err(Deny::PeerNotPrivate)); // Tailscale range
        assert_eq!(peer(&b, "10.0.0.5"), Err(Deny::PeerOtherSubnet));
        assert_eq!(peer(&b, "192.168.1.10"), Err(Deny::PeerIsSelf));
        assert_eq!(
            check_peer(&b, ip("192.168.1.11"), ip("192.168.1.20"), direct(&b)),
            Err(Deny::LocalMismatch)
        );
    }

    #[test]
    fn route_must_be_direct_on_the_same_interface() {
        let b = bind("192.168.1.10", 24);
        let p = ip("192.168.1.20");
        let r = |luid, source: &str, on_link| {
            Some(Route {
                luid,
                source: ip(source),
                on_link,
            })
        };
        assert_eq!(check_peer(&b, b.ip, p, None), Err(Deny::RouteUnknown));
        assert_eq!(
            check_peer(&b, b.ip, p, r(9, "192.168.1.10", true)),
            Err(Deny::RouteOtherInterface)
        );
        assert_eq!(
            check_peer(&b, b.ip, p, r(7, "10.8.0.2", true)),
            Err(Deny::RouteOtherInterface)
        );
        assert_eq!(
            check_peer(&b, b.ip, p, r(7, "192.168.1.10", false)),
            Err(Deny::RouteViaGateway)
        );
    }

    #[test]
    fn only_physical_private_adapters_qualify() {
        let why = |a: Adapter| evaluate(&[a]).1.first().map(|x| x.1);
        assert_eq!(why(adapter()), None);
        for t in [1, 23, 24, 53, 131, 243] {
            assert_eq!(
                why(Adapter {
                    if_type: t,
                    ..adapter()
                }),
                Some(Deny::AdapterType)
            );
        }
        assert_eq!(
            why(Adapter {
                hardware: false,
                ..adapter()
            }),
            Some(Deny::AdapterVirtual)
        );
        assert_eq!(
            why(Adapter {
                up: false,
                ..adapter()
            }),
            Some(Deny::AdapterDown)
        );
        assert_eq!(
            why(Adapter {
                profile: Profile::Public,
                ..adapter()
            }),
            Some(Deny::ProfileNotPrivate)
        );
        assert_eq!(
            why(Adapter {
                profile: Profile::Domain,
                ..adapter()
            }),
            Some(Deny::ProfileNotPrivate)
        );
        assert_eq!(
            why(Adapter {
                profile: Profile::Unknown,
                ..adapter()
            }),
            Some(Deny::ProfileUnknown)
        );
        for bad in [
            "8.8.8.8",
            "169.254.1.1",
            "224.0.0.1",
            "192.168.1.255",
            "192.168.1.0",
            "100.64.0.1",
        ] {
            assert_eq!(
                why(Adapter {
                    addrs: vec![(ip(bad), 24)],
                    ..adapter()
                }),
                Some(Deny::AddressNotPrivate)
            );
        }
    }

    #[test]
    fn any_network_change_invalidates_the_binding() {
        struct Fake(Vec<Adapter>, Signal);
        impl Net for Fake {
            fn adapters(&self) -> Vec<Adapter> {
                self.0.clone()
            }
            fn route(&self, _: Ipv4Addr, _: Ipv4Addr) -> Option<Route> {
                None
            }
            fn signal(&self) -> &Signal {
                &self.1
            }
        }
        let b = bind("192.168.1.10", 24);
        let valid = |a: Adapter| Fake(vec![a], Signal::new()).still_valid(&b);
        assert!(valid(adapter()));
        assert!(!valid(Adapter {
            network_id: "other Wi-Fi, same range".into(),
            ..adapter()
        }));
        assert!(!valid(Adapter {
            profile: Profile::Public,
            ..adapter()
        }));
        assert!(!valid(Adapter {
            gateways: vec![],
            ..adapter()
        }));
        assert!(!valid(Adapter {
            addrs: vec![(ip("192.168.1.10"), 23)],
            ..adapter()
        }));
        assert!(!Fake(vec![], Signal::new()).still_valid(&b));
    }
}
