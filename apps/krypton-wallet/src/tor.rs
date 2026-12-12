//! Tor for the wallet's own connections, without the owner typing anything.
//!
//! A Tor already running on this computer may be used: the Tor service (127.0.0.1:9050) or
//! Tor Browser (127.0.0.1:9150), once Tor's own check has seen a connection through it come
//! out of a Tor exit; on Windows only without a Tor of the wallet's own, and only a listener
//! that is this user's `tor.exe` (see [`external`]). Otherwise the wallet starts a Tor of its
//! own: the one installed with it (`tor\tor.exe` next to `krypton-wallet.exe` on Windows) or
//! the system's `tor` (Linux), with its own data folder
//! under the wallet's, on a free port of 127.0.0.1 and without a control port, and waits
//! until it has connected to the Tor network ("Bootstrapped 100%"). That Tor is stopped when
//! the wallet quits (and ends by itself within seconds if the wallet is killed: it watches
//! the wallet's process), and started again if it ends while it is wanted.
//!
//! Only [`socks`] tells the gate in [`crate::proxy`] where Tor is, and only once it is ready:
//! until then the gate refuses every connection of a private mode.

use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The ports of a Tor that runs anyway: the Tor service, then Tor Browser.
const KNOWN: [(u16, Source); 2] = [(9050, Source::Service), (9150, Source::Browser)];
/// A Tor of the wallet's own that has not connected after this long is reported as slow
/// (it keeps trying).
const SLOW: Duration = Duration::from_secs(120);
/// A Tor of its own that ends within this time of its start counts as a quick end.
const RAN_LONG: Duration = Duration::from_secs(60);
/// Tor's own check of where a connection comes out.
const TOR_CHECK: &str = "https://check.torproject.org/api/ip";
/// How often a Tor that runs anyway is checked again, and how long a port that failed the
/// checks is left alone.
const RECHECK: Duration = Duration::from_secs(30 * 60);
const DISTRUST: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Off,
    Looking,
    Starting,
    Running,
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The Tor service of this computer (port 9050).
    Service,
    /// Tor Browser (port 9150).
    Browser,
    /// The Tor installed with the wallet.
    Bundled,
    /// The system's `tor` program, started by the wallet (Linux, macOS).
    #[cfg_attr(windows, allow(dead_code))]
    System,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Service => "service",
            Source::Browser => "browser",
            Source::Bundled => "bundled",
            Source::System => "system",
        }
    }
}

struct State {
    phase: Phase,
    source: Option<Source>,
    port: Option<u16>,
    /// Bootstrap progress in percent, and Tor's own words for the step.
    progress: u8,
    step: String,
    /// Why Tor is not available: `no_tor` (none found), `exited` (it keeps ending).
    why: &'static str,
    /// Tor's last warning or error, for the page.
    detail: String,
    since: Option<Instant>,
    /// Starts of a Tor of its own in this run of the wallet.
    starts: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    phase: Phase::Off,
    source: None,
    port: None,
    progress: 0,
    step: String::new(),
    why: "",
    detail: String::new(),
    since: None,
    starts: 0,
});
static WANTED: AtomicBool = AtomicBool::new(false);
/// Changes with every switch on or off: a manager thread of an earlier switch-on ends.
static EPOCH: AtomicU64 = AtomicU64::new(0);
/// A Tor the wallet started, with the switch-on it belongs to.
static CHILD: Mutex<Option<(u64, Child)>> = Mutex::new(None);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Wants Tor (a private mode is on) or not. Switching on starts looking for Tor, or starting
/// it, in the background; switching off stops a Tor the wallet started.
pub fn want(dir: &Path, on: bool) {
    *DIR.lock() = Some(dir.to_path_buf());
    if WANTED.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let epoch = EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
    if on {
        set(|s| {
            s.phase = Phase::Looking;
            s.why = "";
            s.detail.clear();
        });
        let spawned = std::thread::Builder::new()
            .name("tor".into())
            .spawn(move || run(epoch));
        if spawned.is_err() {
            set(|s| {
                s.phase = Phase::Unavailable;
                s.why = "exited";
            });
        }
    } else {
        stop_child();
        set(|s| {
            s.phase = Phase::Off;
            s.source = None;
            s.port = None;
            s.progress = 0;
            s.step.clear();
            s.why = "";
            s.detail.clear();
            s.since = None;
        });
        crate::proxy::reroute();
    }
}

/// The wallet quits: a Tor it started ends with it.
pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    EPOCH.fetch_add(1, Ordering::SeqCst);
    stop_child();
}

/// Where Tor takes connections, once it is ready for them.
pub fn socks() -> Option<u16> {
    let s = STATE.lock();
    (s.phase == Phase::Running).then_some(s.port).flatten()
}

/// Tor as the Privacy Center shows it.
pub fn status() -> Value {
    let s = STATE.lock();
    let phase = match s.phase {
        Phase::Off => "off",
        Phase::Looking => "looking",
        Phase::Starting => "starting",
        Phase::Running => "running",
        Phase::Unavailable => "unavailable",
    };
    let secs = s.since.map(|t| t.elapsed().as_secs());
    json!({
        "phase": phase,
        "source": s.source.map(Source::name),
        "port": s.port,
        "progress": s.progress,
        "step": s.step,
        "why": s.why,
        "detail": s.detail,
        "secs": secs,
        "slow": s.phase == Phase::Starting && secs.is_some_and(|t| t >= SLOW.as_secs()),
        "restarts": s.starts.saturating_sub(1),
        "bundled": bundled().is_some(),
        "os": std::env::consts::OS,
    })
}

fn set(f: impl FnOnce(&mut State)) {
    f(&mut STATE.lock());
}

fn alive(epoch: u64) -> bool {
    WANTED.load(Ordering::SeqCst) && EPOCH.load(Ordering::SeqCst) == epoch
}

/// [`set`] for the manager of switch-on `epoch`, while it is still the wanted one.
fn put(epoch: u64, f: impl FnOnce(&mut State)) {
    let mut s = STATE.lock();
    if alive(epoch) {
        f(&mut s);
    }
}

/// Sleeps up to `d`, or less once Tor is no longer wanted.
fn wait(epoch: u64, d: Duration) {
    let end = Instant::now() + d;
    while alive(epoch) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// How long to wait before starting Tor again after `quick` quick ends in a row.
pub(crate) fn restart_after(quick: u32) -> Duration {
    Duration::from_secs(2u64 << quick.min(5)).min(Duration::from_secs(60))
}

fn run(epoch: u64) {
    let mut quick = 0u32;
    let mut distrusted: HashMap<u16, Instant> = HashMap::new();
    while alive(epoch) {
        if let Some((port, source)) = external(epoch, &mut distrusted) {
            put(epoch, |s| {
                s.phase = Phase::Running;
                s.source = Some(source);
                s.port = Some(port);
                s.progress = 100;
                s.step.clear();
                s.why = "";
                s.detail.clear();
                s.since = Some(Instant::now());
            });
            crate::proxy::reroute();
            let mut checked = Instant::now();
            while alive(epoch) && answers(port) {
                wait(epoch, Duration::from_secs(5));
                if alive(epoch) && checked.elapsed() >= RECHECK {
                    if !trusted_listener(port) || !exits_through_tor(port, TOR_CHECK) {
                        distrusted.insert(port, Instant::now());
                        break;
                    }
                    checked = Instant::now();
                }
            }
            if !alive(epoch) {
                break;
            }
            put(epoch, |s| {
                s.phase = Phase::Looking;
                s.port = None;
            });
            crate::proxy::reroute();
            continue;
        }
        let Some((bin, source)) = find() else {
            put(epoch, |s| {
                s.phase = Phase::Unavailable;
                s.source = None;
                s.port = None;
                s.why = "no_tor";
            });
            wait(epoch, Duration::from_secs(10));
            continue;
        };
        let started = Instant::now();
        if let Err(e) = launch(&bin, source, epoch) {
            put(epoch, |s| s.detail = e);
        }
        if !alive(epoch) {
            break;
        }
        quick = if started.elapsed() < RAN_LONG {
            quick.saturating_add(1)
        } else {
            0
        };
        put(epoch, |s| {
            s.phase = if quick >= 3 {
                Phase::Unavailable
            } else {
                Phase::Starting
            };
            s.port = None;
            s.progress = 0;
            s.step.clear();
            s.why = "exited";
        });
        crate::proxy::reroute();
        wait(epoch, restart_after(quick));
    }
}

/// A Tor that runs anyway and may carry the wallet's connections. On Windows any program of
/// any user can listen on 9050 or 9150, so there the wallet's own Tor always comes first,
/// and a Tor that runs anyway is used only when the listener is a `tor.exe` (or Tor
/// Browser's `firefox.exe`) of this user. Everywhere, Tor's own check must see a connection
/// through it come out of a Tor exit before it is used (and again now and then). A port that
/// fails is left alone for a while; its program never gets a connection of the wallet.
fn external(epoch: u64, distrusted: &mut HashMap<u16, Instant>) -> Option<(u16, Source)> {
    if cfg!(windows) && bundled().is_some() {
        return None;
    }
    distrusted.retain(|_, t| t.elapsed() < DISTRUST);
    for (port, source) in KNOWN {
        if !alive(epoch) || distrusted.contains_key(&port) || !answers(port) {
            continue;
        }
        if trusted_listener(port) && exits_through_tor(port, TOR_CHECK) {
            return Some((port, source));
        }
        distrusted.insert(port, Instant::now());
        put(epoch, |s| {
            s.detail = format!("port {port} answers, but not as this user's Tor: it is not used")
        });
    }
    None
}

/// Whether Tor's own check (`url`, which answers `{"IsTor": true, ...}`) sees a connection
/// through the SOCKS port `port` come out of a Tor exit. Asked twice at most.
pub(crate) fn exits_through_tor(port: u16, url: &str) -> bool {
    let Ok(proxy) = reqwest::Proxy::all(format!("socks5h://gk-check:gk@127.0.0.1:{port}")) else {
        return false;
    };
    let Ok(c) = reqwest::blocking::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return false;
    };
    (0..2).any(|_| {
        c.get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json::<Value>())
            .is_ok_and(|v| v["IsTor"].as_bool() == Some(true))
    })
}

/// A `tor.exe`, or Tor Browser's `firefox.exe`.
#[cfg(windows)]
pub(crate) fn tor_image(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("tor.exe") || n.eq_ignore_ascii_case("firefox.exe"))
}

/// Whether every program listening on 127.0.0.1:`port` is a Tor of this user. Elsewhere the
/// ports below 1024 are not the question: the system's Tor service is trusted as such, and
/// Tor's own check decides.
#[cfg(not(windows))]
fn trusted_listener(_port: u16) -> bool {
    true
}

#[cfg(windows)]
fn trusted_listener(port: u16) -> bool {
    let pids = win::listeners(port);
    !pids.is_empty()
        && pids
            .iter()
            .all(|&pid| win::own_image(pid).is_some_and(|p| tor_image(&p)))
}

#[cfg(windows)]
pub(crate) mod win {
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Security::{
        EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    const AF_INET: u32 = 2;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    /// The processes listening on `port` at 127.0.0.1 or 0.0.0.0 (IPv4: where the wallet
    /// connects).
    pub fn listeners(port: u16) -> Vec<u32> {
        let mut size = 0u32;
        let mut buf: Vec<u32> = Vec::new();
        for _ in 0..4 {
            buf.resize(size as usize / 4 + 1, 0);
            size = (buf.len() * 4) as u32;
            // SAFETY: `buf` holds `size` bytes, aligned for the table's u32 fields.
            let r = unsafe {
                GetExtendedTcpTable(
                    buf.as_mut_ptr().cast(),
                    &mut size,
                    0,
                    AF_INET,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            match r {
                0 => {
                    // dwNumEntries, then rows of six u32: state, local address, local port,
                    // remote address, remote port, owning process.
                    let n = buf[0] as usize;
                    return buf[1..]
                        .as_chunks::<6>()
                        .0
                        .iter()
                        .take(n)
                        .filter(|r| {
                            u16::from_be((r[2] & 0xffff) as u16) == port
                                && matches!(r[1].to_ne_bytes(), [127, 0, 0, 1] | [0, 0, 0, 0])
                        })
                        .map(|r| r[5])
                        .collect();
                }
                ERROR_INSUFFICIENT_BUFFER => continue,
                _ => return Vec::new(),
            }
        }
        Vec::new()
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this code opened, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// The account a process runs as (its token's user), as an opaque buffer.
    fn user(process: HANDLE) -> Option<Vec<u64>> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: plain Win32 calls on handles owned here; every buffer is sized by the call.
        unsafe {
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let token = Handle(token);
            let mut need = 0u32;
            GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut need);
            if need == 0 {
                return None;
            }
            let mut buf = vec![0u64; need as usize / 8 + 1];
            let len = (buf.len() * 8) as u32;
            (GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut need) != 0)
                .then_some(buf)
        }
    }

    /// The program file of process `pid`, if it runs as the same user as this wallet.
    pub fn own_image(pid: u32) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        // SAFETY: as in `user`; TOKEN_USER is at the start of the buffers `user` returns.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let h = Handle(h);
            let (theirs, mine) = (user(h.0)?, user(GetCurrentProcess())?);
            let (a, b) = (
                &*(theirs.as_ptr() as *const TOKEN_USER),
                &*(mine.as_ptr() as *const TOKEN_USER),
            );
            if EqualSid(a.User.Sid, b.User.Sid) == 0 {
                return None;
            }
            let mut name = vec![0u16; 1024];
            let mut len = name.len() as u32;
            if QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len) == 0
            {
                return None;
            }
            Some(PathBuf::from(std::ffi::OsString::from_wide(
                &name[..len as usize],
            )))
        }
    }
}

/// Whether a SOCKS5 server answers on 127.0.0.1:`port` (a greeting without authentication,
/// nothing else is sent).
pub(crate) fn answers(port: u16) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(1500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(1500)));
    let mut r = [0u8; 2];
    s.write_all(&[5, 1, 0]).is_ok() && s.read_exact(&mut r).is_ok() && r == [5, 0]
}

/// The Tor installed with the wallet: `tor/tor.exe` (`tor/tor`) next to the wallet's program.
fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe
        .parent()?
        .join("tor")
        .join(if cfg!(windows) { "tor.exe" } else { "tor" });
    p.is_file().then_some(p)
}

/// The Tor program to start: the one installed with the wallet, else the system's.
fn find() -> Option<(PathBuf, Source)> {
    if let Some(p) = bundled() {
        return Some((p, Source::Bundled));
    }
    #[cfg(unix)]
    for p in [
        "/usr/bin/tor",
        "/usr/sbin/tor",
        "/usr/local/bin/tor",
        "/opt/homebrew/bin/tor",
    ] {
        if Path::new(p).is_file() {
            return Some((PathBuf::from(p), Source::System));
        }
    }
    None
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// The bootstrap progress in one line of Tor's log: percent and Tor's words for the step.
pub(crate) fn bootstrap(line: &str) -> Option<(u8, String)> {
    let rest = &line[line.find("Bootstrapped ")? + "Bootstrapped ".len()..];
    let pct: u8 = rest[..rest.find('%')?].parse().ok().filter(|p| *p <= 100)?;
    let step = rest
        .split_once("): ")
        .map(|(_, s)| s)
        .unwrap_or("")
        .trim()
        .chars()
        .take(120)
        .collect();
    Some((pct, step))
}

/// Tor's warnings and errors, as the page may show them.
pub(crate) fn complaint(line: &str) -> Option<String> {
    let at = line.find("[warn] ").or_else(|| line.find("[err] "))?;
    let msg = line[at..].split_once("] ")?.1.trim();
    Some(msg.chars().filter(|c| !c.is_control()).take(240).collect())
}

/// The options a Tor of the wallet's own runs with: SOCKS on 127.0.0.1 only, no control
/// port, its own data folder, and it ends when the wallet's process does.
pub(crate) fn options(data: &Path, port: u16, bin_dir: Option<&Path>, owner: u32) -> Vec<String> {
    let mut o: Vec<String> = [
        "--DataDirectory",
        &data.display().to_string(),
        "--SocksPort",
        &format!("127.0.0.1:{port}"),
        "--ControlPort",
        "0",
        "--ClientOnly",
        "1",
        "--AvoidDiskWrites",
        "1",
        "--Log",
        "notice stdout",
        "--__OwningControllerProcess",
        &owner.to_string(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for (opt, file) in [("--GeoIPFile", "geoip"), ("--GeoIPv6File", "geoip6")] {
        if let Some(f) = bin_dir.map(|d| d.join(file)).filter(|f| f.is_file()) {
            o.extend([opt.to_string(), f.display().to_string()]);
        }
    }
    o
}

/// Starts Tor and follows its log until it ends (or is no longer wanted).
fn launch(bin: &Path, source: Source, epoch: u64) -> Result<(), String> {
    let base = DIR.lock().clone().ok_or("no data folder")?;
    let data = base.join("tor");
    std::fs::create_dir_all(&data).map_err(|e| format!("tor data folder: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700));
    }
    // An empty configuration of its own: a torrc of the system (another SocksPort, a
    // service user) is never read.
    let torrc = base.join("torrc");
    std::fs::write(
        &torrc,
        "# Genoryn Krypton: every option is given on the command line.\n",
    )
    .map_err(|e| format!("torrc: {e}"))?;
    let port = free_port().map_err(|e| format!("no free port: {e}"))?;
    let mut cmd = Command::new(bin);
    cmd.arg("-f")
        .arg(&torrc)
        .arg("--defaults-torrc")
        .arg(&torrc)
        .args(options(&data, port, bin.parent(), std::process::id()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(d) = bin.parent() {
        cmd.current_dir(d);
    }
    let mut child = crate::hidden(&mut cmd)
        .spawn()
        .map_err(|e| format!("could not start Tor: {e}"))?;
    let out = child.stdout.take();
    {
        // Under the lock: a switch-off between the start and here kills it at once.
        let mut slot = CHILD.lock();
        if !alive(epoch) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        if let Some((_, mut old)) = slot.replace((epoch, child)) {
            let _ = old.kill();
            let _ = old.wait();
        }
    }
    put(epoch, |s| {
        s.phase = Phase::Starting;
        s.source = Some(source);
        s.port = Some(port);
        s.progress = 0;
        s.step.clear();
        s.since = Some(Instant::now());
        s.starts += 1;
    });
    if let Some(out) = out {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if let Some((pct, step)) = bootstrap(&line) {
                let ready = pct == 100;
                put(epoch, |s| {
                    s.progress = pct;
                    s.step = step;
                    if ready {
                        s.phase = Phase::Running;
                        s.why = "";
                        s.detail.clear();
                    }
                });
                if ready {
                    crate::proxy::reroute();
                }
            } else if let Some(c) = complaint(&line) {
                put(epoch, |s| s.detail = c);
            }
            if !alive(epoch) {
                break;
            }
        }
    }
    let mut slot = CHILD.lock();
    if slot.as_ref().is_some_and(|(e, _)| *e == epoch)
        && let Some((_, mut c)) = slot.take()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
    Ok(())
}

fn stop_child() {
    if let Some((_, mut c)) = CHILD.lock().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_lines_are_read() {
        assert_eq!(
            bootstrap(
                "Dec 12 06:30:00.000 [notice] Bootstrapped 45% (requesting_descriptors): Asking for relay descriptors"
            ),
            Some((45, "Asking for relay descriptors".into()))
        );
        assert_eq!(
            bootstrap("Dec 12 06:30:09.000 [notice] Bootstrapped 100% (done): Done"),
            Some((100, "Done".into()))
        );
        assert_eq!(bootstrap("[notice] Bootstrapped 140% (x): y"), None);
        assert_eq!(
            bootstrap("[notice] Opening Socks listener on 127.0.0.1:9"),
            None
        );
        assert_eq!(
            complaint("Dec 12 [warn] Problem bootstrapping. Stuck at 5% (conn)"),
            Some("Problem bootstrapping. Stuck at 5% (conn)".into())
        );
        assert_eq!(complaint("Dec 12 [notice] fine"), None);
    }

    #[test]
    fn its_own_tor_listens_on_this_computer_only_without_control_port() {
        let o = options(Path::new("/data/tor"), 41234, None, 77);
        let at = |k: &str| o[o.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!(at("--SocksPort"), "127.0.0.1:41234");
        assert_eq!(at("--ControlPort"), "0");
        assert_eq!(at("--__OwningControllerProcess"), "77");
        assert_eq!(
            at("--DataDirectory"),
            Path::new("/data/tor").display().to_string()
        );
        assert!(!o.iter().any(|x| x.contains("0.0.0.0")));
    }

    #[test]
    fn a_tor_that_keeps_ending_is_started_less_often() {
        assert_eq!(restart_after(0), Duration::from_secs(2));
        assert_eq!(restart_after(2), Duration::from_secs(8));
        assert_eq!(restart_after(9), Duration::from_secs(60));
    }

    #[test]
    fn a_socks_port_is_used_only_once_tor_sees_it_come_out_of_an_exit() {
        use crate::proxy::tests::{fake_tor, http_server};
        let exit = http_server(r#"{"IsTor":true,"IP":"185.220.101.1"}"#);
        let not = http_server(r#"{"IsTor":false,"IP":"203.0.113.9"}"#);
        let odd = http_server("not json");
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let url = "http://check.example/api/ip";
        assert!(exits_through_tor(fake_tor(exit, seen.clone()), url));
        assert!(
            !exits_through_tor(fake_tor(not, seen.clone()), url),
            "a proxy that is not Tor"
        );
        assert!(!exits_through_tor(fake_tor(odd, seen.clone()), url));
        assert!(
            !exits_through_tor(free_port().unwrap(), url),
            "nothing there"
        );
        assert_eq!(
            seen.lock()[0].1,
            "check.example",
            "the name goes to the proxy as it is"
        );
    }

    #[cfg(windows)]
    #[test]
    fn only_tor_programs_may_listen_for_the_wallet() {
        for ok in [
            r"C:\Tor\tor.exe",
            r"C:\x\TOR.EXE",
            r"D:\Tor Browser\Browser\firefox.exe",
        ] {
            assert!(tor_image(Path::new(ok)), "{ok}");
        }
        for bad in [
            r"C:\x\tor.exe.bak",
            r"C:\x\notor.exe",
            r"C:\x\ssh.exe",
            r"C:\x\tor",
        ] {
            assert!(!tor_image(Path::new(bad)), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_listener_is_known_by_its_process_and_its_user() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(win::listeners(port), vec![std::process::id()]);
        let me = win::own_image(std::process::id()).unwrap();
        assert_eq!(me.file_name(), std::env::current_exe().unwrap().file_name());
        assert!(!trusted_listener(port), "this user's program, but not Tor");
        drop(l);
        assert!(win::listeners(port).is_empty());
        assert!(!trusted_listener(port), "nobody listens");
    }

    #[test]
    fn only_a_socks5_server_counts_as_tor() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for (i, c) in l.incoming().take(2).enumerate() {
                let mut c = c.unwrap();
                let mut b = [0u8; 3];
                c.read_exact(&mut b).unwrap();
                let _ = c.write_all(if i == 0 { &[5, 0] } else { b"HT" });
            }
        });
        assert!(answers(port), "a SOCKS5 greeting");
        assert!(!answers(port), "something else");
        t.join().unwrap();
        assert!(!answers(free_port().unwrap()), "nothing");
    }
}
