//! Temperature and power draw of NVIDIA cards, read with nvidia-smi (it comes with the
//! driver and needs no extra rights). Nothing here changes a setting of any card: clocks,
//! voltages, power limits and fans stay as they are. The one thing the miner does with a
//! card that is too hot (`--max-temp`) is to stop giving it work until it has cooled down.
//! Other cards (AMD, Intel) and the CPU report nothing.

use crate::rig::Card;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How often the cards are read.
pub const EVERY: Duration = Duration::from_secs(10);

/// A paused card mines again once it is this much cooler than the limit.
pub const COOLER: f64 = 5.0;

/// Failed readings in a row after which the last ones are forgotten (and a paused card
/// mines again: nothing can be measured any more).
const MISSES: u32 = 3;

/// How long nvidia-smi may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// The most of nvidia-smi's answer that is read.
const MAX_OUTPUT: u64 = 64 << 10;

/// The cards' PCI slots are asked for as well: CUDA and nvidia-smi may number the cards
/// differently.
pub const QUERY: [&str; 2] = [
    "--query-gpu=index,pci.bus_id,temperature.gpu,power.draw",
    "--format=csv,noheader,nounits",
];

/// Where a card sits on the PCI bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pci {
    pub domain: u32,
    pub bus: u32,
    pub device: u32,
}

impl Pci {
    /// nvidia-smi's `pci.bus_id`: `00000000:01:00.0` (domain:bus:device.function, in hex).
    pub fn parse(s: &str) -> Option<Pci> {
        let (domain, rest) = s.trim().split_once(':')?;
        let (bus, rest) = rest.split_once(':')?;
        let device = rest.split('.').next()?;
        let hex = |x: &str| u32::from_str_radix(x, 16).ok();
        Some(Pci {
            domain: hex(domain)?,
            bus: hex(bus)?,
            device: hex(device)?,
        })
    }
}

/// One card's line of nvidia-smi's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub pci: Pci,
    pub temp_c: Option<f64>,
    pub power_w: Option<f64>,
}

/// A figure, if it is one and plausible (`[N/A]`, `[Not Supported]`: none).
fn figure(s: &str, max: f64) -> Option<f64> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=max).contains(v))
}

/// Reads nvidia-smi's answer to [`QUERY`]: `index, pci.bus_id, temperature, power` per line.
pub fn parse(out: &str) -> Vec<Reading> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            if f.len() != 4 {
                return None;
            }
            Some(Reading {
                pci: Pci::parse(f[1])?,
                temp_c: figure(f[2], 150.0),
                power_w: figure(f[3], 5000.0),
            })
        })
        .take(64)
        .collect()
}

/// Whether a card waits to cool down after a reading of `temp_c`: it pauses at the limit
/// and mines again once it is [`COOLER`] below it. Without a limit (0) or a reading it mines.
pub fn next_paused(paused: bool, temp_c: Option<f64>, max_temp: u32) -> bool {
    let Some(t) = temp_c else { return false };
    if max_temp == 0 {
        return false;
    }
    let max = max_temp as f64;
    if paused { t > max - COOLER } else { t >= max }
}

#[derive(Debug, PartialEq)]
pub enum Change {
    /// Card `.0` reached the limit at `.1` °C.
    Paused(usize, f64),
    /// Card `.0` mines again (at `.1` °C; none: no longer measured).
    Resumed(usize, Option<f64>),
}

/// Takes one reading (`None`: nvidia-smi did not answer) into the cards and returns the
/// cards that pause or mine again. A card without a reading of its own shows none.
pub fn apply(
    cards: &[Card],
    reading: Option<&[Reading]>,
    max_temp: u32,
    misses: &mut u32,
) -> Vec<Change> {
    let readings = match reading {
        Some(r) => {
            *misses = 0;
            r
        }
        None => {
            *misses = misses.saturating_add(1);
            if *misses < MISSES {
                return Vec::new();
            }
            &[]
        }
    };
    let mut out = Vec::new();
    for (i, c) in cards.iter().enumerate() {
        let Some(pci) = c.pci else { continue };
        let r = readings.iter().find(|r| r.pci == pci);
        let (t, p) = r.map_or((None, None), |r| (r.temp_c, r.power_w));
        c.set_reading(t, p);
        let was = c.paused();
        let now = next_paused(was, t, max_temp);
        if now != was {
            c.paused.store(now, Ordering::Relaxed);
            out.push(if now {
                Change::Paused(i, t.unwrap_or_default())
            } else {
                Change::Resumed(i, t)
            });
        }
    }
    out
}

/// The temperature limits `--max-temp` takes besides 0 (none), in °C. Below them a card
/// that is merely warm would pause for good.
pub const LIMITS: std::ops::RangeInclusive<u32> = 50..=100;

/// `--max-temp`: 0, or a limit within [`LIMITS`].
pub fn parse_limit(s: &str) -> Result<u32, String> {
    let t: u32 = s
        .trim()
        .parse()
        .map_err(|_| "a whole number of °C".to_string())?;
    if t == 0 || LIMITS.contains(&t) {
        Ok(t)
    } else {
        Err(format!(
            "use 0 (no limit) or {} to {} °C",
            LIMITS.start(),
            LIMITS.end()
        ))
    }
}

/// nvidia-smi, where the driver puts it. Only those places are tried (not the search path,
/// where another program of that name could sit).
fn program() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let files = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        [
            root.join(r"System32\nvidia-smi.exe"),
            files.join(r"NVIDIA Corporation\NVSMI\nvidia-smi.exe"),
        ]
        .into_iter()
        .find(|p| p.is_file())
    }
    #[cfg(not(windows))]
    {
        [
            "/usr/bin/nvidia-smi",
            "/usr/local/bin/nvidia-smi",
            "/opt/bin/nvidia-smi",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    }
}

/// Waits for `child` until `deadline` and kills it then: a program that has closed its
/// output but does not end is not waited for. None: it did not end by itself in time.
fn finish(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => break,
        }
    }
    let _ = child.kill();
    // A killed program ends at once; its end is collected for a moment, not waited for.
    let reap = Instant::now() + Duration::from_secs(1);
    while Instant::now() < reap && !matches!(child.try_wait(), Ok(Some(_))) {
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// One reading of all cards. `Err`: the program cannot be started at all; `Ok(None)`: it
/// failed or did not answer in time.
fn query(exe: &Path) -> std::io::Result<Option<String>> {
    use std::io::Read;
    let mut cmd = Command::new(exe);
    cmd.args(QUERY)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes up every 10 s.
        cmd.creation_flags(0x0800_0000);
    }
    let deadline = Instant::now() + PATIENCE;
    let mut child = cmd.spawn()?;
    let Some(out) = child.stdout.take() else {
        finish(&mut child, Instant::now());
        return Ok(None);
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let ok = out.take(MAX_OUTPUT).read_to_string(&mut s).is_ok();
        let _ = tx.send(ok.then_some(s));
    });
    let got = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()
        .flatten();
    let ended = finish(
        &mut child,
        if got.is_some() {
            deadline
        } else {
            Instant::now()
        },
    );
    Ok(got.filter(|_| ended.is_some_and(|s| s.success())))
}

/// Said when a temperature limit is set but no card's temperature can be read: the limit
/// then does nothing.
pub const UNREADABLE: &str = "temperature limit set but no card's temperature can be read";

fn report_unreadable(max_temp: u32, json_out: bool) {
    if json_out {
        println!(
            "{}",
            json!({"event": "temp_unreadable", "max_temp_c": max_temp})
        );
    }
    eprintln!("{UNREADABLE} (limit {max_temp} °C)");
}

/// Whether a limit is set for graphics cards none of which reports its temperature.
pub fn unreadable(cards: &[Card], max_temp: u32, gpus: bool) -> bool {
    max_temp > 0 && gpus && !cards.iter().any(|c| c.temp_c().is_some())
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn report(cards: &[Card], c: &Change, max_temp: u32, json_out: bool) {
    match *c {
        Change::Paused(i, t) => {
            let resume = max_temp as f64 - COOLER;
            if json_out {
                println!(
                    "{}",
                    json!({"event": "temp_pause", "device": i, "name": cards[i].name, "temp_c": round1(t), "max_temp_c": max_temp, "resume_at_c": resume})
                );
            } else {
                eprintln!(
                    "{}: {t:.0} °C reached the limit of {max_temp} °C: paused until it is {resume:.0} °C",
                    cards[i].name
                );
            }
        }
        Change::Resumed(i, t) => {
            if json_out {
                println!(
                    "{}",
                    json!({"event": "temp_resume", "device": i, "name": cards[i].name, "temp_c": t.map(round1)})
                );
            } else {
                match t {
                    Some(t) => eprintln!("{}: {t:.0} °C, mining again", cards[i].name),
                    None => eprintln!(
                        "{}: its temperature can no longer be read, mining again",
                        cards[i].name
                    ),
                }
            }
        }
    }
}

/// Reads the NVIDIA cards among `cards` every [`EVERY`] on a thread of its own, keeps the
/// readings on the cards and pauses a card at `max_temp` (0: never). Nothing happens when
/// no card is an NVIDIA card or nvidia-smi is not there; with a limit set for graphics
/// cards (`gpus`) that is said, and said again whenever no card's temperature can be read
/// any more.
pub fn watch(shared: Arc<crate::Shared>, max_temp: u32, json_out: bool, gpus: bool) {
    let tell = move || {
        if max_temp > 0 && gpus {
            report_unreadable(max_temp, json_out);
        }
    };
    if !shared.cards.iter().any(|c| c.pci.is_some()) {
        tell();
        return;
    }
    let Some(exe) = program() else {
        tell();
        return;
    };
    std::thread::spawn(move || {
        let cards = &shared.cards[..];
        let mut misses = 0;
        let mut told = false;
        loop {
            let (r, gone) = match query(&exe) {
                Ok(o) => (o.map(|s| parse(&s)), false),
                Err(_) => {
                    misses = MISSES;
                    (None, true)
                }
            };
            for c in apply(cards, r.as_deref(), max_temp, &mut misses) {
                report(cards, &c, max_temp, json_out);
            }
            // After a failed reading the last ones still count, until they are forgotten.
            let none = !cards.iter().any(|c| c.temp_c().is_some());
            if !none {
                told = false;
            } else if !told && (r.is_some() || gone || misses >= MISSES) {
                tell();
                told = true;
            }
            if gone {
                return;
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Where CUDA device `ordinal` sits on the PCI bus.
#[cfg(feature = "cuda")]
pub fn cuda_pci(ordinal: usize) -> Option<Pci> {
    use cudarc::driver::sys::CUdevice_attribute as A;
    let ctx = std::panic::catch_unwind(|| cudarc::driver::CudaContext::new(ordinal))
        .ok()?
        .ok()?;
    let get = |a| ctx.attribute(a).ok().and_then(|v| u32::try_from(v).ok());
    Some(Pci {
        domain: get(A::CU_DEVICE_ATTRIBUTE_PCI_DOMAIN_ID)?,
        bus: get(A::CU_DEVICE_ATTRIBUTE_PCI_BUS_ID)?,
        device: get(A::CU_DEVICE_ATTRIBUTE_PCI_DEVICE_ID)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMI: &str = "0, 00000000:01:00.0, 63, 182.45\n1, 00000000:02:00.0, 86, [N/A]\n2, 00000001:0A:00.0, [N/A], 75.10\r\nnot a line\n";

    #[test]
    fn reads_nvidia_smi() {
        let r = parse(SMI);
        assert_eq!(r.len(), 3);
        assert_eq!(
            r[0],
            Reading {
                pci: Pci {
                    domain: 0,
                    bus: 1,
                    device: 0
                },
                temp_c: Some(63.0),
                power_w: Some(182.45)
            }
        );
        assert_eq!((r[1].temp_c, r[1].power_w), (Some(86.0), None));
        assert_eq!(
            (r[2].pci.domain, r[2].pci.bus, r[2].temp_c, r[2].power_w),
            (1, 10, None, Some(75.1))
        );
        assert!(parse("").is_empty());
        assert!(parse("NVIDIA-SMI has failed because it couldn't communicate").is_empty());
        // Implausible figures are not shown.
        assert_eq!(parse("0, 00000000:01:00.0, 900, -5")[0].temp_c, None);
        assert_eq!(parse("0, 00000000:01:00.0, 900, -5")[0].power_w, None);
        assert_eq!(
            parse(&"0, 00000000:01:00.0, 50, 100\n".repeat(500)).len(),
            64
        );
    }

    #[test]
    fn a_card_pauses_at_the_limit_until_it_is_5_degrees_cooler() {
        assert!(!next_paused(false, Some(84.9), 85));
        assert!(next_paused(false, Some(85.0), 85));
        assert!(next_paused(true, Some(84.0), 85));
        assert!(next_paused(true, Some(80.1), 85));
        assert!(!next_paused(true, Some(80.0), 85));
        // No limit, or nothing measured: it mines.
        assert!(!next_paused(false, Some(120.0), 0));
        assert!(!next_paused(true, Some(120.0), 0));
        assert!(!next_paused(true, None, 85));
    }

    fn rig() -> Vec<Card> {
        vec![
            Card::new("CUDA 0", Pci::parse("00000000:02:00.0")),
            Card::new("CUDA 1", Pci::parse("00000000:01:00.0")),
            Card::new("OpenCL 0", None),
        ]
    }

    /// Readings go to the card on the same PCI slot (CUDA and nvidia-smi may number the
    /// cards differently); a hot card pauses and later mines again, and it is said once.
    #[test]
    fn readings_go_to_their_card_and_pause_it() {
        let cards = rig();
        let mut misses = 0;
        let r = parse(SMI);
        let ch = apply(&cards, Some(&r), 85, &mut misses);
        assert_eq!(ch, vec![Change::Paused(0, 86.0)]);
        assert_eq!((cards[0].temp_c(), cards[0].power_w()), (Some(86.0), None));
        assert_eq!(
            (cards[1].temp_c(), cards[1].power_w()),
            (Some(63.0), Some(182.5))
        );
        assert_eq!((cards[2].temp_c(), cards[2].power_w()), (None, None));
        assert!(cards[0].paused() && !cards[1].paused() && !cards[2].paused());
        // Still paused, and not said again.
        let warm = parse("1, 00000000:02:00.0, 82, 30");
        assert!(apply(&cards, Some(&warm), 85, &mut misses).is_empty());
        assert!(cards[0].paused());
        let cool = parse("1, 00000000:02:00.0, 80, 30");
        assert_eq!(
            apply(&cards, Some(&cool), 85, &mut misses),
            vec![Change::Resumed(0, Some(80.0))]
        );
        assert!(!cards[0].paused());
        // Without a limit the readings are still shown, nothing pauses.
        let hot = parse("1, 00000000:02:00.0, 99, 30");
        assert!(apply(&cards, Some(&hot), 0, &mut misses).is_empty());
        assert_eq!(cards[0].temp_c(), Some(99.0));
    }

    /// One failed reading changes nothing; after three in a row the readings are forgotten
    /// and a paused card mines again (it can no longer be measured).
    #[test]
    fn readings_that_stop_are_forgotten() {
        let cards = rig();
        let mut misses = 0;
        apply(&cards, Some(&parse(SMI)), 85, &mut misses);
        assert!(cards[0].paused());
        assert!(apply(&cards, None, 85, &mut misses).is_empty());
        assert!(apply(&cards, None, 85, &mut misses).is_empty());
        assert!(cards[0].paused());
        assert_eq!(cards[0].temp_c(), Some(86.0));
        assert_eq!(
            apply(&cards, None, 85, &mut misses),
            vec![Change::Resumed(0, None)]
        );
        assert_eq!((cards[0].temp_c(), cards[1].temp_c()), (None, None));
        // A reading that comes back counts from zero again.
        apply(&cards, Some(&parse(SMI)), 85, &mut misses);
        assert_eq!(misses, 0);
        assert!(cards[0].paused());
    }

    /// A limit below 50 °C would pause a card for good: only 0 or 50 to 100 are taken.
    #[test]
    fn only_sensible_limits_are_taken() {
        assert_eq!(parse_limit("0"), Ok(0));
        assert_eq!(parse_limit("50"), Ok(50));
        assert_eq!(parse_limit("85"), Ok(85));
        assert_eq!(parse_limit("100"), Ok(100));
        for bad in ["1", "30", "49", "101", "500", "-1", "", "eighty", "85.5"] {
            assert!(parse_limit(bad).is_err(), "{bad:?}");
        }
    }

    /// A limit with no readable card is reported; without a limit, or on the CPU, it is not.
    #[test]
    fn a_limit_nothing_can_measure_is_noticed() {
        let cards = rig();
        assert!(unreadable(&cards, 85, true));
        assert!(!unreadable(&cards, 0, true));
        assert!(
            !unreadable(&cards, 85, false),
            "the limit is for graphics cards"
        );
        cards[1].set_reading(Some(60.0), None);
        assert!(!unreadable(&cards, 85, true));
    }

    /// nvidia-smi is looked for only where the driver installs it.
    #[test]
    fn nvidia_smi_is_not_looked_for_on_the_search_path() {
        if let Some(p) = program() {
            assert!(p.is_absolute(), "{p:?}");
            #[cfg(windows)]
            assert!(
                p.to_string_lossy()
                    .to_lowercase()
                    .ends_with("nvidia-smi.exe")
            );
            #[cfg(not(windows))]
            assert!(
                [
                    "/usr/bin/nvidia-smi",
                    "/usr/local/bin/nvidia-smi",
                    "/opt/bin/nvidia-smi"
                ]
                .contains(&p.to_string_lossy().as_ref())
            );
        }
    }

    /// A program that does not end is killed at the deadline, not waited for.
    #[test]
    fn a_program_that_does_not_end_is_killed_at_the_deadline() {
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new(r"C:\Windows\System32\ping.exe");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = Command::new("/bin/sleep");
            c.arg("60");
            c
        };
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start");
        let t = Instant::now();
        assert_eq!(finish(&mut child, t + Duration::from_millis(300)), None);
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        assert!(
            matches!(child.try_wait(), Ok(Some(_))),
            "it was killed and has ended"
        );
    }

    #[test]
    fn reads_pci_addresses() {
        assert_eq!(
            Pci::parse("00000000:41:00.0"),
            Some(Pci {
                domain: 0,
                bus: 0x41,
                device: 0
            })
        );
        assert_eq!(Pci::parse("0000:03:1f.0").map(|p| p.device), Some(0x1f));
        assert_eq!(Pci::parse("[N/A]"), None);
        assert_eq!(Pci::parse(""), None);
    }
}
