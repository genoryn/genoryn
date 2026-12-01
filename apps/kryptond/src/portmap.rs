//! Opening the node's P2P port on the home router (`--portmap`, 1.0.65), so other nodes can
//! connect to a node behind it and the network grows through its nodes.
//!
//! NAT-PMP first (RFC 6886: two small UDP packets to the router, port 5351), then UPnP (IGD).
//! Only the P2P port over TCP is mapped, to the same port outside, for 20 minutes at a time
//! and renewed well before it ends, and only once the node's own listener holds the port;
//! nothing else on this computer is opened. Only the router of the interface that carries
//! this computer's traffic to the internet is asked, and only at a private address: behind a
//! VPN that is the VPN's side, never the home router the VPN hides. For UPnP the router that
//! answers must be that very address. When the router's outside address is not a public one
//! (an operator's shared address, CGNAT), nothing is mapped: nobody could reach the node
//! through it anyway. The mapping is taken back when the node stops.

use parking_lot::Mutex;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

/// How long a mapping is asked for: a node that ends without taking it back (its process
/// killed) leaves it open this long at most.
const LEASE: u32 = 20 * 60;
/// A mapping is renewed at half the time the router granted, within these bounds.
const RENEW_MIN: Duration = Duration::from_secs(60);
const RENEW_MAX: Duration = Duration::from_secs(10 * 60);
/// After a failure (no router answers, or it refuses), the next try.
const RETRY: Duration = Duration::from_secs(10 * 60);
const NATPMP_PORT: u16 = 5351;

/// What the mapping looks like now, for the node's map (never the outside address).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Status {
    /// "NAT-PMP", "UPnP", or "" while none.
    pub method: String,
    pub mapped: bool,
    /// Why there is no mapping, in a few words.
    pub note: String,
}

pub static STATUS: Mutex<Option<Status>> = Mutex::new(None);
/// The mapping this node holds now: how, at which router, for which port.
static HELD: Mutex<Option<(&'static str, Ipv4Addr, u16)>> = Mutex::new(None);

pub fn status() -> Option<Status> {
    STATUS.lock().clone()
}

fn set(method: &str, mapped: bool, note: &str) {
    *STATUS.lock() = Some(Status {
        method: method.into(),
        mapped,
        note: note.into(),
    });
}

/// An address of a home or office network, where a router can be.
fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// An outside address other nodes can reach (not private, not an operator's shared range).
fn public(ip: IpAddr) -> bool {
    krypton_p2p::routable(ip)
}

/// This computer's address on the way to the internet (no packet is sent to find it).
async fn outward_ip() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).await.ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

/// The router of this computer's network, when it is a private address: the gateway of the
/// interface that carries traffic to the internet (a computer with VPN or virtual adapters
/// has several). Never another adapter's: behind a VPN, a port opened on the home router
/// would show the address the VPN hides.
async fn gateway() -> Option<Ipv4Addr> {
    let me = outward_ip().await?;
    tokio::task::spawn_blocking(move || {
        netdev::get_interfaces()
            .into_iter()
            .find(|i| i.ipv4.iter().any(|n| n.addr() == me))?
            .gateway?
            .ipv4
            .iter()
            .copied()
            .find(|ip| private(*ip))
    })
    .await
    .ok()
    .flatten()
}

/// This computer's address toward the router (no packet is sent to find it).
async fn local_ip(toward: Ipv4Addr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    s.connect((toward, NATPMP_PORT)).await.ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

/// One NAT-PMP request and its answer (at most 16 bytes are read), tried three times.
async fn natpmp(gw: Ipv4Addr, req: &[u8], op: u8, len: usize) -> Option<[u8; 16]> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    s.connect((gw, NATPMP_PORT)).await.ok()?;
    for wait in [250u64, 500, 1000] {
        s.send(req).await.ok()?;
        let mut b = [0u8; 16];
        if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(wait), s.recv(&mut b)).await
            && n >= len
            && b[0] == 0
            && b[1] == op
        {
            return Some(b);
        }
    }
    None
}

/// The router's outside address and a TCP mapping of `port` to the same port, by NAT-PMP;
/// the time the router granted.
async fn map_natpmp(gw: Ipv4Addr, port: u16, lease: u32) -> Result<u32, &'static str> {
    let a = natpmp(gw, &[0, 0], 128, 12)
        .await
        .ok_or("no NAT-PMP answer")?;
    if u16::from_be_bytes([a[2], a[3]]) != 0 {
        return Err("the router refused NAT-PMP");
    }
    let outside = Ipv4Addr::new(a[8], a[9], a[10], a[11]);
    if !public(IpAddr::V4(outside)) {
        return Err("the router has no public address (shared by the operator)");
    }
    let p = port.to_be_bytes();
    let l = lease.to_be_bytes();
    let req = [0, 2, 0, 0, p[0], p[1], p[0], p[1], l[0], l[1], l[2], l[3]];
    let r = natpmp(gw, &req, 130, 16)
        .await
        .ok_or("no NAT-PMP answer to the mapping")?;
    if u16::from_be_bytes([r[2], r[3]]) != 0 {
        return Err("the router refused the mapping");
    }
    let (inside, mapped) = (
        u16::from_be_bytes([r[8], r[9]]),
        u16::from_be_bytes([r[10], r[11]]),
    );
    if lease > 0 && (inside != port || mapped != port) {
        // Another port outside would not be the one this node tells others: take it back.
        let _ = natpmp(gw, &[0, 2, 0, 0, p[0], p[1], 0, 0, 0, 0, 0, 0], 130, 16).await;
        return Err("the router gave another port");
    }
    Ok(u32::from_be_bytes([r[12], r[13], r[14], r[15]]))
}

/// The router at `gw`, by UPnP.
async fn upnp_router(
    gw: Ipv4Addr,
) -> Result<igd_next::aio::Gateway<igd_next::aio::tokio::Tokio>, &'static str> {
    use igd_next::{SearchOptions, aio::tokio::search_gateway};
    let mut opts = SearchOptions::default();
    opts.timeout = Some(Duration::from_secs(3));
    // The search goes out of the interface toward the router, not a VPN or virtual one.
    let me = local_ip(gw).await.ok_or("no local address")?;
    opts.bind_addr = SocketAddr::V4(SocketAddrV4::new(me, 0));
    let g = tokio::time::timeout(Duration::from_secs(5), search_gateway(opts))
        .await
        .map_err(|_| "no UPnP router answered")?
        .map_err(|_| "no UPnP router answered")?;
    // Another device answering first (a second router, a computer sharing its connection)
    // is not asked: only the router itself.
    if g.addr.ip() != IpAddr::V4(gw) {
        return Err("the UPnP answer did not come from the router");
    }
    Ok(g)
}

/// The same by UPnP, from the router at `gw`; the time asked for.
async fn map_upnp(gw: Ipv4Addr, port: u16, lease: u32) -> Result<u32, &'static str> {
    use igd_next::PortMappingProtocol;
    let g = upnp_router(gw).await?;
    let at = gw;
    let outside = tokio::time::timeout(Duration::from_secs(5), g.get_external_ip())
        .await
        .map_err(|_| "the UPnP router did not answer")?
        .map_err(|_| "the UPnP router did not tell its address")?;
    if !public(outside) {
        return Err("the router has no public address (shared by the operator)");
    }
    let me = local_ip(at).await.ok_or("no local address")?;
    let local = SocketAddr::V4(SocketAddrV4::new(me, port));
    tokio::time::timeout(
        Duration::from_secs(5),
        g.add_port(
            PortMappingProtocol::TCP,
            port,
            local,
            lease,
            "Genoryn Krypton node",
        ),
    )
    .await
    .map_err(|_| "the UPnP router did not answer")?
    .map_err(|_| "the router refused the mapping")?;
    Ok(lease)
}

/// When to renew a mapping the router granted for `granted` seconds.
fn renew_after(granted: u32) -> Duration {
    Duration::from_secs(u64::from(granted) / 2).clamp(RENEW_MIN, RENEW_MAX)
}

/// Keeps the P2P `port` open on the router while the node runs, once `net` holds it.
pub async fn run(port: u16, net: krypton_p2p::Net) {
    if port == 0 {
        return;
    }
    set("", false, "looking for the router");
    loop {
        // The node's own listener must hold the port: never open it for another program.
        for _ in 0..20 {
            if net.listening() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if !net.listening() {
            set("", false, "the node does not listen on its port");
            tokio::time::sleep(RETRY).await;
            continue;
        }
        let r = match gateway().await {
            Some(g) => match map_natpmp(g, port, LEASE).await {
                Ok(t) => Ok(("NAT-PMP", g, t)),
                Err(_) => map_upnp(g, port, LEASE).await.map(|t| ("UPnP", g, t)),
            },
            None => Err(
                "no home router found on the way to the internet (a VPN or a direct connection)",
            ),
        };
        match r {
            Ok((method, g, granted)) => {
                tracing::info!("port {port} opened on the router by {method}");
                *HELD.lock() = Some((method, g, port));
                set(method, true, "");
                tokio::time::sleep(renew_after(granted)).await;
            }
            Err(why) => {
                tracing::info!("port {port} not opened on the router: {why}");
                *HELD.lock() = None;
                set("", false, why);
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

/// Takes the mapping back (the node stops), in a few seconds at most.
pub async fn release() {
    let Some((method, gw, port)) = HELD.lock().take() else {
        return;
    };
    let undo = async {
        if method == "NAT-PMP" {
            let p = port.to_be_bytes();
            let _ = natpmp(gw, &[0, 2, 0, 0, p[0], p[1], 0, 0, 0, 0, 0, 0], 130, 16).await;
        } else if let Ok(g) = upnp_router(gw).await {
            let _ = g
                .remove_port(igd_next::PortMappingProtocol::TCP, port)
                .await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(4), undo)
        .await
        .is_ok()
    {
        tracing::info!("port {port} closed on the router");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_home_router_and_a_public_outside_address() {
        assert!(private(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(private(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!private(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(public(IpAddr::V4(Ipv4Addr::new(84, 46, 159, 230))));
        assert!(
            !public(IpAddr::V4(Ipv4Addr::new(100, 64, 3, 4))),
            "an operator's shared address"
        );
        assert!(!public(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2))));
    }

    /// On a real network (run by hand with --ignored): finds the router and asks it for its
    /// outside address by NAT-PMP and UPnP, maps nothing.
    #[tokio::test]
    #[ignore]
    async fn finds_this_networks_router() {
        let gw = gateway().await;
        eprintln!(
            "toward the internet: {:?}, router: {gw:?}",
            outward_ip().await
        );
        if let Some(g) = gw {
            let a = natpmp(g, &[0, 0], 128, 12).await;
            eprintln!(
                "NAT-PMP: {}",
                if a.is_some() { "answers" } else { "no answer" }
            );
        }
        use igd_next::{SearchOptions, aio::tokio::search_gateway};
        let mut opts = SearchOptions::default();
        opts.timeout = Some(Duration::from_secs(3));
        if let Some(g) = gw
            && let Some(me) = local_ip(g).await
        {
            opts.bind_addr = SocketAddr::V4(SocketAddrV4::new(me, 0));
        }
        match search_gateway(opts).await {
            Ok(g) => eprintln!(
                "UPnP: router at {}, outside address public: {:?}",
                g.addr.ip(),
                g.get_external_ip().await.map(public)
            ),
            Err(e) => eprintln!("UPnP: {e}"),
        }
    }

    #[test]
    fn a_mapping_is_renewed_well_before_it_ends() {
        assert_eq!(renew_after(LEASE), Duration::from_secs(10 * 60));
        assert_eq!(renew_after(600), Duration::from_secs(300));
        assert_eq!(renew_after(30), RENEW_MIN, "a router granting very little");
        assert_eq!(renew_after(86_400), RENEW_MAX);
    }

    #[tokio::test]
    async fn a_router_that_does_not_answer_is_left_alone() {
        // TEST-NET-1: nothing answers there; the attempt ends quickly with a reason.
        let t = std::time::Instant::now();
        let r = map_natpmp(Ipv4Addr::new(192, 0, 2, 1), 30333, 60).await;
        assert!(r.is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
