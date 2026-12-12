//! Sets `krypton_refused` when the GENORYN crates this SDK is built against (by path) have
//! the explicit refusal signal of 1.0.69: `krypton_light::Refused` / `refused` and
//! `Wallet::unacknowledged`. Against 1.0.68 the SDK tells a refusal from its own
//! submission's answer instead (see `node.rs`).

use std::path::Path;

fn has(file: &Path, needles: &[&str]) -> bool {
    std::fs::read_to_string(file).is_ok_and(|s| needles.iter().all(|n| s.contains(n)))
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(krypton_refused)");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("crates");
    let light = root.join("krypton-light").join("src").join("lib.rs");
    let wallet = root.join("krypton-wallet-core").join("src").join("lib.rs");
    println!("cargo::rerun-if-changed={}", light.display());
    println!("cargo::rerun-if-changed={}", wallet.display());
    if has(
        &light,
        &["pub struct Refused(pub String)", "pub fn refused("],
    ) && has(
        &wallet,
        &["pub fn unacknowledged(&self, txid: &Hash32) -> Option<String>"],
    ) {
        println!("cargo::rustc-cfg=krypton_refused");
    }
}
