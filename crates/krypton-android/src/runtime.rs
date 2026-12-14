//! One native thread owns the non-Send engine; waits do not block state/progress queries.
use crate::host::AndroidHost;
use crate::telemetry::Telemetry;
use anyhow::{Context, Result, ensure};
use futures::FutureExt;
use krypton_core::Network;
use krypton_web::Engine;
use serde_json::{Value, json};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use tokio::sync::mpsc as async_mpsc;
use tokio::task::{JoinSet, LocalSet};
use zeroize::Zeroizing;

const STOPPED: &str =
    "The wallet engine stopped. Reopen the app and check History before retrying a payment.";
type Answer = std::result::Result<Value, String>;
type Reply = mpsc::SyncSender<Answer>;
enum Work {
    Request {
        method: String,
        path: String,
        body: Zeroizing<String>,
    },
    Tick,
    Close,
}
struct Command {
    work: Work,
    reply: Reply,
}
struct Service {
    dir: PathBuf,
    network: Network,
    tx: async_mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
    telemetry: Arc<Telemetry>,
}
#[derive(Default)]
struct State {
    service: Option<Service>,
    closing: bool,
}
static STATE: Mutex<State> = Mutex::new(State {
    service: None,
    closing: false,
});

fn init_data(network: Network) -> Value {
    json!({ "version": env!("CARGO_PKG_VERSION"), "network": network.as_str() })
}

pub(crate) fn initialize(dir: &str, network: &str) -> Result<Value> {
    let network = Network::parse(network).context("unknown network")?;
    ensure!(
        Path::new(dir).is_absolute(),
        "wallet data directory must be absolute"
    );
    let dir = Path::new(dir)
        .canonicalize()
        .context("wallet data directory is unavailable")?;
    let mut state = STATE.lock().map_err(|_| anyhow::anyhow!(STOPPED))?;
    ensure!(!state.closing, "wallet is closing");
    if state.service.as_ref().is_some_and(|s| s.tx.is_closed())
        && let Some(mut old) = state.service.take()
        && let Some(thread) = old.thread.take()
    {
        let _ = thread.join();
    }
    if let Some(service) = &state.service {
        ensure!(
            service.dir == dir && service.network == network,
            "close the current wallet engine before changing its storage or network"
        );
        return Ok(init_data(network));
    }
    let (tx, rx) = async_mpsc::channel(16);
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let path = dir.clone();
    let thread = std::thread::Builder::new()
        .name("genoryn-wallet".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(_) => {
                        let _ = ready_tx.send(Err("could not start wallet runtime".into()));
                        return;
                    }
                };
                LocalSet::new().block_on(&runtime, async move {
                    let host = match AndroidHost::new(&path) {
                        Ok(h) => h,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let engine = Rc::new(Engine::with_network(host, network));
                    // Load storage before concurrent calls; this request makes no network request.
                    if let Err(e) = engine.handle("GET", "/api/ping?_poll=1", Value::Null).await {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                    if ready_tx
                        .send(Ok((init_data(network), Arc::clone(&engine.host.telemetry))))
                        .is_err()
                    {
                        return;
                    }
                    run(engine, rx).await;
                });
            }));
            // A panic never crosses the JNI ABI or exposes its payload.
            drop(result);
        })
        .context("start wallet thread")?;
    match ready_rx.recv().map_err(|_| anyhow::anyhow!(STOPPED))? {
        Ok((value, telemetry)) => {
            state.service = Some(Service {
                dir,
                network,
                tx,
                thread: Some(thread),
                telemetry,
            });
            Ok(value)
        }
        Err(error) => {
            let _ = thread.join();
            Err(anyhow::anyhow!(error))
        }
    }
}

async fn run(engine: Rc<Engine<AndroidHost>>, mut rx: async_mpsc::Receiver<Command>) {
    let mut tasks = JoinSet::new();
    let mutations = Rc::new(futures::lock::Mutex::new(()));
    let mut idle = tokio::time::interval(std::time::Duration::from_secs(15));
    idle.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut close_reply = None;
    let mut poisoned = false;
    loop {
        tokio::select! {
            _ = idle.tick() => {
                // Expire idle keys even if Android pauses UI polling. Never interrupt a mutation.
                if let Some(_gate) = mutations.try_lock() {
                    let _ = engine.handle("GET", "/api/wallets?_poll=1", Value::Null).await;
                }
            }
            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                if !matches!(result, Ok(false)) { poisoned = true; break; }
            }
            command = rx.recv(), if tasks.len() < 16 => {
                let Some(command) = command else { break; };
                if matches!(&command.work, Work::Close) {
                    close_reply = Some(command.reply);
                    break;
                }
                let engine = Rc::clone(&engine);
                let mutations = Rc::clone(&mutations);
                tasks.spawn_local(async move {
                    let result = AssertUnwindSafe(async {
                        match command.work {
                            Work::Request { method, path, body } => {
                                let _mutation = if method == "POST" { Some(mutations.lock().await) } else { None };
                                let value = checked_body(&engine, &path, &body).await?;
                                let mut result = engine.handle(&method, &path, value).await?;
                                if method == "GET" && path.split('?').next() == Some("/api/state") {
                                    result["android_sync"] = engine.host.telemetry.snapshot();
                                }
                                // After unlock, display the local receive address
                                // without waiting for any node request. Never return it
                                // for a locked or expired wallet.
                                if method == "GET" && path == "/api/wallets?snapshot=1&_poll=1"
                                    && let Some(id) = result["active"].as_str()
                                    && let Ok(address) = engine.with_wallet(id, |w| Ok(w.address().encode()))
                                {
                                    result["address"] = Value::String(address);
                                    result["settings"] = serde_json::to_value(engine.settings())?;
                                }
                                Ok(result)
                            }
                            Work::Tick => sync_round(&engine).await,
                            Work::Close => unreachable!(),
                        }
                    }).catch_unwind().await;
                    match result {
                        Ok(r) => { let _ = command.reply.send(r.map_err(|e| e.to_string())); false }
                        Err(_) => { let _ = command.reply.send(Err(STOPPED.into())); true }
                    }
                });
            }
        }
    }
    rx.close();
    while let Ok(command) = rx.try_recv() {
        let _ = command
            .reply
            .send(Err("wallet is closing; no action was started".into()));
    }
    // Let already-started payments persist before closing. Never cancel/retry a payment.
    if poisoned {
        tasks.abort_all();
    }
    while let Some(result) = tasks.join_next().await {
        if !matches!(result, Ok(false)) {
            poisoned = true;
            tasks.abort_all();
        }
    }
    let result = if poisoned {
        Err(STOPPED.into())
    } else {
        match AssertUnwindSafe(engine.handle("POST", "/api/wallets/lock-all", json!({})))
            .catch_unwind()
            .await
        {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err(STOPPED.into()),
        }
    };
    drop(engine);
    if let Some(reply) = close_reply {
        let _ = reply.send(result);
    }
}

/// Local registry lookup, never a network query. Polling must not extend the idle timer.
async fn active_wallet(engine: &Engine<AndroidHost>) -> Result<Option<(String, Option<u64>)>> {
    let registry = engine
        .handle("GET", "/api/wallets?_poll=1", Value::Null)
        .await?;
    let Some(id) = registry["active"].as_str().filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    Ok(engine
        .with_wallet(id, |wallet| Ok((id.to_owned(), wallet.synced_height())))
        .ok())
}

/// Bind payments and disclosures to the wallet reviewed in the UI, under the
/// mutation lock. A queued wallet switch must invalidate that review.
async fn checked_body(engine: &Engine<AndroidHost>, path: &str, body: &str) -> Result<Value> {
    let active = if matches!(
        path.split('?').next(),
        Some("/api/send" | "/api/proof" | "/api/verify-proof")
    ) {
        Some(active_wallet(engine).await?.context("wallet locked")?.0)
    } else {
        None
    };
    let mut value: Value = serde_json::from_str(body).context("invalid request JSON")?;
    if let Some(id) = active
        && value["expected_wallet_id"].as_str() != Some(&id)
    {
        crate::wipe(&mut value);
        anyhow::bail!("wallet locked");
    }
    Ok(value)
}

/// Persist exactly one normal engine round. The foreground UI can schedule the
/// next one promptly, and can stop between rounds on lock or backgrounding.
async fn sync_round(engine: &Engine<AndroidHost>) -> Result<Value> {
    let Some(active) = engine.host.telemetry.round() else {
        return Ok(json!({"ok": true, "running": true}));
    };
    let before = active_wallet(engine).await?;
    engine.tick().await?;
    engine.host.telemetry.completed();
    let mut result = json!({"ok": true, "catch_up": false});
    let Some((id, previous)) = before else {
        return Ok(result);
    };
    // Use one state read for the scheduler and UI. Never hand the caller a
    // snapshot of another wallet if selection changed while awaiting the node.
    let mut state = engine
        .handle("GET", "/api/state?_poll=1", Value::Null)
        .await?;
    if state["active"]["id"] != id || state["unlocked"] != true {
        return Ok(result);
    }
    if let Some(height) = state["synced_height"].as_u64() {
        result["catch_up"] =
            json!(previous.is_none_or(|old| height > old) && should_continue(&id, height, &state));
        // The five recent UI rows can be crowded out by pending transactions.
        // Only a confirmed, external GNR receipt qualifies for an alert.
        let receipt = engine.with_wallet(&id, |wallet| {
            Ok(wallet
                .history()
                .iter()
                .filter(|e| {
                    e.amount > 0
                        && e.coin.is_none()
                        && !e.txid.starts_with("payout:")
                        && !e.txid.starts_with("self:")
                })
                .filter_map(|e| e.height)
                .filter(|&h| h <= height)
                .max())
        })?;
        state["receipt_height"] = json!(receipt);
    }
    // History uses its own local paginated route. Avoid copying 100 entries
    // and their memos through JNI on every round.
    if let Some(mut history) = state.as_object_mut().and_then(|obj| obj.remove("history")) {
        crate::wipe(&mut history);
    }
    drop(active);
    state["android_sync"] = engine.host.telemetry.snapshot();
    result["state"] = state;
    Ok(result)
}

fn should_continue(id: &str, height: u64, state: &Value) -> bool {
    state["active"]["id"] == id
        && state["unlocked"] == true
        && state["busy"] == ""
        && state["error"] == ""
        && state["synced_height"].as_u64() == Some(height)
        && state["tip"]["height"]
            .as_u64()
            .is_some_and(|tip| height < tip)
}

fn dispatch(work: Work) -> Result<Value> {
    let tx = {
        let state = STATE.lock().map_err(|_| anyhow::anyhow!(STOPPED))?;
        ensure!(!state.closing, "wallet is closing");
        state
            .service
            .as_ref()
            .context("wallet engine is not initialized")?
            .tx
            .clone()
    };
    let (reply, rx) = mpsc::sync_channel(1);
    tx.try_send(Command { work, reply }).map_err(|e| match e {
        async_mpsc::error::TrySendError::Full(_) => {
            anyhow::anyhow!("wallet is busy; no action was started")
        }
        async_mpsc::error::TrySendError::Closed(_) => anyhow::anyhow!(STOPPED),
    })?;
    // No JNI-side timeout: returning early from a payment invites an unsafe retry.
    rx.recv()
        .map_err(|_| anyhow::anyhow!(STOPPED))?
        .map_err(anyhow::Error::msg)
}

pub(crate) fn request(method: String, path: String, body: Zeroizing<String>) -> Result<Value> {
    ensure!(
        route_allowed(&method, &path),
        "this operation is not available in the Android wallet"
    );
    let limit = if path.split('?').next() == Some("/api/wallets/import") {
        (128 << 20) + 65536
    } else {
        65536
    };
    ensure!(body.len() <= limit, "request is too large");
    if method == "GET" && path.split('?').next() == Some("/api/sync-status") {
        let state = STATE.lock().map_err(|_| anyhow::anyhow!(STOPPED))?;
        ensure!(!state.closing, "wallet is closing");
        let service = state
            .service
            .as_ref()
            .context("wallet engine is not initialized")?;
        ensure!(!service.tx.is_closed(), "{STOPPED}");
        return Ok(service.telemetry.snapshot());
    }
    dispatch(Work::Request { method, path, body })
}
pub(crate) fn tick() -> Result<Value> {
    dispatch(Work::Tick)
}

pub(crate) fn close() -> Result<Value> {
    let tx = {
        let mut state = STATE.lock().map_err(|_| anyhow::anyhow!(STOPPED))?;
        ensure!(!state.closing, "wallet is already closing");
        let Some(service) = &state.service else {
            return Ok(json!({"ok": true}));
        };
        let tx = service.tx.clone();
        state.closing = true;
        tx
    };
    let (reply, rx) = mpsc::sync_channel(1);
    let result = if tx
        .blocking_send(Command {
            work: Work::Close,
            reply,
        })
        .is_ok()
    {
        rx.recv()
            .map_err(|_| anyhow::anyhow!(STOPPED))
            .and_then(|v| v.map_err(anyhow::Error::msg))
    } else {
        Err(anyhow::anyhow!(STOPPED))
    };
    let mut state = STATE.lock().map_err(|_| anyhow::anyhow!(STOPPED))?;
    if let Some(mut service) = state.service.take()
        && let Some(thread) = service.thread.take()
    {
        let _ = thread.join();
    }
    state.closing = false;
    result
}

pub(crate) fn route_allowed(method: &str, path: &str) -> bool {
    if path.len() > 16_384
        || path.contains('#')
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let p = path.split('?').next().unwrap_or("");
    match method {
        "GET" => matches!(
            p,
            "/api/state"
                | "/api/sync-status"
                | "/api/wallets"
                | "/api/send-plan"
                | "/api/send-progress"
                | "/api/fees"
                | "/api/resolve"
                | "/api/qr"
                | "/api/history"
                | "/api/contacts"
                | "/api/published"
                | "/api/chain"
                | "/api/ping"
        ),
        "POST" => matches!(
            p,
            "/api/create"
                | "/api/unlock"
                | "/api/lock"
                | "/api/reveal"
                | "/api/wallets/add"
                | "/api/wallets/unlock"
                | "/api/wallets/lock"
                | "/api/wallets/lock-all"
                | "/api/wallets/use"
                | "/api/wallets/rename"
                | "/api/wallets/password"
                | "/api/wallets/reveal"
                | "/api/wallets/export"
                | "/api/wallets/import"
                | "/api/auto-lock"
                | "/api/password/strength"
                | "/api/send"
                | "/api/address/check"
                | "/api/proof"
                | "/api/verify-proof"
                | "/api/settings"
                | "/api/publish"
                | "/api/contacts/save"
                | "/api/contacts/delete"
                | "/api/contacts/import"
                | "/api/contacts/export"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_wallet_operations_are_exposed() {
        assert!(route_allowed("GET", "/api/state?_poll=1"));
        assert!(route_allowed("GET", "/api/sync-status?_poll=1"));
        assert!(route_allowed("GET", "/api/qr?d=gnr%3Aexample"));
        assert!(route_allowed("POST", "/api/send"));
        for (method, path) in [
            ("GET", "/api/send"),
            ("POST", "/api/state"),
            ("DELETE", "/api/wallets"),
            ("POST", "/api/node/start"),
            ("POST", "/api/miner/start"),
            ("POST", "/api/swap/start"),
            ("POST", "/api/wallets/remove"),
            ("GET", "/api/state/../send"),
            ("GET", "https://genoryn.io/api/state"),
            ("GET", "/api/state#other"),
            ("GET", "/api/state\n"),
            ("GET", "/api/%73tate"),
        ] {
            assert!(!route_allowed(method, path), "{method} {path}");
        }
    }

    #[test]
    fn catch_up_stops_on_wallet_switch_error_busy_lock_or_tip() {
        let mut state = json!({"active":{"id":"a"},"unlocked":true,"busy":"","error":"", "synced_height":1000,"tip":{"height":3000}});
        assert!(should_continue("a", 1000, &state));
        assert!(!should_continue("b", 1000, &state));
        assert!(!should_continue("a", 999, &state));
        for (field, value) in [
            ("unlocked", json!(false)),
            ("busy", json!("send")),
            ("error", json!("verification failed")),
            ("synced_height", Value::Null),
        ] {
            let mut changed = state.clone();
            changed[field] = value;
            assert!(!should_continue("a", 1000, &changed));
        }
        state["tip"]["height"] = json!(1000);
        assert!(!should_continue("a", 1000, &state));
        state["synced_height"] = json!(0);
        assert!(should_continue("a", 0, &state));
    }

    #[test]
    fn initialization_and_concurrent_reads_close_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert_eq!(initialize(path, "devnet").unwrap()["network"], "devnet");
        let activity = request(
            "GET".into(),
            "/api/sync-status?_poll=1".into(),
            Zeroizing::new("null".into()),
        )
        .unwrap();
        assert_eq!(activity["mode"], "light");
        assert_eq!(activity["session_requests"], 0);
        let local = request(
            "GET".into(),
            "/api/wallets?snapshot=1&_poll=1".into(),
            Zeroizing::new("null".into()),
        )
        .unwrap();
        assert!(local.get("address").is_none());
        assert!(initialize(path, "mainnet").is_err());
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let v = request(
                        "GET".into(),
                        "/api/wallets?_poll=1".into(),
                        Zeroizing::new("null".into()),
                    )
                    .unwrap();
                    assert_eq!(v["wallets"].as_array().unwrap().len(), 0);
                });
            }
        });
        close().unwrap();
        assert!(
            request(
                "GET".into(),
                "/api/ping".into(),
                Zeroizing::new("null".into())
            )
            .is_err()
        );
        initialize(path, "devnet").unwrap();
        close().unwrap();
    }
}
