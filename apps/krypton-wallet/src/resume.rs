//! The miner that ran before an in-app update starts again once the wallet it paid is
//! unlocked: the address it pays must be one an unlocked wallet derives from its own keys.
//! `miner-address.txt` and `wallets.json` are plain files another program can write.

use crate::App;
use krypton_core::address::Address;
use parking_lot::Mutex;
use std::path::Path;
use std::sync::Arc;

pub const FILE: &str = "resume-mining.json";

#[derive(Clone, Debug, PartialEq)]
struct Pending {
    addr: String,
    backend: String,
    max_cpu: u32,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// A miner waits for its wallet to be unlocked.
pub fn waiting() -> bool {
    PENDING.lock().is_some()
}

/// What the update left; the file goes when it names no address.
fn read(dir: &Path) -> Option<Pending> {
    let b = std::fs::read(dir.join(FILE)).ok()?;
    let addr = std::fs::read_to_string(dir.join("miner-address.txt"))
        .ok()
        .and_then(|a| Address::decode(a.trim()).ok());
    let Some(addr) = addr else {
        let _ = std::fs::remove_file(dir.join(FILE));
        return None;
    };
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
    Some(Pending {
        addr: addr.encode(),
        backend: v["backend"].as_str().unwrap_or("auto").to_string(),
        max_cpu: v["max_cpu"].as_u64().unwrap_or(50).clamp(1, 100) as u32,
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

fn unlocked(a: &App) -> Vec<Option<String>> {
    let active = a.vault.active_id();
    let ids: Vec<String> = a.vault.unlocked.lock().keys().cloned().collect();
    ids.into_iter()
        .filter(|id| !crate::vault::expired(a, id))
        .map(|id| {
            if id == active {
                a.wallet
                    .try_lock()
                    .and_then(|w| w.as_ref().map(|w| w.address().encode()))
            } else {
                a.vault.others.lock().get(&id).map(|w| w.address().encode())
            }
        })
        .collect()
}

/// Starts the waiting miner once its wallet is unlocked; true when nothing waits any more.
fn step(a: &App) -> bool {
    let Some(p) = PENDING.lock().clone() else {
        return true;
    };
    // Mining the owner started meanwhile is what stays.
    let next = if a.miner_want.lock().is_some() {
        Next::Drop
    } else {
        next(&p, &unlocked(a))
    };
    if next == Next::Wait {
        return false;
    }
    *PENDING.lock() = None;
    let _ = std::fs::remove_file(a.dir.join(FILE));
    if next == Next::Resume {
        let _ = crate::spawn_miner(a, &p.addr, &p.backend, p.max_cpu);
    }
    true
}

/// At start: a miner the update stopped waits for its wallet.
pub fn start(app: &Arc<App>) {
    let Some(p) = read(&app.dir) else {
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
        std::fs::write(d.join(FILE), r#"{"backend":"cuda","max_cpu":900}"#).unwrap();
        std::fs::write(d.join("miner-address.txt"), "not an address").unwrap();
        assert_eq!(read(&d), None);
        assert!(!d.join(FILE).exists(), "dropped");
        let a = addr(3);
        std::fs::write(d.join(FILE), r#"{"backend":"cuda","max_cpu":900}"#).unwrap();
        std::fs::write(d.join("miner-address.txt"), format!(" {}\n", a.encode())).unwrap();
        assert_eq!(
            read(&d),
            Some(Pending {
                addr: a.encode(),
                backend: "cuda".into(),
                max_cpu: 100,
            })
        );
        assert!(d.join(FILE).exists(), "kept until a wallet is unlocked");
        let _ = std::fs::remove_dir_all(&d);
    }
}
