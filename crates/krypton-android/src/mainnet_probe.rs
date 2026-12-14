//! Explicit opt-in measurement: a brand-new, unfunded, disposable wallet only.
//! Reads public light-client endpoints; never opens an existing wallet or submits a tx.
use crate::runtime;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

fn api(method: &str, path: &str, body: Value) -> Value {
    runtime::request(method.into(), path.into(), Zeroizing::new(body.to_string())).unwrap()
}

/// A read-only round. Respect the public node's Retry-After on a shared network.
/// No transaction is created or retried by this fixture.
fn scan() -> (Instant, Value, Value) {
    for attempt in 0..=3 {
        let start = Instant::now();
        let tick = runtime::tick().unwrap();
        let state = api("GET", "/api/state?_poll=1", Value::Null);
        if attempt == 3
            || !state["error"]
                .as_str()
                .is_some_and(|v| v.contains("HTTP 429"))
        {
            assert_eq!(state["error"], "");
            return (start, tick, state);
        }
        assert_eq!(tick["catch_up"], false);
        let seconds = 12 << attempt;
        println!("PUBLIC_LIGHT_COOLDOWN seconds={seconds}");
        std::thread::sleep(Duration::from_secs(seconds));
    }
    unreachable!()
}

#[test]
#[ignore = "explicit public-network measurement with a new empty wallet; run alone"]
fn disposable_mainnet_light_scan_resumes() {
    // "1" checks the first two rounds. "full" also measures catch-up to
    // the public tip, with the same foreground pause as the Android UI.
    let full = match std::env::var("GENORYN_ANDROID_PUBLIC_PROBE").as_deref() {
        Ok("1") => false,
        Ok("full") => true,
        _ => panic!("explicit GENORYN_ANDROID_PUBLIC_PROBE=1 or full required"),
    };
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path().to_str().unwrap();
    let password = "disposable measurement wallet 4972! never fund this";
    runtime::initialize(dir, "mainnet").unwrap();
    let mut created = api(
        "POST",
        "/api/wallets/add",
        json!({"name":"Disposable sync measurement", "password":password}),
    );
    crate::wipe(&mut created);
    let started = Instant::now();
    let checkpoint = krypton_core::Network::Mainnet.params().checkpoint.unwrap();
    let mut last = None;
    let mut at_tip = false;
    let limit = if full { 120 } else { 2 };
    for round in 1..=limit {
        let (round_start, tick, state) = scan();
        assert_eq!(state["node_running"], false);
        assert_eq!(state["settings"]["mode"], "light");
        assert_eq!(state["balance"]["total"], 0);
        let height = state["synced_height"].as_u64().unwrap();
        assert!(
            height >= checkpoint.height,
            "new online wallet must use the mainnet checkpoint"
        );
        assert!(last.is_none_or(|old| height > old));
        at_tip = height >= state["tip"]["height"].as_u64().unwrap();
        assert_eq!(tick["catch_up"], !at_tip);
        last = Some(height);
        let transport = api("GET", "/api/sync-status?_poll=1", Value::Null);
        let storage: u64 = std::fs::read_dir(directory.path().join("engine-v1"))
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum();
        println!(
            "PUBLIC_LIGHT_PROBE {}",
            json!({"round":round, "elapsed_ms":started.elapsed().as_millis(), "verified_height":height, "reported_tip":state["tip"]["height"], "storage_bytes":storage, "transport":transport})
        );
        if at_tip || round == limit {
            break;
        }
        let pause = Duration::from_millis(5200)
            .saturating_sub(round_start.elapsed())
            .max(Duration::from_millis(300));
        std::thread::sleep(pause);
    }
    assert!(!full || at_tip, "did not reach the public tip");
    runtime::close().unwrap();
    let reopening = Instant::now();
    runtime::initialize(dir, "mainnet").unwrap();
    api("POST", "/api/unlock", json!({"password":password}));
    let resumed = api("GET", "/api/state?_poll=1", Value::Null);
    assert_eq!(
        resumed["synced_height"].as_u64(),
        last,
        "verified encrypted scan checkpoint must survive restart before the next tick"
    );
    assert_eq!(resumed["balance"]["total"], 0);
    println!(
        "PUBLIC_LIGHT_RESUME {}",
        json!({"verified_height":last, "resumed_before_tick":true, "elapsed_ms":reopening.elapsed().as_millis(), "transport":resumed["android_sync"]})
    );
    assert_eq!(resumed["android_sync"]["compact_requests"], 0);
    if full {
        let (_, _, after) = scan();
        assert!(after["synced_height"].as_u64().unwrap() >= last.unwrap());
        assert_eq!(after["balance"]["total"], 0);
        println!(
            "PUBLIC_LIGHT_AFTER_RESTART {}",
            json!({"verified_height":after["synced_height"], "reported_tip":after["tip"]["height"], "elapsed_ms":reopening.elapsed().as_millis(), "transport":after["android_sync"]})
        );
    }
    runtime::close().unwrap();
}
