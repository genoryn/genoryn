//! Every connection of the wallet to another computer (the nodes it reads, the offer board,
//! the Bitcoin server, the BTC price and the update check) goes through a small SOCKS5
//! gate inside the wallet, which decides for each one, from the privacy mode chosen now:
//! straight out; through the owner's own proxy; or through Tor. In a private mode without a
//! working Tor it refuses: nothing goes around Tor. A change takes effect at once, and the
//! connections open at that moment are closed, so none carries on the old way.
//!
//! Every HTTP client takes its proxy from the environment when it is built; the gate's
//! address (127.0.0.1, a random port and a random password) is put there once at start,
//! before any thread or client exists. It is `socks5h`, and so is every upstream: names are
//! resolved by Tor (or the owner's proxy), so no DNS lookup leaves this computer outside it.
//! Connections to this computer (a node or Bitcoin Core here) never go through the gate.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

const VARS: [&str; 6] = [
    "ALL_PROXY",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "all_proxy",
    "https_proxy",
    "http_proxy",
];
const LOCAL: &str = "localhost,127.0.0.1,::1";
/// The privacy mode and what it replaced, next to the settings.
pub const PRIVACY_FILE: &str = "wallet-privacy.json";

/// The privacy modes of the Privacy Center.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    /// The wallet connects as configured: straight out, or through the owner's own proxy.
    #[default]
    Off,
    /// The wallet's connections through Tor; the own node keeps running, lets nobody in and
    /// asks the router for nothing (its peers still see this computer's address).
    PrivateNode,
    /// Tor for everything, and no own node.
    Private,
}

impl Privacy {
    pub fn name(self) -> &'static str {
        match self {
            Privacy::Off => "off",
            Privacy::PrivateNode => "private_node",
            Privacy::Private => "private",
        }
    }
    /// How much each mode keeps to itself: a change to a lower one gives something away.
    pub fn rank(self) -> u8 {
        self as u8
    }
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Privacy::PrivateNode,
            2 => Privacy::Private,
            _ => Privacy::Off,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(0);
/// The owner's own proxy (the `proxy` setting), used while no private mode is on.
static CUSTOM: Mutex<Option<String>> = Mutex::new(None);
static LISTENER: Mutex<Option<std::net::TcpListener>> = Mutex::new(None);
static SECRET: OnceLock<String> = OnceLock::new();
static GATE_OK: AtomicBool = AtomicBool::new(false);
static GEN: OnceLock<watch::Sender<u64>> = OnceLock::new();
static STATS: Stats = Stats::new();

/// Connections the gate has passed on (straight, through the owner's proxy, through Tor)
/// and refused, since the wallet started.
pub struct Stats {
    direct: AtomicU64,
    proxy: AtomicU64,
    tor: AtomicU64,
    refused: AtomicU64,
    /// Connections through Tor that failed, or brought nothing back.
    tor_failed: AtomicU64,
}

impl Stats {
    pub const fn new() -> Self {
        Stats {
            direct: AtomicU64::new(0),
            proxy: AtomicU64::new(0),
            tor: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            tor_failed: AtomicU64::new(0),
        }
    }
    pub fn json(&self) -> Value {
        json!({
            "direct": self.direct.load(Ordering::Relaxed),
            "proxy": self.proxy.load(Ordering::Relaxed),
            "tor": self.tor.load(Ordering::Relaxed),
            "refused": self.refused.load(Ordering::Relaxed),
            "tor_failed": self.tor_failed.load(Ordering::Relaxed),
        })
    }
}

/// Checks a proxy setting: empty (no proxy) or `socks5h://host:port`.
pub fn check(p: &str) -> Result<(), &'static str> {
    const USE: &str = "use socks5h://host:port (for example a Tor on another computer), or leave it empty and use a private mode of the Privacy Center";
    if p.is_empty() {
        return Ok(());
    }
    if p.len() > 200 || p.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(USE);
    }
    let Ok(u) = reqwest::Url::parse(p) else {
        return Err(USE);
    };
    let ok = u.scheme() == "socks5h"
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.port().is_some()
        && matches!(u.path(), "" | "/")
        && u.query().is_none()
        && u.fragment().is_none();
    if ok { Ok(()) } else { Err(USE) }
}

/// Puts the gate in place for this process, with the privacy mode and the proxy setting
/// saved in `dir`. Must run before any other thread starts: the environment is only changed
/// while nothing else can read it.
pub fn install(dir: &Path) {
    let read = |f: &str| {
        std::fs::read(dir.join(f))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    };
    let mode = saved_mode(std::fs::read(dir.join(PRIVACY_FILE)));
    MODE.store(mode as u8, Ordering::SeqCst);
    let custom = read("wallet-settings.json")
        .and_then(|v| v.get("proxy")?.as_str().map(|p| p.trim().to_string()))
        .filter(|p| !p.is_empty());
    *CUSTOM.lock() = custom.clone();
    let secret = hex::encode(rand::random::<[u8; 16]>());
    let url = match std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|l| {
        let port = l.local_addr()?.port();
        *LISTENER.lock() = Some(l);
        Ok(port)
    }) {
        Ok(port) => {
            GATE_OK.store(true, Ordering::SeqCst);
            format!("socks5h://gk:{secret}@127.0.0.1:{port}")
        }
        Err(_) => match without_gate(mode, custom.as_deref()) {
            Some(url) => url,
            None => return,
        },
    };
    let _ = SECRET.set(secret);
    for v in VARS {
        // SAFETY: called from `main` before the server, window or any other thread exists.
        unsafe { std::env::set_var(v, &url) };
    }
    for v in ["NO_PROXY", "no_proxy"] {
        unsafe { std::env::set_var(v, LOCAL) };
    }
}

/// Where the clients are sent when the gate cannot be opened: in a private mode nowhere;
/// otherwise the owner's proxy as it is (one that cannot be read: nowhere), or straight out
/// (`None`: the environment is left as it is).
pub(crate) fn without_gate(mode: Privacy, custom: Option<&str>) -> Option<String> {
    match (mode, custom) {
        (Privacy::Off, None) => None,
        (Privacy::Off, Some(p)) if check(p).is_ok() => Some(p.to_string()),
        _ => Some(NOWHERE.to_string()),
    }
}

/// A proxy that no program can be: nothing can listen on port 0, so every connection
/// sent there fails at once.
pub(crate) const NOWHERE: &str = "socks5h://127.0.0.1:0";

/// The privacy mode in the privacy file. No file: off. A file that cannot be read, or read
/// to the end, or that names no mode: Fully private, rather than not private at all.
pub(crate) fn saved_mode(file: io::Result<Vec<u8>>) -> Privacy {
    match file {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Privacy::Off,
        Err(_) => Privacy::Private,
        Ok(b) => serde_json::from_slice::<Value>(&b)
            .ok()
            .and_then(|v| serde_json::from_value::<Privacy>(v.get("mode")?.clone()).ok())
            .unwrap_or(Privacy::Private),
    }
}

/// Opens the gate and wants Tor if a private mode is on.
///
/// The gate runs on a thread and runtime of its own: the server's handlers take the wallet's
/// blocking lock on their runtime's workers, and a round holding that lock waits for its HTTP
/// requests, which pass through this gate. Sharing workers could park all of them (#53).
pub fn start(dir: &Path) {
    crate::tor::want(dir, private());
    let Some(l) = LISTENER.lock().take() else {
        return;
    };
    // The clients already know the gate's port: if it cannot be served, it stays taken by
    // this process (connections to it wait and fail), so no other program can listen there.
    let Ok(held) = l.try_clone() else {
        GATE_OK.store(false, Ordering::SeqCst);
        std::mem::forget(l);
        return;
    };
    let auth = Arc::new(("gk".to_string(), SECRET.get().cloned().unwrap_or_default()));
    match spawn_gate(l, auth, Arc::new(route_now), round().subscribe(), &STATS) {
        Ok(()) => drop(held),
        Err(_) => {
            GATE_OK.store(false, Ordering::SeqCst);
            std::mem::forget(held);
        }
    }
}

/// Serves `l` on a thread with a runtime of its own (see [`start`]).
fn spawn_gate(
    l: std::net::TcpListener,
    auth: Arc<(String, String)>,
    route: Arc<RouteFn>,
    round: watch::Receiver<u64>,
    stats: &'static Stats,
) -> io::Result<()> {
    l.set_nonblocking(true)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_name("gk-gate")
        .enable_all()
        .build()?;
    // Registered with the gate's own runtime; the caller may be on the server's runtime.
    let from_std = {
        let _in_gate = rt.enter();
        TcpListener::from_std(l)
    };
    let l = match from_std {
        Ok(l) => l,
        Err(e) => {
            // A runtime may not be dropped on another runtime's worker.
            rt.shutdown_background();
            return Err(e);
        }
    };
    std::thread::Builder::new()
        .name("gk-gate".into())
        .spawn(move || rt.block_on(serve(l, auth, route, round, stats)))?;
    Ok(())
}

pub fn mode() -> Privacy {
    Privacy::from_u8(MODE.load(Ordering::SeqCst))
}

/// A private mode is on: the wallet's connections go through Tor or nowhere.
pub fn private() -> bool {
    mode() != Privacy::Off
}

/// Takes `p` from now on; the connections open now are closed.
pub fn set_mode(p: Privacy) {
    MODE.store(p as u8, Ordering::SeqCst);
    reroute();
}

/// The owner's proxy setting changed: used from now on.
pub fn set_custom(p: &str) {
    let p = p.trim();
    *CUSTOM.lock() = (!p.is_empty()).then(|| p.to_string());
    reroute();
}

/// Whether this process sends its connections through a proxy now (Tor, or the owner's).
pub fn active() -> bool {
    private() || CUSTOM.lock().is_some()
}

/// Whether the gate runs (it always should; without it nothing changes until a restart).
pub fn gate_ok() -> bool {
    GATE_OK.load(Ordering::SeqCst)
}

pub fn stats() -> Value {
    STATS.json()
}

fn round() -> &'static watch::Sender<u64> {
    GEN.get_or_init(|| watch::channel(0).0)
}

/// Allows read-only observers to discard work from a previous connection route.
pub(super) fn generation() -> u64 {
    *round().borrow()
}

/// The way out changed: connections open now are closed, the next ones take the new way.
pub fn reroute() {
    #[cfg(target_os = "macos")]
    crate::handoff::clear();
    round().send_modify(|g| *g = g.wrapping_add(1));
}

/// The node and the miner keep their own connections, and the browser the owner's: none is
/// given the gate.
pub fn strip(cmd: &mut std::process::Command) {
    for v in VARS.iter().chain(&["NO_PROXY", "no_proxy"]) {
        cmd.env_remove(v);
    }
}

/// Where the gate sends a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    /// Through a SOCKS5 server: the owner's proxy (with its user name and password, if any),
    /// or Tor (`tor`: each destination gets circuits of its own).
    Socks {
        addr: String,
        auth: Option<(String, String)>,
        tor: bool,
    },
    Refuse,
}

/// The way for a connection: in a private mode Tor once it is ready, or none; otherwise the
/// owner's proxy when one is set (none that cannot be read: refused), or straight out.
pub fn route_for(mode: Privacy, custom: Option<&str>, tor: Option<u16>) -> Route {
    match (mode, tor) {
        (Privacy::Off, _) => match custom {
            None => Route::Direct,
            Some(p) => upstream(p).map_or(Route::Refuse, |(addr, auth)| Route::Socks {
                addr,
                auth,
                tor: false,
            }),
        },
        (_, Some(port)) => Route::Socks {
            addr: format!("127.0.0.1:{port}"),
            auth: None,
            tor: true,
        },
        (_, None) => Route::Refuse,
    }
}

fn route_now() -> Route {
    route_for(mode(), CUSTOM.lock().as_deref(), crate::tor::socks())
}

/// Host:port and credentials of a `socks5h://` proxy setting.
fn upstream(p: &str) -> Option<(String, Option<(String, String)>)> {
    check(p).ok()?;
    let u = reqwest::Url::parse(p).ok()?;
    let addr = format!("{}:{}", u.host_str()?, u.port()?);
    let auth = (!u.username().is_empty())
        .then(|| (unescape(u.username()), unescape(u.password().unwrap_or(""))));
    Some((addr, auth))
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).copied().and_then(hex),
                b.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A destination as the client named it: Tor (or the owner's proxy) resolves names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Name(String),
    Ip(IpAddr),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Name(n) => f.write_str(n),
            Target::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

/// A SOCKS5 reply code, carried in an `io::Error`.
#[derive(Debug)]
struct Rep(u8);
impl std::fmt::Display for Rep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SOCKS5 reply {}", self.0)
    }
}
impl std::error::Error for Rep {}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// The reply code that tells the client why its connection was not made.
fn code(e: &io::Error) -> u8 {
    if let Some(r) = e.get_ref().and_then(|r| r.downcast_ref::<Rep>()) {
        return r.0;
    }
    match e.kind() {
        io::ErrorKind::ConnectionRefused => 5,
        io::ErrorKind::TimedOut | io::ErrorKind::NotFound => 4,
        _ => 1,
    }
}

type RouteFn = dyn Fn() -> Route + Send + Sync;

pub(crate) async fn serve(
    l: TcpListener,
    auth: Arc<(String, String)>,
    route: Arc<RouteFn>,
    round: watch::Receiver<u64>,
    stats: &'static Stats,
) {
    loop {
        let Ok((c, peer)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let (auth, route, mut round) = (auth.clone(), route.clone(), round.clone());
        tokio::spawn(async move {
            round.borrow_and_update();
            let _ = handle(c, &auth, &*route, round, stats).await;
        });
    }
}

async fn handle(
    mut c: TcpStream,
    auth: &(String, String),
    route: &RouteFn,
    mut round: watch::Receiver<u64>,
    stats: &Stats,
) -> io::Result<()> {
    let Ok(Ok((target, port))) =
        tokio::time::timeout(Duration::from_secs(10), greet(&mut c, auth)).await
    else {
        return Ok(());
    };
    let mut circuit: Option<String> = None;
    let (up, counter) = match route() {
        Route::Refuse => {
            stats.refused.fetch_add(1, Ordering::Relaxed);
            return reply(&mut c, 2).await;
        }
        Route::Direct => (
            tokio::time::timeout(Duration::from_secs(30), direct(&target, port)).await,
            &stats.direct,
        ),
        Route::Socks { addr, auth, tor } => {
            // Tor: a user name per destination, so each server is reached over circuits of
            // its own and none can be linked to another by the exit they come from.
            let auth = if tor {
                circuit = Some(target.to_string().chars().take(200).collect::<String>());
                circuit.as_deref().map(|h| (isolation(h), "gk".to_string()))
            } else {
                auth
            };
            let wait = Duration::from_secs(if tor { 90 } else { 30 });
            let a = auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
            (
                tokio::time::timeout(wait, via(&addr, a, &target, port)).await,
                if tor { &stats.tor } else { &stats.proxy },
            )
        }
    };
    let failed = |stats: &Stats| {
        if let Some(h) = &circuit {
            stats.tor_failed.fetch_add(1, Ordering::Relaxed);
            new_circuit(h);
        }
    };
    let mut up = match up {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            failed(stats);
            return reply(&mut c, code(&e)).await;
        }
        Err(_) => {
            failed(stats);
            return reply(&mut c, 4).await;
        }
    };
    counter.fetch_add(1, Ordering::Relaxed);
    reply(&mut c, 0).await?;
    let (sent, got) = relay(&mut c, &mut up, &mut round).await;
    // The client asked and gave up before a single byte came back: that circuit does not
    // carry this server's answers, so the next connection to it takes another one.
    if sent > 0 && got == 0 {
        failed(stats);
    }
    Ok(())
}

/// Passes bytes both ways until either side hangs up (a client that hangs up is done:
/// nothing is kept open for it) or the way out changes. Bytes sent and received.
async fn relay(
    c: &mut TcpStream,
    up: &mut TcpStream,
    round: &mut watch::Receiver<u64>,
) -> (u64, u64) {
    let (mut cr, mut cw) = c.split();
    let (mut ur, mut uw) = up.split();
    let (mut a, mut b) = (vec![0u8; 16 << 10], vec![0u8; 16 << 10]);
    let (mut sent, mut got) = (0u64, 0u64);
    loop {
        tokio::select! {
            n = cr.read(&mut a) => match n {
                Ok(n) if n > 0 && uw.write_all(&a[..n]).await.is_ok() => sent += n as u64,
                _ => break,
            },
            n = ur.read(&mut b) => match n {
                Ok(n) if n > 0 && cw.write_all(&b[..n]).await.is_ok() => got += n as u64,
                _ => break,
            },
            _ = round.changed() => break,
        }
    }
    (sent, got)
}

/// Which Tor circuit each destination is on: a number that goes up when one failed.
static CIRCUITS: Mutex<Option<std::collections::HashMap<String, u32>>> = Mutex::new(None);

/// The SOCKS user name for `host`: Tor keeps destinations with different names on different
/// circuits, and a new name after a failure gets a new circuit.
pub(crate) fn isolation(host: &str) -> String {
    match CIRCUITS.lock().as_ref().and_then(|m| m.get(host)) {
        None | Some(0) => format!("gk-{host}"),
        Some(n) => format!("gk-{host}-{n}"),
    }
}

pub(crate) fn new_circuit(host: &str) {
    let mut m = CIRCUITS.lock();
    let m = m.get_or_insert_with(Default::default);
    if m.len() > 1000 && !m.contains_key(host) {
        m.clear();
    }
    let n = m.entry(host.to_string()).or_insert(0);
    *n = n.wrapping_add(1);
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The client's side of SOCKS5: user name and password (RFC 1929) required, CONNECT only.
async fn greet(c: &mut TcpStream, auth: &(String, String)) -> io::Result<(Target, u16)> {
    let mut h = [0u8; 2];
    c.read_exact(&mut h).await?;
    if h[0] != 5 {
        return Err(bad("not SOCKS5"));
    }
    let mut methods = vec![0u8; h[1] as usize];
    c.read_exact(&mut methods).await?;
    if !methods.contains(&2) {
        c.write_all(&[5, 0xff]).await?;
        return Err(bad("no password offered"));
    }
    c.write_all(&[5, 2]).await?;
    let mut v = [0u8; 2];
    c.read_exact(&mut v).await?;
    let mut user = vec![0u8; v[1] as usize];
    c.read_exact(&mut user).await?;
    let mut n = [0u8; 1];
    c.read_exact(&mut n).await?;
    let mut pass = vec![0u8; n[0] as usize];
    c.read_exact(&mut pass).await?;
    let ok = v[0] == 1 && same(&user, auth.0.as_bytes()) & same(&pass, auth.1.as_bytes());
    c.write_all(&[1, if ok { 0 } else { 1 }]).await?;
    if !ok {
        return Err(bad("wrong password"));
    }
    let mut r = [0u8; 4];
    c.read_exact(&mut r).await?;
    if r[0] != 5 {
        return Err(bad("not SOCKS5"));
    }
    if r[1] != 1 {
        reply(c, 7).await?;
        return Err(bad("CONNECT only"));
    }
    let target = match r[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a).await?;
            Target::Ip(IpAddr::from(a))
        }
        4 => {
            let mut a = [0u8; 16];
            c.read_exact(&mut a).await?;
            Target::Ip(IpAddr::from(a))
        }
        3 => {
            let mut l = [0u8; 1];
            c.read_exact(&mut l).await?;
            let mut name = vec![0u8; l[0] as usize];
            c.read_exact(&mut name).await?;
            let name = String::from_utf8(name).map_err(|_| bad("name"))?;
            if name.is_empty() || name.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
                reply(c, 8).await?;
                return Err(bad("name"));
            }
            Target::Name(name)
        }
        _ => {
            reply(c, 8).await?;
            return Err(bad("address type"));
        }
    };
    let mut p = [0u8; 2];
    c.read_exact(&mut p).await?;
    Ok((target, u16::from_be_bytes(p)))
}

async fn reply(c: &mut TcpStream, rep: u8) -> io::Result<()> {
    c.write_all(&[5, rep, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

async fn direct(t: &Target, port: u16) -> io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = match t {
        Target::Ip(ip) => vec![SocketAddr::new(*ip, port)],
        Target::Name(n) => tokio::net::lookup_host((n.as_str(), port)).await?.collect(),
    };
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for a in addrs {
        match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(a)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = e,
            Err(_) => last = io::ErrorKind::TimedOut.into(),
        }
    }
    Err(last)
}

/// The gate's side of SOCKS5 towards Tor or the owner's proxy: the name goes as it is.
pub(crate) async fn via(
    proxy: &str,
    auth: Option<(&str, &str)>,
    t: &Target,
    port: u16,
) -> io::Result<TcpStream> {
    let mut s = TcpStream::connect(proxy).await?;
    s.write_all(if auth.is_some() {
        &[5, 1, 2]
    } else {
        &[5, 1, 0]
    })
    .await?;
    let mut m = [0u8; 2];
    s.read_exact(&mut m).await?;
    match (m, auth) {
        ([5, 0], _) => {}
        ([5, 2], Some((u, p))) => {
            let (u, p) = (
                &u.as_bytes()[..u.len().min(255)],
                &p.as_bytes()[..p.len().min(255)],
            );
            let mut b = vec![1, u.len() as u8];
            b.extend_from_slice(u);
            b.push(p.len() as u8);
            b.extend_from_slice(p);
            s.write_all(&b).await?;
            let mut r = [0u8; 2];
            s.read_exact(&mut r).await?;
            if r[1] != 0 {
                return Err(io::Error::other(Rep(2)));
            }
        }
        _ => return Err(io::Error::other(Rep(1))),
    }
    let mut req = vec![5, 1, 0];
    match t {
        Target::Ip(IpAddr::V4(a)) => {
            req.push(1);
            req.extend_from_slice(&a.octets());
        }
        Target::Ip(IpAddr::V6(a)) => {
            req.push(4);
            req.extend_from_slice(&a.octets());
        }
        Target::Name(n) => {
            let n = &n.as_bytes()[..n.len().min(255)];
            req.push(3);
            req.push(n.len() as u8);
            req.extend_from_slice(n);
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await?;
    let mut r = [0u8; 4];
    s.read_exact(&mut r).await?;
    if r[1] != 0 {
        return Err(io::Error::other(Rep(r[1])));
    }
    let len = match r[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await?;
            l[0] as usize
        }
        _ => return Err(bad("reply address type")),
    };
    let mut rest = vec![0u8; len + 2];
    s.read_exact(&mut rest).await?;
    Ok(s)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn only_socks5h_with_host_and_port() {
        for ok in [
            "",
            "socks5h://127.0.0.1:9050",
            "socks5h://127.0.0.1:9150",
            "socks5h://tor.lan:9050",
            "socks5h://user:pass@127.0.0.1:9050",
            "socks5h://[::1]:9050",
        ] {
            assert!(check(ok).is_ok(), "{ok}");
        }
        for bad in [
            "socks5://127.0.0.1:9050",
            "http://127.0.0.1:8080",
            "https://proxy.example:443",
            "socks5h://127.0.0.1",
            "socks5h://:9050",
            "socks5h://127.0.0.1:9050/x",
            "socks5h://127.0.0.1:9050?a=1",
            "socks5h://127.0.0.1:9050 ",
            "127.0.0.1:9050",
            "tor",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
        assert!(check(&format!("socks5h://{}:9050", "a".repeat(200))).is_err());
    }

    #[test]
    fn a_private_mode_goes_through_tor_or_nowhere() {
        use Privacy::*;
        for m in [Private, PrivateNode] {
            assert_eq!(
                route_for(m, None, None),
                Route::Refuse,
                "{m:?}: Tor not ready"
            );
            assert_eq!(
                route_for(m, Some("socks5h://10.0.0.2:1080"), None),
                Route::Refuse,
                "{m:?}: the owner's proxy is no way around Tor"
            );
            assert_eq!(
                route_for(m, Some("socks5h://10.0.0.2:1080"), Some(41000)),
                Route::Socks {
                    addr: "127.0.0.1:41000".into(),
                    auth: None,
                    tor: true
                }
            );
        }
        assert_eq!(route_for(Off, None, Some(9050)), Route::Direct);
        assert_eq!(
            route_for(Off, Some("socks5h://us%40r:p%3Ass@tor.lan:9050"), None),
            Route::Socks {
                addr: "tor.lan:9050".into(),
                auth: Some(("us@r".into(), "p:ss".into())),
                tor: false
            }
        );
        assert_eq!(
            route_for(Off, Some("http://10.0.0.2:8080"), None),
            Route::Refuse,
            "a proxy setting that cannot be used is no reason to go straight"
        );
        assert!(Private.rank() > PrivateNode.rank() && PrivateNode.rank() > Off.rank());
    }

    #[test]
    fn only_a_missing_privacy_file_means_off() {
        use io::ErrorKind::*;
        assert_eq!(saved_mode(Err(NotFound.into())), Privacy::Off);
        for e in [PermissionDenied, InvalidData, Interrupted, Other] {
            assert_eq!(saved_mode(Err(e.into())), Privacy::Private, "{e:?}");
        }
        let file = |s: &str| saved_mode(Ok(s.as_bytes().to_vec()));
        assert_eq!(file(r#"{"mode":"off"}"#), Privacy::Off);
        assert_eq!(file(r#"{"mode":"private_node"}"#), Privacy::PrivateNode);
        for bad in ["", "{", "{}", r#"{"mode":"tor"}"#, r#"{"mode":1}"#] {
            assert_eq!(file(bad), Privacy::Private, "{bad:?}");
        }
    }

    #[test]
    fn without_a_gate_privacy_goes_nowhere() {
        use Privacy::*;
        assert_eq!(without_gate(Off, None), None, "straight out, as before");
        assert_eq!(
            without_gate(Off, Some("socks5h://tor.lan:9050")).as_deref(),
            Some("socks5h://tor.lan:9050")
        );
        assert_eq!(
            without_gate(Off, Some("http://x:1")).as_deref(),
            Some(NOWHERE)
        );
        for m in [Private, PrivateNode] {
            assert_eq!(without_gate(m, None).as_deref(), Some(NOWHERE));
            assert_eq!(
                without_gate(m, Some("socks5h://tor.lan:9050")).as_deref(),
                Some(NOWHERE)
            );
        }
        // Nothing can listen there, and nothing gets through.
        assert!(
            std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port()
                != 0
        );
        let web = http_server("never");
        let t = std::time::Instant::now();
        assert!(
            client(NOWHERE)
                .get(format!("http://127.0.0.1:{web}/"))
                .send()
                .is_err()
        );
        assert!(client(NOWHERE).get("http://node.example/").send().is_err());
        assert!(t.elapsed() < Duration::from_secs(8), "fails at once");
    }

    /// An HTTP server on this computer that answers every request with `body`.
    pub(crate) fn http_server(body: &'static str) -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    /// A SOCKS5 server standing in for Tor: records the user name and the destination it
    /// was asked for, and connects every request to 127.0.0.1:`to`.
    pub(crate) fn fake_tor(to: u16, seen: Arc<Mutex<Vec<(String, String)>>>) -> u16 {
        fake_tor_with(to, seen, None)
    }

    /// [`fake_tor`] whose circuit for the user name `stall` accepts the connection and then
    /// brings nothing back, as a bad Tor circuit does.
    fn fake_tor_with(
        to: u16,
        seen: Arc<Mutex<Vec<(String, String)>>>,
        stall: Option<&'static str>,
    ) -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let seen = seen.clone();
                std::thread::spawn(move || {
                    let mut b = [0u8; 2];
                    c.read_exact(&mut b).unwrap();
                    let mut m = vec![0u8; b[1] as usize];
                    c.read_exact(&mut m).unwrap();
                    c.write_all(&[5, 2]).unwrap();
                    let mut v = [0u8; 2];
                    c.read_exact(&mut v).unwrap();
                    let mut u = vec![0u8; v[1] as usize];
                    c.read_exact(&mut u).unwrap();
                    let mut n = [0u8; 1];
                    c.read_exact(&mut n).unwrap();
                    let mut p = vec![0u8; n[0] as usize];
                    c.read_exact(&mut p).unwrap();
                    c.write_all(&[1, 0]).unwrap();
                    let mut r = [0u8; 4];
                    c.read_exact(&mut r).unwrap();
                    assert_eq!(r[3], 3, "Tor is given the name, not an address");
                    let mut l = [0u8; 1];
                    c.read_exact(&mut l).unwrap();
                    let mut name = vec![0u8; l[0] as usize + 2];
                    c.read_exact(&mut name).unwrap();
                    name.truncate(l[0] as usize);
                    let user = String::from_utf8(u).unwrap();
                    seen.lock()
                        .push((user.clone(), String::from_utf8(name).unwrap()));
                    c.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
                    if stall == Some(user.as_str()) {
                        let mut sink = [0u8; 4096];
                        while c.read(&mut sink).is_ok_and(|n| n > 0) {}
                        return;
                    }
                    let mut up = std::net::TcpStream::connect(("127.0.0.1", to)).unwrap();
                    let mut c2 = c.try_clone().unwrap();
                    let mut up2 = up.try_clone().unwrap();
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut up2, &mut c2);
                    });
                    let _ = std::io::copy(&mut c, &mut up);
                });
            }
        });
        port
    }

    struct Gate {
        _rt: tokio::runtime::Runtime,
        url: String,
        stats: &'static Stats,
        round: watch::Sender<u64>,
    }

    fn gate(route: impl Fn() -> Route + Send + Sync + 'static) -> Gate {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let stats: &'static Stats = Box::leak(Box::new(Stats::new()));
        let (round, rx) = watch::channel(0);
        let l = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = l.local_addr().unwrap().port();
        let auth = Arc::new(("gk".to_string(), "s3cret".to_string()));
        rt.spawn(serve(l, auth, Arc::new(route), rx, stats));
        Gate {
            _rt: rt,
            url: format!("socks5h://gk:s3cret@127.0.0.1:{port}"),
            stats,
            round,
        }
    }

    fn client(proxy: &str) -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .proxy(reqwest::Proxy::all(proxy).unwrap())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
    }

    #[test]
    fn the_gate_keeps_serving_while_the_servers_workers_are_blocked() {
        // #53: the server's handlers park its workers on the wallet lock while a round holding
        // that lock waits for a request through the gate.
        let web = http_server("through");
        let server = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let stats: &'static Stats = Box::leak(Box::new(Stats::new()));
        let (_round, rx) = watch::channel(0);
        let auth = Arc::new(("gk".to_string(), "s3cret".to_string()));
        server
            .block_on(async {
                spawn_gate(
                    l,
                    auth,
                    Arc::new(|| route_for(Privacy::Off, None, None)),
                    rx,
                    stats,
                )
            })
            .unwrap();
        let (parked_tx, parked_rx) = std::sync::mpsc::channel();
        server.spawn(async move {
            parked_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(8));
        });
        parked_rx.recv().unwrap();
        let started = std::time::Instant::now();
        let r = client(&format!("socks5h://gk:s3cret@127.0.0.1:{port}"))
            .get(format!("http://127.0.0.1:{web}/"))
            .send()
            .unwrap();
        assert_eq!(r.text().unwrap(), "through");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        server.shutdown_background();
    }

    #[test]
    fn without_tor_a_private_mode_refuses_every_connection() {
        let web = http_server("ok");
        let g = gate(|| route_for(Privacy::Private, None, None));
        for url in [
            format!("http://127.0.0.1:{web}/"),
            "http://node.example/v1/info".to_string(),
            "https://genoryn.io/v1/info".to_string(),
        ] {
            assert!(client(&g.url).get(&url).send().is_err(), "{url}");
        }
        let s = g.stats.json();
        assert_eq!(s["refused"], 3);
        assert_eq!(s["direct"], 0);
        assert_eq!(s["tor"], 0);
    }

    #[test]
    fn off_goes_straight_and_a_wrong_password_gets_nothing() {
        let web = http_server("straight");
        let g = gate(|| route_for(Privacy::Off, None, None));
        let r = client(&g.url)
            .get(format!("http://127.0.0.1:{web}/"))
            .send()
            .unwrap();
        assert_eq!(r.text().unwrap(), "straight");
        assert_eq!(g.stats.json()["direct"], 1);
        let wrong = g.url.replace("s3cret", "guess");
        assert!(
            client(&wrong)
                .get(format!("http://127.0.0.1:{web}/"))
                .send()
                .is_err()
        );
        assert_eq!(g.stats.json()["direct"], 1);
    }

    #[test]
    fn tor_gets_the_name_and_a_circuit_per_destination() {
        let web = http_server("via tor");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let tor = fake_tor(web, seen.clone());
        let g = gate(move || route_for(Privacy::Private, None, Some(tor)));
        for host in ["node.example", "board.example"] {
            let r = client(&g.url)
                .get(format!("http://{host}/v1/info"))
                .send()
                .unwrap();
            assert_eq!(r.text().unwrap(), "via tor");
        }
        assert_eq!(
            *seen.lock(),
            vec![
                ("gk-node.example".to_string(), "node.example".to_string()),
                ("gk-board.example".to_string(), "board.example".to_string())
            ]
        );
        assert_eq!(g.stats.json()["tor"], 2);
    }

    /// A Tor circuit that takes the request and brings nothing back (the client times out):
    /// the next connection to that server goes over another circuit, and gets through.
    #[test]
    fn a_circuit_that_brings_nothing_back_is_left_for_another() {
        let web = http_server("answer");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let tor = fake_tor_with(web, seen.clone(), Some("gk-stall.example"));
        let g = gate(move || route_for(Privacy::Private, None, Some(tor)));
        let quick = reqwest::blocking::Client::builder()
            .proxy(reqwest::Proxy::all(&g.url).unwrap())
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        assert!(
            quick
                .get("http://stall.example/v1/header/0")
                .send()
                .is_err()
        );
        let t = std::time::Instant::now();
        while g.stats.json()["tor_failed"] == 0 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(g.stats.json()["tor_failed"], 1);
        let r = quick
            .get("http://stall.example/v1/header/0")
            .send()
            .unwrap();
        assert_eq!(r.text().unwrap(), "answer");
        let users: Vec<String> = seen.lock().iter().map(|(u, _)| u.clone()).collect();
        assert_eq!(users, ["gk-stall.example", "gk-stall.example-1"]);
        assert_eq!(isolation("stall.example"), "gk-stall.example-1");
        assert_eq!(isolation("never.example"), "gk-never.example");
    }

    #[test]
    fn a_change_of_way_closes_open_connections() {
        // An echo server the connection stays open to.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let echo = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut c2 = c.try_clone().unwrap();
                    let mut c = c;
                    let _ = std::io::copy(&mut c, &mut c2);
                });
            }
        });
        let g = gate(|| Route::Direct);
        let port: u16 = g.url.rsplit(':').next().unwrap().parse().unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(&[5, 1, 2]).unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).unwrap();
        s.write_all(b"\x01\x02gk\x06s3cret").unwrap();
        s.read_exact(&mut b).unwrap();
        assert_eq!(b, [1, 0]);
        let mut req = vec![5, 1, 0, 1, 127, 0, 0, 1];
        req.extend_from_slice(&echo.to_be_bytes());
        s.write_all(&req).unwrap();
        let mut rep = [0u8; 10];
        s.read_exact(&mut rep).unwrap();
        assert_eq!(rep[1], 0);
        s.write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        s.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        g.round.send_modify(|v| *v += 1);
        let mut rest = [0u8; 1];
        assert_eq!(s.read(&mut rest).unwrap_or(0), 0, "closed by the gate");
    }
}
