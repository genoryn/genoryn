//! Peer-to-peer networking: encrypted sessions, connection limits, address book.
//! Protocol logic (sync, relay) lives in the node, which consumes [`Event`]s.

#![forbid(unsafe_code)]

pub mod message;
mod recovery;
pub mod session;

pub use message::{Hello, Message};

use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};

/// A peer whose unsent data exceeds this is not reading: it is disconnected.
pub const MAX_QUEUED_BYTES: usize = 128 * 1024 * 1024;
/// Serving bulk data (blocks, transactions) pauses while a peer has this much unsent.
pub const SOFT_QUEUED_BYTES: usize = 32 * 1024 * 1024;
/// Inbound connections still in the handshake, in total.
const MAX_PENDING_HANDSHAKES: usize = 64;
/// ...and from one public address: a home's nodes connect one after another, while a few
/// addresses cannot hold every handshake slot.
const MAX_PENDING_PER_IP: usize = 2;

pub type PeerId = u64;

#[derive(Clone, Debug)]
pub struct Config {
    pub magic: [u8; 4],
    pub listen: Option<SocketAddr>,
    pub seeds: Vec<String>,
    pub max_outbound: usize,
    pub max_inbound: usize,
    pub max_per_ip: usize,
}

#[derive(Clone, Debug)]
pub struct PeerInfo {
    pub id: PeerId,
    pub addr: SocketAddr,
    pub inbound: bool,
    pub hello: Option<Hello>,
    pub since: u64,
}

#[derive(Debug)]
pub enum Event {
    Connected(PeerId),
    Message(PeerId, Message),
    Disconnected(PeerId),
}

struct Peer {
    info: PeerInfo,
    tx: mpsc::Sender<Vec<u8>>,
    dial: Option<String>,
    /// Bytes handed to the writer task and not yet written to the socket.
    queued: Arc<AtomicUsize>,
    connected: Instant,
    /// When it last delivered a new block, or a new transaction (see [`Net::note_block`]).
    useful_block: Option<Instant>,
    useful_tx: Option<Instant>,
}

impl Peer {
    /// Queues a frame; false when the peer is too far behind and must be dropped.
    fn enqueue(&self, bytes: Vec<u8>) -> bool {
        let n = bytes.len();
        if self.queued.load(Ordering::Relaxed) + n > MAX_QUEUED_BYTES {
            return false;
        }
        self.queued.fetch_add(n, Ordering::Relaxed);
        if self.tx.try_send(bytes).is_err() {
            // Silently dropping a frame (a block reply, say) would stall the peer's sync.
            self.queued.fetch_sub(n, Ordering::Relaxed);
            return false;
        }
        true
    }
}

/// Limits and bans apply per IPv4 address and per IPv6 /64 (one customer's prefix). An
/// IPv4 address seen through a dual-stack socket counts as itself.
fn ip_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

/// A peer in either direction must complete its introduction or free the slot.
const HELLO_DEADLINE: Duration = Duration::from_secs(30);
const MAX_ADDR_BOOK: usize = 5000;
/// Addresses kept from one network group (IPv4 /16, IPv6 /32), so one provider's range
/// cannot fill the book and surround a node with its own peers.
const MAX_PER_GROUP: usize = 16;

#[cfg(test)]
thread_local! {
    /// Tests: this computer's addresses count as public ones for the one-per-address rules.
    static LOCAL_AS_PUBLIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The rules for public addresses (one connection out to each, few pending handshakes)
/// apply to `ip`.
fn one_per_ip(ip: IpAddr) -> bool {
    #[cfg(test)]
    if LOCAL_AS_PUBLIC.with(|c| c.get()) {
        return true;
    }
    routable(ip)
}

/// Whether `ip` is a public internet address. Peers may only point a node at those: never
/// at this computer, its local network or special ranges, where a node's connection
/// attempts could probe or flood other machines.
pub fn routable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_unspecified()
                || a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_multicast()
                || a.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return routable(IpAddr::V4(v4));
            }
            let s = a.segments();
            !(a.is_unspecified()
                || a.is_loopback()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8))
        }
    }
}

fn group(ip: IpAddr) -> (u8, u32) {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let o = a.octets();
            (4, u32::from(o[0]) << 8 | u32::from(o[1]))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            (6, u32::from(s[0]) << 16 | u32::from(s[1]))
        }
    }
}

/// Inbound peers kept from one network group (IPv4 /16, IPv6 /32) at most: a few
/// providers' ranges cannot take every inbound slot.
fn max_inbound_per_group(max_inbound: usize) -> usize {
    (max_inbound / 8).max(4)
}

/// An inbound peer as eviction sees it.
struct Candidate {
    id: PeerId,
    group: (u8, u32),
    connected: Instant,
    block: Option<Instant>,
    tx: Option<Instant>,
}

/// Which inbound peer makes room for a new one, as Bitcoin Core chooses: the peers that
/// most recently delivered new blocks (8) or transactions (4), and one peer from each of
/// 4 network groups picked by a secret of this node, are kept. Of the others, the newest
/// peer of the network group with the most peers goes. None when every one is kept.
fn pick_eviction(mut c: Vec<Candidate>, salt: u64) -> Option<PeerId> {
    use std::hash::{Hash, Hasher};
    fn keep_recent(c: &mut Vec<Candidate>, n: usize, at: impl Fn(&Candidate) -> Option<Instant>) {
        let mut v: Vec<(Instant, PeerId)> =
            c.iter().filter_map(|x| at(x).map(|t| (t, x.id))).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        let kept: HashSet<PeerId> = v.into_iter().take(n).map(|x| x.1).collect();
        c.retain(|x| !kept.contains(&x.id));
    }
    keep_recent(&mut c, 8, |x| x.block);
    keep_recent(&mut c, 4, |x| x.tx);
    let keyed = |g: &(u8, u32)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (salt, g).hash(&mut h);
        h.finish()
    };
    let mut groups: Vec<(u8, u32)> = c.iter().map(|x| x.group).collect();
    groups.sort_by_key(keyed);
    groups.dedup();
    for g in groups.into_iter().take(4) {
        if let Some(oldest) = c
            .iter()
            .filter(|x| x.group == g)
            .min_by_key(|x| x.connected)
            .map(|x| x.id)
        {
            c.retain(|x| x.id != oldest);
        }
    }
    let mut by_group: HashMap<(u8, u32), Vec<&Candidate>> = HashMap::new();
    for x in &c {
        by_group.entry(x.group).or_default().push(x);
    }
    let (_, members) = by_group
        .into_iter()
        .max_by_key(|(_, v)| (v.len(), v.iter().map(|x| x.connected).max()))?;
    members
        .into_iter()
        .max_by_key(|x| x.connected)
        .map(|x| x.id)
}

struct Inner {
    cfg: Config,
    /// This node's secret for choosing which network groups eviction keeps.
    salt: u64,
    peers: Mutex<HashMap<PeerId, Peer>>,
    next: AtomicU64,
    events: mpsc::Sender<Event>,
    addrs: Mutex<HashSet<String>>,
    recovery: Mutex<recovery::Recent>,
    banned: Mutex<HashMap<IpAddr, Instant>>,
    handshakes: Arc<Semaphore>,
    /// Inbound handshakes in progress per IP.
    pending: Mutex<HashMap<IpAddr, usize>>,
    /// Outbound targets being dialed right now.
    dialing: Mutex<HashSet<String>>,
    /// One turn per public address (see [`ip_key`]) for dialing out: a node keeps one
    /// connection out to each address, and a second target on an address waits for the
    /// first attempt to end.
    dial_turns: Mutex<HashMap<IpAddr, Arc<tokio::sync::Mutex<()>>>>,
    /// The listening socket is bound.
    bound: std::sync::atomic::AtomicBool,
    /// When a node of each address (see [`ip_key`]) last introduced itself on this network:
    /// how many nodes there are, as far as this one has met them. Only the number is told.
    seen: Mutex<Seen>,
    started: Instant,
}

/// The most addresses remembered for the count of nodes.
const MAX_SEEN: usize = 200_000;
/// The most of them from one network group (IPv4 /16, IPv6 /32): one provider's range,
/// handed out prefix by prefix, cannot fill the count with nodes that are one computer.
const MAX_SEEN_PER_GROUP: u32 = 8_192;
/// How long an address counts.
pub const SEEN_FOR: Duration = Duration::from_secs(24 * 3600);
/// The addresses that no longer count are dropped this often at most (a walk through all
/// of them), however many nodes introduce themselves meanwhile.
const SEEN_PRUNE_EVERY: Duration = Duration::from_secs(60);

/// The addresses met (see `Inner::seen`), how many of them each network group has, and
/// when those that no longer count were last dropped.
#[derive(Default)]
struct Seen {
    at: HashMap<IpAddr, Instant>,
    groups: HashMap<(u8, u32), u32>,
    pruned: Option<Instant>,
}

impl Seen {
    fn note(&mut self, ip: IpAddr, now: Instant) {
        let key = ip_key(ip);
        if let Some(t) = self.at.get_mut(&key) {
            *t = now;
            return;
        }
        let g = group(key);
        let full = |s: &Self| {
            s.at.len() >= MAX_SEEN || s.groups.get(&g).copied().unwrap_or(0) >= MAX_SEEN_PER_GROUP
        };
        if full(self) {
            if self
                .pruned
                .is_some_and(|p| now.duration_since(p) < SEEN_PRUNE_EVERY)
            {
                return;
            }
            self.pruned = Some(now);
            self.at.retain(|_, t| now.duration_since(*t) < SEEN_FOR);
            self.groups.clear();
            for k in self.at.keys() {
                *self.groups.entry(group(*k)).or_insert(0) += 1;
            }
            if full(self) {
                return;
            }
        }
        self.at.insert(key, now);
        *self.groups.entry(g).or_insert(0) += 1;
    }
}

/// What dialing a target came to.
enum Dialed {
    Session(
        SocketAddr,
        session::SendHalf,
        session::RecvHalf,
        Option<tokio::sync::OwnedMutexGuard<()>>,
    ),
    /// This node already has a connection out to that address: the target is kept.
    Skipped,
    Failed,
}

#[derive(Clone)]
pub struct Net {
    inner: Arc<Inner>,
}

const BAN_TIME: Duration = Duration::from_secs(24 * 3600);

impl Net {
    pub fn start(cfg: Config) -> (Net, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel(4096);
        let addrs = cfg.seeds.iter().cloned().collect();
        let recovery = Mutex::new(recovery::Recent::new(&cfg.seeds));
        let net = Net {
            inner: Arc::new(Inner {
                cfg,
                salt: rand::random(),
                peers: Mutex::new(HashMap::new()),
                next: AtomicU64::new(1),
                events: tx,
                addrs: Mutex::new(addrs),
                recovery,
                banned: Mutex::new(HashMap::new()),
                handshakes: Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES)),
                pending: Mutex::new(HashMap::new()),
                dialing: Mutex::new(HashSet::new()),
                dial_turns: Mutex::new(HashMap::new()),
                bound: std::sync::atomic::AtomicBool::new(false),
                seen: Mutex::new(Seen::default()),
                started: Instant::now(),
            }),
        };
        if let Some(l) = net.inner.cfg.listen {
            let n = net.clone();
            tokio::spawn(async move {
                if let Err(e) = n.listen(l).await {
                    tracing::error!("p2p listener stopped: {e}");
                }
            });
        }
        let n = net.clone();
        tokio::spawn(async move { n.dial_loop().await });
        (net, rx)
    }

    async fn listen(&self, addr: SocketAddr) -> anyhow::Result<()> {
        let l = TcpListener::bind(addr).await?;
        self.inner.bound.store(true, Ordering::Relaxed);
        tracing::info!("p2p listening on {addr}");
        loop {
            let (s, peer) = match l.accept().await {
                Ok(x) => x,
                Err(e) => {
                    // Transient (e.g. out of file descriptors): keep listening.
                    tracing::warn!("p2p accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
            };
            if self.is_banned(&peer.ip()) {
                continue;
            }
            let key = ip_key(peer.ip());
            let g = group(peer.ip());
            let max_inbound = self.inner.cfg.max_inbound;
            {
                let p = self.inner.peers.lock();
                // Connections still in their handshake count for their address too.
                let pending = self.inner.pending.lock().get(&key).copied().unwrap_or(0);
                let same_ip = p
                    .values()
                    .filter(|x| ip_key(x.info.addr.ip()) == key)
                    .count()
                    + pending;
                let same_group = p
                    .values()
                    .filter(|x| x.info.inbound && group(x.info.addr.ip()) == g)
                    .count();
                if max_inbound == 0
                    || same_ip >= self.inner.cfg.max_per_ip
                    || same_group >= max_inbound_per_group(max_inbound)
                {
                    continue;
                }
            }
            let Ok(permit) = self.inner.handshakes.clone().try_acquire_owned() else {
                continue;
            };
            {
                let cap = if one_per_ip(peer.ip()) {
                    MAX_PENDING_PER_IP.min(self.inner.cfg.max_per_ip)
                } else {
                    self.inner.cfg.max_per_ip
                };
                let mut p = self.inner.pending.lock();
                let c = p.entry(key).or_insert(0);
                if *c >= cap {
                    continue;
                }
                *c += 1;
            }
            let n = self.clone();
            tokio::spawn(async move {
                let magic = n.inner.cfg.magic;
                let hs =
                    tokio::time::timeout(Duration::from_secs(10), session::respond(s, magic)).await;
                {
                    let mut p = n.inner.pending.lock();
                    if let Some(c) = p.get_mut(&key) {
                        *c -= 1;
                        if *c == 0 {
                            p.remove(&key);
                        }
                    }
                }
                drop(permit);
                match hs {
                    Ok(Ok((send, recv))) => {
                        if n.make_room() {
                            n.run_peer(peer, true, None, send, recv, None).await
                        }
                    }
                    _ => tracing::debug!("inbound handshake with {peer} failed"),
                }
            });
        }
    }

    /// When the inbound slots are full, an idle peer makes room for one that has just
    /// completed its handshake, so whoever holds the slots cannot keep new nodes out
    /// (useful and diverse peers stay). Only after the handshake: a bare connection
    /// costs nothing and must not push anyone out. False: no room.
    fn make_room(&self) -> bool {
        let mut p = self.inner.peers.lock();
        let inbound = p.values().filter(|x| x.info.inbound).count();
        if inbound < self.inner.cfg.max_inbound {
            return true;
        }
        let c = p
            .values()
            .filter(|x| x.info.inbound)
            .map(|x| Candidate {
                id: x.info.id,
                group: group(x.info.addr.ip()),
                connected: x.connected,
                block: x.useful_block,
                tx: x.useful_tx,
            })
            .collect();
        match pick_eviction(c, self.inner.salt) {
            Some(id) => {
                if let Some(x) = p.remove(&id) {
                    tracing::debug!("evicted inbound peer {} for a new one", x.info.addr);
                }
                true
            }
            None => false,
        }
    }

    /// How many nodes' addresses this node knows (its address book).
    pub fn known(&self) -> usize {
        self.inner.addrs.lock().len()
    }

    /// Whether other nodes can connect to this one: it listens, and its port is bound.
    pub fn listening(&self) -> bool {
        self.inner.cfg.listen.is_some() && self.inner.bound.load(Ordering::Relaxed)
    }

    /// Whether `peer` is still connected (messages it queued before it was dropped or
    /// banned are not worth handling).
    pub fn connected(&self, peer: PeerId) -> bool {
        self.inner.peers.lock().contains_key(&peer)
    }

    async fn dial_loop(&self) {
        let mut turn = 0;
        loop {
            let (outbound, connected): (usize, HashSet<String>) = {
                let p = self.inner.peers.lock();
                (
                    p.values().filter(|x| !x.info.inbound).count(),
                    p.values().filter_map(|x| x.dial.clone()).collect(),
                )
            };
            let dialing = self.inner.dialing.lock().len();
            let free = self
                .inner
                .cfg
                .max_outbound
                .saturating_sub(outbound + dialing);
            if free > 0 {
                use rand::seq::SliceRandom;
                let busy =
                    |a: &String| connected.contains(a) || self.inner.dialing.lock().contains(a);
                let seeds = &self.inner.cfg.seeds;
                let mut first: Vec<String> = seeds.iter().filter(|a| !busy(a)).cloned().collect();
                let mut rest: Vec<String> = self
                    .inner
                    .addrs
                    .lock()
                    .iter()
                    .filter(|a| !seeds.contains(a))
                    .cloned()
                    .collect();
                rest.retain(|a| !busy(a));
                first.shuffle(&mut rand::thread_rng());
                rest.shuffle(&mut rand::thread_rng());
                let mut retry = self.inner.recovery.lock().ready(&mut rest, Instant::now());
                retry.retain(|a| !busy(a));
                let targets = recovery::plan(first, rest, retry, outbound, turn);
                turn = (turn + 1) % 4;
                for a in targets.into_iter().take(free) {
                    let n = self.clone();
                    tokio::spawn(async move { n.dial(a).await });
                }
            }
            // Turns nobody holds or waits for.
            self.inner
                .dial_turns
                .lock()
                .retain(|_, t| Arc::strong_count(t) > 1);
            tokio::time::sleep(Duration::from_secs(8)).await;
        }
    }

    pub async fn dial(&self, target: String) {
        if !self.inner.dialing.lock().insert(target.clone()) {
            return;
        }
        let session = self.handshake_with(&target).await;
        self.inner.dialing.lock().remove(&target);
        match session {
            Dialed::Session(addr, send, recv, turn) => {
                self.run_peer(addr, false, Some(target), send, recv, turn)
                    .await
            }
            // Forget failed gossip. A previous outbound Hello survives separately.
            Dialed::Failed if !self.inner.cfg.seeds.contains(&target) => {
                self.inner.addrs.lock().remove(&target);
            }
            Dialed::Failed | Dialed::Skipped => {}
        }
    }

    async fn handshake_with(&self, target: &str) -> Dialed {
        let Ok(Ok(mut addrs)) =
            tokio::time::timeout(Duration::from_secs(10), tokio::net::lookup_host(target)).await
        else {
            return Dialed::Failed;
        };
        let Some(addr) = addrs.next() else {
            return Dialed::Failed;
        };
        if self.inner.cfg.seeds.iter().any(|s| s == target) {
            self.inner.recovery.lock().exclude(target, addr);
        } else if !self.inner.recovery.lock().attempt(addr, Instant::now()) {
            return Dialed::Skipped;
        }
        if self.is_banned(&addr.ip()) || Some(addr) == self.inner.cfg.listen {
            return Dialed::Failed;
        }
        // One connection out to each public address: two names of one node (the seeds) took
        // two of its slots for the same address, and a node takes only so many from one
        // address, so the other computers of a home could not connect. A second target on
        // the address waits for the first attempt, and is tried if that one failed. The turn
        // is held until the peer is in the table, and given back however the attempt ends.
        // Nodes on one computer or local network (tests, a home lab) are dialed one by one.
        if !one_per_ip(addr.ip()) {
            return match self.connect_to(addr).await {
                Some((a, send, recv)) => Dialed::Session(a, send, recv, None),
                None => Dialed::Failed,
            };
        }
        let key = ip_key(addr.ip());
        let turn = self.inner.dial_turns.lock().entry(key).or_default().clone();
        let turn = turn.lock_owned().await;
        if self.has_outbound_to(key) {
            return Dialed::Skipped;
        }
        match self.connect_to(addr).await {
            Some((a, send, recv)) => Dialed::Session(a, send, recv, Some(turn)),
            None => Dialed::Failed,
        }
    }

    fn has_outbound_to(&self, key: IpAddr) -> bool {
        self.inner
            .peers
            .lock()
            .values()
            .any(|x| !x.info.inbound && ip_key(x.info.addr.ip()) == key)
    }

    async fn connect_to(
        &self,
        addr: SocketAddr,
    ) -> Option<(SocketAddr, session::SendHalf, session::RecvHalf)> {
        let Ok(Ok(s)) =
            tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr)).await
        else {
            return None;
        };
        let _ = s.set_nodelay(true);
        match tokio::time::timeout(
            Duration::from_secs(10),
            session::initiate(s, self.inner.cfg.magic),
        )
        .await
        {
            Ok(Ok((send, recv))) => Some((addr, send, recv)),
            _ => {
                tracing::debug!("outbound handshake with {addr} failed");
                None
            }
        }
    }

    async fn run_peer(
        &self,
        addr: SocketAddr,
        inbound: bool,
        dial: Option<String>,
        mut send: session::SendHalf,
        mut recv: session::RecvHalf,
        turn: Option<tokio::sync::OwnedMutexGuard<()>>,
    ) {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(1024);
        let info = PeerInfo {
            id,
            addr,
            inbound,
            hello: None,
            since: krypton_core::now(),
        };
        let queued = Arc::new(AtomicUsize::new(0));
        self.inner.peers.lock().insert(
            id,
            Peer {
                info,
                tx,
                dial,
                queued: queued.clone(),
                connected: Instant::now(),
                useful_block: None,
                useful_tx: None,
            },
        );
        drop(turn);
        let _ = self.inner.events.send(Event::Connected(id)).await;
        // Signals the reader once the peer is dropped or its socket stops accepting data.
        let closed = Arc::new(tokio::sync::Notify::new());
        let closed_w = closed.clone();
        let writer = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let sent = send.send(&m).await;
                queued.fetch_sub(m.len(), Ordering::Relaxed);
                if sent.is_err() {
                    break;
                }
            }
            closed_w.notify_one();
        });
        let started = Instant::now();
        loop {
            let introduced = self
                .inner
                .peers
                .lock()
                .get(&id)
                .is_some_and(|p| p.info.hello.is_some());
            let wait = if !introduced {
                let left = HELLO_DEADLINE.saturating_sub(started.elapsed());
                if left.is_zero() {
                    tracing::debug!("peer {addr} never introduced itself");
                    break;
                }
                left
            } else {
                Duration::from_secs(600)
            };
            let frame = tokio::select! {
                f = tokio::time::timeout(wait, recv.recv()) => f,
                _ = closed.notified() => break,
            };
            if frame.is_err() && !introduced {
                continue;
            }
            match frame {
                Ok(Ok(frame)) => match Message::decode(&frame) {
                    Ok(m) => {
                        if self.inner.events.send(Event::Message(id, m)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::debug!("peer {addr} sent a malformed message: {e}");
                        self.ban(id);
                        break;
                    }
                },
                _ => break,
            }
            if !self.inner.peers.lock().contains_key(&id) {
                break;
            }
        }
        writer.abort();
        self.inner.peers.lock().remove(&id);
        let _ = self.inner.events.send(Event::Disconnected(id)).await;
    }

    pub fn send(&self, peer: PeerId, m: &Message) {
        let mut ps = self.inner.peers.lock();
        if let Some(p) = ps.get(&peer)
            && !p.enqueue(m.encode())
        {
            tracing::debug!("peer {} stopped reading; disconnecting", p.info.addr);
            ps.remove(&peer);
        }
    }

    pub fn broadcast(&self, m: &Message, except: Option<PeerId>) {
        let bytes = m.encode();
        let mut ps = self.inner.peers.lock();
        let stalled: Vec<PeerId> = ps
            .iter()
            .filter(|(id, p)| Some(**id) != except && p.info.hello.is_some())
            .filter(|(_, p)| !p.enqueue(bytes.clone()))
            .map(|(id, _)| *id)
            .collect();
        for id in stalled {
            ps.remove(&id);
        }
    }

    /// Bytes queued for `peer` and not yet written (0 for unknown peers).
    pub fn queued_bytes(&self, peer: PeerId) -> usize {
        self.inner
            .peers
            .lock()
            .get(&peer)
            .map(|p| p.queued.load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// A node at `ip` introduced itself (the caller has checked that it is of this network).
    fn note_seen(&self, ip: IpAddr) {
        self.inner.seen.lock().note(ip, Instant::now());
    }

    /// How many addresses' nodes this node has met within `within` (connected now or
    /// before), and for how many seconds it has been counting.
    pub fn seen_nodes(&self, within: Duration) -> (usize, u64) {
        let now = Instant::now();
        let s = self.inner.seen.lock();
        (
            s.at.values()
                .filter(|t| now.duration_since(**t) < within)
                .count(),
            self.inner.started.elapsed().as_secs(),
        )
    }

    pub fn set_hello(&self, peer: PeerId, h: Hello) {
        let mut ps = self.inner.peers.lock();
        let mut met = None;
        let mut outbound = None;
        if let Some(p) = ps.get_mut(&peer) {
            // Keep only the socket we reached, never a port advertised by a peer.
            if !p.info.inbound
                && p.dial
                    .as_ref()
                    .is_some_and(|s| !self.inner.cfg.seeds.contains(s))
            {
                outbound = Some(p.info.addr);
            }
            if p.info.hello.is_none() {
                met = Some(p.info.addr.ip());
            }
            // Only a peer's first Hello may add its listening address to the book.
            if p.info.hello.is_none() && p.info.inbound && h.listen_port != 0 {
                let a = SocketAddr::new(p.info.addr.ip(), h.listen_port);
                let mut book = self.inner.addrs.lock();
                self.insert_addr(&mut book, a);
            }
            p.info.hello = Some(h);
        }
        drop(ps);
        if let Some(addr) = outbound
            && !self.is_banned(&addr.ip())
        {
            self.inner
                .recovery
                .lock()
                .remember(addr, krypton_core::now(), true);
        }
        if let Some(ip) = met {
            self.note_seen(ip);
        }
    }

    /// The peer delivered a block this node did not have: eviction keeps such peers.
    pub fn note_block(&self, peer: PeerId) {
        if let Some(p) = self.inner.peers.lock().get_mut(&peer) {
            p.useful_block = Some(Instant::now());
        }
    }

    /// The peer delivered a transaction this node did not have.
    pub fn note_tx(&self, peer: PeerId) {
        if let Some(p) = self.inner.peers.lock().get_mut(&peer) {
            p.useful_tx = Some(Instant::now());
        }
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        self.inner
            .peers
            .lock()
            .values()
            .map(|p| p.info.clone())
            .collect()
    }

    pub fn ready_peers(&self) -> Vec<PeerId> {
        self.inner
            .peers
            .lock()
            .values()
            .filter(|p| p.info.hello.is_some())
            .map(|p| p.info.id)
            .collect()
    }

    pub fn disconnect(&self, peer: PeerId) {
        self.inner.peers.lock().remove(&peer);
    }

    /// Disconnects and refuses the peer's IP for a day (invalid data, protocol abuse).
    pub fn ban(&self, peer: PeerId) {
        if let Some(p) = self.inner.peers.lock().remove(&peer) {
            if !p.info.addr.ip().is_loopback() {
                self.inner
                    .banned
                    .lock()
                    .insert(ip_key(p.info.addr.ip()), Instant::now());
                self.inner.recovery.lock().forget(p.info.addr.ip());
            }
            tracing::warn!("banned peer {}", p.info.addr);
        }
    }

    fn is_banned(&self, ip: &IpAddr) -> bool {
        let mut b = self.inner.banned.lock();
        b.retain(|_, t| t.elapsed() < BAN_TIME);
        b.contains_key(&ip_key(*ip))
    }

    /// Whether a peer may point this node at `s`: a public address on an unprivileged
    /// port. A node that itself listens on a local address (a test network) accepts local
    /// peers too.
    fn acceptable(&self, s: &SocketAddr) -> bool {
        let local_net = self
            .inner
            .cfg
            .listen
            .is_some_and(|l| !l.ip().is_unspecified() && !routable(l.ip()));
        s.port() >= 1024 && !s.ip().is_unspecified() && (routable(s.ip()) || local_net)
    }

    fn insert_addr(&self, book: &mut HashSet<String>, s: SocketAddr) {
        if book.len() >= MAX_ADDR_BOOK || !self.acceptable(&s) {
            return;
        }
        let g = group(s.ip());
        let same = book
            .iter()
            .filter_map(|x| x.parse::<SocketAddr>().ok())
            .filter(|x| group(x.ip()) == g)
            .count();
        if same < MAX_PER_GROUP {
            book.insert(s.to_string());
        }
    }

    pub fn add_addrs(&self, v: Vec<String>) {
        let mut a = self.inner.addrs.lock();
        for x in v.into_iter().take(message::MAX_ADDRS) {
            if let Ok(s) = x.parse::<SocketAddr>() {
                self.insert_addr(&mut a, s);
            }
        }
    }

    /// Addresses to share with a peer: public ones only (never a seed's host name or
    /// anything local), in random order so no peer learns the whole book at once.
    pub fn addrs(&self) -> Vec<String> {
        use rand::seq::SliceRandom;
        let mut v: Vec<String> = self
            .inner
            .addrs
            .lock()
            .iter()
            .filter(|x| {
                x.parse::<SocketAddr>()
                    .is_ok_and(|s| routable(s.ip()) && s.port() >= 1024)
            })
            .cloned()
            .collect();
        v.shuffle(&mut rand::thread_rng());
        v.truncate(message::MAX_ADDRS);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peers_cannot_point_a_node_at_local_or_special_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.9",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "192.0.2.7",
            "198.18.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!routable(bad.parse().unwrap()), "{bad}");
        }
        for good in [
            "2.24.162.163",
            "8.8.8.8",
            "2a01:4f8::1",
            "::ffff:2.24.162.163",
        ] {
            assert!(routable(good.parse().unwrap()), "{good}");
        }
    }

    #[tokio::test]
    async fn the_address_book_keeps_only_public_diverse_addresses() {
        let (n, _rx) = Net::start(Config {
            magic: *b"TEST",
            listen: None,
            seeds: vec![],
            max_outbound: 0,
            max_inbound: 0,
            max_per_ip: 4,
        });
        n.add_addrs(vec![
            "127.0.0.1:30334".into(),
            "192.168.1.1:30333".into(),
            "8.8.8.8:22".into(),
            "8.8.8.8:30333".into(),
            "[fe80::1]:30333".into(),
            "not an address".into(),
        ]);
        assert_eq!(n.addrs(), vec!["8.8.8.8:30333".to_string()]);
        // One /16 fills at most MAX_PER_GROUP places.
        n.add_addrs(
            (0..200)
                .map(|i| format!("5.6.{}.{}:30333", i / 250, i % 250 + 1))
                .collect(),
        );
        let same = n.addrs().iter().filter(|a| a.starts_with("5.6.")).count();
        assert_eq!(same, MAX_PER_GROUP);
    }
    #[tokio::test]
    async fn nodes_met_are_counted_by_address() {
        let (n, _rx) = Net::start(Config {
            magic: *b"TEST",
            listen: None,
            seeds: vec![],
            max_outbound: 0,
            max_inbound: 0,
            max_per_ip: 4,
        });
        assert_eq!(n.seen_nodes(SEEN_FOR).0, 0);
        n.note_seen("203.0.113.7".parse().unwrap());
        n.note_seen("::ffff:203.0.113.7".parse().unwrap());
        n.note_seen("203.0.113.7".parse().unwrap());
        n.note_seen("198.51.100.1".parse().unwrap());
        // One customer's IPv6 prefix is one address.
        n.note_seen("2a01:4f8:1:2::1".parse().unwrap());
        n.note_seen("2a01:4f8:1:2::9".parse().unwrap());
        assert_eq!(n.seen_nodes(SEEN_FOR).0, 3);
        // Only those met within the time asked for.
        tokio::time::sleep(Duration::from_millis(60)).await;
        n.note_seen("198.51.100.2".parse().unwrap());
        assert_eq!(n.seen_nodes(Duration::from_millis(50)).0, 1);
        assert_eq!(n.seen_nodes(SEEN_FOR).0, 4);
    }

    #[test]
    fn one_range_cannot_fill_the_count_of_nodes() {
        // A provider's whole IPv6 range, handed out prefix by prefix, is one computer as
        // far as anyone can tell: it counts up to the cap of its group and no further.
        let mut s = Seen::default();
        let t0 = Instant::now();
        for i in 0..MAX_SEEN_PER_GROUP + 500 {
            let ip = std::net::Ipv6Addr::new(0x2a01, 0x4f8, (i >> 16) as u16, i as u16, 0, 0, 0, 1);
            s.note(IpAddr::V6(ip), t0);
        }
        assert_eq!(s.at.len(), MAX_SEEN_PER_GROUP as usize);
        // Nodes elsewhere are counted as before, and one already met stays counted.
        s.note("203.0.113.7".parse().unwrap(), t0);
        s.note("2a01:4f8::1".parse().unwrap(), t0);
        assert_eq!(s.at.len(), MAX_SEEN_PER_GROUP as usize + 1);
        // Once those of the range no longer count, there is room for it again; the walk
        // that drops them is made once a minute at most.
        let day = t0 + SEEN_FOR + Duration::from_secs(1);
        s.note("2a01:4f8:ffff:1::1".parse().unwrap(), day);
        assert_eq!(s.at.len(), 1);
        assert_eq!(s.groups.values().sum::<u32>(), 1);
        for i in 0..MAX_SEEN_PER_GROUP {
            let ip = std::net::Ipv6Addr::new(0x2a01, 0x4f8, 0xfffe, i as u16, 0, 0, 0, 1);
            s.note(IpAddr::V6(ip), day);
        }
        assert_eq!(s.at.len(), MAX_SEEN_PER_GROUP as usize);
        let walked = s.pruned;
        s.note(
            "2a01:4f8:ffff:2::1".parse().unwrap(),
            day + Duration::from_secs(5),
        );
        assert_eq!(s.pruned, walked, "no second walk within the minute");
        assert_eq!(s.at.len(), MAX_SEEN_PER_GROUP as usize);
    }

    #[test]
    fn mapped_ipv4_counts_as_itself() {
        let mapped: IpAddr = "::ffff:2.24.162.163".parse().unwrap();
        let plain: IpAddr = "2.24.162.163".parse().unwrap();
        assert_eq!(ip_key(mapped), ip_key(plain));
        assert_eq!(group(mapped), group(plain));
        assert_ne!(
            ip_key(mapped),
            ip_key("::ffff:2.24.162.164".parse().unwrap())
        );
    }

    #[test]
    fn eviction_keeps_useful_and_diverse_peers_and_drops_a_crowd() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut c = Vec::new();
        // 16 idle peers from 4 groups of 4 (one operator), connected first.
        for i in 0..16u64 {
            c.push(Candidate {
                id: i,
                group: (4, 100 + (i / 4) as u32),
                connected: at(i),
                block: None,
                tx: None,
            });
        }
        // Honest peers, each from its own group; two relay blocks, one transactions.
        for i in 16..24u64 {
            c.push(Candidate {
                id: i,
                group: (4, 1000 + i as u32),
                connected: at(100 + i),
                block: (i < 18).then(|| at(200 + i)),
                tx: (i == 18).then(|| at(300)),
            });
        }
        for salt in 0..50 {
            let gone = pick_eviction(
                c.iter()
                    .map(|x| Candidate {
                        id: x.id,
                        group: x.group,
                        connected: x.connected,
                        block: x.block,
                        tx: x.tx,
                    })
                    .collect(),
                salt,
            )
            .unwrap();
            assert!(gone < 16, "a peer of the crowd goes, not peer {gone}");
        }
        // Every peer useful: nobody is evicted for a newcomer.
        let all: Vec<Candidate> = (0..8u64)
            .map(|i| Candidate {
                id: i,
                group: (4, i as u32),
                connected: at(i),
                block: Some(at(50 + i)),
                tx: None,
            })
            .collect();
        assert_eq!(pick_eviction(all, 7), None);
    }

    #[tokio::test]
    async fn two_nodes_handshake_and_exchange() {
        let la: SocketAddr = "127.0.0.1:38711".parse().unwrap();
        let (a, mut ea) = Net::start(Config {
            magic: *b"TEST",
            listen: Some(la),
            seeds: vec![],
            max_outbound: 8,
            max_inbound: 8,
            max_per_ip: 8,
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (b, mut eb) = Net::start(Config {
            magic: *b"TEST",
            listen: None,
            seeds: vec![],
            max_outbound: 8,
            max_inbound: 8,
            max_per_ip: 8,
        });
        let b2 = b.clone();
        tokio::spawn(async move { b2.dial(la.to_string()).await });
        let pa = loop {
            if let Some(Event::Connected(id)) = ea.recv().await {
                break id;
            }
        };
        let pb = loop {
            if let Some(Event::Connected(id)) = eb.recv().await {
                break id;
            }
        };
        a.send(pa, &Message::Ping(42));
        loop {
            if let Some(Event::Message(id, Message::Ping(42))) = eb.recv().await {
                assert_eq!(id, pb);
                break;
            }
        }
        // Wrong network magic is refused.
        let (c, _ec) = Net::start(Config {
            magic: *b"XXXX",
            listen: None,
            seeds: vec![],
            max_outbound: 8,
            max_inbound: 8,
            max_per_ip: 8,
        });
        c.dial(la.to_string()).await;
        assert!(c.peers().is_empty());
    }

    #[tokio::test]
    async fn one_connection_out_to_an_address_and_the_second_name_still_tried() {
        LOCAL_AS_PUBLIC.with(|c| c.set(true));
        let la: SocketAddr = "127.0.0.1:38721".parse().unwrap();
        let (_a, _ea) = Net::start(Config {
            magic: *b"TEST",
            listen: Some(la),
            seeds: vec![],
            max_outbound: 8,
            max_inbound: 8,
            max_per_ip: 8,
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        // Two seeds on one address: the first refuses (nothing listens there), so the second
        // must still be dialed rather than turned away while the first is tried.
        let closed = "127.0.0.1:38722".to_string();
        let open = la.to_string();
        let (b, _eb) = Net::start(Config {
            magic: *b"TEST",
            listen: None,
            seeds: vec![closed.clone(), open.clone()],
            max_outbound: 0,
            max_inbound: 0,
            max_per_ip: 8,
        });
        let (b1, b2) = (b.clone(), b.clone());
        let (c1, c2) = (closed.clone(), open.clone());
        let t1 = tokio::spawn(async move { b1.dial(c1).await });
        let t2 = tokio::spawn(async move { b2.dial(c2).await });
        for _ in 0..50 {
            if !b.peers().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(b.peers().len(), 1, "connected through the second name");
        // A third target on the same address is skipped, not dialed, and not forgotten.
        let other = "127.0.0.1:38723".to_string();
        b.inner.addrs.lock().insert(other.clone());
        b.dial(other.clone()).await;
        assert_eq!(b.peers().len(), 1);
        assert!(
            b.inner.addrs.lock().contains(&other),
            "a skipped address is kept"
        );
        // Every turn was given back: nobody holds one once the dials are done.
        assert!(
            b.inner
                .dial_turns
                .lock()
                .values()
                .all(|t| t.try_lock().is_ok())
        );
        t1.abort();
        t2.abort();
        LOCAL_AS_PUBLIC.with(|c| c.set(false));
    }
}
