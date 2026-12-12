fn main() {
    // WebAssembly gets 1 MiB of stack by default; the proof-of-work checks and the
    // zk-STARK prover run on the extension's single thread and need more.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=-zstack-size=16777216");
    }
}
