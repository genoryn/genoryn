//! Restart only a miner explicitly started in this wallet on this computer.
//! A local file indicates the last run. It is not authority to choose the payout,
//! hardware, or limits: after unlock these must match the encrypted wallet's record.
//! One-shot markers written by earlier installers keep their old behavior.

use crate::App;
use anyhow::{Context, Result, ensure};
use krypton_core::address::Address;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

pub const FILE: &str = "miner-restart-v1.json";
const LEGACY_FILE: &str = "resume-mining.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    addr: String,
    backend: String,
    max_cpu: u32,
}

const APPROVAL: &str = "miner-restart-v1";
/// Serialize starts, automatic restarts and Stop. Never hold this across an await.
pub static CONTROL: Mutex<()> = Mutex::new(());
static PENDING: Mutex<Option<Plan>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    run: Pending,
    max_temp: u32,
    /// Match this specific run. A copied settings file is not an approval.
    run_id: String,
}

impl Plan {
    fn valid(&self, temp: u32) -> bool {
        self.max_temp == temp
            && (temp == 0 || crate::MINER_TEMPS.contains(&temp))
            && (1..=100).contains(&self.run.max_cpu)
            && matches!(
                self.run.backend.as_str(),
                "auto" | "opencl" | "cuda" | "cpu"
            )
            && self.run_id.len() == 32
            && self.run_id.bytes().all(|b| b.is_ascii_hexdigit())
            && Address::decode(&self.run.addr).is_ok_and(|a| a.encode() == self.run.addr)
    }

    fn approved(&self, approval: Option<&serde_json::Value>) -> bool {
        // Empty run_id is reserved to the pre-upgrade, one-shot path below.
        self.run_id.is_empty() || approval == Some(&serde_json::json!(self))
    }
}

fn clear_file(dir: &Path) -> Result<()> {
    for file in [FILE, LEGACY_FILE] {
        match std::fs::remove_file(dir.join(file)) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e).context("could not cancel miner restart"),
        }
    }
    Ok(())
}

pub fn cancel(dir: &Path) -> Result<()> {
    *PENDING.lock() = None;
    clear_file(dir)
}

/// Closing stops the in-process retry loop but preserves the owner's next start.
pub fn closing(app: &App) {
    *PENDING.lock() = None;
    if app.miner_stats.lock().wrong_payee.is_some() {
        let _ = clear_file(&app.dir);
    }
}

/// Change the default without ever starting a miner. Even enabling it for a
/// running miner requires its unlocked payout wallet. Disable works while locked.
pub fn configure(a: &App, enabled: bool, run: Option<&(String, String, u32)>) -> Result<()> {
    let plan = match run.filter(|_| enabled) {
        Some(run) => Some(approved_run(a, run)?),
        None => None,
    };
    cancel(&a.dir)?;
    let old = a.settings.lock().miner_restart.replace(enabled);
    if let Err(e) = a.save_settings() {
        a.settings.lock().miner_restart = old;
        return Err(e);
    }
    if let Some(plan) = plan {
        crate::write_settings(&a.dir.join(FILE), &serde_json::to_vec(&plan)?)?;
    }
    Ok(())
}

fn approved_run(a: &App, (addr, backend, max_cpu): &(String, String, u32)) -> Result<Plan> {
    let temp = a
        .settings
        .lock()
        .miner_max_temp
        .unwrap_or(crate::MINER_MAX_TEMP);
    let plan = Plan {
        run: Pending {
            addr: addr.clone(),
            backend: backend.clone(),
            max_cpu: *max_cpu,
        },
        max_temp: temp,
        run_id: hex::encode(rand::random::<[u8; 16]>()),
    };
    ensure!(plan.valid(temp), "invalid mining settings");
    let id = a.vault.active_id();
    ensure!(
        !crate::vault::expired(a, &id),
        "unlock the payout wallet first"
    );
    let mut guard = a
        .wallet
        .try_lock_for(std::time::Duration::from_secs(5))
        .context("wallet busy")?;
    let w = guard.as_mut().context("unlock the payout wallet first")?;
    ensure!(
        w.address().encode() == *addr,
        "unlock the payout wallet first"
    );
    w.set_app_data(APPROVAL, serde_json::json!(plan))?;
    Ok(plan)
}

/// A miner waits for its wallet to be unlocked.
pub fn waiting() -> bool {
    PENDING.lock().is_some()
}

/// What the update left; the file goes when it names no address.
fn read(dir: &Path) -> Option<Pending> {
    let b = std::fs::read(dir.join(LEGACY_FILE)).ok()?;
    let path = dir.join("miner-address.txt");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 16_384 {
        return None;
    }
    let addr = std::fs::read_to_string(path)
        .ok()
        .and_then(|a| Address::decode(a.trim()).ok());
    let Some(addr) = addr else {
        let _ = std::fs::remove_file(dir.join(LEGACY_FILE));
        return None;
    };
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Legacy {
        backend: String,
        max_cpu: u32,
    }
    let v: Legacy = serde_json::from_slice(&b).ok()?;
    if !matches!(v.backend.as_str(), "auto" | "cpu" | "cuda" | "opencl") {
        return None;
    }
    Some(Pending {
        addr: addr.encode(),
        backend: v.backend,
        max_cpu: v.max_cpu.clamp(1, 100),
    })
}

#[derive(Debug, PartialEq)]
enum Next {
    Wait,
    Resume,
    Drop,
}

/// `unlocked`: the address of each unlocked wallet, from its keys (`None`: the wallet is
/// out with the background sync this moment).
fn next(p: &Pending, unlocked: &[Option<String>]) -> Next {
    if unlocked
        .iter()
        .any(|a| a.as_deref() == Some(p.addr.as_str()))
    {
        Next::Resume
    } else if unlocked.is_empty() || unlocked.iter().any(Option::is_none) {
        Next::Wait
    } else {
        Next::Drop
    }
}

fn read_plan(dir: &Path, enabled: Option<bool>, temp: u32) -> Option<Plan> {
    let file = dir.join(if enabled.is_none() { LEGACY_FILE } else { FILE });
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 16_384 {
        return None;
    }
    match enabled {
        Some(false) => None,
        None => Some(Plan {
            run: read(dir)?,
            max_temp: temp,
            run_id: String::new(),
        }),
        Some(true) => {
            let plan: Plan = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
            plan.valid(temp).then_some(plan)
        }
    }
}

/// A mismatch in the encrypted plan is not the same as waiting on a different wallet.
fn unlocked(a: &App, plan: &Plan) -> Result<Vec<Option<String>>> {
    let inspect = |w: &crate::Wallet| {
        let addr = w.address().encode();
        ensure!(
            addr != plan.run.addr || plan.approved(w.app_data(APPROVAL)),
            "invalid mining settings"
        );
        Ok(addr)
    };
    let active = a.vault.active_id();
    let ids: Vec<String> = a.vault.unlocked.lock().keys().cloned().collect();
    ids.into_iter()
        .filter(|id| !crate::vault::expired(a, id))
        .map(|id| {
            if id == active {
                a.wallet
                    .try_lock()
                    .and_then(|w| w.as_ref().map(inspect))
                    .transpose()
            } else {
                a.vault.others.lock().get(&id).map(inspect).transpose()
            }
        })
        .collect()
}

/// Starts the waiting miner once its wallet is unlocked; true when nothing waits any more.
fn step(a: &App) -> bool {
    if crate::PROGRAMS_UPDATING.load(std::sync::atomic::Ordering::Acquire) {
        return false;
    }
    let _gate = CONTROL.lock();
    let Some(plan) = PENDING.lock().clone() else {
        return true;
    };
    let p = &plan.run;
    // Mining the owner started meanwhile is what stays.
    let next = if a.miner_want.lock().is_some() {
        Next::Drop
    } else {
        match unlocked(a, &plan) {
            Err(_) => Next::Drop,
            Ok(addresses) => match next(p, &addresses) {
                // Other wallets can be used without mining. Wait for the payout wallet.
                Next::Drop if !plan.run_id.is_empty() => Next::Wait,
                action => action,
            },
        }
    };
    if next == Next::Wait {
        return false;
    }
    // During a private full-node restart the public fallback is forbidden.
    // Keep the approval pending while the local node catches up. The next
    // iteration must check control, payout, lock and limits again after Stop.
    if next == Next::Resume
        && crate::proxy::private()
        && a.settings.lock().mode == "full"
        && !crate::node::synced()
    {
        return false;
    }
    *PENDING.lock() = None;
    if (next == Next::Drop || plan.run_id.is_empty())
        && let Err(e) = clear_file(&a.dir)
    {
        *a.last_error.lock() = e.to_string();
        return true;
    }
    if next == Next::Resume
        && let Err(e) = crate::start_miner(a, &p.addr, &p.backend, p.max_cpu)
    {
        let _ = clear_file(&a.dir);
        *a.last_error.lock() = format!("Mining did not resume: {e}");
    }
    true
}

/// Nothing starts at system boot or while the payout wallet stays locked.
pub fn start(app: &Arc<App>) {
    let settings = app.settings.lock();
    let Some(p) = read_plan(
        &app.dir,
        settings.miner_restart,
        settings.miner_max_temp.unwrap_or(crate::MINER_MAX_TEMP),
    ) else {
        return;
    };
    *PENDING.lock() = Some(p);
    let a = app.clone();
    tokio::spawn(async move {
        // The node comes up first.
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        loop {
            let b = a.clone();
            if tokio::task::spawn_blocking(move || step(&b))
                .await
                .unwrap_or(true)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_core::Network;

    fn addr(seed: u8) -> Address {
        let sk = krypton_crypto::kem::SecretKey::from_seed(&[seed; 96]);
        Address {
            network: Network::Devnet,
            owner: krypton_crypto::rescue::SpendKeys::from_sk(krypton_crypto::rescue::scalar(
                seed as u64,
            ))
            .owner,
            kem: sk.public().clone(),
        }
    }

    #[test]
    fn the_miner_resumes_only_for_an_unlocked_wallet_of_its_own_address() {
        let (mine, other) = (addr(1).encode(), addr(2).encode());
        let p = Pending {
            addr: mine.clone(),
            backend: "cpu".into(),
            max_cpu: 40,
        };
        assert_eq!(next(&p, &[]), Next::Wait, "nothing unlocked yet");
        assert_eq!(next(&p, &[Some(mine.clone())]), Next::Resume);
        assert_eq!(
            next(&p, &[Some(other.clone()), Some(mine.clone())]),
            Next::Resume
        );
        assert_eq!(next(&p, &[Some(other.clone())]), Next::Drop);
        assert_eq!(
            next(&p, &[Some(other), None]),
            Next::Wait,
            "a wallet out with the sync may be the one"
        );
    }

    #[test]
    fn what_the_update_left_is_read_strictly() {
        let d = std::env::temp_dir().join(format!("gk-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read(&d), None, "no update stopped a miner");
        std::fs::write(d.join(LEGACY_FILE), r#"{"backend":"cuda","max_cpu":900}"#).unwrap();
        std::fs::write(d.join("miner-address.txt"), "not an address").unwrap();
        assert_eq!(read(&d), None);
        assert!(!d.join(LEGACY_FILE).exists(), "dropped");
        let a = addr(3);
        std::fs::write(d.join(LEGACY_FILE), r#"{"backend":"cuda","max_cpu":900}"#).unwrap();
        std::fs::write(d.join("miner-address.txt"), format!(" {}\n", a.encode())).unwrap();
        assert_eq!(
            read(&d),
            Some(Pending {
                addr: a.encode(),
                backend: "cuda".into(),
                max_cpu: 100,
            })
        );
        assert!(
            d.join(LEGACY_FILE).exists(),
            "kept until a wallet is unlocked"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    fn example() -> Plan {
        Plan {
            run: Pending {
                addr: addr(9).encode(),
                backend: "cuda".into(),
                max_cpu: 45,
            },
            max_temp: 85,
            run_id: "1a".repeat(16),
        }
    }

    #[test]
    fn restart_is_bound_to_an_approved_run_and_hardware_limits() {
        let p = example();
        assert!(p.valid(85));
        assert!(!p.valid(0));
        let consent = serde_json::json!(p);
        assert!(p.approved(Some(&consent)));
        assert!(!p.approved(None));
        for (key, val) in [
            ("backend", serde_json::json!("cpu")),
            ("max_cpu", serde_json::json!(100)),
            ("addr", serde_json::json!(addr(3).encode())),
        ] {
            let mut tampered = consent.clone();
            tampered["run"][key] = val;
            assert!(!p.approved(Some(&tampered)));
        }
        let mut stale = consent.clone();
        stale["run_id"] = serde_json::json!("ff".repeat(16));
        assert!(!p.approved(Some(&stale)));
        let mut no_limit = consent.clone();
        no_limit["max_temp"] = serde_json::json!(0);
        assert!(!p.approved(Some(&no_limit)));
    }

    #[test]
    fn no_marker_no_consent_or_stop_means_no_restart() {
        let d = std::env::temp_dir().join(format!("gk-restart-{}", rand::random::<u64>()));
        std::fs::create_dir(&d).unwrap();
        assert_eq!(read_plan(&d, Some(true), 85), None);
        let mut p = example();
        let save = |v: &Plan| {
            crate::write_settings(&d.join(FILE), &serde_json::to_vec(v).unwrap()).unwrap()
        };
        save(&p);
        assert_eq!(read_plan(&d, None, 85), None);
        assert_eq!(read_plan(&d, Some(false), 85), None);
        assert_eq!(read_plan(&d, Some(true), 75), None);
        assert_eq!(read_plan(&d, Some(true), 85), Some(p.clone()));
        // Startup, closing and an installer relaunch must not consume a recurring
        // plan. Re-read it from disk on each simulated launch without re-arming.
        for _ in 0..3 {
            let restart = read_plan(&d, Some(true), 85).unwrap();
            assert!(restart.approved(Some(&serde_json::json!(p))));
            assert_eq!(next(&restart.run, &[]), Next::Wait);
            assert_eq!(
                next(&restart.run, &[Some(p.run.addr.clone())]),
                Next::Resume
            );
        }
        p.run.max_cpu = 101;
        save(&p);
        assert_eq!(read_plan(&d, Some(true), 85), None);
        p.run.max_cpu = 40;
        p.run_id.clear();
        save(&p);
        assert_eq!(read_plan(&d, Some(true), 85), None);
        std::fs::write(d.join(FILE), b"{}").unwrap();
        assert_eq!(read_plan(&d, Some(true), 85), None);
        std::fs::write(d.join(FILE), vec![0u8; 16385]).unwrap();
        assert_eq!(read_plan(&d, Some(true), 85), None);
        save(&example());
        *PENDING.lock() = Some(example());
        assert!(waiting());
        cancel(&d).unwrap();
        cancel(&d).unwrap();
        assert!(!waiting());
        assert_eq!(read_plan(&d, Some(true), 85), None);
        std::fs::remove_dir(d).unwrap();
    }
}
