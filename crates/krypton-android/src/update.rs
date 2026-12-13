//! Verify the existing release manifest; Android separately verifies APK hashes and package signatures.
use anyhow::{Result, ensure};
use krypton_crypto::sign::{MLDSA_SIG_LEN, SLH_SIG_LEN, hybrid_verify};
use serde_json::{Value, json};

const KEY: &str = include_str!("../../../docs/release-key.pub");
const CONTEXT: &[u8] = b"genoryn-krypton/release/v1";

pub(crate) fn verify(manifest: &str, signature: &str) -> Result<Value> {
    let key = hex::decode(KEY.trim())?;
    verify_with_key(&key, manifest, signature)?;
    Ok(json!({ "verified": true }))
}

fn verify_with_key(key: &[u8], manifest: &str, signature: &str) -> Result<()> {
    ensure!(
        !manifest.is_empty() && manifest.len() <= 256 * 1024,
        "invalid release manifest size"
    );
    let signature = signature.trim();
    ensure!(
        signature.len() == 2 * (MLDSA_SIG_LEN + SLH_SIG_LEN),
        "invalid release signature size"
    );
    let signature = hex::decode(signature)
        .map_err(|_| anyhow::anyhow!("invalid release signature encoding"))?;
    ensure!(
        hybrid_verify(key, manifest.as_bytes(), &signature, CONTEXT),
        "release signature is invalid"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_crypto::sign::HybridKey;

    #[test]
    fn unsigned_or_malformed_manifests_are_refused() {
        assert!(verify("abc", "").is_err());
        assert!(verify("", "00").is_err());
        assert!(verify("abc", &"00".repeat(MLDSA_SIG_LEN + SLH_SIG_LEN)).is_err());
    }

    #[test]
    fn signature_binds_exact_bytes_and_release_context() {
        // Ephemeral deterministic test key, unrelated to the project's signing key.
        let key = HybridKey::from_seed(&[17; 128]);
        let manifest = "deadbeef  genoryn-krypton-android.apk\n";
        let signature = hex::encode(key.sign(manifest.as_bytes(), CONTEXT).unwrap());
        verify_with_key(&key.public_bytes(), manifest, &signature).unwrap();
        assert!(verify_with_key(&key.public_bytes(), manifest.trim_end(), &signature).is_err());
        assert!(verify_with_key(&key.public_bytes(), "deadbeef  other.apk\n", &signature).is_err());
        // The test key is never trusted by the production entry point.
        assert!(verify(manifest, &signature).is_err());
        let other = hex::encode(
            key.sign(manifest.as_bytes(), b"genoryn-krypton/coins/v1")
                .unwrap(),
        );
        assert!(verify_with_key(&key.public_bytes(), manifest, &other).is_err());
    }
}
