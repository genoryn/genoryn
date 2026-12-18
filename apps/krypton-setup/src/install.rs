//! Per-user installation (no administrator rights): files, shortcuts, uninstaller entry.

use anyhow::{Context, Result};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

pub const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));
pub const APP_NAME: &str = "Genoryn Krypton";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GenorynKrypton";
pub const UNINSTALLER: &str = "Uninstall Genoryn Krypton.exe";
/// Every file an install put into the folder (one relative path per line): uninstalling
/// removes these and nothing else.
const MANIFEST: &str = "installed-files.txt";

#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub desktop: bool,
    pub start_menu: bool,
}

/// Shared progress for the UI: permille done and the current step text.
#[derive(Default)]
pub struct Progress {
    pub permille: AtomicU32,
    pub step: parking::Text,
}

pub mod parking {
    use std::sync::Mutex;
    #[derive(Default)]
    pub struct Text(Mutex<String>);
    impl Text {
        pub fn set(&self, s: &str) {
            *self.0.lock().unwrap() = s.to_string();
        }
        pub fn get(&self) -> String {
            self.0.lock().unwrap().clone()
        }
    }
}

pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Programs").join(APP_NAME)
}

/// Whether `dir` holds an install of ours (or a copy of the app).
fn is_ours(dir: &Path) -> bool {
    dir.join(MANIFEST).is_file()
        || dir.join(UNINSTALLER).is_file()
        || dir.join("krypton-wallet.exe").is_file()
}

/// The folder an install goes into: the chosen one when it is ours or empty, otherwise
/// a "Genoryn Krypton" folder inside it, so a drive, the profile or any folder with other
/// files in it is never treated as the app's own.
pub fn install_dir(chosen: &Path) -> PathBuf {
    let empty = std::fs::read_dir(chosen).map_or(true, |mut rd| rd.next().is_none());
    if chosen.parent().is_some() && (is_ours(chosen) || empty) {
        chosen.to_path_buf()
    } else {
        chosen.join(APP_NAME)
    }
}

/// The files of this installer's payload, as relative paths.
fn payload_files() -> Vec<PathBuf> {
    let Ok(mut z) = zip::ZipArchive::new(Cursor::new(PAYLOAD)) else {
        return Vec::new();
    };
    (0..z.len())
        .filter_map(|i| {
            let f = z.by_index(i).ok()?;
            (!f.is_dir()).then(|| f.enclosed_name()).flatten()
        })
        .collect()
}

/// A relative path that stays inside the install folder.
fn inside(rel: &Path) -> bool {
    !rel.as_os_str().is_empty()
        && rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn read_manifest(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join(MANIFEST))
        .unwrap_or_default()
        .lines()
        .map(|l| PathBuf::from(l.trim()))
        .filter(|p| inside(p))
        .collect()
}

/// The program's own Windows tools, from the system folder only (a `powershell.exe` or
/// `cmd.exe` next to the installer, say in Downloads, is never the one run).
#[cfg(windows)]
fn system_tool(rel: &str) -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join(rel)
}

/// Resolves a per-user shell folder the way Explorer does, so redirected folders
/// (OneDrive Desktop, roaming profiles) get the shortcut the user actually sees.
#[cfg(windows)]
fn shell_folder(name: &str) -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders")
        .ok()?;
    let raw: String = key.get_value(name).ok()?;
    let mut out = String::new();
    let mut rest = raw.as_str();
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else {
            break;
        };
        out.push_str(&rest[..start]);
        let var = &rest[start + 1..start + 1 + len];
        match std::env::var(var) {
            Ok(v) => out.push_str(&v),
            Err(_) => out.push_str(&rest[start..start + len + 2]),
        }
        rest = &rest[start + len + 2..];
    }
    out.push_str(rest);
    let p = PathBuf::from(out);
    (p.is_absolute() && p.is_dir()).then_some(p)
}

#[cfg(not(windows))]
fn shell_folder(_: &str) -> Option<PathBuf> {
    None
}

fn desktop_dir() -> Option<PathBuf> {
    shell_folder("Desktop")
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop")))
}

fn start_menu_dir() -> Option<PathBuf> {
    shell_folder("Programs")
        .or_else(|| {
            std::env::var_os("APPDATA")
                .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"))
        })
        .map(|p| p.join(APP_NAME))
}

/// Unredirected desktop location; a stale shortcut there is removed on upgrade and uninstall.
fn legacy_desktop_lnk() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|p| {
        PathBuf::from(p)
            .join("Desktop")
            .join(format!("{APP_NAME}.lnk"))
    })
}

/// Stops wallet, node and miner processes started from `dir` (upgrade in place), and the
/// wallet's own Tor (`tor\tor.exe` in it; a Tor installed elsewhere is not touched).
fn stop_running(dir: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Get-Process krypton-wallet,kryptond,krypton-miner,tor -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -like '{}\\*' }} | Stop-Process -Force",
            dir.display().to_string().replace('\'', "''")
        );
        let _ = std::process::Command::new(system_tool(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000)
            .output();
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
    let _ = dir;
}

/// Removes leftovers of interrupted or in-place upgrades: the `.new`, `.old-*` and `.kept-*`
/// copies [`replace_file`] and [`swap_in`] make of the program's own files, and no other file.
fn sweep(dir: &Path, files: &[PathBuf]) {
    for rel in files {
        let dest = dir.join(rel);
        let _ = std::fs::remove_file(dest.with_extension("new"));
        let (Some(parent), Some(stem)) = (dest.parent(), dest.file_stem()) else {
            continue;
        };
        let stem = stem.to_string_lossy();
        let copies = [format!("{stem}.old-"), format!("{stem}.kept-")];
        if let Ok(rd) = std::fs::read_dir(parent) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if copies.iter().any(|c| {
                    n.strip_prefix(c.as_str()).is_some_and(|pid| {
                        !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
                    })
                }) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

#[cfg(test)]
type RenameFails = Box<dyn FnMut(&Path, &Path) -> bool>;

#[cfg(test)]
thread_local! {
    /// Makes [`rename`] fail where it returns true.
    static RENAME_FAILS: std::cell::RefCell<Option<RenameFails>> =
        const { std::cell::RefCell::new(None) };
}

fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if RENAME_FAILS.with_borrow_mut(|f| f.as_mut().is_some_and(|f| f(from, to))) {
        return Err(std::io::Error::other("rename refused by the test"));
    }
    std::fs::rename(from, to)
}

/// Replaces `dest` with `data`, even if `dest` is a running executable (Windows lets a
/// running .exe be renamed, not overwritten).
fn replace_file(dest: &Path, data: &[u8]) -> Result<()> {
    let tmp = dest.with_extension("new");
    std::fs::write(&tmp, data).with_context(|| format!("write {}", tmp.display()))?;
    put_in_place(&tmp, dest)
}

/// Where [`put_in_place`] moves a `dest` that is in use ([`sweep`] removes it later).
fn aside_of(dest: &Path) -> PathBuf {
    dest.with_extension(format!("old-{}", std::process::id()))
}

/// Puts the file written as `tmp` in the place of `dest` (see [`replace_file`]). A rename
/// replaces an existing file in one step (MoveFileExW with MOVEFILE_REPLACE_EXISTING), so
/// `dest` is never missing; one in use is moved aside first, and back if `tmp` still cannot
/// take its place.
fn put_in_place(tmp: &Path, dest: &Path) -> Result<()> {
    let Err(e) = rename(tmp, dest) else {
        return Ok(());
    };
    if !dest.is_file() {
        return Err(e).with_context(|| format!("replace {}", dest.display()));
    }
    let aside = aside_of(dest);
    rename(dest, &aside).with_context(|| {
        format!(
            "{} is in use; close Genoryn Krypton and retry",
            dest.display()
        )
    })?;
    if let Err(e) = rename(tmp, dest) {
        if rename(&aside, dest).is_err() {
            let _ = std::fs::copy(&aside, dest);
        }
        return Err(e).with_context(|| format!("replace {}", dest.display()));
    }
    Ok(())
}

/// Where [`swap_in`] keeps the old program until the new one is in place.
fn kept_of(dest: &Path) -> PathBuf {
    dest.with_extension(format!("kept-{}", std::process::id()))
}

/// Whether `dest` is a whole copy of `kept`, as far as its size tells.
fn whole(dest: &Path, kept: &Path) -> bool {
    match (std::fs::metadata(dest), std::fs::metadata(kept)) {
        (Ok(d), Ok(k)) => d.is_file() && d.len() == k.len(),
        _ => false,
    }
}

/// [`put_in_place`], keeping the old `dest` (when there was one) as [`kept_of`] to put
/// back with [`put_back`]. When it fails, the old `dest` is there again.
fn swap_in(tmp: &Path, dest: &Path) -> Result<Option<PathBuf>> {
    if !dest.is_file() {
        put_in_place(tmp, dest)?;
        return Ok(None);
    }
    let kept = kept_of(dest);
    let _ = std::fs::remove_file(&kept);
    // A second name for the old file (a copy where links are not possible): `dest` itself
    // stays in place until the rename replaces it.
    if std::fs::hard_link(dest, &kept).is_err() {
        std::fs::copy(dest, &kept).with_context(|| format!("keep {}", dest.display()))?;
    }
    if let Err(e) = put_in_place(tmp, dest) {
        // A failed replacement leaves the old `dest`, or none: the kept copy goes only once
        // `dest` is whole again.
        if !whole(dest, &kept) && rename(&kept, dest).is_err() {
            let _ = std::fs::copy(&kept, dest);
        }
        if whole(dest, &kept) {
            let _ = std::fs::remove_file(&kept);
            let _ = std::fs::remove_file(aside_of(dest));
        }
        return Err(e);
    }
    Ok(Some(kept))
}

/// Puts the old program back over the new one in one step; when that fails the new one
/// stays (a program of the other release, never none). One that was not there before
/// stays too.
fn put_back(dest: &Path, kept: Option<&Path>) -> std::io::Result<()> {
    match kept {
        Some(kept) => rename(kept, dest),
        None => Ok(()),
    }
}

/// The programs an update may replace while the wallet keeps running.
pub const NODE_PROGRAMS: [&str; 2] = ["kryptond.exe", "krypton-miner.exe"];

/// Replaces the node and the miner of an existing installation with this installer's, and
/// nothing else (the wallet's own update while a swap runs or an offer is open: the wallet
/// stays as it is, and stops and starts its node and miner around this itself). No process
/// is stopped; no shortcut, list of installed files or registry entry is touched.
pub fn install_programs(dir: &Path) -> Result<()> {
    programs_from(dir, PAYLOAD)
}

fn programs_from(dir: &Path, payload: &[u8]) -> Result<()> {
    anyhow::ensure!(
        is_ours(dir),
        "{} is not an installation of Genoryn Krypton",
        dir.display()
    );
    let mut z =
        zip::ZipArchive::new(Cursor::new(payload)).context("this installer has no payload")?;
    // Both or neither: read first, replace after.
    let mut found = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(rel) = f.enclosed_name() else {
            continue;
        };
        if f.is_dir() || !NODE_PROGRAMS.iter().any(|n| rel == Path::new(n)) {
            continue;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)?;
        anyhow::ensure!(!buf.is_empty(), "{} is empty", rel.display());
        found.push((rel, buf));
    }
    anyhow::ensure!(
        found.len() == NODE_PROGRAMS.len()
            && NODE_PROGRAMS
                .iter()
                .all(|n| found.iter().any(|(rel, _)| rel == Path::new(n))),
        "this installer does not carry the node and the miner"
    );
    // Both are written beside the old ones first: what fails (a full disk, a folder that
    // cannot be written) fails here, with both old programs still in place. Only then are
    // they put in place, one after the other; if the second cannot be, the first old one
    // goes back.
    let staged: Vec<(PathBuf, PathBuf)> = found
        .iter()
        .map(|(rel, _)| {
            let dest = dir.join(rel);
            (dest.with_extension("new"), dest)
        })
        .collect();
    let forget = |staged: &[(PathBuf, PathBuf)]| {
        for (tmp, _) in staged {
            let _ = std::fs::remove_file(tmp);
        }
    };
    for ((tmp, _), (_, buf)) in staged.iter().zip(&found) {
        if let Err(e) = std::fs::write(tmp, buf) {
            forget(&staged);
            return Err(e).with_context(|| format!("write {}", tmp.display()));
        }
    }
    let mut done: Vec<(&PathBuf, Option<PathBuf>)> = Vec::new();
    for (tmp, dest) in &staged {
        match swap_in(tmp, dest) {
            Ok(old) => done.push((dest, old)),
            Err(e) => {
                forget(&staged);
                let mut e = e;
                for (dest, old) in done.iter().rev() {
                    if let Err(back) = put_back(dest, old.as_deref()) {
                        e = e.context(format!("{} could not be put back ({back})", dest.display()));
                    }
                }
                return Err(e);
            }
        }
    }
    for old in done.iter().filter_map(|(_, old)| old.as_ref()) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

pub fn install(opts: &Options, p: &Arc<Progress>) -> Result<()> {
    let mut z =
        zip::ZipArchive::new(Cursor::new(PAYLOAD)).context("this installer has no payload")?;
    std::fs::create_dir_all(&opts.dir).context("create install directory")?;
    let mut files = read_manifest(&opts.dir);
    for f in payload_files()
        .into_iter()
        .chain([PathBuf::from(UNINSTALLER)])
    {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    #[cfg(windows)]
    market_links::check(&opts.dir)?;
    p.step.set("Preparing");
    stop_running(&opts.dir);
    sweep(&opts.dir, &files);
    let total: u64 = (0..z.len())
        .filter_map(|i| z.by_index(i).ok().map(|f| f.size()))
        .sum::<u64>()
        .max(1);
    let mut done = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(rel) = f.enclosed_name() else {
            continue;
        };
        let dest = opts.dir.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        p.step.set(&format!(
            "Installing {}",
            dest.file_name().and_then(|n| n.to_str()).unwrap_or("")
        ));
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)?;
        replace_file(&dest, &buf)?;
        done += buf.len() as u64;
        p.permille
            .store((done * 880 / total) as u32, Ordering::Relaxed);
    }
    p.step.set("Creating the uninstaller");
    let me = std::env::current_exe()?;
    let uninst = opts.dir.join(UNINSTALLER);
    if me != uninst {
        replace_file(&uninst, &std::fs::read(&me)?).context("copy uninstaller")?;
    }
    sweep(&opts.dir, &files);
    let list: String = files.iter().map(|f| format!("{}\n", f.display())).collect();
    std::fs::write(opts.dir.join(MANIFEST), list).context("write the list of installed files")?;
    p.permille.store(920, Ordering::Relaxed);
    p.step.set("Creating shortcuts");
    let wallet = opts.dir.join("krypton-wallet.exe");
    let icon = opts.dir.join("genoryn.ico");
    if opts.desktop
        && let Some(d) = desktop_dir()
    {
        let lnk = d.join(format!("{APP_NAME}.lnk"));
        shortcut(&wallet, &icon, &opts.dir, &lnk)?;
        if let Some(old) = legacy_desktop_lnk().filter(|o| *o != lnk) {
            let _ = std::fs::remove_file(old);
        }
    }
    if opts.start_menu
        && let Some(d) = start_menu_dir()
    {
        std::fs::create_dir_all(&d)?;
        shortcut(
            &wallet,
            &icon,
            &opts.dir,
            &d.join(format!("{APP_NAME}.lnk")),
        )?;
        shortcut(
            &uninst,
            &icon,
            &opts.dir,
            &d.join(format!("Uninstall {APP_NAME}.lnk")),
        )?;
    }
    p.permille.store(960, Ordering::Relaxed);
    p.step.set("Registering with Windows");
    register(&opts.dir, &uninst, &icon)?;
    p.permille.store(1000, Ordering::Relaxed);
    p.step.set("Ready");
    Ok(())
}

#[cfg(windows)]
fn shortcut(target: &Path, icon: &Path, dir: &Path, lnk: &Path) -> Result<()> {
    let mut sl = mslnk::ShellLink::new(target).map_err(|e| anyhow::anyhow!("shortcut: {e}"))?;
    sl.set_icon_location(Some(icon.to_string_lossy().into_owned()));
    sl.set_working_dir(Some(dir.to_string_lossy().into_owned()));
    sl.set_name(Some(APP_NAME.to_string()));
    sl.create_lnk(lnk)
        .map_err(|e| anyhow::anyhow!("shortcut: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn shortcut(_: &Path, _: &Path, _: &Path, _: &Path) -> Result<()> {
    Ok(())
}

/// Market links open a public draft inside the installed wallet. Always invoke
/// an absolute executable directly, never a shell or a path from the website.
#[cfg(windows)]
mod market_links {
    use super::*;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, REG_OPENED_EXISTING_KEY};

    const KEY: &str = r"Software\Classes\genoryn-market";
    const COMMAND: &str = r"shell\open\command";
    const OWNER: &str = "GenorynKryptonMarketV1";

    fn command(wallet: &Path) -> Result<String> {
        let path = wallet.to_str().context("unreadable wallet path")?;
        anyhow::ensure!(
            wallet.is_absolute()
                && !path.starts_with(r"\\")
                && wallet
                    .file_name()
                    .is_some_and(|s| s == "krypton-wallet.exe")
                && !path.contains(['"', '%'])
                && !path.chars().any(char::is_control),
            "choose a local installation path without percent signs"
        );
        Ok(format!(r#""{path}" --market-review "%1""#))
    }

    fn owns(wallet: &Path, owner: &str, value: &str) -> bool {
        wallet.to_str() == Some(owner) && command(wallet).is_ok_and(|expected| value == expected)
    }

    fn current(key: &RegKey, wallet: &Path) -> bool {
        let owner: String = key.get_value(OWNER).unwrap_or_default();
        let value: String = key
            .open_subkey(COMMAND)
            .and_then(|k| k.get_value(""))
            .unwrap_or_default();
        owns(wallet, &owner, &value)
    }

    /// A conflicting protocol must surface before replacing any programs.
    pub fn check(dir: &Path) -> Result<()> {
        let wallet = std::path::absolute(dir)?.join("krypton-wallet.exe");
        command(&wallet)?;
        match RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY) {
            Ok(key) => anyhow::ensure!(
                current(&key, &wallet),
                "another application handles Genoryn market links"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    pub fn register(dir: &Path) -> Result<()> {
        let wallet = std::path::absolute(dir)?.join("krypton-wallet.exe");
        let value = command(&wallet)?;
        anyhow::ensure!(wallet.is_file(), "missing installed wallet");
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, disposition) = user.create_subkey(KEY)?;
        if disposition == REG_OPENED_EXISTING_KEY {
            anyhow::ensure!(
                current(&key, &wallet),
                "another application handles Genoryn market links"
            );
            return Ok(());
        }
        let write = || -> std::io::Result<()> {
            key.set_value("", &"URL:Genoryn Krypton market review")?;
            key.set_value(OWNER, &wallet.as_os_str())?;
            key.create_subkey("DefaultIcon")?
                .0
                .set_value("", &format!(r#""{}",0"#, wallet.display()))?;
            key.create_subkey(COMMAND)?.0.set_value("", &value)?;
            key.set_value("URL Protocol", &"")?;
            Ok(())
        };
        if let Err(e) = write() {
            drop(key);
            let _ = user.delete_subkey_all(KEY);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn remove(dir: &Path) -> Result<()> {
        let wallet = std::path::absolute(dir)?.join("krypton-wallet.exe");
        let user = RegKey::predef(HKEY_CURRENT_USER);
        match user.open_subkey(KEY) {
            Ok(key) if current(&key, &wallet) => {
                drop(key);
                user.delete_subkey_all(KEY)?;
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn protocol_command_is_quoted_and_the_handler_must_be_ours() {
            let exe = Path::new(r"C:\A folder\krypton-wallet.exe");
            let value = command(exe).unwrap();
            assert_eq!(
                value,
                r#""C:\A folder\krypton-wallet.exe" --market-review "%1""#
            );
            let owner = exe.to_str().unwrap();
            assert!(owns(exe, owner, &value));
            assert!(!owns(exe, "", &value));
            assert!(!owns(exe, owner, &format!("{value} --port 10")));
            assert!(!owns(
                Path::new(r"C:\Other\krypton-wallet.exe"),
                owner,
                &value
            ));
            for bad in [
                r"krypton-wallet.exe",
                r"C:\%1\krypton-wallet.exe",
                r"C:\Other.exe",
                r"\\host\share\krypton-wallet.exe",
            ] {
                assert!(command(Path::new(bad)).is_err());
            }
        }
    }
}

#[cfg(windows)]
fn register(dir: &Path, uninst: &Path, icon: &Path) -> Result<()> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL_KEY)?;
    // The folder and the Tor folder in it (when the release has one).
    let size_kb: u32 = [dir.to_path_buf(), dir.join("tor")]
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| e.ok()?.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| (m.len() / 1024) as u32)
        .sum();
    k.set_value("DisplayName", &APP_NAME)?;
    k.set_value("DisplayVersion", &VERSION)?;
    k.set_value("Publisher", &"Genoryn Krypton contributors")?;
    k.set_value("DisplayIcon", &icon.to_string_lossy().as_ref())?;
    k.set_value("InstallLocation", &dir.to_string_lossy().as_ref())?;
    k.set_value(
        "UninstallString",
        &format!("\"{}\" --uninstall", uninst.display()),
    )?;
    k.set_value("URLInfoAbout", &"https://genoryn.io")?;
    k.set_value("EstimatedSize", &size_kb)?;
    k.set_value("NoModify", &1u32)?;
    k.set_value("NoRepair", &1u32)?;
    market_links::register(dir)
}

#[cfg(not(windows))]
fn register(_: &Path, _: &Path, _: &Path) -> Result<()> {
    Ok(())
}

/// Removes program files, shortcuts and the uninstaller entry. Wallet data in
/// %APPDATA%\GenorynKrypton (wallets, chain) is never touched.
pub fn uninstall(dir: &Path, p: &Arc<Progress>) -> Result<()> {
    p.step.set("Stopping Genoryn Krypton");
    stop_running(dir);
    p.permille.store(200, Ordering::Relaxed);
    p.step.set("Removing shortcuts");
    for lnk in [
        desktop_dir().map(|d| d.join(format!("{APP_NAME}.lnk"))),
        legacy_desktop_lnk(),
    ]
    .into_iter()
    .flatten()
    {
        let _ = std::fs::remove_file(lnk);
    }
    if let Some(d) = start_menu_dir() {
        let _ = std::fs::remove_dir_all(d);
    }
    p.permille.store(450, Ordering::Relaxed);
    #[cfg(windows)]
    market_links::remove(dir)?;
    p.step.set("Removing program files");
    // Only what an install put there: other files in the folder stay, and so does the
    // folder then.
    let mut files = read_manifest(dir);
    files.extend(payload_files());
    remove_installed(dir, &files);
    p.permille.store(800, Ordering::Relaxed);
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL_KEY);
    }
    // The running uninstaller removes itself after it exits, then the folder if nothing
    // else is left in it. The path goes into a cmd line, so one with characters cmd would
    // interpret is left in place.
    #[cfg(windows)]
    if !dir
        .to_string_lossy()
        .contains(['"', '%', '^', '&', '|', '<', '>', '!'])
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "ping 127.0.0.1 -n 3 > nul & del /f /q \"{}\" & rmdir \"{}\"",
            dir.join(UNINSTALLER).display(),
            dir.display()
        );
        let _ = std::process::Command::new(system_tool("cmd.exe"))
            .args(["/C", &script])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    p.permille.store(1000, Ordering::Relaxed);
    p.step
        .set("Removed. Your wallets in %APPDATA%\\GenorynKrypton were kept.");
    Ok(())
}

/// Deletes the listed files (and the folders they leave empty) and the manifest; the
/// uninstaller itself goes after it exits.
fn remove_installed(dir: &Path, files: &[PathBuf]) {
    let files: Vec<&PathBuf> = files
        .iter()
        .filter(|f| inside(f) && f.as_os_str() != UNINSTALLER)
        .collect();
    let owned: Vec<PathBuf> = files.iter().map(|f| (*f).clone()).collect();
    sweep(dir, &owned);
    for rel in &files {
        let _ = std::fs::remove_file(dir.join(rel));
    }
    for rel in &files {
        let mut d = dir.join(rel);
        while d.pop() && d != dir && d.starts_with(dir) {
            if std::fs::remove_dir(&d).is_err() {
                break;
            }
        }
    }
    let _ = std::fs::remove_file(dir.join(MANIFEST));
}

pub fn launch(dir: &Path) {
    let _ = std::process::Command::new(dir.join("krypton-wallet.exe"))
        .current_dir(dir)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gk-setup-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_folder_with_other_files_gets_its_own_subfolder() {
        let d = temp("dir");
        assert_eq!(install_dir(&d), d, "an empty folder is used as it is");
        assert_eq!(install_dir(&d.join("new")), d.join("new"));
        std::fs::write(d.join("notes.txt"), "mine").unwrap();
        assert_eq!(install_dir(&d), d.join(APP_NAME));
        std::fs::write(d.join(UNINSTALLER), "").unwrap();
        assert_eq!(install_dir(&d), d, "an install of ours is updated in place");
        let root = d.ancestors().last().unwrap().to_path_buf();
        assert_eq!(install_dir(&root), root.join(APP_NAME));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A payload as a release's: the programs by name.
    fn payload(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn a_node_only_update_replaces_the_node_and_the_miner_and_nothing_else() {
        let d = temp("node-only");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        let new = payload(&[
            ("krypton-wallet.exe", "wallet 2"),
            ("kryptond.exe", "node 2"),
            ("krypton-miner.exe", "miner 2"),
            ("README.txt", "readme 2"),
        ]);
        // Not an installation of ours: nothing is written there.
        assert!(programs_from(&d, &new).is_err());
        assert!(std::fs::read_dir(&d).unwrap().next().is_none());
        for (f, text) in [
            ("krypton-wallet.exe", "wallet 1"),
            ("kryptond.exe", "node 1"),
            ("krypton-miner.exe", "miner 1"),
            ("README.txt", "readme 1"),
        ] {
            std::fs::write(d.join(f), text).unwrap();
        }
        // An installer without both programs replaces neither.
        let half = payload(&[
            ("kryptond.exe", "node 2"),
            ("krypton-wallet.exe", "wallet 2"),
        ]);
        assert!(programs_from(&d, &half).is_err());
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 1".into(), "miner 1".into())
        );
        // The second program cannot be written (a folder stands where its new file goes):
        // the first is not replaced either, and nothing of the attempt is left behind.
        std::fs::create_dir(d.join("krypton-miner.new")).unwrap();
        assert!(programs_from(&d, &new).is_err());
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 1".into(), "miner 1".into())
        );
        assert!(!d.join("kryptond.new").exists());
        std::fs::remove_dir(d.join("krypton-miner.new")).unwrap();
        programs_from(&d, &new).unwrap();
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 2".into(), "miner 2".into())
        );
        assert_eq!(
            (read("krypton-wallet.exe"), read("README.txt")),
            ("wallet 1".into(), "readme 1".into())
        );
        let mut names: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "README.txt",
                "krypton-miner.exe",
                "krypton-wallet.exe",
                "kryptond.exe"
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    fn names(d: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn installed(name: &str) -> PathBuf {
        let d = temp(name);
        for (f, text) in [
            ("krypton-wallet.exe", "wallet 1"),
            ("kryptond.exe", "node 1"),
            ("krypton-miner.exe", "miner 1"),
        ] {
            std::fs::write(d.join(f), text).unwrap();
        }
        d
    }

    fn release() -> Vec<u8> {
        payload(&[("kryptond.exe", "node 2"), ("krypton-miner.exe", "miner 2")])
    }

    #[test]
    fn the_node_goes_back_when_the_miner_cannot_take_its_place() {
        let d = installed("rollback");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        // Written beside it fine, but a folder stands where the new miner goes.
        std::fs::remove_file(d.join("krypton-miner.exe")).unwrap();
        std::fs::create_dir(d.join("krypton-miner.exe")).unwrap();
        std::fs::write(d.join("krypton-miner.exe").join("x"), "x").unwrap();
        assert!(programs_from(&d, &release()).is_err());
        assert_eq!(read("kryptond.exe"), "node 1");
        assert!(d.join("krypton-miner.exe").join("x").is_file());
        assert_eq!(
            names(&d),
            ["krypton-miner.exe", "krypton-wallet.exe", "kryptond.exe"],
            "nothing of the attempt is left behind"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn the_node_goes_back_when_the_miner_is_held_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = installed("held");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(d.join("krypton-miner.exe"))
            .unwrap();
        assert!(programs_from(&d, &release()).is_err());
        drop(held);
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 1".into(), "miner 1".into())
        );
        assert_eq!(
            names(&d),
            ["krypton-miner.exe", "krypton-wallet.exe", "kryptond.exe"]
        );
        programs_from(&d, &release()).unwrap();
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 2".into(), "miner 2".into())
        );
        assert_eq!(
            names(&d),
            ["krypton-miner.exe", "krypton-wallet.exe", "kryptond.exe"]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    fn fail_renames(f: impl FnMut(&Path, &Path) -> bool + 'static) {
        RENAME_FAILS.with_borrow_mut(|h| *h = Some(Box::new(f)));
    }

    fn ends(p: &Path, name: &str) -> bool {
        p.file_name().is_some_and(|n| n == name)
    }

    #[test]
    fn two_failed_renames_in_a_row_leave_the_old_program() {
        let d = installed("twice");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        // Nothing can be renamed to the node: the old one moved aside comes back as a copy.
        fail_renames(|_, to| ends(to, "kryptond.exe"));
        assert!(programs_from(&d, &release()).is_err());
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 1".into(), "miner 1".into())
        );
        assert_eq!(
            names(&d),
            ["krypton-miner.exe", "krypton-wallet.exe", "kryptond.exe"]
        );
        // And the one moved aside is lost on the way back too: the kept copy comes back.
        let aside = aside_of(&d.join("kryptond.exe"));
        fail_renames(move |from, to| {
            if from == aside {
                let _ = std::fs::remove_file(from);
            }
            ends(to, "kryptond.exe")
        });
        assert!(programs_from(&d, &release()).is_err());
        assert_eq!(read("kryptond.exe"), "node 1");
        assert_eq!(
            names(&d),
            ["krypton-miner.exe", "krypton-wallet.exe", "kryptond.exe"]
        );
        fail_renames(|_, _| false);
        programs_from(&d, &release()).unwrap();
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 2".into(), "miner 2".into())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_node_that_cannot_go_back_stays_new_and_is_never_missing() {
        let d = installed("no-way-back");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        let kept = kept_of(&d.join("kryptond.exe"));
        fail_renames(move |from, to| ends(to, "krypton-miner.exe") || from == kept);
        let e = programs_from(&d, &release()).unwrap_err();
        assert!(format!("{e:#}").contains("could not be put back"), "{e:#}");
        assert_eq!(
            (read("kryptond.exe"), read("krypton-miner.exe")),
            ("node 2".into(), "miner 1".into())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Whichever renames fail, both programs are there afterwards, each whole; both are new
    /// when it succeeds, and of one release unless a program could not be put back.
    #[test]
    fn no_failed_rename_leaves_a_program_missing() {
        let d = installed("every-failure");
        let read = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default();
        for mask in 0u32..1 << 10 {
            for e in std::fs::read_dir(&d).unwrap() {
                std::fs::remove_file(e.unwrap().path()).unwrap();
            }
            for (f, text) in [
                ("krypton-wallet.exe", "wallet 1"),
                ("kryptond.exe", "node 1"),
                ("krypton-miner.exe", "miner 1"),
            ] {
                std::fs::write(d.join(f), text).unwrap();
            }
            let mut call = 0;
            fail_renames(move |_, _| {
                call += 1;
                call <= 32 && mask & (1 << (call - 1)) != 0
            });
            let r = programs_from(&d, &release());
            let (node, miner) = (read("kryptond.exe"), read("krypton-miner.exe"));
            assert!(
                ["node 1", "node 2"].contains(&node.as_str()),
                "{mask:b}: {node:?}"
            );
            assert!(
                ["miner 1", "miner 2"].contains(&miner.as_str()),
                "{mask:b}: {miner:?}"
            );
            match r {
                Ok(()) => assert_eq!((&*node, &*miner), ("node 2", "miner 2"), "{mask:b}"),
                Err(e) if !format!("{e:#}").contains("could not be put back") => {
                    assert_eq!((&*node, &*miner), ("node 1", "miner 1"), "{mask:b}: {e:#}")
                }
                Err(_) => {}
            }
            assert!(
                !names(&d).iter().any(|n| n.ends_with(".new")),
                "{mask:b}: {:?}",
                names(&d)
            );
        }
        fail_renames(|_, _| false);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_is_replaced_in_one_step() {
        let d = temp("in-place");
        let (tmp, dest) = (d.join("kryptond.new"), d.join("kryptond.exe"));
        std::fs::write(&dest, "node 1").unwrap();
        std::fs::write(&tmp, "node 2").unwrap();
        put_in_place(&tmp, &dest).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "node 2");
        assert_eq!(names(&d), ["kryptond.exe"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_cannot_be_replaced_stays() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("stays");
        let (tmp, dest) = (d.join("kryptond.new"), d.join("kryptond.exe"));
        std::fs::write(&dest, "node 1").unwrap();
        std::fs::write(&tmp, "node 2").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&dest)
            .unwrap();
        assert!(put_in_place(&tmp, &dest).is_err());
        drop(held);
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "node 1");
        assert_eq!(names(&d), ["kryptond.exe", "kryptond.new"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uninstalling_removes_only_what_was_installed() {
        let d = temp("rm");
        std::fs::create_dir_all(d.join("lib")).unwrap();
        for f in [
            "krypton-wallet.exe",
            "lib/a.dll",
            "photo.jpg",
            "keep.new",
            "krypton-wallet.old-123",
            "krypton-wallet.kept-123",
            "krypton-wallet.new",
        ] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::fs::write(
            d.join(MANIFEST),
            "krypton-wallet.exe\nlib/a.dll\n../outside.txt\n",
        )
        .unwrap();
        let files = read_manifest(&d);
        assert_eq!(files.len(), 2, "a path out of the folder is never listed");
        remove_installed(&d, &files);
        assert!(!d.join("krypton-wallet.exe").exists());
        assert!(
            !d.join("lib").exists(),
            "an emptied folder of ours goes too"
        );
        assert!(!d.join("krypton-wallet.old-123").exists());
        assert!(!d.join("krypton-wallet.kept-123").exists());
        assert!(!d.join("krypton-wallet.new").exists());
        assert!(!d.join(MANIFEST).exists());
        assert!(d.join("photo.jpg").exists(), "other files stay");
        assert!(
            d.join("keep.new").exists(),
            "only leftovers of our own files are swept"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
