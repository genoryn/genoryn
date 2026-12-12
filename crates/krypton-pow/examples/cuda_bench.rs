//! CUDA search speed of each mode on the mainnet-size dataset of an epoch (development
//! only, not shipped). Every mode is checked against the CPU on that dataset first.
//! `cargo run --release -p krypton-pow --features cuda --example cuda_bench -- EPOCH [SECS] [RUNS] [MODES]`
//! MODES: lanes per hash, comma-separated (default `1,8,4`); SECS per run after a warm-up.

#[cfg(feature = "cuda")]
fn main() {
    use krypton_pow::cpu::Job;
    use krypton_pow::cuda::{CudaMiner, Mode};
    use krypton_pow::{Cache, PowParams, hash_light, header_words, target_from_difficulty};
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, d: u64| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let epoch = arg(0, 0);
    let secs = arg(1, 60);
    let runs = arg(2, 3);
    let modes: Vec<Mode> = args
        .get(3)
        .map_or("1,8,4", String::as_str)
        .split(',')
        .map(|s| Mode::parse(s).expect("mode: 1, 4 or 8"))
        .collect();
    let p = PowParams::STANDARD;
    let t = Instant::now();
    let cache = Cache::new(&p, &[7; 32], epoch);
    let pairs = p.dataset_pairs(epoch);
    println!(
        "epoch {epoch}: dataset {} bytes ({} pairs), cache {:.1}s",
        p.dataset_items(epoch) * 64,
        pairs,
        t.elapsed().as_secs_f64()
    );
    let ctx = cudarc::driver::CudaContext::new(0).expect("cuda");
    let hdr = [0x17u8; 32];
    let hw = header_words(&hdr);
    for mode in modes {
        let (free0, total) = ctx.mem_get_info().unwrap();
        let t = Instant::now();
        let mut m = CudaMiner::new(0).expect("cuda");
        let started = t.elapsed();
        if m.mode != mode {
            m = CudaMiner::with_kernel_mode(0, m.kernel, mode).expect("cuda");
        }
        assert_eq!((m.mode, &m.note), (mode, &None));
        let tag = format!("{} {} {}", m.info.name, m.kernel.name(), mode.name());
        println!(
            "{tag}: CudaMiner::new (PTX load, self-test of the default mode) {:.2}s",
            started.as_secs_f64()
        );
        let t = Instant::now();
        m.prepare(&p, &cache).unwrap();
        let built = t.elapsed();
        let (free1, _) = ctx.mem_get_info().unwrap();
        let start = (1u64 << 32) - 100;
        for (i, g) in m.hash_batch(&hdr, start, 300).unwrap().iter().enumerate() {
            let n = start + i as u64;
            assert_eq!(*g, hash_light(&cache, pairs, &hw, n), "{tag}: nonce {n}");
        }
        println!(
            "{tag}: dataset built in {:.2}s, matches the CPU; GPU memory used by this process {} MiB (device {} of {} MiB in use)",
            built.as_secs_f64(),
            free0.saturating_sub(free1) >> 20,
            total.saturating_sub(free1) >> 20,
            total >> 20
        );
        let mut job = Job {
            header: hw,
            target: target_from_difficulty(u128::MAX),
            start_nonce: 0,
        };
        // The miner's launch size rule: each launch near 100 ms.
        let mut batch = 1u32 << 20;
        let warm = Instant::now();
        while warm.elapsed() < Duration::from_secs(15) {
            let t = Instant::now();
            m.search(&job, batch).unwrap();
            job.start_nonce += batch as u64;
            let ms = t.elapsed().as_millis();
            if ms < 60 && batch < 1 << 28 {
                batch *= 2;
            } else if ms > 200 && batch > 1 << 16 {
                batch /= 2;
            }
        }
        let mut rates = Vec::new();
        for r in 0..runs {
            let t = Instant::now();
            let mut n = 0u64;
            while t.elapsed() < Duration::from_secs(secs) {
                m.search(&job, batch).unwrap();
                job.start_nonce += batch as u64;
                n += batch as u64;
            }
            let rate = n as f64 / t.elapsed().as_secs_f64() / 1e6;
            println!("{tag}: run {} {rate:.2} MH/s (batch {batch})", r + 1);
            rates.push(rate);
        }
        rates.sort_by(f64::total_cmp);
        let mid = rates.len() / 2;
        let median = if rates.len() % 2 == 1 {
            rates[mid]
        } else {
            (rates[mid - 1] + rates[mid]) / 2.0
        };
        println!(
            "RESULT {tag}: min {:.2} median {:.2} max {:.2} MH/s over {} runs of {secs}s",
            rates[0],
            median,
            rates[rates.len() - 1],
            rates.len()
        );
    }
}

#[cfg(not(feature = "cuda"))]
fn main() {
    eprintln!("build with --features cuda");
}
