//! krypton-miner: mines Genoryn Krypton on the CPU or on GPUs (CUDA / OpenCL).
//!
//! The miner never needs a wallet or keys: it asks a node for work paying to your
//! address, searches nonces against the share target, and submits every share.
//! Rewards are proportional to the shares you find (see docs/spec/rewards.md), so
//! the miner must stay online to deliver them. Every GPU solution is re-verified on
//! the CPU before submission. Several GPUs mine at the same time, one thread each.

mod rig;
mod temps;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use krypton_pow::cpu::{self, Job};
use krypton_pow::{Cache, Dataset, PowParams};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The most a node's answer may be: a mining job is a few kilobytes.
const MAX_ANSWER: u64 = 4 << 20;

/// Set when the miner was asked to stop (`--stdin-control`): the search ends after the
/// launch that is running, the devices are released in order and the process ends by
/// itself. A process that is killed in the middle of a GPU launch leaves the driver to tear
/// the work down, and on a desktop the same card draws the screen.
static STOP: AtomicBool = AtomicBool::new(false);

fn stopping() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Whether a line on standard input asks the miner to stop.
fn stop_line(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case("stop")
}

/// How long a stop may take before the process ends anyway when no device is busy (a
/// node that does not answer, a dataset that is being built on the CPU): ending then
/// harms nothing, and the caller is not kept waiting.
const STOP_PATIENCE: Duration = Duration::from_secs(3);

/// How long a stop waits for a device that is busy (the dataset is being built on the
/// graphics card: seconds). Ending in the middle of that is what stopping in order is
/// there to avoid; the limit is for a driver that hangs.
const DEVICE_PATIENCE: Duration = Duration::from_secs(10);

/// How many threads are in a call that works on a device: a launch, building the dataset,
/// releasing the device (each GPU has a thread of its own).
static ON_DEVICE: AtomicUsize = AtomicUsize::new(0);

/// Marks the time spent in such a call.
struct OnDevice;

impl OnDevice {
    fn enter() -> OnDevice {
        ON_DEVICE.fetch_add(1, Ordering::Relaxed);
        OnDevice
    }
}

impl Drop for OnDevice {
    fn drop(&mut self) {
        ON_DEVICE.fetch_sub(1, Ordering::Relaxed);
    }
}

fn on_device() -> bool {
    ON_DEVICE.load(Ordering::Relaxed) > 0
}

/// Whether a miner that was asked to stop this long ago ends now, by itself having failed
/// to: after the patience when no device is busy, and when one is, only at the limit.
fn give_up(waited: Duration, on_device: bool) -> bool {
    waited >= STOP_PATIENCE && (!on_device || waited >= DEVICE_PATIENCE)
}

/// Reads standard input for the line `stop`. The end of the input is not a stop: a miner
/// started without a terminal (a rig, a service) has none, and keeps mining.
fn watch_stdin() {
    std::thread::spawn(|| {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) if stop_line(&line) => break,
                Ok(_) => {}
            }
        }
        STOP.store(true, Ordering::Relaxed);
        // The main thread ends the process itself as soon as it is back in its loop. Still
        // here after the patience: it waits for the node or builds a dataset on the CPU,
        // and ending now harms nothing. A device that is busy is waited for.
        let asked = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if give_up(asked.elapsed(), on_device()) {
                std::process::exit(0);
            }
        }
    });
}

/// A node's answer as JSON, read only up to [`MAX_ANSWER`].
fn answer(r: reqwest::blocking::Response) -> Result<Value> {
    use std::io::Read;
    let mut b = Vec::new();
    r.take(MAX_ANSWER + 1).read_to_end(&mut b)?;
    anyhow::ensure!(
        b.len() as u64 <= MAX_ANSWER,
        "the node's answer is too large"
    );
    Ok(serde_json::from_slice(&b)?)
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Backend {
    /// Use every NVIDIA GPU (CUDA), else OpenCL GPUs, else the CPU
    Auto,
    Cpu,
    /// NVIDIA GPUs, GTX 10 series and newer
    Cuda,
    Opencl,
}

#[derive(Parser, Debug)]
#[command(
    name = "krypton-miner",
    version,
    about = "Genoryn Krypton miner (CPU or GPU)"
)]
struct Args {
    /// Node API URL
    #[arg(long, default_value = "http://127.0.0.1:30334", env = "KRYPTON_NODE")]
    node: String,
    /// Payout address: the full gnr1... address, or its short form gnrs1... (resolved
    /// through the node and checked against its hash here)
    #[arg(long, env = "KRYPTON_MINER_ADDRESS")]
    address: Option<String>,
    /// Read the payout address from a file
    #[arg(long)]
    address_file: Option<std::path::PathBuf>,
    #[arg(long, value_enum, default_value_t = Backend::Auto)]
    backend: Backend,
    /// CPU threads (default: from --max-cpu)
    #[arg(long)]
    threads: Option<usize>,
    /// Upper bound on CPU usage in percent when mining on the CPU
    #[arg(long, default_value_t = 100)]
    max_cpu: u32,
    /// GPU device indices (default: all)
    #[arg(long, value_delimiter = ',')]
    devices: Vec<usize>,
    /// Nonces per GPU launch (auto-tuned when omitted)
    #[arg(long)]
    batch: Option<u32>,
    /// Pause a GPU that reaches this temperature in °C until it is 5 °C cooler (0: no
    /// limit, else 50 to 100). NVIDIA cards only (read with nvidia-smi); no setting of a
    /// card is changed
    #[arg(long, default_value_t = 0, value_parser = temps::parse_limit)]
    max_temp: u32,
    /// Print machine-readable JSON status lines
    #[arg(long)]
    json: bool,
    /// List devices and exit
    #[arg(long)]
    list_devices: bool,
    /// End cleanly when the line `stop` arrives on standard input: the search ends after
    /// the launch that is running and the graphics card is released in order (the wallet
    /// stops its miner this way)
    #[arg(long)]
    stdin_control: bool,
}

struct Shared {
    hashes: AtomicU64,
    accepted: AtomicU64,
    shares: AtomicU64,
    rejected: AtomicU64,
    height: AtomicU64,
    /// When the node last accepted a share or block (unix seconds; 0: not yet).
    last_share: AtomicU64,
    /// One per device the engine mines on (the CPU: one).
    cards: Vec<rig::Card>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The full address behind the short address `short`, as a node's directory returned it
/// (`full`). The short form is a hash of the full address, so nothing a node returns can
/// stand in for another address.
fn checked_full(short: &str, full: &str) -> Result<String> {
    use krypton_core::address::Address;
    let (network, id) = Address::parse_short(short).map_err(|e| anyhow::anyhow!("{e}"))?;
    let a = Address::decode(full).map_err(|e| anyhow::anyhow!("payout address: {e}"))?;
    if a.short_id() != id || a.network != network {
        bail!("the node returned another address for {short}: refusing to mine");
    }
    Ok(a.encode())
}

/// The payout address to mine to: a full address as given, or the full address of a short
/// one, from the node's directory (waiting for the node if it cannot be reached yet).
fn payout_address(input: &str, base: &str, http: &reqwest::blocking::Client) -> Result<String> {
    let s = input.trim();
    if krypton_core::address::Address::parse_short(s).is_err() {
        krypton_core::address::Address::decode(s)
            .map_err(|e| anyhow::anyhow!("payout address: {e}"))?;
        return Ok(s.to_string());
    }
    loop {
        let r = http.get(format!("{base}/v1/address/{s}")).send();
        match r {
            Ok(r) if r.status().as_u16() == 404 => bail!(
                "the node does not know the short address {s}: open the wallet once while it is online (it publishes the address), or pass the full address"
            ),
            Ok(r) if r.status().is_success() => {
                let v = answer(r)?;
                return checked_full(s, v["address"].as_str().context("node answer")?);
            }
            Ok(r) => eprintln!("waiting for node: {}", r.status()),
            Err(e) => eprintln!("waiting for node: {e}"),
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[derive(Clone)]
struct Work {
    job_id: u64,
    height: u64,
    pow_hash: [u8; 32],
    share_difficulty: u128,
    epoch: u64,
    chain_seed: [u8; 32],
    params: PowParams,
}

/// Network figures for the share-of-network estimate.
#[derive(Default, Clone, Copy)]
struct NetView {
    hashrate: f64,
    subsidy: u64,
    unpaid: u64,
}

/// Turns a node's template into work, trusting nothing but the job number: the header
/// must pay `address`, and the hash to grind, the share target, the epoch and the chain
/// are all derived from that header and from the address's own network. A node can
/// therefore not make this miner work for someone else, on another chain, or on a
/// made-up epoch.
fn verify_work(v: &Value, address: &str) -> Result<Work> {
    use krypton_core::address::Address;
    use krypton_core::types::BlockHeader;
    let addr = Address::decode(address).map_err(|e| anyhow::anyhow!("payout address: {e}"))?;
    let chain = addr.network.params();
    let owner = addr.owner_bytes();
    let raw = hex::decode(v["header"].as_str().context(
        "the node does not show whom its work pays: update the node to 1.0.38 or later",
    )?)?;
    let header = BlockHeader::from_bytes(&raw).map_err(|e| anyhow::anyhow!("header: {e}"))?;
    if header.miner != owner {
        bail!("the node's work pays another address: refusing to mine it");
    }
    if header.height == 0 || header.nonce != 0 {
        bail!("the node sent a malformed header");
    }
    // A height the network cannot have reached (blocks every 60 s on average; twice as fast
    // is already implausible): its epoch would make this miner build a huge dataset for
    // nothing.
    let elapsed = krypton_core::now().saturating_sub(chain.genesis_time);
    let plausible = elapsed / (krypton_core::difficulty::TARGET_SPACING / 2) + 1_000;
    if header.height > plausible {
        bail!("the node's work is for a height the network cannot have reached yet");
    }
    if let Some(n) = v["network"].as_str()
        && n != addr.network.as_str()
    {
        bail!(
            "the node is on {n}, but your address is for {}",
            addr.network.as_str()
        );
    }
    Ok(Work {
        job_id: v["job_id"].as_u64().context("job_id")?,
        height: header.height,
        pow_hash: header.pow_hash(),
        share_difficulty: krypton_core::reward::share_difficulty(header.difficulty),
        epoch: krypton_pow::epoch_of(header.height),
        chain_seed: krypton_core::consensus::genesis_block(&chain).hash(),
        params: chain.pow,
    })
}

struct Client {
    base: String,
    http: reqwest::blocking::Client,
    address: String,
}

impl Client {
    fn template(&self) -> Result<Work> {
        let r = self
            .http
            .post(format!("{}/v1/mining/template", self.base))
            .json(&json!({"address": self.address}))
            .send()?;
        let status = r.status();
        let v = answer(r)?;
        if !status.is_success() {
            bail!("node: {}", clean(v["error"].as_str().unwrap_or("error")));
        }
        verify_work(&v, &self.address)
    }
    fn submit(&self, job_id: u64, nonce: u64) -> Result<Value> {
        let r = self
            .http
            .post(format!("{}/v1/mining/submit", self.base))
            .json(&json!({"job_id": job_id, "nonce": nonce}))
            .send()?;
        answer(r)
    }
    fn net_view(&self) -> Result<NetView> {
        let i = answer(self.http.get(format!("{}/v1/info", self.base)).send()?)?;
        let m = answer(
            self.http
                .get(format!("{}/v1/miner/{}", self.base, self.address))
                .send()?,
        )?;
        Ok(NetView {
            hashrate: i["hashrate"].as_f64().unwrap_or(0.0),
            subsidy: i["next_subsidy"].as_u64().unwrap_or(0),
            unpaid: m["unpaid"].as_u64().unwrap_or(0),
        })
    }
}

/// (fraction of network hashrate, expected GNR per day) for a miner at `rate` H/s.
fn expected(rate: f64, net: &NetView) -> (f64, f64) {
    let total = net.hashrate.max(rate);
    if total <= 0.0 {
        return (0.0, 0.0);
    }
    let frac = (rate / total).clamp(0.0, 1.0);
    (frac, frac * 1440.0 * net.subsidy as f64 / 1e8)
}

enum Engine {
    Cpu {
        threads: usize,
        dataset: Option<Arc<Dataset>>,
    },
    #[cfg(feature = "cuda")]
    Cuda(Vec<krypton_pow::cuda::CudaMiner>),
    #[cfg(feature = "opencl")]
    Opencl(Vec<krypton_pow::opencl::ClMiner>),
}

/// One GPU as the miner sees it, and whether it can mine (with the reason if not).
struct Probe {
    backend: &'static str,
    index: usize,
    name: String,
    memory_mib: u64,
    /// CUDA: the compute capability ("6.0") and the kernel chosen for it.
    compute: Option<String>,
    kernel: Option<&'static str>,
    error: Option<String>,
}

/// Lists every device and tries to set each one up for mining (compiling the kernel),
/// so a device that cannot mine says why.
fn probe_devices() -> (Vec<Probe>, Vec<String>) {
    #[cfg_attr(not(any(feature = "cuda", feature = "opencl")), allow(unused_mut))]
    let mut v = Vec::new();
    #[cfg_attr(not(any(feature = "cuda", feature = "opencl")), allow(unused_mut))]
    let mut notes = Vec::new();
    #[cfg(feature = "cuda")]
    match krypton_pow::cuda::devices() {
        Ok(d) => {
            for x in d {
                let error = krypton_pow::cuda::CudaMiner::probe(x.ordinal)
                    .err()
                    .map(|e| e.to_string());
                let (major, minor) = x.compute_capability;
                v.push(Probe {
                    backend: "cuda",
                    index: x.ordinal,
                    name: x.name,
                    memory_mib: (x.memory_bytes >> 20) as u64,
                    compute: Some(format!("{major}.{minor}")),
                    kernel: x.kernel.ok().map(|k| k.name()),
                    error,
                });
            }
        }
        Err(e) => notes.push(format!("CUDA: unavailable ({e})")),
    }
    #[cfg(feature = "opencl")]
    match krypton_pow::opencl::devices() {
        Ok(d) => {
            for (i, n, m) in d {
                let error = krypton_pow::opencl::ClMiner::new(i)
                    .err()
                    .map(|e| e.to_string());
                v.push(Probe {
                    backend: "opencl",
                    index: i,
                    name: n,
                    memory_mib: m >> 20,
                    compute: None,
                    kernel: None,
                    error,
                });
            }
        }
        Err(e) => notes.push(format!("OpenCL: unavailable ({e})")),
    }
    (v, notes)
}

fn list_devices(json: bool) {
    let (devs, notes) = probe_devices();
    if json {
        let list: Vec<Value> = devs
            .iter()
            .map(|d| {
                json!({"backend": d.backend, "index": d.index, "name": d.name,
                       "memory_mib": d.memory_mib, "compute_capability": d.compute,
                       "kernel": d.kernel, "usable": d.error.is_none(), "error": d.error})
            })
            .collect();
        println!(
            "{}",
            json!({"cpu_threads": num_cpus::get(), "gpus": list, "notes": notes})
        );
        return;
    }
    println!("CPU: {} logical cores", num_cpus::get());
    for d in &devs {
        println!("{}", probe_line(d));
    }
    for n in notes {
        println!("{n}");
    }
}

fn probe_line(d: &Probe) -> String {
    let tag = if d.backend == "cuda" {
        "CUDA"
    } else {
        "OpenCL"
    };
    let mut about = format!("{} MiB", d.memory_mib);
    if let Some(c) = &d.compute {
        about += &format!(", compute capability {c}");
    }
    if let Some(k) = d.kernel {
        about += &format!(", kernel {k}");
    }
    match &d.error {
        None => format!("{tag} {}: {} ({about}) - usable", d.index, d.name),
        Some(e) => format!("{tag} {}: {} ({about}) - NOT usable: {e}", d.index, d.name),
    }
}

fn pick_engine(a: &Args) -> Result<Engine> {
    let threads = a
        .threads
        .unwrap_or_else(|| {
            ((num_cpus::get() as u32 * a.max_cpu.clamp(1, 100)).div_ceil(100)) as usize
        })
        .max(1);
    // Why each GPU that was tried could not be used (shown if none works).
    #[cfg_attr(not(any(feature = "cuda", feature = "opencl")), allow(unused_mut))]
    let mut why: Vec<String> = Vec::new();
    #[cfg(feature = "cuda")]
    if matches!(a.backend, Backend::Auto | Backend::Cuda) {
        match krypton_pow::cuda::devices() {
            Ok(devs) => {
                let mut miners = Vec::new();
                for d in devs
                    .iter()
                    .filter(|d| a.devices.is_empty() || a.devices.contains(&d.ordinal))
                {
                    match krypton_pow::cuda::CudaMiner::new(d.ordinal) {
                        Ok(m) => miners.push(m),
                        Err(e) => why.push(format!("CUDA {} ({}): {e}", d.ordinal, d.name)),
                    }
                }
                if !miners.is_empty() {
                    return Ok(Engine::Cuda(miners));
                }
            }
            Err(e) => why.push(format!("CUDA: {e}")),
        }
        if a.backend == Backend::Cuda {
            bail!("no usable NVIDIA GPU found: {}", reasons(&why));
        }
    }
    #[cfg(feature = "opencl")]
    if matches!(a.backend, Backend::Auto | Backend::Opencl) {
        match krypton_pow::opencl::devices() {
            Ok(devs) => {
                let mut miners = Vec::new();
                for (i, n, _) in devs
                    .iter()
                    .filter(|(i, _, _)| a.devices.is_empty() || a.devices.contains(i))
                {
                    match krypton_pow::opencl::ClMiner::new(*i) {
                        Ok(m) => miners.push(m),
                        Err(e) => why.push(format!("OpenCL {i} ({n}): {e}")),
                    }
                }
                if !miners.is_empty() {
                    if !why.is_empty() {
                        eprintln!("skipped: {}", reasons(&why));
                    }
                    return Ok(Engine::Opencl(miners));
                }
            }
            Err(e) => why.push(format!("OpenCL: {e}")),
        }
        if a.backend == Backend::Opencl {
            bail!("no usable OpenCL GPU found: {}", reasons(&why));
        }
    }
    if !why.is_empty() {
        eprintln!("no GPU could mine, using the CPU: {}", reasons(&why));
    }
    Ok(Engine::Cpu {
        threads,
        dataset: None,
    })
}

/// How many devices the engine mines on (CPU: 1).
fn engine_devices(e: &Engine) -> usize {
    match e {
        Engine::Cpu { .. } => 1,
        #[cfg(feature = "cuda")]
        Engine::Cuda(m) => m.len(),
        #[cfg(feature = "opencl")]
        Engine::Opencl(m) => m.len(),
    }
}

/// The devices of the engine, in the order it mines on them.
fn engine_cards(e: &Engine) -> Vec<rig::Card> {
    match e {
        Engine::Cpu { threads, .. } => {
            vec![rig::Card::new(format!("CPU x{threads} threads"), None)]
        }
        #[cfg(feature = "cuda")]
        Engine::Cuda(m) => m
            .iter()
            .map(|x| {
                rig::Card::new(
                    format!("CUDA {} {}", x.info.ordinal, x.info.name),
                    temps::cuda_pci(x.info.ordinal),
                )
            })
            .collect(),
        #[cfg(feature = "opencl")]
        Engine::Opencl(m) => m
            .iter()
            .map(|x| rig::Card::new(format!("OpenCL {} {}", x.index, x.name), None))
            .collect(),
    }
}

fn reasons(why: &[String]) -> String {
    if why.is_empty() {
        "no GPU of this kind was found (see --list-devices)".into()
    } else {
        why.join("; ")
    }
}

/// DLLs are no longer looked for in the folder the miner is started from (often Downloads),
/// where a library of a name the miner tries first (cuda.dll) would otherwise run inside it.
/// The rest of the search order stays as Windows has it: the OpenCL runtimes of some
/// vendors load parts of themselves by name after start, from folders only that order finds.
#[cfg(windows)]
fn system_dlls_only() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDllDirectoryW(path: *const u16) -> i32;
    }
    let empty: [u16; 1] = [0];
    // SAFETY: a plain Win32 call with an empty, NUL-terminated string that outlives it.
    unsafe {
        SetDllDirectoryW(empty.as_ptr());
    }
}

/// The payout address as given: on the command line or in KRYPTON_MINER_ADDRESS, or in a
/// file. Both at once is refused: an address left in the environment would otherwise
/// decide silently where the rewards of a miner started with a file go.
fn address_input(address: Option<&str>, file: Option<&std::path::Path>) -> Result<String> {
    match (address, file) {
        (Some(_), Some(_)) => bail!(
            "both a payout address (--address or KRYPTON_MINER_ADDRESS) and --address-file are given: pass only one"
        ),
        (Some(x), None) => Ok(x.trim().to_string()),
        (None, Some(f)) => Ok(std::fs::read_to_string(f)?.trim().to_string()),
        (None, None) => {
            bail!("pass --address <your address> (create one with `krypton-wallet-cli new`)")
        }
    }
}

/// Tells of a device that failed: it mines no more this session, the others go on.
#[cfg_attr(not(any(feature = "cuda", feature = "opencl")), allow(dead_code))]
fn device_failed(json_out: bool) -> impl Fn(usize, &rig::Card, &anyhow::Error) + Sync {
    move |i, card, e| {
        let why = clean(&e.to_string());
        if json_out {
            println!(
                "{}",
                json!({"event": "device_failed", "device": i, "name": card.name, "error": why})
            );
        }
        eprintln!(
            "{}: stopped mining for this session ({why}); the other devices go on",
            card.name
        );
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    system_dlls_only();
    let a = Args::parse();
    if a.list_devices {
        list_devices(a.json);
        return Ok(());
    }
    if a.stdin_control {
        watch_stdin();
    }
    let input = address_input(a.address.as_deref(), a.address_file.as_deref())?;
    let base = a.node.trim_end_matches('/').to_string();
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let address = payout_address(&input, &base, &http)?;
    let client = Client {
        base,
        http,
        address,
    };
    let started = Instant::now();
    let mut engine = pick_engine(&a)?;
    let shared = Arc::new(Shared {
        hashes: AtomicU64::new(0),
        accepted: AtomicU64::new(0),
        shares: AtomicU64::new(0),
        rejected: AtomicU64::new(0),
        height: AtomicU64::new(0),
        last_share: AtomicU64::new(0),
        cards: engine_cards(&engine),
    });
    let gpus = !matches!(engine, Engine::Cpu { .. });
    temps::watch(shared.clone(), a.max_temp, a.json, gpus);
    let net = Arc::new(std::sync::Mutex::new(NetView::default()));
    {
        let net = net.clone();
        let c = Client {
            base: client.base.clone(),
            http: client.http.clone(),
            address: client.address.clone(),
        };
        std::thread::spawn(move || {
            loop {
                if let Ok(v) = c.net_view() {
                    *net.lock().unwrap() = v;
                }
                std::thread::sleep(Duration::from_secs(30));
            }
        });
    }
    let desc = match &engine {
        Engine::Cpu { threads, .. } => format!("CPU x{threads} threads"),
        #[cfg(feature = "cuda")]
        Engine::Cuda(m) => m
            .iter()
            .map(|x| format!("CUDA {} {}", x.info.ordinal, x.info.name))
            .collect::<Vec<_>>()
            .join(", "),
        #[cfg(feature = "opencl")]
        Engine::Opencl(m) => m
            .iter()
            .map(|x| format!("OpenCL {} {}", x.index, x.name))
            .collect::<Vec<_>>()
            .join(", "),
    };
    // On the start line: the wallet shows any other line of the miner as its error.
    #[cfg(feature = "cuda")]
    let kernels: String = match &engine {
        Engine::Cuda(m) => m
            .iter()
            .map(|x| {
                let (major, minor) = x.info.compute_capability;
                let note = x
                    .note
                    .as_deref()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default();
                format!(
                    " | CUDA {}: kernel {} {}, compute capability {major}.{minor}{note}",
                    x.info.ordinal,
                    x.kernel.name(),
                    x.mode.name()
                )
            })
            .collect(),
        _ => String::new(),
    };
    #[cfg(not(feature = "cuda"))]
    let kernels = String::new();
    eprintln!(
        "krypton-miner {} | {} | node {}{kernels}",
        env!("CARGO_PKG_VERSION"),
        desc,
        client.base
    );
    if a.json {
        let short = krypton_core::address::Address::decode(&client.address)
            .map(|x| x.short())
            .unwrap_or_default();
        println!(
            "{}",
            json!({"event": "start", "version": env!("CARGO_PKG_VERSION"), "device": desc, "devices": engine_devices(&engine), "max_temp_c": a.max_temp, "node": client.base, "address": short})
        );
    }

    {
        let s = shared.clone();
        let json_out = a.json;
        let desc = desc.clone();
        let net = net.clone();
        let max_temp = a.max_temp;
        std::thread::spawn(move || {
            let mut last = 0u64;
            let mut last_dev = vec![0u64; s.cards.len()];
            let mut t = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(10));
                let h = s.hashes.load(Ordering::Relaxed);
                let secs = t.elapsed().as_secs_f64();
                let rate = (h - last) as f64 / secs;
                last = h;
                t = Instant::now();
                let devs = device_status(&s.cards, &mut last_dev, secs);
                let power = total_power(&s.cards);
                let unreadable = temps::unreadable(&s.cards, max_temp, gpus);
                let (acc, shares, rej, height) = (
                    s.accepted.load(Ordering::Relaxed),
                    s.shares.load(Ordering::Relaxed),
                    s.rejected.load(Ordering::Relaxed),
                    s.height.load(Ordering::Relaxed),
                );
                let nv = *net.lock().unwrap();
                let (frac, per_day) = expected(rate, &nv);
                if json_out {
                    println!(
                        "{}",
                        json!({"event": "status", "version": env!("CARGO_PKG_VERSION"), "uptime_secs": started.elapsed().as_secs(), "last_share_at": s.last_share.load(Ordering::Relaxed), "hashrate_hs": rate, "hashes": h, "accepted_blocks": acc, "accepted_shares": shares, "rejected": rej, "height": height, "device": desc, "network_hashrate_hs": nv.hashrate, "network_fraction": frac, "expected_gnr_per_day": per_day, "unpaid": nv.unpaid, "devices": devs, "power_w": power, "max_temp_c": max_temp, "temp_unreadable": unreadable})
                    );
                } else {
                    eprintln!(
                        "[{}] {:.2} {} | {:.2}% of network ≈ {:.2} GNR/day | height {} | shares {} | blocks {} | unpaid {} GNR | rejected {}",
                        desc,
                        fmt_rate(rate).0,
                        fmt_rate(rate).1,
                        frac * 100.0,
                        per_day,
                        height,
                        shares,
                        acc,
                        fmt_gnr(nv.unpaid),
                        rej
                    );
                    if s.cards.len() > 1 || s.cards.iter().any(|c| c.temp_c().is_some()) {
                        for d in &devs {
                            eprintln!("  {}", device_line(d));
                        }
                    }
                }
            }
        });
    }

    let mut cache: Option<Arc<Cache>> = None;
    loop {
        if stopping() {
            break;
        }
        let work = match client.template() {
            Ok(w) => w,
            Err(e) => {
                eprintln!("waiting for node: {}", clean(&e.to_string()));
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        // Epochs only move forward, one at a time: anything else is not the chain we mine.
        if let Some(c) = &cache
            && (work.epoch < c.epoch || work.epoch > c.epoch + 1)
        {
            eprintln!(
                "the node's work is for epoch {} while mining epoch {}: ignoring it",
                work.epoch, c.epoch
            );
            std::thread::sleep(Duration::from_secs(5));
            continue;
        }
        shared.height.store(work.height, Ordering::Relaxed);
        if cache.as_ref().map(|c| c.epoch) != Some(work.epoch) {
            eprintln!("preparing epoch {} ...", work.epoch);
            let t = Instant::now();
            let c = Arc::new(Cache::new(&work.params, &work.chain_seed, work.epoch));
            match &mut engine {
                Engine::Cpu { threads, dataset } => {
                    *dataset = Some(Arc::new(Dataset::generate(&work.params, &c, *threads)));
                }
                #[cfg(feature = "cuda")]
                Engine::Cuda(ms) => {
                    rig::load_all(ms, &shared.cards, &work.params, &c, &device_failed(a.json))?
                }
                #[cfg(feature = "opencl")]
                Engine::Opencl(ms) => {
                    rig::load_all(ms, &shared.cards, &work.params, &c, &device_failed(a.json))?
                }
            }
            eprintln!(
                "epoch {} ready in {:.1}s",
                work.epoch,
                t.elapsed().as_secs_f64()
            );
            cache = Some(c);
            // Asked to stop while the dataset was being built: no search is started.
            if stopping() {
                break;
            }
        }
        let c = cache.clone().expect("cache");
        let job = Job {
            header: krypton_pow::header_words(&work.pow_hash),
            target: krypton_pow::target_from_difficulty(work.share_difficulty),
            start_nonce: rand::random::<u64>() & !0xffff_ffff,
        };
        let found = mine_round(
            &mut engine,
            &job,
            &c,
            &shared,
            &client,
            &work,
            a.batch,
            a.json,
        )?;
        if let Some(nonce) = found {
            match client.submit(work.job_id, nonce) {
                Ok(v) if v["accepted"].as_bool() == Some(true) => {
                    let block = v["kind"].as_str() == Some("block");
                    if block {
                        shared.accepted.fetch_add(1, Ordering::Relaxed);
                    }
                    shared.shares.fetch_add(1, Ordering::Relaxed);
                    shared.last_share.store(unix_now(), Ordering::Relaxed);
                    if a.json {
                        println!(
                            "{}",
                            json!({"event": if block { "block" } else { "share" }, "height": v["height"], "hash": v["hash"]})
                        );
                    } else if block {
                        eprintln!(
                            "BLOCK FOUND at height {} ({})",
                            v["height"],
                            clean(v["hash"].as_str().unwrap_or(""))
                        );
                    }
                }
                Ok(v) => {
                    shared.rejected.fetch_add(1, Ordering::Relaxed);
                    eprintln!("solution not accepted: {v}");
                }
                Err(e) => eprintln!("submit failed: {}", clean(&e.to_string())),
            }
        }
    }
    // Asked to stop: nothing is running on the devices any more. They are released here,
    // in order, and the process ends by itself.
    {
        let _busy = OnDevice::enter();
        drop(engine);
    }
    if a.json {
        println!("{}", json!({"event": "stopped"}));
    } else {
        eprintln!("stopped");
    }
    Ok(())
}

/// Text from the node as this miner prints it: control characters replaced and the length
/// bounded, so a node cannot write lines of its own into the log (Hive OS reads the log for
/// the dashboard's figures).
fn clean(s: &str) -> String {
    s.chars()
        .take(300)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

fn fmt_gnr(krypton: u64) -> String {
    format!("{}.{:08}", krypton / 100_000_000, krypton % 100_000_000)
}

fn fmt_rate(r: f64) -> (f64, &'static str) {
    if r >= 1e9 {
        (r / 1e9, "GH/s")
    } else if r >= 1e6 {
        (r / 1e6, "MH/s")
    } else if r >= 1e3 {
        (r / 1e3, "kH/s")
    } else {
        (r, "H/s")
    }
}

/// Each device's part of a status line: its hashrate over the last `secs` (from its count
/// of hashes, `last` being the counts at the previous line), temperature and power draw
/// where they are known (null otherwise), and whether it waits to cool down.
fn device_status(cards: &[rig::Card], last: &mut [u64], secs: f64) -> Vec<Value> {
    cards
        .iter()
        .zip(last.iter_mut())
        .enumerate()
        .map(|(i, (c, l))| {
            let h = c.hashes.load(Ordering::Relaxed);
            let rate = if secs > 0.0 {
                h.saturating_sub(*l) as f64 / secs
            } else {
                0.0
            };
            *l = h;
            let mut v = json!({"index": i, "name": c.name, "hashrate_hs": rate, "temp_c": c.temp_c(), "power_w": c.power_w(), "paused": c.paused(), "failed": c.failed()});
            if let Some(p) = c.pci {
                v["pci_bus"] = json!(p.bus);
            }
            v
        })
        .collect()
}

/// The power draw of the devices that report it (none: no device does).
fn total_power(cards: &[rig::Card]) -> Option<f64> {
    let known: Vec<f64> = cards.iter().filter_map(|c| c.power_w()).collect();
    (!known.is_empty()).then(|| (known.iter().sum::<f64>() * 10.0).round() / 10.0)
}

/// One device in the plain (not JSON) status output.
fn device_line(d: &Value) -> String {
    let (r, unit) = fmt_rate(d["hashrate_hs"].as_f64().unwrap_or(0.0));
    let mut s = format!("{}: {r:.2} {unit}", d["name"].as_str().unwrap_or(""));
    if let Some(t) = d["temp_c"].as_f64() {
        s += &format!(" | {t:.0} °C");
    }
    if let Some(p) = d["power_w"].as_f64() {
        s += &format!(" | {p:.0} W");
    }
    if d["paused"].as_bool() == Some(true) {
        s += " | paused, cooling down";
    }
    if d["failed"].as_bool() == Some(true) {
        s += " | failed, no longer mining";
    }
    s
}

/// Mines until a solution is found or the node's template changes (checked every 2 s).
#[allow(clippy::too_many_arguments)]
#[cfg_attr(
    not(any(feature = "cuda", feature = "opencl")),
    allow(unused_variables)
)]
fn mine_round(
    engine: &mut Engine,
    job: &Job,
    cache: &Cache,
    shared: &Arc<Shared>,
    client: &Client,
    work: &Work,
    batch: Option<u32>,
    json_out: bool,
) -> Result<Option<u64>> {
    let stale = |client: &Client| -> bool {
        client
            .template()
            .map(|w| w.height != work.height || w.pow_hash != work.pow_hash)
            .unwrap_or(false)
    };
    let _ = cache;
    match engine {
        Engine::Cpu { threads, dataset } => {
            let ds = dataset.clone().expect("dataset");
            let stop = Arc::new(AtomicBool::new(false));
            let hashes = Arc::new(AtomicU64::new(0));
            let (st, hs, j, th) = (stop.clone(), hashes.clone(), *job, *threads);
            let worker = std::thread::spawn(move || cpu::mine(ds, j, th, st, hs));
            let mut seen = 0;
            let mut last_check = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let h = hashes.load(Ordering::Relaxed);
                shared.hashes.fetch_add(h - seen, Ordering::Relaxed);
                shared.cards[0]
                    .hashes
                    .fetch_add(h - seen, Ordering::Relaxed);
                seen = h;
                if stopping() {
                    stop.store(true, Ordering::Relaxed);
                }
                if worker.is_finished() || stop.load(Ordering::Relaxed) {
                    break;
                }
                if last_check.elapsed() > Duration::from_secs(2) {
                    last_check = Instant::now();
                    if stale(client) {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            }
            let sol = worker.join().expect("miner thread");
            let h = hashes.load(Ordering::Relaxed);
            shared
                .hashes
                .fetch_add(h.saturating_sub(seen), Ordering::Relaxed);
            shared.cards[0]
                .hashes
                .fetch_add(h.saturating_sub(seen), Ordering::Relaxed);
            Ok(sol.map(|s| s.nonce))
        }
        // Every card mines at the same time on a thread of its own; a stop ends each after
        // the launch it runs, so nothing runs on a card when this returns.
        #[cfg(feature = "cuda")]
        Engine::Cuda(ms) => rig::search_all(
            ms,
            &shared.cards,
            job,
            cache,
            rig::Launch {
                fixed: batch,
                start: 1 << 22,
                tune: true,
            },
            &shared.hashes,
            &mut || stale(client),
            &stopping,
            &device_failed(json_out),
        ),
        #[cfg(feature = "opencl")]
        Engine::Opencl(ms) => rig::search_all(
            ms,
            &shared.cards,
            job,
            cache,
            rig::Launch {
                fixed: batch,
                start: 1 << 21,
                tune: false,
            },
            &shared.hashes,
            &mut || stale(client),
            &stopping,
            &device_failed(json_out),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_core::Network;
    use krypton_core::address::Address;
    use krypton_core::consensus::genesis_block;

    fn address(seed: u8) -> Address {
        let sk = krypton_crypto::kem::SecretKey::from_seed(&[seed; 96]);
        Address {
            network: Network::Devnet,
            owner: krypton_crypto::rescue::SpendKeys::from_sk(krypton_crypto::rescue::scalar(
                seed as u64,
            ))
            .owner,
            kem: sk.public().clone(),
        }
    }

    /// The wallet stops its miner with the line `stop`; nothing else on that input does.
    #[test]
    fn only_the_word_stop_stops() {
        for yes in ["stop", "stop\n", "  STOP\r\n", "Stop "] {
            assert!(stop_line(yes), "{yes:?}");
        }
        for no in [
            "",
            "\n",
            "stop now",
            "stopped",
            "st op",
            "quit",
            "{\"stop\":true}",
        ] {
            assert!(!stop_line(no), "{no:?}");
        }
        assert!(!stopping());
    }

    /// A miner that was asked to stop and has not ended by itself ends after the patience
    /// when no device is busy; one whose device is busy is given until the limit, so that a
    /// dataset being built on the card is not cut off.
    #[test]
    fn a_stop_waits_for_a_busy_device() {
        let ms = Duration::from_millis;
        assert!(STOP_PATIENCE < DEVICE_PATIENCE);
        for on_device in [false, true] {
            assert!(!give_up(ms(0), on_device));
            assert!(!give_up(STOP_PATIENCE - ms(1), on_device));
            assert!(give_up(DEVICE_PATIENCE, on_device));
            assert!(give_up(DEVICE_PATIENCE + ms(1), on_device));
        }
        assert!(give_up(STOP_PATIENCE, false));
        assert!(!give_up(STOP_PATIENCE, true));
        assert!(!give_up(DEVICE_PATIENCE - ms(1), true));

        // The mark is set for exactly the time of the calls it guards, also when several
        // devices are in one at the same time.
        assert!(!on_device());
        {
            let _busy = OnDevice::enter();
            assert!(on_device());
            {
                let _other = OnDevice::enter();
                assert!(on_device());
            }
            assert!(on_device(), "one device still works");
        }
        assert!(!on_device());
    }

    #[test]
    fn node_text_cannot_write_log_lines() {
        let s = clean("bad\n{\"event\":\"status\"}\r\u{1b}[2J");
        assert!(
            !s.contains('\n') && !s.contains('\r') && !s.contains('\u{1b}'),
            "{s}"
        );
        assert_eq!(clean(&"x".repeat(1000)).len(), 300);
    }

    /// A node's template is accepted only if its header pays this miner, and everything
    /// mined is derived from that header, not from what the node says next to it.
    #[test]
    fn work_must_pay_the_miner() {
        let me = address(1);
        let thief = address(2);
        let p = Network::Devnet.params();
        let mut h = genesis_block(&p).header;
        h.height = 40_000;
        h.miner = me.owner_bytes();
        let job = |h: &krypton_core::types::BlockHeader| {
            json!({"job_id": 7, "header": hex::encode(h.to_bytes()), "network": "devnet",
            "pow_hash": "00".repeat(32), "epoch": 999, "chain_seed": "11".repeat(32), "height": 1, "share_difficulty": "1"})
        };
        let w = verify_work(&job(&h), &me.encode()).expect("pays us");
        assert_eq!((w.job_id, w.height), (7, 40_000));
        assert_eq!(w.pow_hash, h.pow_hash(), "the hash comes from the header");
        assert_eq!(
            w.epoch,
            krypton_pow::epoch_of(40_000),
            "the epoch comes from the height"
        );
        assert_eq!(
            w.chain_seed,
            genesis_block(&p).hash(),
            "the chain comes from the address"
        );
        assert_eq!(
            w.share_difficulty,
            krypton_core::reward::share_difficulty(h.difficulty)
        );
        // Work that pays someone else, or no proof of whom it pays, is refused.
        let mut stolen = h.clone();
        stolen.miner = thief.owner_bytes();
        assert!(verify_work(&job(&stolen), &me.encode()).is_err());
        let mut old = job(&h);
        old.as_object_mut().unwrap().remove("header");
        assert!(verify_work(&old, &me.encode()).is_err());
        let mut other = job(&h);
        other["network"] = json!("mainnet");
        assert!(verify_work(&other, &me.encode()).is_err());
        // A height the network cannot have reached is refused (its epoch would be huge).
        let mut far = h.clone();
        far.height = 1_000_000_000;
        assert!(verify_work(&job(&far), &me.encode()).is_err());
    }

    /// A short address is resolved by a node, but only the full address it is the hash of
    /// is accepted: a node cannot make the miner pay anyone else.
    #[test]
    fn a_short_address_resolves_only_to_its_own_full_address() {
        let me = address(1);
        let thief = address(2);
        assert_eq!(
            checked_full(&me.short(), &me.encode()).unwrap(),
            me.encode()
        );
        assert!(checked_full(&me.short(), &thief.encode()).is_err());
        assert!(checked_full(&me.short(), "gnr1nonsense").is_err());
        assert!(checked_full("not-an-address", &me.encode()).is_err());
        // The short form is short enough for any mining dashboard's wallet field.
        assert!(me.short().len() < 80, "{}", me.short().len());
        assert!(me.encode().len() > 1000);
    }

    /// The status line has each device's own hashrate (its hashes since the last line),
    /// and temperature and power only where they were read.
    #[test]
    fn status_shows_every_device() {
        let cards = vec![
            rig::Card::new("CUDA 0 A", temps::Pci::parse("00000000:01:00.0")),
            rig::Card::new("OpenCL 0 B", None),
        ];
        cards[0].hashes.store(5_000, Ordering::Relaxed);
        cards[1].hashes.store(1_000, Ordering::Relaxed);
        cards[0].set_reading(Some(71.0), Some(150.25));
        cards[0].paused.store(true, Ordering::Relaxed);
        let mut last = vec![1_000, 0];
        let d = device_status(&cards, &mut last, 10.0);
        assert_eq!(last, vec![5_000, 1_000]);
        assert_eq!(d[0]["hashrate_hs"], json!(400.0));
        assert_eq!(d[1]["hashrate_hs"], json!(100.0));
        assert_eq!(
            (d[0]["temp_c"].clone(), d[0]["power_w"].clone()),
            (json!(71.0), json!(150.3))
        );
        assert_eq!(
            (d[1]["temp_c"].clone(), d[1]["power_w"].clone()),
            (Value::Null, Value::Null)
        );
        assert_eq!(
            (d[0]["paused"].clone(), d[0]["pci_bus"].clone()),
            (json!(true), json!(1))
        );
        assert!(d[1].get("pci_bus").is_none());
        assert_eq!(d[1]["index"], json!(1));
        assert_eq!(total_power(&cards), Some(150.3));
        assert_eq!(total_power(&cards[1..]), None);
        assert_eq!(
            device_line(&d[0]),
            "CUDA 0 A: 400.00 H/s | 71 °C | 150 W | paused, cooling down"
        );
        assert_eq!(device_line(&d[1]), "OpenCL 0 B: 100.00 H/s");
    }

    #[test]
    fn device_list_shows_the_cuda_kernel() {
        let probe = |backend, compute: Option<&str>, kernel, error: Option<&str>| Probe {
            backend,
            index: 0,
            name: "Card".into(),
            memory_mib: 8192,
            compute: compute.map(Into::into),
            kernel,
            error: error.map(Into::into),
        };
        assert_eq!(
            probe_line(&probe("cuda", Some("6.1"), Some("sm60"), None)),
            "CUDA 0: Card (8192 MiB, compute capability 6.1, kernel sm60) - usable"
        );
        assert_eq!(
            probe_line(&probe("cuda", Some("5.2"), None, Some("too old"))),
            "CUDA 0: Card (8192 MiB, compute capability 5.2) - NOT usable: too old"
        );
        assert_eq!(
            probe_line(&probe("opencl", None, None, None)),
            "OpenCL 0: Card (8192 MiB) - usable"
        );
    }

    #[test]
    fn the_temperature_limit_is_checked() {
        let base = ["krypton-miner", "--address", "x"];
        let parse = |extra: &[&str]| Args::try_parse_from(base.iter().chain(extra));
        assert_eq!(parse(&[]).unwrap().max_temp, 0, "off unless asked for");
        assert_eq!(parse(&["--max-temp", "85"]).unwrap().max_temp, 85);
        assert_eq!(parse(&["--max-temp", "0"]).unwrap().max_temp, 0);
        for bad in ["500", "-1", "1", "30", "49", "101"] {
            assert!(parse(&["--max-temp", bad]).is_err(), "{bad}");
        }
    }

    /// A payout address in the environment (or on the command line) next to an address
    /// file is refused, so that a variable left behind cannot redirect the rewards.
    #[test]
    fn an_address_and_an_address_file_together_are_refused() {
        let dir = std::env::temp_dir().join(format!("gk-miner-addr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, " gnr1mine \n").unwrap();
        let e = address_input(Some("gnr1thief"), Some(&f)).unwrap_err();
        assert!(e.to_string().contains("pass only one"), "{e}");
        assert_eq!(address_input(None, Some(&f)).unwrap(), "gnr1mine");
        assert_eq!(address_input(Some(" gnr1me "), None).unwrap(), "gnr1me");
        assert!(address_input(None, None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        // The environment variable reaches the same field as the flag.
        let cmd = <Args as clap::CommandFactory>::command();
        let arg = cmd
            .get_arguments()
            .find(|x| x.get_id() == "address")
            .unwrap();
        assert_eq!(
            arg.get_env().and_then(|v| v.to_str()),
            Some("KRYPTON_MINER_ADDRESS")
        );
    }

    /// Every environment variable the miner reads, so that the wallet can clear them all
    /// for the miners it starts (its list must match this one).
    #[test]
    fn the_environment_the_miner_reads() {
        let cmd = <Args as clap::CommandFactory>::command();
        let mut env: Vec<String> = cmd
            .get_arguments()
            .filter_map(|x| x.get_env())
            .map(|v| v.to_string_lossy().into_owned())
            .collect();
        env.sort();
        assert_eq!(env, ["KRYPTON_MINER_ADDRESS", "KRYPTON_NODE"]);
    }
}
