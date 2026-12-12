//! Secrets (wallet password, API token, the exchange's own secret) come from an environment
//! variable or a file. Their values never appear in an error, a log line or an API answer.

use anyhow::{Context, Result, ensure};
use rand::RngCore;
use std::path::Path;
use zeroize::Zeroizing;

/// The value of `env` if it is set and not empty, else the contents of `file` (one trailing
/// line break removed). `what` names the secret in errors.
pub fn read_secret(env: &str, file: Option<&Path>, what: &str) -> Result<Zeroizing<String>> {
    if !env.is_empty()
        && let Ok(v) = std::env::var(env)
        && !v.is_empty()
    {
        return Ok(Zeroizing::new(v));
    }
    let f = file.with_context(|| {
        format!("{what}: set the environment variable {env} or configure a file for it")
    })?;
    crate::perms::warn_if_readable(&[(what, f)]);
    let meta = std::fs::metadata(f).with_context(|| format!("{what}: cannot read its file"))?;
    ensure!(meta.len() <= 64 * 1024, "{what}: its file is too large");
    let raw = Zeroizing::new(
        std::fs::read_to_string(f).with_context(|| format!("{what}: cannot read its file"))?,
    );
    let v = raw.trim_end_matches(['\r', '\n']);
    ensure!(!v.is_empty(), "{what}: its file is empty");
    Ok(Zeroizing::new(v.to_string()))
}

/// Writes a fresh random secret (64 hex characters) to `path`, which must not exist yet.
pub fn create_secret_file(path: &Path) -> Result<()> {
    let mut b = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut *b);
    let hex = Zeroizing::new(hex::encode(*b));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o
        .open(path)
        .with_context(|| format!("cannot create {} (does it exist already?)", path.display()))?;
    use std::io::Write;
    f.write_all(hex.as_bytes())?;
    f.sync_all()?;
    drop(f);
    crate::perms::restrict(path, false)
}

/// Equality that takes the same time wherever the inputs differ.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Keys derived from the exchange's own secret, one per purpose.
#[derive(Clone)]
pub struct ExchangeKeys {
    pub challenge: Zeroizing<[u8; 32]>,
}

impl ExchangeKeys {
    pub fn from_secret(secret: &str) -> Result<Self> {
        ensure!(
            secret.chars().count() >= 32,
            "the exchange secret must have at least 32 characters (genoryn-exchange init makes one)"
        );
        Ok(Self {
            challenge: Zeroizing::new(blake3::derive_key(
                "GENORYN exchange SDK 2026 challenge MAC v1",
                secret.as_bytes(),
            )),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_from_env_or_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("pw");
        std::fs::write(&f, "correct horse battery\r\n").unwrap();
        let v = read_secret("GX_TEST_UNSET_VARIABLE_1069", Some(&f), "wallet password").unwrap();
        assert_eq!(v.as_str(), "correct horse battery");
        let e = read_secret("GX_TEST_UNSET_VARIABLE_1069", None, "wallet password")
            .unwrap_err()
            .to_string();
        assert!(e.contains("GX_TEST_UNSET_VARIABLE_1069"));
        std::fs::write(&f, "\n").unwrap();
        assert!(read_secret("", Some(&f), "x").is_err());
        let s = d.path().join("secret");
        create_secret_file(&s).unwrap();
        assert_eq!(std::fs::read_to_string(&s).unwrap().len(), 64);
        assert!(create_secret_file(&s).is_err(), "never overwrites");
    }

    #[test]
    fn errors_never_contain_the_secret() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s");
        std::fs::write(&f, "short").unwrap();
        let v = read_secret("", Some(&f), "exchange secret").unwrap();
        let e = ExchangeKeys::from_secret(&v).err().unwrap().to_string();
        assert!(!e.contains("short"));
    }

    #[test]
    fn constant_time_compare() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"abcd"));
    }
}
