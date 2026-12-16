//! Self-update from GitHub releases.
//!
//! A release is installed only if its `SHA256SUMS` carries a valid hybrid
//! ML-DSA-87 + SLH-DSA-SHAKE-256s signature by the project's release key (compiled
//! into this binary) and the downloaded installer matches the signed hash. A
//! compromised download host, CDN or GitHub account cannot push code without that key.

use anyhow::{Context, Result, bail, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/genoryn/genoryn/releases/latest";
const LATEST_PAGE: &str = "https://github.com/genoryn/genoryn/releases/latest";
#[cfg(target_os = "macos")]
const RELEASE_KEY_HEX: &str = include_str!("../../../docs/macos-release-key.pub");
#[cfg(not(target_os = "macos"))]
const RELEASE_KEY_HEX: &str = include_str!("../../../docs/release-key.pub");
const CTX: &[u8] = b"genoryn-krypton/release/v1";
/// The installer of 1.0.66 is 25.7 MB (1.0.0: 14.6 MB). A release whose installer outgrows
/// this cannot be installed by the wallets that carry it: raise it releases ahead.
const MAX_INSTALLER: u64 = 80 << 20;
/// A release whose download failed is not fetched again for an hour, then two, four ... at
/// most a day; another release starts over. The installer of a validly signed release can
/// still be swapped on the host for something that never matches its signed hash.
const HOLD_FIRST: u64 = 3600;
const HOLD_MAX: u64 = 24 * 3600;
/// In the wallet's folder, so a restart does not start over.
const HOLD_FILE: &str = "update-hold.json";

#[derive(Clone, Debug, Serialize)]
pub struct Available {
    pub version: String,
    pub page: String,
    /// Installer asset for this platform (None: download manually).
    #[serde(skip)]
    installer: Option<(String, String)>,
    /// From the authenticated manifest at check time. Used only to recognize
    /// an already-applied node-only update, never to authorize a download.
    #[serde(skip)]
    pub(super) installer_sha256: Option<String>,
    #[serde(skip)]
    sums: Option<String>,
    #[serde(skip)]
    sig: Option<String>,
    pub can_install: bool,
}

/// Strict `[v]MAJOR.MINOR.PATCH`: the version also names the installer file.
fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim();
    let mut it = v.strip_prefix('v').unwrap_or(v).split('.');
    let mut num = || {
        it.next()
            .filter(|s| !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse().ok())
    };
    let r = (num()?, num()?, num()?);
    it.next().is_none().then_some(r)
}

/// Whether `candidate` is a newer release than `current`.
pub fn newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Preserve the guard for a pair already at or ahead of the offered release.
/// Missing or unrecognized versions must not suppress an update attempt.
pub(super) fn programs_current(release: &str, node: &str, miner: &str) -> bool {
    match (parse(release), parse(node), parse(miner)) {
        (Some(v), Some(n), Some(m)) => n >= v && m >= v,
        _ => false,
    }
}

fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(concat!(
            "genoryn-krypton-wallet/",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(Duration::from_secs(600))
        .build()?)
}

/// The version of the latest release ("1.0.66"), read from where the page of the latest
/// release leads to. One small request to the website, which is not counted as requests to
/// GitHub's API are (sixty an hour for everyone behind one address): this is what the
/// wallet looks at every ten minutes. It only says whether [`check`] is worth asking;
/// nothing is installed on its word.
pub fn latest_version() -> Option<String> {
    let r = reqwest::blocking::Client::builder()
        .user_agent(concat!(
            "genoryn-krypton-wallet/",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?
        .get(LATEST_PAGE)
        .send()
        .ok()?;
    if !r.status().is_redirection() {
        return None;
    }
    version_of(r.headers().get(reqwest::header::LOCATION)?.to_str().ok()?)
}

/// The version a release page's address names (strictly ours, strictly a version).
fn version_of(location: &str) -> Option<String> {
    let tag = location
        .trim()
        .strip_prefix("https://github.com/genoryn/genoryn/releases/tag/v")?;
    parse(tag).map(|_| tag.to_string())
}

/// The latest release if it is newer than this build.
pub fn check() -> Result<Option<Available>> {
    let v: serde_json::Value = http()?
        .get(LATEST)
        .header("accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .json()?;
    let tag = v["tag_name"].as_str().context("release tag")?.to_string();
    if !newer(&tag, env!("CARGO_PKG_VERSION")) || v["draft"].as_bool() == Some(true) {
        return Ok(None);
    }
    let version = tag.trim().trim_start_matches('v').to_string();
    // The signed checksums name each file with its version, so binding the installer
    // name to the tag stops an old (validly signed) installer being served as an update.
    let installer_name = format!("GenorynKrypton-{version}-Windows-x64-Setup.exe");
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |pred: &dyn Fn(&str) -> bool| {
        assets.iter().find_map(|a| {
            let n = a["name"].as_str()?;
            let url = a["browser_download_url"].as_str()?;
            pred(n).then(|| (n.to_string(), url.to_string()))
        })
    };
    let installer = if cfg!(windows) {
        find(&|n: &str| n == installer_name)
    } else {
        None
    };
    let manifest = if cfg!(target_os = "macos") {
        "SHA256SUMS-macOS"
    } else {
        "SHA256SUMS"
    };
    let sums = find(&|n: &str| n == manifest).map(|x| x.1);
    let sig = find(&|n: &str| n == format!("{manifest}.sig")).map(|x| x.1);
    // Announce nothing that the release key has not signed: someone holding only the
    // GitHub account could otherwise steer users to an unsigned download page.
    let (Some(sums_url), Some(sig_url)) = (sums.clone(), sig.clone()) else {
        return Ok(None);
    };
    let c = http()?;
    let signed = signed_sums(&c, &sums_url, &sig_url)?;
    #[cfg(target_os = "macos")]
    {
        let file = format!("GenorynKrypton-{version}-macOS-Universal.dmg");
        if !signed.lines().any(|line| {
            line.split_once("  ").is_some_and(|(hash, name)| {
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && name == file
            })
        }) || find(&|n| n == file).is_none()
        {
            return Ok(None);
        }
    }
    if !signed
        .lines()
        .any(|l| l.contains(&format!("-{version}-")) || l.contains(&format!("_{version}_")))
    {
        return Ok(None);
    }
    let can_install = installer.is_some();
    Ok(Some(Available {
        page: format!("https://github.com/genoryn/genoryn/releases/tag/v{version}"),
        version,
        installer,
        installer_sha256: checksum(&signed, &installer_name),
        sums,
        sig,
        can_install,
    }))
}

/// Downloads `SHA256SUMS` and its signature; errors unless the release key signed it.
fn signed_sums(c: &reqwest::blocking::Client, sums_url: &str, sig_url: &str) -> Result<String> {
    let sums = fetch(c, sums_url, 1 << 20)?;
    let sig_hex = fetch(c, sig_url, 1 << 20)?;
    let key = hex::decode(RELEASE_KEY_HEX.trim()).context("embedded release key")?;
    let sig =
        hex::decode(String::from_utf8_lossy(&sig_hex).trim()).context("signature encoding")?;
    if !krypton_crypto::sign::hybrid_verify(&key, &sums, &sig, CTX) {
        bail!("release signature is invalid: update refused");
    }
    Ok(String::from_utf8_lossy(&sums).into_owned())
}

fn fetch(c: &reqwest::blocking::Client, url: &str, max: u64) -> Result<Vec<u8>> {
    ensure!(
        url.starts_with("https://github.com/genoryn/genoryn/"),
        "unexpected download location"
    );
    let r = c.get(url).send()?.error_for_status()?;
    if let Some(len) = r.content_length() {
        ensure!(len <= max, "download too large");
    }
    // Bounded even without a Content-Length (chunked responses).
    let mut b = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(r, max + 1), &mut b)?;
    ensure!(b.len() as u64 <= max, "download too large");
    Ok(b)
}

/// Copies at most `max` bytes of `src` into `f`; the SHA-256 of what was copied.
fn copy_capped(src: impl Read, max: u64, f: &mut std::fs::File) -> Result<String> {
    let mut src = src.take(max + 1);
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 << 10];
    let mut n = 0u64;
    loop {
        let k = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        n += k as u64;
        ensure!(n <= max, "download too large");
        h.update(&buf[..k]);
        f.write_all(&buf[..k])?;
    }
    Ok(hex::encode(h.finalize()))
}

pub(super) fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// Failed downloads of one release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Hold {
    version: String,
    failures: u32,
    /// Unix seconds; no download of `version` before.
    until: u64,
}

impl Hold {
    /// No hold ends more than [`HOLD_MAX`] from now: one that does (a clock set back, a
    /// planted file) holds nothing.
    fn valid(&self, now: u64) -> bool {
        self.until <= now.saturating_add(HOLD_MAX)
    }
    /// Seconds a download of `version` still waits at `now`.
    fn left(&self, version: &str, now: u64) -> u64 {
        if self.version != version || !self.valid(now) {
            return 0;
        }
        self.until.saturating_sub(now)
    }
    fn after_failure(prev: Option<&Hold>, version: &str, now: u64) -> Hold {
        let failures = prev
            .filter(|h| h.version == version && h.valid(now))
            .map_or(0, |h| h.failures)
            .saturating_add(1);
        let wait = (HOLD_FIRST << (failures - 1).min(5)).min(HOLD_MAX);
        Hold {
            version: version.to_string(),
            failures,
            until: now.saturating_add(wait),
        }
    }
}

/// Outer `None`: not read from the wallet's folder yet.
static HOLD: Mutex<Option<Option<Hold>>> = Mutex::new(None);

fn hold_of(state: &Path, mem: &mut Option<Option<Hold>>, now: u64) -> Option<Hold> {
    let file = state.join(HOLD_FILE);
    let h = mem.get_or_insert_with(|| {
        std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
    });
    if h.as_ref().is_some_and(|h: &Hold| !h.valid(now)) {
        *h = None;
        let _ = std::fs::remove_file(&file);
    }
    h.clone()
}

/// Kept in memory even when the file cannot be written.
fn remember(state: &Path, mem: &mut Option<Option<Hold>>, hold: Option<Hold>) {
    let file = state.join(HOLD_FILE);
    match &hold {
        Some(h) => {
            if let Ok(b) = serde_json::to_vec(h) {
                let _ = std::fs::write(&file, b);
            }
        }
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
    *mem = Some(hold);
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Downloads the installer and verifies the signed checksums. Returns its path and verified
/// SHA-256 (from this download, even if the signed manifest changed since check). A release
/// whose download failed waits (see [`HOLD_FIRST`]); `state` is the wallet's folder.
pub fn download_verified(a: &Available, dir: &Path, state: &Path) -> Result<(PathBuf, String)> {
    let t = now();
    let left = hold_of(state, &mut HOLD.lock(), t).map_or(0, |h| h.left(&a.version, t));
    if left > 0 {
        let mins = left.div_ceil(60);
        let when = if mins < 120 {
            format!("{mins} min")
        } else {
            format!("{} h", mins.div_ceil(60))
        };
        bail!(
            "an earlier download of {} failed; it is tried again in {}",
            a.version,
            when
        );
    }
    let r = download(a, dir);
    let mut mem = HOLD.lock();
    let t = now();
    let hold = match &r {
        Ok(_) => None,
        Err(_) => Some(Hold::after_failure(
            hold_of(state, &mut mem, t).as_ref(),
            &a.version,
            t,
        )),
    };
    remember(state, &mut mem, hold);
    r
}

fn checksum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (h, n) = l.split_once("  ")?;
        (n.trim() == name).then(|| h.trim().to_lowercase())
    })
}

fn download(a: &Available, dir: &Path) -> Result<(PathBuf, String)> {
    let (name, url) = a
        .installer
        .clone()
        .context("no installer for this platform")?;
    ensure!(
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
        "unexpected installer name"
    );
    ensure!(
        url.starts_with("https://github.com/genoryn/genoryn/"),
        "unexpected download location"
    );
    let c = http()?;
    let sums = signed_sums(
        &c,
        a.sums.as_deref().context("SHA256SUMS missing")?,
        a.sig.as_deref().context("SHA256SUMS.sig missing")?,
    )?;
    let want = checksum(&sums, &name).context("installer not listed in the signed checksums")?;
    let r = c.get(&url).send()?.error_for_status()?;
    if let Some(len) = r.content_length() {
        ensure!(len <= MAX_INSTALLER, "download too large");
    }
    // A fresh, unpredictable folder: nothing can be planted at the path in advance.
    let dir = dir.join(hex::encode(rand::random::<[u8; 12]>()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&name);
    let checked = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let got = copy_capped(r, MAX_INSTALLER, &mut f)?;
        ensure!(
            got == want,
            "installer hash does not match the signed checksums"
        );
        f.sync_all()?;
        drop(f);
        // Hash what is on disk right before it runs.
        ensure!(
            sha256_file(&path)? == want,
            "installer changed on disk: update refused"
        );
        Ok(())
    })();
    if checked.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    checked.map(|()| (path, want))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installer_digest_requires_the_exact_asset_name() {
        let hash = "ab".repeat(32);
        let sums = format!(
            "{}  other-setup.exe\n{}  setup.exe\r\n",
            "c".repeat(64),
            hash
        );
        assert_eq!(checksum(&sums, "setup.exe"), Some(hash));
        assert!(checksum(&sums, "missing.exe").is_none());
    }

    #[test]
    fn versions_guard_an_already_current_or_newer_pair() {
        assert!(programs_current("1.0.79", "1.0.80", "1.0.79"));
        assert!(programs_current("1.0.79", "1.0.81", "1.0.80"));
        assert!(programs_current("1.0.79", "1.0.79", "1.0.79"));
        assert!(!programs_current("1.0.79", "1.0.71", "1.0.71"));
        assert!(!programs_current("1.0.79", "1.0.80", "1.0.71"));
        assert!(!programs_current("1.0.79", "unknown", "1.0.80"));
    }

    #[test]
    fn version_order() {
        assert!(newer("v1.0.1", "1.0.0"));
        assert!(newer("1.1.0", "1.0.9"));
        assert!(newer("v2.0.0", "1.99.99"));
        assert!(!newer("v1.0.0", "1.0.0"));
        assert!(!newer("v0.9.9", "1.0.0"));
        assert!(!newer("garbage", "1.0.0"));
        assert!(!newer("v9.0.0-/../../x", "1.0.0"), "strict tags only");
        assert!(!newer("v9.0.0.1", "1.0.0"));
        assert!(!newer("v9..0", "1.0.0"));
    }
    #[test]
    fn the_latest_release_is_read_from_its_page() {
        let page = "https://github.com/genoryn/genoryn/releases/tag/";
        assert_eq!(
            version_of(&format!("{page}v1.0.66")).as_deref(),
            Some("1.0.66")
        );
        for bad in [
            format!("{page}1.0.66"),
            format!("{page}v1.0"),
            format!("{page}v1.0.66/../x"),
            format!("{page}v1.0.66?x=1"),
            "https://github.com/someone/else/releases/tag/v9.9.9".to_string(),
            "https://example.org/genoryn/genoryn/releases/tag/v9.9.9".to_string(),
            "/genoryn/genoryn/releases".to_string(),
        ] {
            assert_eq!(version_of(&bad), None, "{bad}");
        }
    }
    /// On the internet (run by hand with --ignored).
    #[test]
    #[ignore]
    fn the_release_page_names_a_version() {
        let v = latest_version().expect("the release page");
        assert!(parse(&v).is_some(), "{v}");
    }
    #[test]
    fn a_failed_download_waits_longer_each_time_up_to_a_day() {
        let t = 1_000_000;
        let mut h: Option<Hold> = None;
        let mut waits = Vec::new();
        for _ in 0..8 {
            let next = Hold::after_failure(h.as_ref(), "1.0.68", t);
            waits.push(next.left("1.0.68", t));
            h = Some(next);
        }
        assert_eq!(
            waits,
            [3600, 7200, 14400, 28800, 57600, 86400, 86400, 86400]
        );
        let h = h.unwrap();
        assert_eq!(h.left("1.0.68", t + 86400), 0);
        assert_eq!(h.left("1.0.69", t), 0, "another release is not held");
        assert_eq!(
            Hold::after_failure(Some(&h), "1.0.69", t).left("1.0.69", t),
            3600,
            "another release starts over"
        );
        // A hold ending more than a day from now (a clock set back, a planted one) holds
        // nothing, and the next failure starts over.
        assert_eq!(h.left("1.0.68", t - 1), 0);
        assert_eq!(h.left("1.0.68", 0), 0);
        let first = Hold::after_failure(None, "1.0.68", t);
        assert_eq!(first.left("1.0.68", t - 3600), 7200);
        assert_eq!(first.left("1.0.68", t - 82800), 86400);
        assert_eq!(first.left("1.0.68", t - 82801), 0);
        let far = Hold {
            until: u64::MAX,
            ..h.clone()
        };
        for now in [0, t, u64::MAX - HOLD_MAX - 1] {
            assert_eq!(far.left("1.0.68", now), 0);
        }
        assert_eq!(
            Hold::after_failure(Some(&far), "1.0.68", t).left("1.0.68", t),
            3600
        );
        assert_eq!(
            Hold::after_failure(
                Some(&Hold {
                    failures: u32::MAX,
                    ..h
                }),
                "1.0.68",
                u64::MAX
            )
            .until,
            u64::MAX
        );
    }
    #[test]
    fn the_hold_outlives_a_restart() {
        let d = std::env::temp_dir().join(format!("gk-update-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = now();
        let h = Hold::after_failure(None, "1.0.68", t);
        let mut mem = None;
        assert_eq!(hold_of(&d, &mut mem, t), None);
        remember(&d, &mut mem, Some(h.clone()));
        let mut restarted = None;
        assert_eq!(hold_of(&d, &mut restarted, t), Some(h.clone()));
        std::fs::write(d.join(HOLD_FILE), b"not json").unwrap();
        assert_eq!(hold_of(&d, &mut None, t), None);
        assert_eq!(
            hold_of(&d, &mut mem, t),
            Some(h.clone()),
            "memory holds without the file"
        );
        // The clock set back by more than a day: the hold in memory is void too.
        assert_eq!(hold_of(&d, &mut mem, t - 86401), None);
        assert_eq!(hold_of(&d, &mut mem, t), None);
        remember(&d, &mut mem, Some(h));
        remember(&d, &mut mem, None);
        assert!(!d.join(HOLD_FILE).exists());
        assert_eq!(hold_of(&d, &mut mem, t), None);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_planted_hold_holds_nothing() {
        let d = std::env::temp_dir().join(format!("gk-update-planted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = now();
        for until in [u64::MAX, t + 86401] {
            std::fs::write(
                d.join(HOLD_FILE),
                format!(r#"{{"version":"1.0.68","failures":3,"until":{until}}}"#),
            )
            .unwrap();
            let mut mem = None;
            assert_eq!(hold_of(&d, &mut mem, t), None, "{until}");
            assert!(!d.join(HOLD_FILE).exists(), "{until}");
            assert_eq!(mem, Some(None));
        }
        // One within a day is kept, as a hold this wallet wrote.
        std::fs::write(
            d.join(HOLD_FILE),
            format!(
                r#"{{"version":"1.0.68","failures":3,"until":{}}}"#,
                t + 86400
            ),
        )
        .unwrap();
        let h = hold_of(&d, &mut None, t).unwrap();
        assert_eq!(h.left("1.0.68", t), 86400);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn the_installer_download_is_capped_while_it_streams() {
        let d = std::env::temp_dir().join(format!("gk-update-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let data = vec![7u8; 200_000];
        let mut f = std::fs::File::create(d.join("ok")).unwrap();
        assert_eq!(
            copy_capped(&data[..], 200_000, &mut f).unwrap(),
            hex::encode(Sha256::digest(&data))
        );
        drop(f);
        assert_eq!(
            sha256_file(&d.join("ok")).unwrap(),
            hex::encode(Sha256::digest(&data))
        );
        let mut f = std::fs::File::create(d.join("big")).unwrap();
        assert!(copy_capped(&data[..], 199_999, &mut f).is_err());
        drop(f);
        assert!(std::fs::metadata(d.join("big")).unwrap().len() <= 199_999);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn embedded_key_is_valid_hex() {
        assert!(hex::decode(RELEASE_KEY_HEX.trim()).unwrap().len() > 1000);
    }
}
