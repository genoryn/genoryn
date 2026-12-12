//! WebAssembly in the browser has no threads: spawning, scoping or sleeping a thread, and
//! asking how many there are, panics there. None of that may be reachable from the
//! extension's build; the few places that have it are named here with why they are not.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

const THREADS: [&str; 9] = [
    "std::thread",
    "thread::spawn",
    "thread::scope",
    "thread::sleep",
    "available_parallelism",
    "ThreadPoolBuilder",
    "par_iter",
    "par_chunks",
    "num_cpus",
];

/// (file, line content, why it is never reached in the browser).
const KNOWN: [(&str, &str, &str); 7] = [
    (
        "krypton-swap/src/board.rs",
        "std::thread::available_parallelism",
        "`mine` returns before it on wasm32 (one loop)",
    ),
    (
        "krypton-swap/src/board.rs",
        "std::thread::scope",
        "`mine` returns before it on wasm32 (one loop)",
    ),
    (
        "krypton-wallet-core/src/lib.rs",
        "std::thread::sleep(MERGE_POLL)",
        "`Wallet::send_auto`: the engine has its own, waiting with the host's sleep",
    ),
    (
        "krypton-pow/src/lib.rs",
        "rayon::ThreadPoolBuilder",
        "`Dataset::generate`: the CPU miner's dataset, never built by a verifier",
    ),
    (
        "krypton-pow/src/lib.rs",
        ".par_chunks_mut(4096)",
        "`Dataset::generate`: the CPU miner's dataset, never built by a verifier",
    ),
    (
        "krypton-pow/src/cpu.rs",
        "std::thread::scope",
        "the CPU miner",
    ),
    (
        "krypton-core/src/consensus.rs",
        ".par_iter()",
        "full block validation of a node; rayon runs it on the current thread on wasm anyway",
    ),
];

/// Modules declared under a feature the browser build never enables: `cuda` / `opencl` in
/// krypton-pow's lib.rs, and krypton-light's blocking HTTP `client`.
const GPU_ONLY: [&str; 3] = [
    "krypton-pow/src/cuda.rs",
    "krypton-pow/src/opencl.rs",
    "krypton-light/src/client.rs",
];

/// Lines with a thread primitive outside items built only for tests, for the desktop's
/// blocking backends (`net`), for other targets, or for GPU mining.
fn ungated(src: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let (mut depth, mut gated_at, mut next_gated) = (0i64, None::<i64>, false);
    for (i, line) in src.lines().enumerate() {
        let t = line.trim();
        let gate = [
            "test",
            "feature = \"net\"",
            "not(target_arch = \"wasm32\")",
            "cuda",
            "opencl",
        ];
        if t.starts_with("#[cfg(") && gate.iter().any(|g| t.contains(g)) {
            next_gated = true;
        } else if next_gated && gated_at.is_none() && !t.starts_with("#[") && !t.is_empty() {
            gated_at = Some(depth);
            next_gated = false;
        }
        if gated_at.is_none() && !t.starts_with("//") && THREADS.iter().any(|p| t.contains(p)) {
            out.push((i + 1, t.to_string()));
        }
        let code = code_of(t);
        depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
        if let Some(d) = gated_at
            && depth <= d
            && (t.ends_with('}') || t.ends_with("};") || t.ends_with(';'))
        {
            gated_at = None;
        }
    }
    out
}

/// A line without its string literals (their braces are not blocks).
fn code_of(line: &str) -> String {
    let c: Vec<char> = line.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        match c[i] {
            '"' => {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
            }
            '\'' if c.get(i + 1) == Some(&'\\') && c.get(i + 3) == Some(&'\'') => i += 3,
            '\'' if c.get(i + 2) == Some(&'\'') => i += 2,
            x => out.push(x),
        }
        i += 1;
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "tests") {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs")
            && p.file_name().is_some_and(|n| {
                n != "tests.rs"
                    && n != "memory_tests.rs"
                    && !GPU_ONLY.iter().any(|g| p.ends_with(g))
            })
        {
            out.push(p);
        }
    }
}

#[test]
fn nothing_reachable_in_the_browser_uses_threads() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let pow = std::fs::read_to_string(crates.join("krypton-pow/src/lib.rs"))
        .unwrap()
        .replace("\r\n", "\n");
    for m in [
        "#[cfg(feature = \"cuda\")]\npub mod cuda;",
        "#[cfg(feature = \"opencl\")]\npub mod opencl;",
    ] {
        assert!(pow.contains(m), "krypton-pow no longer gates: {m}");
    }
    let light = std::fs::read_to_string(crates.join("krypton-light/src/lib.rs"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        light.contains("#[cfg(feature = \"client\")]\npub mod client;"),
        "krypton-light no longer gates its blocking client"
    );
    let mut found = Vec::new();
    let mut seen_known = vec![false; KNOWN.len()];
    for c in [
        "krypton-web",
        "krypton-wallet-core",
        "krypton-swap",
        "krypton-light",
        "krypton-core",
        "krypton-zk",
        "krypton-crypto",
        "krypton-pow",
    ] {
        let mut files = Vec::new();
        rust_files(&crates.join(c).join("src"), &mut files);
        assert!(!files.is_empty(), "{c}");
        for f in files {
            let rel = f
                .strip_prefix(&crates)
                .unwrap()
                .display()
                .to_string()
                .replace('\\', "/");
            for (n, l) in ungated(&std::fs::read_to_string(&f).unwrap()) {
                match KNOWN
                    .iter()
                    .position(|(file, line, _)| rel == *file && l.contains(line))
                {
                    Some(k) => seen_known[k] = true,
                    None => found.push(format!("{rel}:{n}: {l}")),
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "thread use reachable in the browser:\n{}",
        found.join("\n")
    );
    // A place named here that no longer exists is taken off the list.
    for (k, seen) in seen_known.iter().enumerate() {
        assert!(seen, "no longer there: {:?}", KNOWN[k]);
    }
    // The one in the swap board is behind its wasm32 branch.
    let board = std::fs::read_to_string(crates.join("krypton-swap/src/board.rs")).unwrap();
    let wasm = board
        .find("if cfg!(target_arch = \"wasm32\")")
        .expect("wasm32 branch");
    let threads = board.find("std::thread::available_parallelism").unwrap();
    assert!(wasm < threads);
    // The engine never calls the wallet's own merging send.
    let send = std::fs::read_to_string(crates.join("krypton-web/src/send.rs")).unwrap();
    assert!(!send.contains("w.send_auto("));
    // The scanner itself.
    let sample = "fn a() {\n    std::thread::sleep(d);\n}\n#[cfg(test)]\nmod t {\n    fn b() { std::thread::spawn(|| {}); }\n}\n";
    assert_eq!(ungated(sample).len(), 1);
}
