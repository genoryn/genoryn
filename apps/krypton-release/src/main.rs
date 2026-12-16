//! krypton-release: post-quantum release signing.
//!
//!   krypton-release keygen <secret-seed-file> <public-key-file>
//!   krypton-release public <secret-seed-file|-> <public-key-file>
//!   krypton-release sums <dir>                          -> writes <dir>/SHA256SUMS
//!   krypton-release sign <secret-seed-file> <SHA256SUMS> -> writes SHA256SUMS.sig
//!     (`-` as the seed file reads the hex seed from standard input, so it never has to
//!     be written to disk)
//!   krypton-release verify <public-key-file> <SHA256SUMS> <SHA256SUMS.sig>
//!   krypton-release sign-coins <secret-seed-file> <verified-assets.json>
//!   krypton-release verify-coins <public-key-file> <verified-assets.json> <.sig>
//!     (the list of Krypton coins the project verified, signed under its own context so
//!     neither kind of signature can stand in for the other)
//!
//! A signature is valid only if BOTH ML-DSA-87 (FIPS 204) and SLH-DSA-SHAKE-256s
//! (FIPS 205, hash-based) verify.

use anyhow::{Context, Result, bail};
use krypton_crypto::sign::{HybridKey, hybrid_verify};
use rand_core::RngCore;
use sha2::{Digest, Sha256};
use std::path::Path;
use zeroize::Zeroizing;

const CTX: &[u8] = b"genoryn-krypton/release/v1";
const COINS_CTX: &[u8] = b"genoryn-krypton/verified-coins/v1";

fn read_hex(p: &str) -> Result<Vec<u8>> {
    let s = if p == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        s
    } else {
        std::fs::read_to_string(p).with_context(|| p.to_string())?
    };
    // A byte-order mark is not part of the key (Windows PowerShell adds one to pipes).
    Ok(hex::decode(s.trim().trim_start_matches('\u{feff}').trim())?)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("keygen") if a.len() == 3 => {
            if Path::new(&a[1]).exists() {
                bail!("{} exists; refusing to overwrite a signing key", a[1]);
            }
            let mut seed = Zeroizing::new([0u8; 128]);
            rand_core::OsRng.fill_bytes(&mut *seed);
            let k = HybridKey::from_seed(&seed);
            // Created here and now (never over a file that appeared meanwhile), readable by
            // its owner only.
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            let mut f = o
                .open(&a[1])
                .with_context(|| format!("{}: refusing to overwrite a signing key", a[1]))?;
            std::io::Write::write_all(&mut f, Zeroizing::new(hex::encode(*seed)).as_bytes())?;
            f.sync_all()?;
            std::fs::write(&a[2], hex::encode(k.public_bytes()) + "\n")?;
            println!(
                "public key fingerprint {}",
                &hex::encode(Sha256::digest(k.public_bytes()))[..16]
            );
        }
        Some("public") if a.len() == 3 => {
            let raw = Zeroizing::new(read_hex(&a[1])?);
            let seed: Zeroizing<[u8; 128]> = Zeroizing::new(
                raw.as_slice()
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("bad seed"))?,
            );
            let key = HybridKey::from_seed(&seed);
            let mut out = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&a[2])?;
            std::io::Write::write_all(&mut out, hex::encode(key.public_bytes()).as_bytes())?;
            std::io::Write::write_all(&mut out, b"\n")?;
        }
        Some("sums") if a.len() == 2 => {
            let dir = Path::new(&a[1]);
            let mut names: Vec<String> = std::fs::read_dir(dir)?
                .filter_map(|e| e.ok())
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with("SHA256SUMS"))
                .collect();
            names.sort();
            let mut out = String::new();
            for n in names {
                let h = Sha256::digest(std::fs::read(dir.join(&n))?);
                out += &format!("{}  {}\n", hex::encode(h), n);
            }
            std::fs::write(dir.join("SHA256SUMS"), &out)?;
            print!("{out}");
        }
        Some(cmd @ ("sign" | "sign-coins")) if a.len() == 3 => {
            let ctx = if cmd == "sign" { CTX } else { COINS_CTX };
            let raw = Zeroizing::new(read_hex(&a[1])?);
            let seed: Zeroizing<[u8; 128]> = Zeroizing::new(
                raw.as_slice()
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("bad seed"))?,
            );
            let k = HybridKey::from_seed(&seed);
            let msg = std::fs::read(&a[2])?;
            if cmd == "sign-coins" {
                serde_json::from_slice::<serde_json::Value>(&msg)
                    .context("the coin list is not JSON")?;
            }
            let sig = k.sign(&msg, ctx).map_err(|e| anyhow::anyhow!("{e}"))?;
            assert!(hybrid_verify(&k.public_bytes(), &msg, &sig, ctx));
            println!("signed {} ({} bytes of signature)", a[2], sig.len());
            std::fs::write(format!("{}.sig", a[2]), hex::encode(sig) + "\n")?;
        }
        Some(cmd @ ("verify" | "verify-coins")) if a.len() == 4 => {
            let ctx = if cmd == "verify" { CTX } else { COINS_CTX };
            let pk = read_hex(&a[1])?;
            let msg = std::fs::read(&a[2])?;
            let sig = read_hex(&a[3])?;
            if hybrid_verify(&pk, &msg, &sig, ctx) {
                println!("OK: valid ML-DSA-87 + SLH-DSA-SHAKE-256s signature");
            } else {
                bail!("INVALID signature");
            }
        }
        _ => bail!(
            "usage: krypton-release keygen|public|sums|sign|verify|sign-coins|verify-coins ..."
        ),
    }
    Ok(())
}
