//! NVIDIA GPU backend (CUDA driver API, loaded at runtime: no toolkit needed).
//! The kernel ships as PTX and is JIT-compiled by the driver for the installed GPU
//! (GTX 10 series and newer).
#![allow(unsafe_code)]

use crate::cpu::{Job, Solution};
use crate::{Cache, PowParams, hash_light, header_words};
use cudarc::driver::{
    CudaContext, CudaFunction, CudaModule, CudaSlice, CudaStream, LaunchConfig, PushKernelArg,
};
use cudarc::nvrtc::Ptx;
use rayon::prelude::*;
use std::sync::Arc;

const MAX_RESULTS: u32 = 8;
const BLOCK: u32 = 256;
/// Forces a kernel (`sm60` or `sm75`) instead of the one chosen by compute capability:
/// for testing the older PTX on a newer card.
pub const KERNEL_ENV: &str = "KRYPTON_CUDA_KERNEL";
/// Threads per hash: `1` (the classic kernel), `4` or `8` (the default).
pub const LANES_ENV: &str = "KRYPTON_CUDA_LANES";

/// How the search spreads one hash over threads. The lane kernels let 4 or 8 threads load
/// each 128-byte dataset pair together, one coalesced access instead of 8 scattered ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One thread per hash (the kernel up to 1.0.68): the fallback.
    Classic,
    Lanes4,
    Lanes8,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Classic, Mode::Lanes4, Mode::Lanes8];
    pub const DEFAULT: Mode = Mode::Lanes8;

    pub fn lanes(self) -> u32 {
        match self {
            Mode::Classic => 1,
            Mode::Lanes4 => 4,
            Mode::Lanes8 => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Classic => "classic",
            Mode::Lanes4 => "4 lanes",
            Mode::Lanes8 => "8 lanes",
        }
    }

    /// The search and hash-batch kernels.
    fn functions(self) -> (&'static str, &'static str) {
        match self {
            Mode::Classic => ("kh_search", "kh_hash_batch"),
            Mode::Lanes4 => ("kh_search_l4", "kh_hash_batch_l4"),
            Mode::Lanes8 => ("kh_search_l8", "kh_hash_batch_l8"),
        }
    }

    /// Threads per block, and the nonces a block hashes: with 8 lanes each thread still
    /// starts and ends the hash of its own nonce, and the 8 lanes run their 8 hashes in turn.
    fn block(self) -> (u32, u32) {
        match self {
            Mode::Classic | Mode::Lanes8 => (BLOCK, BLOCK),
            Mode::Lanes4 => (BLOCK, BLOCK / 4),
        }
    }

    /// The launch that hashes nonces `0..count` (of the start nonce), each exactly once:
    /// the kernels drop the indices from `count` on.
    fn launch(self, count: u32) -> LaunchConfig {
        let (threads, nonces) = self.block();
        LaunchConfig {
            grid_dim: (count.div_ceil(nonces), 1, 1),
            block_dim: (threads, 1, 1),
            shared_mem_bytes: 0,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Mode::ALL
            .into_iter()
            .find(|m| s.trim() == m.lanes().to_string())
    }

    /// The mode for the value of [`LANES_ENV`]: the default when it is unset or empty, and
    /// with a warning when it names no mode.
    pub fn select(forced: Option<&str>) -> (Self, Option<String>) {
        match forced.map(str::trim).filter(|s| !s.is_empty()) {
            None => (Mode::DEFAULT, None),
            Some(s) => match Mode::parse(s) {
                Some(m) => (m, None),
                None => (
                    Mode::DEFAULT,
                    Some(format!(
                        "{LANES_ENV}={} is not 1, 4 or 8: using {}",
                        shown(s),
                        Mode::DEFAULT.lanes()
                    )),
                ),
            },
        }
    }

    fn from_env() -> (Self, Option<String>) {
        Mode::select(std::env::var(LANES_ENV).ok().as_deref())
    }

    /// The mode to search again in after the CPU refused a solution found in this one; none
    /// for the classic kernel, whose mismatch is the card's fault.
    pub fn after_mismatch(self) -> Option<Mode> {
        (self != Mode::Classic).then_some(Mode::Classic)
    }
}

/// An environment variable's value as it may appear in the miner's output, which tools
/// such as Hive OS parse: printable ASCII without `|`, at most 16 characters.
fn shown(s: &str) -> String {
    let mut v: String = s
        .chars()
        .take(16)
        .map(|c| match c {
            ' '..='~' if c != '|' => c,
            _ => '?',
        })
        .collect();
    if s.chars().count() > 16 {
        v.push_str("...");
    }
    v
}

/// The PTX builds of `kernels/kryptohash.cu`, the same source with only `-arch` changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// `-arch=compute_60`: Pascal (GTX 10 series, P100) and Volta.
    Sm60,
    /// `-arch=compute_75`: Turing and newer.
    Sm75,
}

impl Kernel {
    pub const ALL: [Kernel; 2] = [Kernel::Sm60, Kernel::Sm75];

    pub fn name(self) -> &'static str {
        match self {
            Kernel::Sm60 => "sm60",
            Kernel::Sm75 => "sm75",
        }
    }

    fn ptx(self) -> &'static str {
        match self {
            Kernel::Sm60 => include_str!("../kernels/kryptohash_sm60.ptx"),
            Kernel::Sm75 => include_str!("../kernels/kryptohash.ptx"),
        }
    }

    /// The oldest compute capability the driver can compile this PTX for.
    pub fn min_capability(self) -> (i32, i32) {
        match self {
            Kernel::Sm60 => (6, 0),
            Kernel::Sm75 => (7, 5),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Kernel::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(s.trim()))
    }

    /// The kernel for a device of compute capability `cc`, or why it cannot mine with CUDA.
    pub fn for_capability(cc: (i32, i32)) -> Result<Self, String> {
        if cc >= Kernel::Sm75.min_capability() {
            Ok(Kernel::Sm75)
        } else if cc >= Kernel::Sm60.min_capability() {
            Ok(Kernel::Sm60)
        } else {
            Err(format!(
                "compute capability {}.{} is too old for the CUDA kernel (it needs 6.0, a GTX 10 series card, or newer); mine on this card with --backend opencl",
                cc.0, cc.1
            ))
        }
    }

    /// As [`Kernel::for_capability`], unless `forced` (the value of [`KERNEL_ENV`]) names
    /// a kernel, which is then used if the device can run it.
    pub fn select(cc: (i32, i32), forced: Option<&str>) -> Result<Self, String> {
        let Some(s) = forced.map(str::trim).filter(|s| !s.is_empty()) else {
            return Kernel::for_capability(cc);
        };
        let k = Kernel::parse(s)
            .ok_or_else(|| format!("{KERNEL_ENV}={}: use sm60 or sm75", shown(s)))?;
        let (major, minor) = k.min_capability();
        if cc < (major, minor) {
            return Err(format!(
                "{KERNEL_ENV}={} needs compute capability {major}.{minor} or newer; this card has {}.{}",
                shown(s),
                cc.0,
                cc.1
            ));
        }
        Ok(k)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("CUDA: {0}")]
    Cuda(String),
    #[error("GPU result mismatch: the GPU produced a hash that does not verify")]
    Mismatch,
}

fn e<E: std::fmt::Debug>(x: E) -> GpuError {
    GpuError::Cuda(format!("{x:?}"))
}

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub ordinal: usize,
    pub name: String,
    pub memory_bytes: usize,
    /// (major, minor)
    pub compute_capability: (i32, i32),
    /// The kernel this device mines with, or why it cannot mine with CUDA.
    pub kernel: Result<Kernel, String>,
}

impl DeviceInfo {
    fn of(ctx: &CudaContext, ordinal: usize) -> Result<Self, GpuError> {
        let cc = ctx.compute_capability().map_err(e)?;
        let forced = std::env::var(KERNEL_ENV).ok();
        Ok(DeviceInfo {
            ordinal,
            name: ctx.name().map_err(e)?,
            memory_bytes: ctx.total_mem().map_err(e)?,
            compute_capability: cc,
            kernel: Kernel::select(cc, forced.as_deref()),
        })
    }
}

pub fn devices() -> Result<Vec<DeviceInfo>, GpuError> {
    let n = std::panic::catch_unwind(CudaContext::device_count)
        .map_err(|_| GpuError::Cuda("NVIDIA driver library not found".into()))?
        .map_err(e)?;
    let mut v = Vec::new();
    for ordinal in 0..n as usize {
        let ctx = CudaContext::new(ordinal).map_err(e)?;
        v.push(DeviceInfo::of(&ctx, ordinal)?);
    }
    Ok(v)
}

/// A hash as a little-endian 256-bit integer, the form of a target.
fn limbs(h: &[u8; 32]) -> crate::U256 {
    std::array::from_fn(|i| u64::from_le_bytes(h[i * 8..i * 8 + 8].try_into().expect("8")))
}

fn load_module(ctx: &Arc<CudaContext>, kernel: Kernel) -> Result<Arc<CudaModule>, GpuError> {
    ctx.load_module(Ptx::from_src(kernel.ptx())).map_err(|x| {
        let m = format!("{x:?}");
        // The kernel is compiled by the driver (PTX JIT): a broken driver install fails
        // here while the card itself is listed fine.
        if m.contains("UNSUPPORTED_PTX_VERSION") {
            GpuError::Cuda(format!("{m}: the NVIDIA driver is too old for the mining kernel; install driver 520 or newer and try again"))
        } else if m.contains("JIT") || m.contains("PTX") || m.contains("INVALID_IMAGE") {
            GpuError::Cuda(format!("{m}: the NVIDIA driver could not compile the mining kernel; reinstall the driver (a clean install) and try again"))
        } else {
            GpuError::Cuda(m)
        }
    })
}

fn open(ordinal: usize) -> Result<(Arc<CudaContext>, DeviceInfo), GpuError> {
    let ctx = std::panic::catch_unwind(|| CudaContext::new(ordinal))
        .map_err(|_| GpuError::Cuda("NVIDIA driver library not found".into()))?
        .map_err(e)?;
    let info = DeviceInfo::of(&ctx, ordinal)?;
    Ok((ctx, info))
}

pub struct CudaMiner {
    pub info: DeviceInfo,
    pub kernel: Kernel,
    /// The search in use: [`LANES_ENV`] or the default, unless its self-test failed.
    pub mode: Mode,
    /// Why `mode` is not the one asked for (an invalid [`LANES_ENV`], a failed self-test, a
    /// refused solution).
    pub note: Option<String>,
    /// A switch to the classic kernel while mining, not told yet.
    switched: Option<String>,
    stream: Arc<CudaStream>,
    module: Arc<CudaModule>,
    f_dataset: CudaFunction,
    f_search: CudaFunction,
    f_batch: CudaFunction,
    dataset: Option<(u64, CudaSlice<u32>, u32)>,
    results: CudaSlice<u32>,
    header: CudaSlice<u32>,
    target: CudaSlice<u32>,
    cache_items: u32,
}

impl CudaMiner {
    /// The miner for device `ordinal`, with the kernel chosen for it ([`DeviceInfo::kernel`]).
    pub fn new(ordinal: usize) -> Result<Self, GpuError> {
        let (ctx, info) = open(ordinal)?;
        let kernel = info.kernel.clone().map_err(GpuError::Cuda)?;
        Self::load(ctx, info, kernel, Mode::from_env())
    }

    /// The miner for device `ordinal` with `kernel`, if the device can run it.
    pub fn with_kernel(ordinal: usize, kernel: Kernel) -> Result<Self, GpuError> {
        Self::with_kernel_mode(ordinal, kernel, Mode::from_env().0)
    }

    /// As [`CudaMiner::with_kernel`], searching in `mode` if its self-test passes.
    pub fn with_kernel_mode(ordinal: usize, kernel: Kernel, mode: Mode) -> Result<Self, GpuError> {
        let (ctx, mut info) = open(ordinal)?;
        info.kernel = Kernel::select(info.compute_capability, Some(kernel.name()));
        let kernel = info.kernel.clone().map_err(GpuError::Cuda)?;
        Self::load(ctx, info, kernel, (mode, None))
    }

    /// Whether device `ordinal` can mine: the driver compiles its kernel, but nothing runs on
    /// the card (no self-test, no dataset), so it can be asked while the card mines.
    pub fn probe(ordinal: usize) -> Result<DeviceInfo, GpuError> {
        let (ctx, info) = open(ordinal)?;
        let kernel = info.kernel.clone().map_err(GpuError::Cuda)?;
        let module = load_module(&ctx, kernel)?;
        module.load_function("kh_dataset").map_err(e)?;
        for m in Mode::ALL {
            let (search, batch) = m.functions();
            module.load_function(search).map_err(e)?;
            module.load_function(batch).map_err(e)?;
        }
        Ok(info)
    }

    fn load(
        ctx: Arc<CudaContext>,
        info: DeviceInfo,
        kernel: Kernel,
        (mode, note): (Mode, Option<String>),
    ) -> Result<Self, GpuError> {
        let module = load_module(&ctx, kernel)?;
        let stream = ctx.default_stream();
        let results = stream
            .alloc_zeros::<u32>(1 + 2 * MAX_RESULTS as usize)
            .map_err(e)?;
        let header = stream.alloc_zeros::<u32>(8).map_err(e)?;
        let target = stream.alloc_zeros::<u32>(8).map_err(e)?;
        let (search, batch) = Mode::Classic.functions();
        let mut m = Self {
            info,
            kernel,
            mode: Mode::Classic,
            note,
            switched: None,
            f_dataset: module.load_function("kh_dataset").map_err(e)?,
            f_search: module.load_function(search).map_err(e)?,
            f_batch: module.load_function(batch).map_err(e)?,
            module,
            stream,
            dataset: None,
            results,
            header,
            target,
            cache_items: 0,
        };
        if mode != Mode::Classic
            && let Err(why) = m.set_mode(mode).and_then(|()| m.self_test())
        {
            m.set_mode(Mode::Classic)?;
            m.note = Some(format!(
                "the {} kernel failed its self-test ({why}): using the classic kernel",
                mode.name()
            ));
        }
        if let Some(n) = &m.note {
            tracing::warn!("CUDA {} ({}): {n}", m.info.ordinal, m.info.name);
        }
        tracing::info!(
            "CUDA {} ({}): compute capability {}.{}, kernel {}, {}",
            m.info.ordinal,
            m.info.name,
            m.info.compute_capability.0,
            m.info.compute_capability.1,
            kernel.name(),
            m.mode.name()
        );
        Ok(m)
    }

    fn set_mode(&mut self, mode: Mode) -> Result<(), GpuError> {
        let (search, batch) = mode.functions();
        self.f_search = self.module.load_function(search).map_err(e)?;
        self.f_batch = self.module.load_function(batch).map_err(e)?;
        self.mode = mode;
        Ok(())
    }

    /// Hashes nonces of a small dataset in the current mode and compares them with the CPU,
    /// then searches them for the lowest of those hashes, and with a target every hash meets.
    fn self_test(&mut self) -> Result<(), GpuError> {
        let p = PowParams::DEVNET;
        let cache = Cache::new(&p, &[0x5a; 32], 0);
        let r = self.prepare(&p, &cache).and_then(|()| {
            let pairs = p.dataset_pairs(0);
            let hdr = [0xc3u8; 32];
            let hw = header_words(&hdr);
            // Several blocks in every mode and not a whole number of them, across the 32-bit
            // boundary of the nonce.
            let (start, count) = ((1u64 << 32) - 301, 645u32);
            let cpu: Vec<[u8; 32]> = (0..count as u64)
                .into_par_iter()
                .map(|i| hash_light(&cache, pairs, &hw, start + i))
                .collect();
            let gpu = self.hash_batch(&hdr, start, count)?;
            if let Some(i) = (0..cpu.len()).find(|&i| gpu.get(i) != Some(&cpu[i])) {
                return Err(GpuError::Cuda(format!(
                    "nonce {} hashes differently",
                    start + i as u64
                )));
            }
            let (low, n) = (start..)
                .zip(&cpu)
                .map(|(n, h)| (limbs(h), n))
                .min_by_key(|(l, _)| [l[3], l[2], l[1], l[0]])
                .expect("hashes");
            let mut job = Job {
                header: hw,
                target: low,
                start_nonce: start,
            };
            let found = self.search(&job, count)?;
            if found != [n] {
                return Err(GpuError::Cuda(format!(
                    "the search found {found:?} instead of nonce {n}"
                )));
            }
            job.target = [u64::MAX; 4];
            let found = self.launch_search(&job, count)?[0];
            if found != count {
                return Err(GpuError::Cuda(format!(
                    "{found} of {count} nonces searched"
                )));
            }
            Ok(())
        });
        self.dataset = None;
        self.cache_items = 0;
        r
    }

    pub fn epoch(&self) -> Option<u64> {
        self.dataset.as_ref().map(|d| d.0)
    }

    /// Builds the epoch dataset on the GPU from the (CPU-generated) cache.
    pub fn prepare(&mut self, params: &PowParams, cache: &Cache) -> Result<(), GpuError> {
        if self.epoch() == Some(cache.epoch) {
            return Ok(());
        }
        self.dataset = None;
        let items = params.dataset_items(cache.epoch) as u32;
        let cache_dev = self.stream.clone_htod(&cache.words()).map_err(e)?;
        let mut ds = self
            .stream
            .alloc_zeros::<u32>(items as usize * 16)
            .map_err(e)?;
        let n = cache.items.len() as u32;
        let chunk: u32 = 1 << 18;
        let mut start = 0u32;
        while start < items {
            let count = chunk.min(items - start);
            let cfg = LaunchConfig {
                grid_dim: (count.div_ceil(BLOCK), 1, 1),
                block_dim: (BLOCK, 1, 1),
                shared_mem_bytes: 0,
            };
            let mut b = self.stream.launch_builder(&self.f_dataset);
            b.arg(&cache_dev)
                .arg(&n)
                .arg(&mut ds)
                .arg(&start)
                .arg(&count);
            unsafe { b.launch(cfg) }.map_err(e)?;
            start += count;
        }
        self.stream.synchronize().map_err(e)?;
        self.cache_items = n;
        self.dataset = Some((cache.epoch, ds, items / 2));
        Ok(())
    }

    /// Searches `count` nonces starting at `job.start_nonce`.
    pub fn search(&mut self, job: &Job, count: u32) -> Result<Vec<u64>, GpuError> {
        let r = self.launch_search(job, count)?;
        let found = (r[0] as usize).min(MAX_RESULTS as usize);
        Ok((0..found)
            .map(|i| r[1 + 2 * i] as u64 | ((r[2 + 2 * i] as u64) << 32))
            .collect())
    }

    /// The results buffer after a search: the number of hashes that met the target, then
    /// the first [`MAX_RESULTS`] of their nonces.
    fn launch_search(&mut self, job: &Job, count: u32) -> Result<Vec<u32>, GpuError> {
        let (_, ds, pairs) = self
            .dataset
            .as_ref()
            .ok_or(GpuError::Cuda("dataset not prepared".into()))?;
        let pairs = *pairs;
        if count == 0 {
            return Ok(vec![0; 1 + 2 * MAX_RESULTS as usize]);
        }
        let tgt: Vec<u32> = job
            .target
            .iter()
            .flat_map(|l| [*l as u32, (*l >> 32) as u32])
            .collect();
        self.stream
            .memcpy_htod(&job.header, &mut self.header)
            .map_err(e)?;
        self.stream.memcpy_htod(&tgt, &mut self.target).map_err(e)?;
        self.stream.memset_zeros(&mut self.results).map_err(e)?;
        let max = MAX_RESULTS;
        let mut b = self.stream.launch_builder(&self.f_search);
        b.arg(ds)
            .arg(&pairs)
            .arg(&self.header)
            .arg(&self.target)
            .arg(&job.start_nonce)
            .arg(&count)
            .arg(&mut self.results)
            .arg(&max);
        unsafe { b.launch(self.mode.launch(count)) }.map_err(e)?;
        self.stream.clone_dtoh(&self.results).map_err(e)
    }

    /// Search and re-verify every candidate on the CPU with the light algorithm. A solution
    /// the CPU refuses from a lane kernel switches this card to the classic kernel, which
    /// searches the same nonces again ([`CudaMiner::take_switch`] tells of it once).
    pub fn search_verified(
        &mut self,
        job: &Job,
        count: u32,
        cache: &Cache,
    ) -> Result<Option<Solution>, GpuError> {
        if self.epoch() != Some(cache.epoch) {
            return Err(GpuError::Cuda(format!(
                "the dataset on the card is not for epoch {}",
                cache.epoch
            )));
        }
        let r = self.verified_once(job, count, cache);
        if !matches!(r, Err(GpuError::Mismatch)) {
            return r;
        }
        let Some(next) = self.mode.after_mismatch() else {
            return r;
        };
        let note = format!(
            "the {} kernel found a solution the processor refused: using the {} kernel",
            self.mode.name(),
            next.name()
        );
        self.set_mode(next)?;
        tracing::warn!("CUDA {} ({}): {note}", self.info.ordinal, self.info.name);
        self.note = Some(note.clone());
        self.switched = Some(note);
        self.verified_once(job, count, cache)
    }

    /// The note of a switch to the classic kernel while mining, the first time it is asked.
    pub fn take_switch(&mut self) -> Option<String> {
        self.switched.take()
    }

    fn verified_once(
        &mut self,
        job: &Job,
        count: u32,
        cache: &Cache,
    ) -> Result<Option<Solution>, GpuError> {
        let pairs = self.dataset.as_ref().map(|d| d.2).unwrap_or(0);
        let Some(&nonce) = self.search(job, count)?.first() else {
            return Ok(None);
        };
        let h = hash_light(cache, pairs, &job.header, nonce);
        if crate::hash_le_cmp_target(&h, &job.target) {
            Ok(Some(Solution { nonce, hash: h }))
        } else {
            Err(GpuError::Mismatch)
        }
    }

    /// Hashes `count` consecutive nonces (self-test against the CPU implementation).
    pub fn hash_batch(
        &mut self,
        header: &[u8; 32],
        start: u64,
        count: u32,
    ) -> Result<Vec<[u8; 32]>, GpuError> {
        let (_, ds, pairs) = self
            .dataset
            .as_ref()
            .ok_or(GpuError::Cuda("dataset not prepared".into()))?;
        let pairs = *pairs;
        if count == 0 {
            return Ok(Vec::new());
        }
        let hw = header_words(header);
        self.stream.memcpy_htod(&hw, &mut self.header).map_err(e)?;
        let mut out = self
            .stream
            .alloc_zeros::<u32>(count as usize * 8)
            .map_err(e)?;
        let mut b = self.stream.launch_builder(&self.f_batch);
        b.arg(ds)
            .arg(&pairs)
            .arg(&self.header)
            .arg(&start)
            .arg(&count)
            .arg(&mut out);
        unsafe { b.launch(self.mode.launch(count)) }.map_err(e)?;
        let v = self.stream.clone_dtoh(&out).map_err(e)?;
        Ok(v.chunks(8)
            .map(|c| {
                let mut h = [0u8; 32];
                for (i, w) in c.iter().enumerate() {
                    h[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
                }
                h
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_matches_cpu() {
        let Ok(devs) = devices() else { return };
        if devs.is_empty() {
            return;
        }
        let p = PowParams::DEVNET;
        let cache = Cache::new(&p, &[8; 32], 0);
        let mut m = CudaMiner::new(0).unwrap();
        m.prepare(&p, &cache).unwrap();
        let hdr = [0x42u8; 32];
        let gpu = m.hash_batch(&hdr, 1000, 64).unwrap();
        let pairs = p.dataset_pairs(0);
        for (k, g) in gpu.iter().enumerate() {
            assert_eq!(
                *g,
                hash_light(&cache, pairs, &header_words(&hdr), 1000 + k as u64),
                "nonce {}",
                1000 + k
            );
        }
        let job = Job {
            header: header_words(&hdr),
            target: crate::target_from_difficulty(2000),
            start_nonce: 0,
        };
        let sol = m
            .search_verified(&job, 1 << 16, &cache)
            .unwrap()
            .expect("solution within 65536 nonces");
        assert!(crate::meets_difficulty(&sol.hash, 2000));
    }

    /// Every PTX in every mode on every device that can run it, against the CPU. It runs
    /// kernels on the GPU, so only when asked: `cargo test -p krypton-pow --features cuda --
    /// --ignored`.
    #[test]
    #[ignore = "runs on the GPU"]
    fn each_kernel_matches_cpu() {
        let Ok(devs) = devices() else { return };
        let p = PowParams::DEVNET;
        let cache = Cache::new(&p, &[8; 32], 0);
        let pairs = p.dataset_pairs(0);
        let hdr = [0x42u8; 32];
        let hw = header_words(&hdr);
        // The 6 lowest hashes of `span` nonces from `base` are the only ones that meet
        // `target`; the searches below cut the range right before and after them.
        let (base, span) = ((7u64 << 32) - 2500, 5000u32);
        let mut by_hash: Vec<(crate::U256, u64)> = (0..span as u64)
            .map(|i| {
                let l = limbs(&hash_light(&cache, pairs, &hw, base + i));
                ([l[3], l[2], l[1], l[0]], base + i)
            })
            .collect();
        by_hash.sort();
        let mut planted: Vec<u64> = by_hash[..6].iter().map(|x| x.1).collect();
        planted.sort();
        let target = limbs(&hash_light(&cache, pairs, &hw, by_hash[5].1));
        let mut cuts: Vec<u64> = planted.iter().flat_map(|&n| [n, n + 1]).collect();
        cuts.extend([base, base + span as u64, 7 << 32]);
        cuts.sort();
        cuts.dedup();
        for d in &devs {
            for k in Kernel::ALL {
                if d.compute_capability < k.min_capability() {
                    eprintln!("CUDA {} {}: {} skipped", d.ordinal, d.name, k.name());
                    continue;
                }
                for mode in Mode::ALL {
                    let tag = format!("CUDA {} {} {} {}", d.ordinal, d.name, k.name(), mode.name());
                    let mut m = CudaMiner::with_kernel_mode(d.ordinal, k, mode).unwrap();
                    assert_eq!((m.kernel, m.mode, &m.note), (k, mode, &None), "{tag}");
                    m.prepare(&p, &cache).unwrap();
                    // Consecutive launches of partial blocks, one across the 32-bit
                    // boundary of the nonce: every nonce hashed once, in order.
                    for (start, counts) in [
                        (1000u64, &[300u32, 1, 77, 31, 33][..]),
                        ((1 << 32) - 45, &[64, 7][..]),
                    ] {
                        let mut n = start;
                        for &count in counts {
                            let gpu = m.hash_batch(&hdr, n, count).unwrap();
                            assert_eq!(gpu.len(), count as usize, "{tag}");
                            for g in gpu {
                                assert_eq!(
                                    g,
                                    hash_light(&cache, pairs, &hw, n),
                                    "{tag}: nonce {n}"
                                );
                                n += 1;
                            }
                        }
                    }
                    let mut found = Vec::new();
                    for w in cuts.windows(2) {
                        let job = Job {
                            header: hw,
                            target,
                            start_nonce: w[0],
                        };
                        found.extend(m.search(&job, (w[1] - w[0]) as u32).unwrap());
                    }
                    found.sort();
                    assert_eq!(found, planted, "{tag}");
                    // Every nonce meets this target: the count is exact for any size.
                    for count in [1u32, 31, 32, 33, 255, 257, 1000] {
                        let job = Job {
                            header: hw,
                            target: [u64::MAX; 4],
                            start_nonce: (1 << 32) - 100,
                        };
                        assert_eq!(m.launch_search(&job, count).unwrap()[0], count, "{tag}");
                    }
                    let job = Job {
                        header: hw,
                        target: crate::target_from_difficulty(2000),
                        start_nonce: 7 << 32,
                    };
                    let sol = m.search_verified(&job, 1 << 16, &cache).unwrap();
                    let sol = sol.unwrap_or_else(|| panic!("{tag}: no solution in 65536 nonces"));
                    assert!(crate::meets_difficulty(&sol.hash, 2000), "{tag}");
                    assert_eq!((m.mode, m.take_switch()), (mode, None), "{tag}");
                    let other = Cache::new(&p, &[8; 32], 1);
                    assert!(m.search_verified(&job, 1, &other).is_err(), "{tag}");
                    eprintln!("{tag}: matches the CPU");
                }
            }
        }
    }

    #[test]
    fn lanes_from_the_environment() {
        assert_eq!(Mode::select(None), (Mode::Lanes8, None));
        assert_eq!(Mode::select(Some(" ")), (Mode::Lanes8, None));
        assert_eq!(Mode::select(Some("1")), (Mode::Classic, None));
        assert_eq!(Mode::select(Some(" 4 ")), (Mode::Lanes4, None));
        assert_eq!(Mode::select(Some("8")), (Mode::Lanes8, None));
        for bad in ["2", "16", "0", "-8", "eight", "8 lanes"] {
            let (m, warn) = Mode::select(Some(bad));
            assert_eq!(m, Mode::DEFAULT, "{bad}");
            let warn = warn.unwrap();
            assert!(warn.contains(LANES_ENV) && warn.contains(bad), "{warn}");
        }
        let (_, warn) = Mode::select(Some("8|x\u{1b}[2J\né 0123456789abcdef"));
        let warn = warn.unwrap();
        assert_eq!(
            warn,
            "KRYPTON_CUDA_LANES=8?x?[2J?? 012345... is not 1, 4 or 8: using 8"
        );
        assert!(warn.chars().all(|c| (' '..='~').contains(&c) && c != '|'));
        let e = Kernel::select((12, 0), Some("sm|61\r\nHASHRATE 1 TH/s")).unwrap_err();
        assert!(
            !e.contains('|') && !e.contains('\n') && !e.contains("TH/s"),
            "{e}"
        );
    }

    #[test]
    fn a_refused_solution_falls_back_to_the_classic_kernel_once() {
        assert_eq!(Mode::Lanes8.after_mismatch(), Some(Mode::Classic));
        assert_eq!(Mode::Lanes4.after_mismatch(), Some(Mode::Classic));
        assert_eq!(Mode::Classic.after_mismatch(), None);
    }

    #[test]
    fn launches_cover_each_nonce_once() {
        for mode in Mode::ALL {
            let (threads, nonces) = mode.block();
            assert_eq!(threads % 32, 0, "whole warps");
            // As the kernels index nonces: one per thread, or (4 lanes) one per group.
            let per_thread = matches!(mode, Mode::Classic | Mode::Lanes8);
            assert_eq!(threads, nonces * if per_thread { 1 } else { 4 }, "{mode:?}");
            for count in [
                1u32,
                7,
                31,
                32,
                33,
                255,
                256,
                257,
                1 << 16,
                (1 << 28) + 3,
                u32::MAX,
            ] {
                let cfg = mode.launch(count);
                let grid = cfg.grid_dim.0 as u64;
                assert_eq!(cfg.block_dim, (threads, 1, 1));
                assert!(grid * nonces as u64 >= count as u64, "{mode:?} {count}");
                assert!(
                    (grid - 1) * (nonces as u64) < count as u64,
                    "{mode:?} {count}"
                );
                assert!(grid < 1 << 31, "{mode:?} {count}");
            }
        }
    }

    #[test]
    fn kernel_by_compute_capability() {
        let ok = |cc| Kernel::for_capability(cc).unwrap();
        assert_eq!(ok((6, 0)), Kernel::Sm60);
        assert_eq!(ok((6, 1)), Kernel::Sm60);
        assert_eq!(ok((6, 2)), Kernel::Sm60);
        assert_eq!(ok((7, 0)), Kernel::Sm60);
        assert_eq!(ok((7, 2)), Kernel::Sm60);
        assert_eq!(ok((7, 5)), Kernel::Sm75);
        assert_eq!(ok((8, 6)), Kernel::Sm75);
        assert_eq!(ok((12, 0)), Kernel::Sm75);
        for cc in [(5, 3), (5, 2), (3, 5)] {
            let e = Kernel::for_capability(cc).unwrap_err();
            assert!(e.contains("needs 6.0") && e.contains("opencl"), "{e}");
        }
        assert_eq!(Kernel::select((12, 0), Some("sm60")), Ok(Kernel::Sm60));
        assert_eq!(Kernel::select((12, 0), Some(" SM60 ")), Ok(Kernel::Sm60));
        assert_eq!(Kernel::select((6, 1), Some("")), Ok(Kernel::Sm60));
        assert_eq!(Kernel::select((8, 9), None), Ok(Kernel::Sm75));
        assert!(Kernel::select((6, 1), Some("sm75")).is_err());
        assert!(Kernel::select((5, 2), Some("sm60")).is_err());
        assert!(Kernel::select((12, 0), Some("sm61")).is_err());
        assert!(Kernel::select((12, 0), Some("sm90")).is_err());
    }

    #[test]
    fn both_ptx_builds_differ_only_in_target() {
        let lines = |k: Kernel| {
            k.ptx()
                .lines()
                .filter(|l| !l.starts_with(".target"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(lines(Kernel::Sm60), lines(Kernel::Sm75));
        assert!(Kernel::Sm60.ptx().contains("\n.target sm_60"));
        assert!(Kernel::Sm75.ptx().contains("\n.target sm_75"));
    }
}
