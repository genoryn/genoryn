//! A local dial hint, independent of the address list we send other nodes.
//! A successful introduction is not authority over chain selection or validation.
use super::{Duration, HashMap, Instant, IpAddr, Net, SocketAddr, group, ip_key, routable};

const KEEP: usize = 64;
const PER_GROUP: usize = 4;
const TTL: u64 = 7 * 24 * 60 * 60;
const HINTS: usize = 16;
const HINT_TTL: u64 = 30 * 60;

struct Entry {
    since: u64,
    next: Instant,
    attempts: u8,
}

pub(super) struct Recent {
    entries: HashMap<SocketAddr, Entry>,
    // Legacy peers.txt has no proof of contact. Its entries cannot displace
    // remembered sockets and can never appear in the recovery file.
    hints: HashMap<SocketAddr, Entry>,
    // At most one current resolution per configured target. Never resolve DNS
    // just to load the cache. Replace it only when a normal dial resolves it.
    excluded: HashMap<String, IpAddr>,
}

fn fresh(hello: u64, now: u64) -> bool {
    hello != 0 && hello <= now && now - hello < TTL
}

fn public(a: SocketAddr) -> bool {
    if a.port() < 1024 || !routable(a.ip()) {
        return false;
    }
    match a {
        SocketAddr::V4(_) => true,
        // No scopes, mapped addresses, or transition tunnels in local storage.
        SocketAddr::V6(v) => {
            let s = v.ip().segments();
            v.scope_id() == 0
                && v.flowinfo() == 0
                && (s[0] & 0xe000) == 0x2000
                && s[0] != 0x2002
                && (s[0], s[1]) != (0x2001, 0)
        }
    }
}

impl Recent {
    pub(super) fn new(seeds: &[String]) -> Self {
        let mut cache = Self {
            entries: HashMap::new(),
            hints: HashMap::new(),
            excluded: HashMap::new(),
        };
        for s in seeds {
            if let Ok(a) = s.parse() {
                cache.exclude(s, a);
            }
        }
        cache
    }

    pub(super) fn forget(&mut self, ip: IpAddr) {
        self.entries.retain(|a, _| ip_key(a.ip()) != ip_key(ip));
        self.hints.retain(|a, _| ip_key(a.ip()) != ip_key(ip));
    }

    pub(super) fn exclude(&mut self, seed: &str, addr: SocketAddr) {
        self.excluded.insert(seed.to_owned(), ip_key(addr.ip()));
        self.forget(addr.ip());
    }

    pub(super) fn remember(&mut self, addr: SocketAddr, hello: u64, live: bool) {
        let now = krypton_core::now();
        if !public(addr)
            || !fresh(hello, now)
            || self.excluded.values().any(|&x| x == ip_key(addr.ip()))
        {
            return;
        }
        self.entries.retain(|_, e| fresh(e.since, now));
        if !live && self.entries.contains_key(&addr) {
            return; // Disk input must never clear backoff or refresh an entry.
        }
        let mut oldest = None;
        let mut same = 0;
        for (&a, e) in &self.entries {
            if ip_key(a.ip()) == ip_key(addr.ip()) {
                if !live {
                    return;
                }
                oldest = Some((a, e.since));
                break;
            }
            if group(a.ip()) == group(addr.ip()) {
                same += 1;
            }
        }
        if oldest.is_none() && (same >= PER_GROUP || self.entries.len() >= KEEP) {
            oldest = self
                .entries
                .iter()
                .filter(|(a, _)| same < PER_GROUP || group(a.ip()) == group(addr.ip()))
                .min_by_key(|(_, e)| e.since)
                .map(|(&a, e)| (a, e.since));
        }
        if let Some((a, at)) = oldest {
            if !live && at >= hello {
                return;
            }
            self.entries.remove(&a);
        }
        self.hints
            .retain(|a, _| ip_key(a.ip()) != ip_key(addr.ip()));
        self.entries.insert(
            addr,
            Entry {
                since: hello,
                next: Instant::now(),
                attempts: 0,
            },
        );
    }

    fn startup_hint(&mut self, addr: SocketAddr) {
        let key = ip_key(addr.ip());
        if self.hints.len() >= HINTS
            || self.excluded.values().any(|&x| x == key)
            || self
                .entries
                .keys()
                .chain(self.hints.keys())
                .any(|a| ip_key(a.ip()) == key)
            || self
                .hints
                .keys()
                .filter(|a| group(a.ip()) == group(addr.ip()))
                .count()
                >= PER_GROUP
        {
            return;
        }
        self.hints.insert(
            addr,
            Entry {
                since: krypton_core::now(),
                next: Instant::now(),
                attempts: 0,
            },
        );
    }

    // Start the cooldown at dial time. A failed handshake or connection that
    // never introduces itself cannot bypass backoff. Only an accepted Hello resets it.
    pub(super) fn attempt(&mut self, addr: SocketAddr, now: Instant) -> bool {
        let Some(e) = self
            .entries
            .get_mut(&addr)
            .or_else(|| self.hints.get_mut(&addr))
        else {
            return true;
        };
        if now < e.next {
            return false;
        }
        e.next = now + Duration::from_secs((16u64 << e.attempts).min(600));
        e.attempts = (e.attempts + 1).min(6);
        true
    }

    pub(super) fn ready(&mut self, gossip: &mut Vec<String>, now: Instant) -> Vec<String> {
        let wall = krypton_core::now();
        self.entries.retain(|_, e| fresh(e.since, wall));
        self.hints
            .retain(|_, e| wall.checked_sub(e.since).is_some_and(|age| age < HINT_TTL));
        // Never let an identical, re-advertised endpoint bypass its cooldown.
        gossip.retain(|s| {
            !s.parse::<SocketAddr>()
                .is_ok_and(|a| self.entries.contains_key(&a) || self.hints.contains_key(&a))
        });
        let mut due: Vec<_> = self
            .entries
            .iter()
            .chain(self.hints.iter())
            .filter(|(_, e)| now >= e.next)
            .collect();
        due.sort_by_key(|(_, e)| e.next);
        due.into_iter().map(|(a, _)| a.to_string()).collect()
    }
}

/// Rotate the first slot even for a node limited to one outbound. With few
/// connections, seeds still get every other first choice. A large book cannot
/// suppress recovery, nor can a stale recovery list starve discovery.
pub(super) fn plan(
    mut seeds: Vec<String>,
    mut gossip: Vec<String>,
    mut retry: Vec<String>,
    outbound: usize,
    turn: u8,
) -> Vec<String> {
    retry.truncate(2);
    let mut next = Vec::new();
    if outbound < 2 && turn.is_multiple_of(2) {
        next.extend(seeds.pop());
    } else if turn != 1 {
        next.extend(gossip.pop());
    }
    next.append(&mut retry);
    if outbound < 2 && turn.is_multiple_of(2) {
        next.append(&mut seeds);
    }
    next.append(&mut gossip);
    next.append(&mut seeds);
    next
}

impl Net {
    /// A configured seed alone is never evidence for replacing a working book.
    /// The legacy file still holds gossip, not the separate successful-dial list.
    pub fn persistent_book(&self) -> Vec<String> {
        let mut sample = self.addrs();
        sample.retain(|s| {
            !self.inner.cfg.seeds.contains(s)
                && s.parse::<SocketAddr>()
                    .is_ok_and(|a| !self.is_banned(&a.ip()))
        });
        sample
    }

    /// Restore the legacy gossip file through normal validation. Give a small,
    /// diverse subset extra chances when the machine starts before the network.
    pub fn restore_book(&self, mut addrs: Vec<String>) {
        addrs.truncate(super::message::MAX_ADDRS);
        self.add_addrs(addrs.clone());
        for s in addrs {
            if let Ok(a) = s.parse::<SocketAddr>()
                && (public(a)
                    || (a.ip().is_loopback()
                        && self.inner.cfg.listen.is_some_and(|l| l.ip().is_loopback())))
                && Some(a) != self.inner.cfg.listen
                && self.inner.addrs.lock().contains(&a.to_string())
                && !self.is_banned(&a.ip())
            {
                self.inner.recovery.lock().startup_hint(a);
            }
        }
    }

    /// Recent public outbound sockets and original Hello times (Unix seconds).
    /// Local restart hints only. Do not publish or include in Addr replies.
    pub fn recovery_addrs(&self) -> Vec<(String, u64)> {
        let now = krypton_core::now();
        let mut entries: Vec<_> = self
            .inner
            .recovery
            .lock()
            .entries
            .iter()
            .filter(|(_, e)| fresh(e.since, now))
            .map(|(&a, e)| (a, e.since))
            .collect();
        entries.retain(|(a, _)| !self.is_banned(&a.ip()));
        entries.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
        entries
            .into_iter()
            .map(|(a, at)| (a.to_string(), at))
            .collect()
    }

    /// Restore untrusted, network-specific hints without putting them in gossip,
    /// updating timestamps or making them configured seeds.
    pub fn restore_recovery(&self, addrs: Vec<(String, u64)>) {
        for (s, at) in addrs.into_iter().take(KEEP) {
            if s.len() <= 64
                && let Ok(a) = s.parse::<SocketAddr>()
                && !self.is_banned(&a.ip())
                && Some(a) != self.inner.cfg.listen
            {
                self.inner.recovery.lock().remember(a, at, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Hello, Peer, PeerInfo};

    // Synthetic public sockets are never dialled. No outbound slots are enabled.
    fn offline(seeds: Vec<String>) -> Net {
        Net::start(Config {
            magic: *b"TEST",
            listen: None,
            seeds,
            max_outbound: 0,
            max_inbound: 0,
            max_per_ip: 1,
        })
        .0
    }

    #[tokio::test]
    async fn a_configured_numeric_seed_alone_does_not_replace_the_old_book() {
        let n = offline(vec!["8.8.4.4:30333".into()]);
        assert!(n.persistent_book().is_empty());
        n.add_addrs(vec!["1.1.1.1:30333".into()]);
        assert_eq!(n.persistent_book(), ["1.1.1.1:30333"]);
    }

    #[test]
    fn one_free_slot_is_shared_even_when_seeds_are_down() {
        for outbound in 0..2 {
            let picks = (0..4)
                .map(|turn| {
                    let targets = plan(
                        vec!["seed".into(); 8],
                        vec!["gossip".into(); 100],
                        vec!["retry".into(); 8],
                        outbound,
                        turn,
                    );
                    assert_eq!(targets.iter().filter(|s| s.as_str() == "retry").count(), 2);
                    targets[0].clone()
                })
                .collect::<Vec<_>>();
            assert_eq!(picks, ["seed", "retry", "seed", "gossip"]);
        }
    }

    #[tokio::test]
    async fn restart_hints_preserve_age_and_stay_out_of_gossip() {
        let n = offline(vec!["8.8.4.4:30333".into(), "seed.invalid:30333".into()]);
        let now = krypton_core::now();
        let good = "9.9.9.9:30333".to_string();
        let row = (good.clone(), now - 300);
        n.restore_recovery(vec![
            row.clone(),
            ("8.8.4.4:30333".into(), now),
            ("127.0.0.1:30333".into(), now),
            ("10.0.0.1:30333".into(), now),
            ("8.8.8.8:80".into(), now),
            ("[::ffff:10.0.0.1]:30333".into(), now),
            ("[fe80::1]:30333".into(), now),
            ("1.1.1.1:30333".into(), now - TTL),
            ("8.8.8.8:30333".into(), now + 600),
            ("host.invalid:30333".into(), now),
        ]);
        assert_eq!(n.recovery_addrs(), vec![row.clone()]);
        assert!(!n.addrs().contains(&good));
        n.restore_book(vec![good.clone()]);
        n.restore_recovery(vec![(good.clone(), now)]);
        assert_eq!(n.recovery_addrs(), vec![row]);
        n.inner
            .recovery
            .lock()
            .exclude("seed.invalid", good.parse().unwrap());
        assert!(n.recovery_addrs().is_empty());
    }

    #[tokio::test]
    async fn startup_hints_retry_after_failed_dial_without_becoming_history() {
        let n = offline(vec![]);
        let a = "8.8.8.8:30333";
        n.restore_book(vec![a.into(), "127.0.0.1:30333".into(), "invalid".into()]);
        n.inner.addrs.lock().remove(a);
        let now = Instant::now();
        let mut cache = n.inner.recovery.lock();
        let mut book = vec![a.to_owned()];
        assert_eq!(cache.ready(&mut book, now), [a]);
        assert!(book.is_empty());
        let mut t = now;
        for wait in [16, 32, 64, 128, 256, 512, 600, 600] {
            assert!(cache.attempt(a.parse().unwrap(), t));
            t += Duration::from_secs(wait);
            assert!(
                cache
                    .ready(&mut book, t - Duration::from_secs(1))
                    .is_empty()
            );
            assert_eq!(cache.ready(&mut book, t), [a]);
        }
        cache.hints.values_mut().next().unwrap().since -= HINT_TTL;
        assert!(cache.ready(&mut book, t).is_empty());
        drop(cache);
        assert!(n.recovery_addrs().is_empty());
    }

    #[tokio::test]
    async fn only_introduced_public_outbound_sockets_are_remembered_and_ban_forgets() {
        let n = offline(vec!["seed.invalid:30333".into()]);
        let hello = Hello {
            version: 1,
            chain_id: "test".into(),
            genesis: [0; 32],
            height: 0,
            best: [0; 32],
            user_agent: String::new(),
            listen_port: 9999,
            nonce: 1,
        };
        for (id, addr, inbound, dial) in [
            (1, "8.8.8.8:30333", true, None),
            (2, "1.1.1.1:30333", false, Some("seed.invalid:30333")),
            (3, "127.0.0.1:30333", false, Some("127.0.0.1:30333")),
            (4, "9.9.9.9:30333", false, Some("9.9.9.9:30333")),
        ] {
            n.inner.peers.lock().insert(
                id,
                Peer {
                    info: PeerInfo {
                        id,
                        addr: addr.parse().unwrap(),
                        inbound,
                        hello: None,
                        since: 0,
                    },
                    tx: tokio::sync::mpsc::channel(1).0,
                    dial: dial.map(str::to_owned),
                    queued: Default::default(),
                    connected: Instant::now(),
                    useful_block: None,
                    useful_tx: None,
                },
            );
            assert!(n.recovery_addrs().is_empty());
            n.set_hello(id, hello.clone());
        }
        let rows = n.recovery_addrs();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "9.9.9.9:30333");
        n.ban(4);
        n.restore_recovery(rows);
        assert!(n.recovery_addrs().is_empty());
    }

    #[test]
    fn recovery_is_small_and_diverse() {
        let mut c = Recent::new(&[]);
        let now = krypton_core::now();
        for i in 1..=90 {
            c.remember(format!("8.1.0.{i}:30333").parse().unwrap(), now, true);
        }
        assert_eq!(c.entries.len(), PER_GROUP);
        for i in 1..=90 {
            let addr = format!("9.{i}.0.1:30333").parse().unwrap();
            c.remember(addr, now, true);
            c.startup_hint(format!("11.{i}.0.1:30333").parse().unwrap());
        }
        assert_eq!(c.entries.len(), KEEP);
        assert_eq!(c.hints.len(), HINTS);
    }
}
