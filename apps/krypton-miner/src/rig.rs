//! Mining on several devices at once: one thread per device, each on a nonce range of its
//! own, and what the miner knows about each device (hashrate, temperature, power draw).
// A miner built without GPU support mines on the CPU only.
#![cfg_attr(not(any(feature = "cuda", feature = "opencl")), allow(dead_code))]

use crate::temps::Pci;
use anyhow::{Result, anyhow};
use krypton_pow::cpu::Job;
use krypton_pow::{Cache, PowParams};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Told of a device that failed and mines no more this session: its number, its card and
/// why.
pub type OnFail<'a> = &'a (dyn Fn(usize, &Card, &anyhow::Error) + Sync);

/// A device that searches nonces. A nonce it returns has been checked on the CPU.
pub trait Device: Send {
    /// Builds the epoch's dataset on the device.
    fn load_epoch(&mut self, params: &PowParams, cache: &Cache) -> Result<()>;
    /// Searches `count` nonces from `job.start_nonce`.
    fn search_checked(&mut self, job: &Job, count: u32, cache: &Cache) -> Result<Option<u64>>;
}

/// Device `i` starts `i << RANGE_BITS` nonces after the round's start: about 1.8 * 10^13
/// nonces each, a day at 200 MH/s, while a round lasts until the next block or share.
pub const RANGE_BITS: u32 = 44;

/// How often the node is asked whether its work has changed.
const STALE_EVERY: Duration = Duration::from_secs(2);

/// How long a paused card waits before it looks again.
const PAUSE_NAP: Duration = Duration::from_millis(200);

const UNKNOWN: u32 = u32::MAX;

/// What the miner knows about one device.
pub struct Card {
    pub name: String,
    /// Where the card sits on the PCI bus (NVIDIA cards): nvidia-smi's readings are
    /// matched to it by this, as its numbering need not be CUDA's.
    pub pci: Option<Pci>,
    pub hashes: AtomicU64,
    /// Tenths of a degree Celsius and of a watt ([`UNKNOWN`]: not known).
    temp: AtomicU32,
    power: AtomicU32,
    /// Waits for the card to cool down (`--max-temp`): it gets no work meanwhile.
    pub paused: AtomicBool,
    /// The launch size the auto-tune arrived at (0: not tuned yet), kept between rounds.
    batch: AtomicU32,
    /// Failed (an error, a solution the CPU check refused): it mines no more this session,
    /// while the other devices go on.
    failed: AtomicBool,
}

fn tenths(v: Option<f64>) -> u32 {
    v.filter(|x| x.is_finite() && (0.0..100_000.0).contains(x))
        .map(|x| (x * 10.0).round() as u32)
        .unwrap_or(UNKNOWN)
}

fn from_tenths(v: u32) -> Option<f64> {
    (v != UNKNOWN).then(|| v as f64 / 10.0)
}

impl Card {
    pub fn new(name: impl Into<String>, pci: Option<Pci>) -> Card {
        Card {
            name: name.into(),
            pci,
            hashes: AtomicU64::new(0),
            temp: AtomicU32::new(UNKNOWN),
            power: AtomicU32::new(UNKNOWN),
            paused: AtomicBool::new(false),
            batch: AtomicU32::new(0),
            failed: AtomicBool::new(false),
        }
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    pub fn temp_c(&self) -> Option<f64> {
        from_tenths(self.temp.load(Ordering::Relaxed))
    }

    pub fn power_w(&self) -> Option<f64> {
        from_tenths(self.power.load(Ordering::Relaxed))
    }

    pub fn set_reading(&self, temp_c: Option<f64>, power_w: Option<f64>) {
        self.temp.store(tenths(temp_c), Ordering::Relaxed);
        self.power.store(tenths(power_w), Ordering::Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }
}

/// How many nonces each launch searches.
#[derive(Clone, Copy, Debug)]
pub struct Launch {
    /// `--batch`: always this many.
    pub fixed: Option<u32>,
    /// Otherwise the first launch of a device.
    pub start: u32,
    /// Whether the size then follows the time a launch takes.
    pub tune: bool,
}

/// The next launch size: each launch is kept near 100 ms, as a stop or a new block waits
/// for the launch that runs. Only the amount of work per launch changes, nothing of the card.
pub fn tuned(b: u32, took: Duration) -> u32 {
    let ms = took.as_millis();
    if ms < 60 && b < 1 << 28 {
        b * 2
    } else if ms > 200 && b > 1 << 16 {
        b / 2
    } else {
        b
    }
}

/// What a device's thread ended with; a panic counts as an error.
fn guarded<T>(name: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(anyhow!("the device's thread failed")))
        .map_err(|e| anyhow!("{name}: {e}"))
}

/// Takes a card out of the session after an error, and returns that error if no card is
/// left to mine.
fn drop_card(
    i: usize,
    card: &Card,
    e: anyhow::Error,
    left: &AtomicUsize,
    on_fail: OnFail,
) -> Option<anyhow::Error> {
    card.failed.store(true, Ordering::Relaxed);
    on_fail(i, card, &e);
    (left.fetch_sub(1, Ordering::SeqCst) == 1).then_some(e)
}

fn live(cards: &[Card]) -> usize {
    cards.iter().filter(|c| !c.failed()).count()
}

/// Builds the epoch's dataset on every device at once. A device that fails is taken out
/// of the session (see [`search_all`]); an error only when none is left.
pub fn load_all<D: Device>(
    devs: &mut [D],
    cards: &[Card],
    params: &PowParams,
    cache: &Cache,
    on_fail: OnFail,
) -> Result<()> {
    assert_eq!(devs.len(), cards.len(), "one card per device");
    let left = AtomicUsize::new(live(cards));
    if left.load(Ordering::SeqCst) == 0 {
        anyhow::bail!("every device has failed");
    }
    std::thread::scope(|s| {
        let jobs: Vec<_> = devs
            .iter_mut()
            .zip(cards)
            .enumerate()
            .filter(|(_, (_, c))| !c.failed())
            .map(|(i, (d, c))| {
                (
                    i,
                    c,
                    s.spawn(move || guarded(&c.name, || d.load_epoch(params, cache))),
                )
            })
            .collect();
        let mut last = None;
        for (i, c, j) in jobs {
            let r = j
                .join()
                .unwrap_or_else(|_| Err(anyhow!("the device's thread failed")));
            if let Err(e) = r {
                last = drop_card(i, c, e, &left, on_fail).or(last);
            }
        }
        last.map_or(Ok(()), Err)
    })
}

/// Mines `job` on every device that has not failed, at once and one thread each, until a
/// device finds a solution, `stale` says that the node's work has changed (asked every
/// 2 s) or `stop` is set. A device that fails (an error of the driver, a solution the CPU
/// check refused) is taken out of the session and `on_fail` is told; the others mine on,
/// and only when no device is left is the last error returned. Every device ends after the
/// launch it is running, so nothing runs on any card when this returns. Hashes are counted
/// per card and in `total`.
#[allow(clippy::too_many_arguments)]
pub fn search_all<D: Device>(
    devs: &mut [D],
    cards: &[Card],
    job: &Job,
    cache: &Cache,
    launch: Launch,
    total: &AtomicU64,
    stale: &mut dyn FnMut() -> bool,
    stop: &(dyn Fn() -> bool + Sync),
    on_fail: OnFail,
) -> Result<Option<u64>> {
    assert_eq!(devs.len(), cards.len(), "one card per device");
    let left = AtomicUsize::new(live(cards));
    if left.load(Ordering::SeqCst) == 0 {
        anyhow::bail!("every device has failed");
    }
    let done = AtomicBool::new(false);
    let found = Mutex::new(None);
    let failed = Mutex::new(None);
    std::thread::scope(|s| {
        for (i, (d, card)) in devs
            .iter_mut()
            .zip(cards)
            .enumerate()
            .filter(|(_, (_, c))| !c.failed())
        {
            let (done, found, failed, left) = (&done, &found, &failed, &left);
            s.spawn(move || {
                let r = guarded(&card.name, || {
                    mine_on(i, d, card, job, cache, launch, total, done, stop)
                });
                match r {
                    Ok(Some(n)) => {
                        found
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get_or_insert(n);
                        done.store(true, Ordering::Relaxed);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        if let Some(e) = drop_card(i, card, e, left, on_fail) {
                            *failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                            done.store(true, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
        let mut checked = Instant::now();
        while !done.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            if stop() {
                break;
            }
            if checked.elapsed() >= STALE_EVERY {
                checked = Instant::now();
                if stale() {
                    done.store(true, Ordering::Relaxed);
                }
            }
        }
    });
    if let Some(e) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    Ok(found.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// One device's part of a round: launches until it finds a solution, the round is done or
/// `stop` is set.
#[allow(clippy::too_many_arguments)]
fn mine_on<D: Device>(
    i: usize,
    d: &mut D,
    card: &Card,
    job: &Job,
    cache: &Cache,
    launch: Launch,
    total: &AtomicU64,
    done: &AtomicBool,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Option<u64>> {
    let mut nonce = job.start_nonce.wrapping_add((i as u64) << RANGE_BITS);
    let mut b = launch
        .fixed
        .unwrap_or(match card.batch.load(Ordering::Relaxed) {
            0 => launch.start,
            b => b,
        })
        .max(1);
    while !done.load(Ordering::Relaxed) && !stop() {
        if card.paused() {
            std::thread::sleep(PAUSE_NAP);
            continue;
        }
        let t = Instant::now();
        let j = Job {
            start_nonce: nonce,
            ..*job
        };
        let r = d.search_checked(&j, b, cache)?;
        card.hashes.fetch_add(b as u64, Ordering::Relaxed);
        total.fetch_add(b as u64, Ordering::Relaxed);
        if r.is_some() {
            return Ok(r);
        }
        nonce = nonce.wrapping_add(b as u64);
        if launch.fixed.is_none() && launch.tune {
            b = tuned(b, t.elapsed());
            card.batch.store(b, Ordering::Relaxed);
        }
    }
    Ok(None)
}

#[cfg(feature = "cuda")]
impl Device for krypton_pow::cuda::CudaMiner {
    fn load_epoch(&mut self, params: &PowParams, cache: &Cache) -> Result<()> {
        let _busy = crate::OnDevice::enter();
        self.prepare(params, cache).map_err(|e| anyhow!("{e}"))
    }

    fn search_checked(&mut self, job: &Job, count: u32, cache: &Cache) -> Result<Option<u64>> {
        let _busy = crate::OnDevice::enter();
        let s = self.search_verified(job, count, cache);
        if let Some(n) = self.take_switch() {
            eprintln!("CUDA {} {}: {n}", self.info.ordinal, self.info.name);
        }
        Ok(s.map_err(|e| anyhow!("{e}"))?.map(|s| s.nonce))
    }
}

#[cfg(feature = "opencl")]
impl Device for krypton_pow::opencl::ClMiner {
    fn load_epoch(&mut self, params: &PowParams, cache: &Cache) -> Result<()> {
        let _busy = crate::OnDevice::enter();
        self.prepare(params, cache).map_err(|e| anyhow!("{e}"))
    }

    fn search_checked(&mut self, job: &Job, count: u32, cache: &Cache) -> Result<Option<u64>> {
        let _busy = crate::OnDevice::enter();
        let s = self
            .search_verified(job, count, cache)
            .map_err(|e| anyhow!("{e}"))?;
        Ok(s.map(|s| s.nonce))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Stands in for a graphics card: each launch takes `took`, and the nonce `answer` is
    /// found when a launch covers it. Every launch is written down.
    struct Fake {
        took: Duration,
        answer: Option<u64>,
        fail_after: Option<usize>,
        launches: Vec<(u64, u32, Instant)>,
        busy: Arc<AtomicUsize>,
        most_busy: Arc<AtomicUsize>,
        loaded: Option<u64>,
    }

    impl Fake {
        fn new(took_ms: u64, busy: &Arc<AtomicUsize>, most: &Arc<AtomicUsize>) -> Fake {
            Fake {
                took: Duration::from_millis(took_ms),
                answer: None,
                fail_after: None,
                launches: Vec::new(),
                busy: busy.clone(),
                most_busy: most.clone(),
                loaded: None,
            }
        }
    }

    impl Device for Fake {
        fn load_epoch(&mut self, _: &PowParams, cache: &Cache) -> Result<()> {
            let n = self.busy.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_busy.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(self.took);
            self.busy.fetch_sub(1, Ordering::SeqCst);
            self.loaded = Some(cache.epoch);
            Ok(())
        }

        fn search_checked(&mut self, job: &Job, count: u32, _: &Cache) -> Result<Option<u64>> {
            let n = self.busy.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_busy.fetch_max(n, Ordering::SeqCst);
            self.launches.push((job.start_nonce, count, Instant::now()));
            std::thread::sleep(self.took);
            self.busy.fetch_sub(1, Ordering::SeqCst);
            if self.fail_after.is_some_and(|k| self.launches.len() > k) {
                return Err(anyhow!("GPU result mismatch"));
            }
            Ok(self
                .answer
                .filter(|a| a.wrapping_sub(job.start_nonce) < count as u64))
        }
    }

    fn cache() -> Cache {
        Cache::new(&PowParams::DEVNET, &[7; 32], 0)
    }

    fn job(start: u64) -> Job {
        Job {
            header: [0; 8],
            target: [0; 4],
            start_nonce: start,
        }
    }

    fn cards(n: usize) -> Vec<Card> {
        (0..n)
            .map(|i| Card::new(format!("fake {i}"), None))
            .collect()
    }

    fn quiet(_: usize, _: &Card, _: &anyhow::Error) {}

    const FIXED: Launch = Launch {
        fixed: Some(1000),
        start: 0,
        tune: false,
    };

    /// A stop that comes `after` the round began.
    fn stop_after(after: Duration) -> impl Fn() -> bool + Sync {
        let t = Instant::now();
        move || t.elapsed() >= after
    }

    /// Four cards mine at the same time (not one after another), each on its own range,
    /// and every hash is counted for its card and in the total.
    #[test]
    fn every_device_mines_at_the_same_time_on_its_own_range() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..4).map(|_| Fake::new(20, &busy, &most)).collect();
        let cs = cards(4);
        let total = AtomicU64::new(0);
        let start = 0xffff_ff00_0000_0000;
        let r = search_all(
            &mut devs,
            &cs,
            &job(start),
            &cache(),
            FIXED,
            &total,
            &mut || false,
            &stop_after(Duration::from_millis(1500)),
            &quiet,
        )
        .unwrap();
        assert_eq!(r, None);
        assert_eq!(most.load(Ordering::SeqCst), 4, "all four ran at once");
        assert_eq!(
            busy.load(Ordering::SeqCst),
            0,
            "nothing runs after the round"
        );
        let mut sum = 0;
        for (i, (d, c)) in devs.iter().zip(&cs).enumerate() {
            assert!(d.launches.len() >= 5, "device {i}: {}", d.launches.len());
            let first = start.wrapping_add((i as u64) << RANGE_BITS);
            for (k, (s, n, _)) in d.launches.iter().enumerate() {
                assert_eq!(*n, 1000);
                assert_eq!(*s, first.wrapping_add(k as u64 * 1000), "contiguous");
            }
            let h = c.hashes.load(Ordering::Relaxed);
            assert_eq!(h, d.launches.len() as u64 * 1000);
            sum += h;
        }
        assert_eq!(total.load(Ordering::Relaxed), sum);
        // No two devices search the same nonce.
        let mut spans: Vec<(u64, u64)> = devs
            .iter()
            .flat_map(|d| d.launches.iter().map(|(s, n, _)| (*s, *n as u64)))
            .collect();
        spans.sort();
        for w in spans.windows(2) {
            assert!(w[0].0.wrapping_add(w[0].1) <= w[1].0, "{w:?}");
        }
    }

    /// The datasets of all cards are built at once.
    #[test]
    fn datasets_are_built_on_all_devices_at_once() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..3).map(|_| Fake::new(100, &busy, &most)).collect();
        let t = Instant::now();
        load_all(&mut devs, &cards(3), &PowParams::DEVNET, &cache(), &quiet).unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(290),
            "{:?}",
            t.elapsed()
        );
        assert_eq!(most.load(Ordering::SeqCst), 3);
        assert!(devs.iter().all(|d| d.loaded == Some(0)));
    }

    /// A solution on one card ends the round for all of them, and is what is returned.
    #[test]
    fn a_solution_ends_the_round_on_every_device() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..3).map(|_| Fake::new(10, &busy, &most)).collect();
        let want = (2u64 << RANGE_BITS) + 5_500;
        devs[2].answer = Some(want);
        let cs = cards(3);
        let t = Instant::now();
        let r = search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop_after(Duration::from_secs(20)),
            &quiet,
        )
        .unwrap();
        assert_eq!(r, Some(want));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(busy.load(Ordering::SeqCst), 0);
        assert_eq!(devs[2].launches.len(), 6, "found in its sixth launch");
    }

    /// A card that fails (here: a solution the CPU check refused) is taken out for the
    /// session and said once; the other cards mine on, in this round and the next ones.
    #[test]
    fn a_failing_device_is_dropped_and_the_others_mine_on() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..3).map(|_| Fake::new(10, &busy, &most)).collect();
        devs[1].fail_after = Some(3);
        let cs = cards(3);
        let told = Mutex::new(Vec::new());
        let tell = |i: usize, c: &Card, e: &anyhow::Error| {
            told.lock()
                .unwrap()
                .push((i, c.name.clone(), e.to_string()));
        };
        let round = |devs: &mut Vec<Fake>| {
            search_all(
                devs,
                &cs,
                &job(0),
                &cache(),
                FIXED,
                &AtomicU64::new(0),
                &mut || false,
                &stop_after(Duration::from_millis(1500)),
                &tell,
            )
        };
        assert_eq!(round(&mut devs).unwrap(), None, "the round went on");
        assert!(cs[1].failed() && !cs[0].failed() && !cs[2].failed());
        assert_eq!(devs[1].launches.len(), 4);
        // Sleeps of a slow test machine (10 ms each) may last several times as long.
        assert!(devs[0].launches.len() > 5 && devs[2].launches.len() > 5);
        {
            let t = told.lock().unwrap();
            assert_eq!(t.len(), 1);
            assert_eq!((t[0].0, t[0].1.as_str()), (1, "fake 1"));
            assert!(
                t[0].2.contains("fake 1") && t[0].2.contains("mismatch"),
                "{t:?}"
            );
        }
        // The next round leaves it out.
        devs.iter_mut().for_each(|d| d.launches.clear());
        assert_eq!(round(&mut devs).unwrap(), None);
        assert!(devs[1].launches.is_empty());
        assert!(!devs[0].launches.is_empty() && !devs[2].launches.is_empty());
        assert_eq!(told.lock().unwrap().len(), 1, "said once");
        // Its dataset is not built again either.
        devs.iter_mut().for_each(|d| d.loaded = None);
        load_all(&mut devs, &cs, &PowParams::DEVNET, &cache(), &tell).unwrap();
        assert_eq!(devs[1].loaded, None);
        assert_eq!((devs[0].loaded, devs[2].loaded), (Some(0), Some(0)));
        assert_eq!(busy.load(Ordering::SeqCst), 0);
    }

    /// When every card has failed, the error comes back and the miner ends as before.
    #[test]
    fn when_every_device_has_failed_the_error_is_returned() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..2).map(|_| Fake::new(10, &busy, &most)).collect();
        devs[0].fail_after = Some(2);
        devs[1].fail_after = Some(5);
        let cs = cards(2);
        let e = search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop_after(Duration::from_secs(20)),
            &quiet,
        )
        .unwrap_err();
        assert!(e.to_string().contains("fake 1"), "the last one: {e}");
        assert!(cs.iter().all(Card::failed));
        assert_eq!(busy.load(Ordering::SeqCst), 0);
        let again = search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop_after(Duration::from_secs(20)),
            &quiet,
        );
        assert!(again.is_err());
        assert!(load_all(&mut devs, &cs, &PowParams::DEVNET, &cache(), &quiet).is_err());
    }

    /// A card whose dataset cannot be built is dropped; the others mine.
    #[test]
    fn a_device_that_cannot_build_its_dataset_is_dropped() {
        struct NoMemory;
        impl Device for NoMemory {
            fn load_epoch(&mut self, _: &PowParams, _: &Cache) -> Result<()> {
                Err(anyhow!("out of memory"))
            }
            fn search_checked(&mut self, _: &Job, _: u32, _: &Cache) -> Result<Option<u64>> {
                panic!("a card without a dataset is not searched")
            }
        }
        let cs = cards(1);
        let mut devs = vec![NoMemory];
        let e = load_all(&mut devs, &cs, &PowParams::DEVNET, &cache(), &quiet).unwrap_err();
        assert!(e.to_string().contains("out of memory"), "{e}");
        assert!(cs[0].failed());
    }

    /// A panic on a device's thread counts as that device failing.
    #[test]
    fn a_panicking_device_counts_as_failed() {
        struct Panics;
        impl Device for Panics {
            fn load_epoch(&mut self, _: &PowParams, _: &Cache) -> Result<()> {
                Ok(())
            }
            fn search_checked(&mut self, _: &Job, _: u32, _: &Cache) -> Result<Option<u64>> {
                panic!("driver bug")
            }
        }
        let cs = cards(1);
        let e = search_all(
            &mut [Panics],
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop_after(Duration::from_secs(20)),
            &quiet,
        )
        .unwrap_err();
        assert!(e.to_string().contains("fake 0"), "{e}");
        assert!(cs[0].failed());
    }

    /// A stop lets each card finish the launch it runs and starts no other.
    #[test]
    fn a_stop_starts_no_further_launch() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..3).map(|_| Fake::new(30, &busy, &most)).collect();
        let cs = cards(3);
        let flag = AtomicBool::new(false);
        let begun = Instant::now();
        let stop = || {
            if begun.elapsed() >= Duration::from_millis(200) {
                flag.store(true, Ordering::SeqCst);
            }
            flag.load(Ordering::SeqCst)
        };
        let r = search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop,
            &quiet,
        )
        .unwrap();
        let ended = Instant::now();
        assert_eq!(r, None);
        assert_eq!(busy.load(Ordering::SeqCst), 0, "nothing runs on a card");
        assert!(ended - begun < Duration::from_millis(400));
        for d in &devs {
            let last = d.launches.last().unwrap().2;
            assert!(
                last - begun < Duration::from_millis(230),
                "{:?}",
                last - begun
            );
        }
    }

    /// New work from the node ends the round (asked every 2 s, while the cards mine on).
    #[test]
    fn stale_work_ends_the_round() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..2).map(|_| Fake::new(10, &busy, &most)).collect();
        let cs = cards(2);
        let mut asked = 0;
        let t = Instant::now();
        let r = search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || {
                asked += 1;
                true
            },
            &stop_after(Duration::from_secs(20)),
            &quiet,
        )
        .unwrap();
        assert_eq!(r, None);
        assert_eq!(asked, 1);
        let took = t.elapsed();
        assert!(took >= STALE_EVERY && took < STALE_EVERY * 2, "{took:?}");
        assert!(
            devs.iter().all(|d| d.launches.len() > 10),
            "mined while waiting"
        );
    }

    /// A card that waits to cool down gets no work; the others mine on.
    #[test]
    fn a_paused_card_gets_no_work() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut devs: Vec<Fake> = (0..3).map(|_| Fake::new(10, &busy, &most)).collect();
        let cs = cards(3);
        cs[1].paused.store(true, Ordering::Relaxed);
        search_all(
            &mut devs,
            &cs,
            &job(0),
            &cache(),
            FIXED,
            &AtomicU64::new(0),
            &mut || false,
            &stop_after(Duration::from_millis(250)),
            &quiet,
        )
        .unwrap();
        assert!(devs[1].launches.is_empty());
        assert_eq!(cs[1].hashes.load(Ordering::Relaxed), 0);
        assert!(!devs[0].launches.is_empty() && !devs[2].launches.is_empty());
    }

    /// Each card tunes its own launch size and keeps it for the next round; `--batch` wins.
    #[test]
    fn each_card_tunes_its_own_launch_size() {
        let (busy, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        // Launches that take 1 ms grow; ones that take 250 ms shrink.
        let mut devs = vec![Fake::new(1, &busy, &most), Fake::new(250, &busy, &most)];
        let cs = cards(2);
        let auto = Launch {
            fixed: None,
            start: 1 << 20,
            tune: true,
        };
        let run = |devs: &mut Vec<Fake>, l: Launch| {
            search_all(
                devs,
                &cs,
                &job(0),
                &cache(),
                l,
                &AtomicU64::new(0),
                &mut || false,
                &stop_after(Duration::from_millis(300)),
                &quiet,
            )
            .unwrap()
        };
        run(&mut devs, auto);
        let fast = cs[0].batch.load(Ordering::Relaxed);
        let slow = cs[1].batch.load(Ordering::Relaxed);
        assert!(fast > 1 << 20, "{fast}");
        assert!(slow < 1 << 20, "{slow}");
        assert_eq!(devs[1].launches[0].1, 1 << 20);
        devs.iter_mut().for_each(|d| d.launches.clear());
        run(&mut devs, auto);
        assert_eq!(devs[0].launches[0].1, fast, "kept from the last round");
        assert_eq!(devs[1].launches[0].1, slow);
        devs.iter_mut().for_each(|d| d.launches.clear());
        run(&mut devs, FIXED);
        assert!(devs.iter().all(|d| d.launches.iter().all(|l| l.1 == 1000)));
    }

    #[test]
    fn launch_sizes_stay_within_bounds() {
        let ms = Duration::from_millis;
        assert_eq!(tuned(1 << 22, ms(10)), 1 << 23);
        assert_eq!(tuned(1 << 22, ms(100)), 1 << 22);
        assert_eq!(tuned(1 << 22, ms(300)), 1 << 21);
        assert_eq!(tuned(1 << 28, ms(1)), 1 << 28);
        assert_eq!(tuned(1 << 16, ms(900)), 1 << 16);
    }

    #[test]
    fn readings_are_kept_in_tenths() {
        let c = Card::new("x", None);
        assert_eq!((c.temp_c(), c.power_w()), (None, None));
        c.set_reading(Some(63.0), Some(182.46));
        assert_eq!((c.temp_c(), c.power_w()), (Some(63.0), Some(182.5)));
        c.set_reading(Some(f64::NAN), Some(-1.0));
        assert_eq!((c.temp_c(), c.power_w()), (None, None));
    }
}
