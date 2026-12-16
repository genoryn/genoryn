//! Optional, process-local sharing for the desktop wallet. Only typed public chain
//! responses enter this module. No generic HTTP cache, private lookups or writes.
use crate::client::FeeRates;
use crate::client::NodeInfo;
use anyhow::{Result, bail};
use krypton_core::types::BlockHeader;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct PublicReads {
    pub(super) tips: Pool<NodeInfo>,
    pub(super) headers: Pool<BlockHeader>,
    pub(super) batches: Pool<Vec<u8>>,
    pub(super) fees: Pool<Option<FeeRates>>,
}
struct Entry<T> {
    until: Instant,
    result: Option<T>,
    failures: u32,
}
impl<T> Default for Entry<T> {
    fn default() -> Self {
        Self {
            until: Instant::now(),
            result: None,
            failures: 0,
        }
    }
}
type Slot<T> = Arc<Mutex<Entry<T>>>;
pub(super) struct Pool<T>(Mutex<HashMap<String, Slot<T>>>);
impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}
fn wait(failures: u32) -> Duration {
    Duration::from_secs((2 << failures.saturating_sub(1).min(5)).min(60))
}
pub(super) trait Retain {
    fn small(&self) -> bool {
        true
    }
}
impl Retain for Vec<u8> {
    fn small(&self) -> bool {
        self.len() <= 1024 * 1024
    }
}
impl Retain for NodeInfo {
    fn small(&self) -> bool {
        serde_json::to_vec(self).is_ok_and(|v| v.len() <= 65536)
    }
}
impl Retain for BlockHeader {}
impl Retain for Option<FeeRates> {}
#[cfg(test)]
impl Retain for u64 {}
impl<T: Clone + Retain> Pool<T> {
    // The table lock is released before I/O. Identical callers wait on the
    // same slot, other endpoints keep working during a slow request.
    pub(super) fn read(
        &self,
        key: String,
        ttl: Duration,
        fetch: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let slot = {
            let mut table = self.0.lock().unwrap_or_else(|p| p.into_inner());
            table.retain(|_, v| {
                Arc::strong_count(v) > 1
                    || v.try_lock().is_ok_and(|s| {
                        let grace = if s.failures > 0 {
                            Duration::from_secs(120)
                        } else {
                            Duration::ZERO
                        };
                        Instant::now() < s.until + grace
                    })
            });
            if table.len() >= 16 && !table.contains_key(&key) {
                drop(table);
                return fetch();
            }
            Arc::clone(table.entry(key).or_default())
        };
        let mut s = slot.lock().unwrap_or_else(|p| p.into_inner());
        if Instant::now() < s.until {
            if let Some(value) = &s.result {
                return Ok(value.clone());
            }
            bail!("public node unavailable, waiting before retry");
        }
        s.result = None;
        match fetch() {
            Ok(value) => {
                s.failures = 0;
                s.until = Instant::now() + ttl;
                if value.small() {
                    s.result = Some(value.clone());
                } else {
                    s.until = Instant::now();
                }
                Ok(value)
            }
            Err(error) => {
                s.failures = s.failures.saturating_add(1);
                s.until = Instant::now() + wait(s.failures);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[test]
    fn concurrent_public_reads_are_combined_and_isolated() {
        let n = AtomicUsize::new(0);
        let pool = Pool::<u64>::default();
        std::thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    assert_eq!(
                        pool.read("devnet".into(), Duration::from_secs(3), || {
                            n.fetch_add(1, Ordering::Relaxed);
                            std::thread::sleep(Duration::from_millis(20));
                            Ok(5)
                        })
                        .unwrap(),
                        5
                    );
                });
            }
        });
        assert_eq!(n.load(Ordering::Relaxed), 1);
        assert_eq!(
            pool.read("other".into(), Duration::ZERO, || Ok(7)).unwrap(),
            7
        );
        assert_eq!(
            pool.read("other".into(), Duration::ZERO, || Ok(8)).unwrap(),
            8
        );
    }
    #[test]
    fn errors_back_off_without_reusing_a_stale_success() {
        let p = Pool::<u64>::default();
        let read = |f: fn() -> Result<u64>| p.read("node".into(), Duration::ZERO, f);
        read(|| Ok(2)).unwrap();
        assert!(read(|| bail!("unavailable")).is_err());
        assert!(read(|| panic!("retried too soon")).is_err());
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 32].map(|n| wait(n).as_secs()),
            [2, 4, 8, 16, 32, 60, 60]
        );
    }
}
