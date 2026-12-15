//! Real, isolated devnet roundtrip. No mainnet wallet or node is opened.
use crate::runtime;
use serde_json::{Value, json};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;
const PW_A: &str = "native fixture alpha 4821! correct horse";
const PW_B: &str = "native fixture beta 9732! battery staple";
const BACKUP_PW: &str = "native fixture backup 7362! encrypted test";
const RESTORE_PW: &str = "native fixture restore 1846! fresh password";
const GNR: u64 = 100_000_000;
struct Fixture {
    children: Vec<Child>,
    _dir: tempfile::TempDir,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = runtime::close();
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
fn api(method: &str, path: &str, body: Value) -> Value {
    runtime::request(method.into(), path.into(), Zeroizing::new(body.to_string()))
        .unwrap_or_else(|e| panic!("{method} {path}: {e}"))
}
fn post(path: &str, body: Value) -> Value {
    api("POST", path, body)
}
fn state() -> Value {
    api("GET", "/api/state?_poll=1", Value::Null)
}
fn until(what: &str, seconds: u64, ready: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let _ = runtime::tick();
        let value = state();
        if ready(&value) {
            eprintln!("Devnet verified: {what}");
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "{what}: timed out (height {}, error {})",
            value["synced_height"],
            value["error"]
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}
fn spendable(value: &Value) -> u64 {
    value["balance"]["spendable"].as_u64().unwrap_or(0)
}
fn executable(bin: &Path, name: &str) -> PathBuf {
    bin.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    })
}
fn spawn(mut command: Command) -> Child {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.spawn().expect("start temporary devnet process")
}
fn open(dir: &Path, node: &str) {
    std::fs::create_dir_all(dir).unwrap();
    runtime::initialize(dir.to_str().unwrap(), "devnet").unwrap();
    post("/api/settings", json!({"mode":"light", "nodes":[node]}));
}
#[test]
#[ignore = "requires explicit local devnet binaries; run alone with --ignored --test-threads=1"]
fn native_wallet_devnet_roundtrip() {
    let bin = PathBuf::from(
        std::env::var("KRYPTON_ANDROID_TEST_BIN")
            .expect("set KRYPTON_ANDROID_TEST_BIN to local devnet binaries"),
    );
    assert!(executable(&bin, "kryptond").is_file());
    assert!(executable(&bin, "krypton-miner").is_file());
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let first = root.join("native");
    let restored = root.join("restored");
    let imported = root.join("imported");
    let a_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let b_port = TcpListener::bind("127.0.0.1:0").unwrap();
    let p2p = a_port.local_addr().unwrap();
    let rpc = b_port.local_addr().unwrap();
    let node = format!("http://{rpc}");
    drop(a_port);
    drop(b_port);
    let mut fixture = Fixture {
        children: vec![],
        _dir: temp,
    };
    let mut command = Command::new(executable(&bin, "kryptond"));
    command
        .args([
            "--network",
            "devnet",
            "--no-seeds",
            "--listen",
            &p2p.to_string(),
            "--rpc",
            &rpc.to_string(),
        ])
        .arg("--data-dir")
        .arg(root.join("node"));
    fixture.children.push(spawn(command));
    let started = Instant::now();
    loop {
        if TcpStream::connect_timeout(&rpc, Duration::from_millis(200)).is_ok() {
            break;
        }
        assert!(
            fixture.children[0].try_wait().unwrap().is_none(),
            "devnet node exited during startup"
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "devnet node did not start"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    open(&first, &node);
    assert_eq!(state()["network"], "devnet");
    let a = post(
        "/api/wallets/add",
        json!({"name":"Native Alice", "password":PW_A}),
    );
    let id_a = a["id"].as_str().unwrap().to_string();
    let address_a = state()["address"].as_str().unwrap().to_string();
    let local = api("GET", "/api/wallets?snapshot=1&_poll=1", Value::Null);
    assert!(local["address"] == address_a);
    let b = post(
        "/api/wallets/add",
        json!({"name":"Native Bob", "password":PW_B, "owner_password":PW_A}),
    );
    let id_b = b["id"].as_str().unwrap().to_string();
    let words_b = Zeroizing::new(b["mnemonic"].as_str().unwrap().to_string());
    assert_eq!(words_b.split_whitespace().count(), 24);
    post("/api/wallets/use", json!({"id":id_b}));
    let address_b = state()["address"].as_str().unwrap().to_string();
    assert_ne!(address_a, address_b);
    post("/api/wallets/use", json!({"id":id_a}));
    let mut miner = Command::new(executable(&bin, "krypton-miner"));
    miner.args([
        "--node",
        &node,
        "--address",
        &address_a,
        "--backend",
        "cpu",
        "--max-cpu",
        "25",
    ]);
    fixture.children.push(spawn(miner));
    until("mature devnet reward", 300, |v| spendable(v) >= 2 * GNR);
    let fees = api("GET", "/api/fees", Value::Null);
    let min = fees["min"].as_u64().unwrap();
    let max = fees["max"].as_u64().unwrap();
    for preset in ["economy", "normal", "fast"] {
        assert!((min..=max).contains(&fees[preset].as_u64().unwrap()));
    }
    let fee = fees["normal"].as_u64().unwrap() + 1; // custom, down to one krypton
    let max_path = format!("/api/send-plan?max=1&fee={fee}");
    for invalid in [min - 1, max + 1] {
        let result = runtime::request(
            "GET".into(),
            format!("/api/send-plan?max=1&fee={invalid}"),
            Zeroizing::new("null".into()),
        );
        assert!(result.is_err());
    }
    // Even a valid password cannot apply a missing or stale wallet review.
    for expected in [None, Some(&id_b)] {
        let mut body = json!({"to":address_b,"amount":"1","password":PW_A});
        if let Some(id) = expected {
            body["expected_wallet_id"] = json!(id);
        }
        let result = runtime::request(
            "POST".into(),
            "/api/send".into(),
            Zeroizing::new(body.to_string()),
        );
        assert!(result.is_err_and(|e| e.to_string() == "wallet locked"));
    }
    let wrong = runtime::request(
        "POST".into(),
        "/api/send".into(),
        Zeroizing::new(
            json!({"expected_wallet_id":id_a,"to":address_b,"amount":"1","password":"incorrect test password"}).to_string(),
        ),
    );
    assert!(wrong.is_err());
    let capped = runtime::request(
        "POST".into(),
        "/api/send".into(),
        Zeroizing::new(
            json!({"expected_wallet_id":id_a,"to":address_b,"amount":"1","password":PW_A,"fee":krypton_core::emission::format_amount(fee),"max_fee":(fee - 1).to_string()}).to_string(),
        ),
    );
    assert!(capped.is_err_and(|e| e.to_string() == "Network fee went up, review again"));
    const REFERENCE: &str = "GX000000123456";
    let sent = post(
        "/api/send",
        json!({"expected_wallet_id":id_a,"to":address_b,"amount":"1","memo":REFERENCE,"password":PW_A,"fee":krypton_core::emission::format_amount(fee),"max_fee":fee.to_string()}),
    );
    assert!(sent["unconfirmed"].is_null());
    let txid = sent["txid"].as_str().unwrap().to_string();
    post("/api/wallets/use", json!({"id":id_b}));
    until("confirmed native payment", 300, |v| spendable(v) == GNR);
    let single = api("GET", &max_path, Value::Null);
    assert!(single["merge"] == false);
    assert_eq!(single["max"], GNR - fee);
    let snapshot = runtime::tick().unwrap();
    assert_eq!(snapshot["state"]["active"]["id"], id_b);
    assert!(snapshot["state"]["receipt_height"].is_u64());
    assert!(snapshot["state"].get("history").is_none());
    let history = api("GET", "/api/history?kind=in&_poll=1", Value::Null);
    let receipt = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["amount"].as_u64() == Some(GNR) && r["memo"] == REFERENCE && r["height"].is_u64()
        })
        .expect("confirmed incoming receipt")["txid"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        api("GET", "/api/history?kind=out&_poll=1", Value::Null)["items"]
            .as_array()
            .unwrap()
            .is_empty(),
        "Bob must not inherit Alice's outgoing history after switching wallets"
    );
    post("/api/wallets/use", json!({"id":id_a}));
    let snapshot = runtime::tick().unwrap();
    assert_eq!(snapshot["state"]["active"]["id"], id_a);
    assert!(snapshot["state"]["receipt_height"].is_null());
    assert_ne!(
        spendable(&state()),
        GNR,
        "Alice's selected balance must remain distinct from Bob's received balance"
    );
    let sent_history = api("GET", "/api/history?kind=out&_poll=1", Value::Null);
    assert!(
        sent_history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["txid"] == txid && r["provable"] == true && r["fee"] == fee)
    );
    let proof = post("/api/proof", json!({"expected_wallet_id":id_a,"txid":txid}));
    let code = Zeroizing::new(proof["proof"].as_str().unwrap().to_string());
    post("/api/wallets/use", json!({"id":id_b}));
    for owner in [&id_a, &id_b] {
        // Stale selection and incoming-only history are both ineligible.
        let export = runtime::request(
            "POST".into(),
            "/api/proof".into(),
            Zeroizing::new(json!({"expected_wallet_id":owner,"txid":txid}).to_string()),
        );
        assert!(export.is_err());
    }
    let checked = post(
        "/api/verify-proof",
        json!({"expected_wallet_id":id_b,"proof":code.as_str()}),
    );
    assert!(checked["txid"] == txid);
    assert!(checked["value"] == GNR);
    assert!(checked["memo"] == REFERENCE);
    assert!(checked["recipient_confirmed"] == true);
    assert!(checked["pending"] != true);
    let invalid = runtime::request(
        "POST".into(),
        "/api/verify-proof".into(),
        Zeroizing::new(
            json!({"expected_wallet_id":id_b,"proof":&code[..code.len()-1]}).to_string(),
        ),
    );
    assert!(invalid.is_err());
    let backup = post(
        "/api/wallets/export",
        json!({"id":id_b,"password":PW_B,"backup_password":BACKUP_PW}),
    );
    let backup_data = Zeroizing::new(backup["data"].as_str().unwrap().to_string());
    let (desktop, _memory) =
        krypton_wallet_core::Wallet::open_bytes(backup_data.as_bytes(), BACKUP_PW).unwrap();
    assert_eq!(desktop.address().encode(), address_b);
    assert_eq!(desktop.balance().spendable, GNR);
    drop(desktop);
    runtime::close().unwrap();
    runtime::initialize(first.to_str().unwrap(), "devnet").unwrap();
    assert_eq!(state()["unlocked"], false);
    post("/api/unlock", json!({"password":PW_B}));
    let reopened = until("payment after engine restart", 120, |v| spendable(v) == GNR);
    assert_eq!(reopened["address"], address_b);
    let history = api("GET", "/api/history?kind=in&_poll=1", Value::Null);
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["txid"] == receipt)
    );
    runtime::close().unwrap();
    open(&restored, &node);
    post(
        "/api/wallets/add",
        json!({"name":"Restored Bob","password":RESTORE_PW,"mnemonic":words_b.as_str(),"birthday":0}),
    );
    let recovered = until("24-word native restore", 300, |v| spendable(v) == GNR);
    assert_eq!(recovered["address"], address_b);
    runtime::close().unwrap();
    open(&imported, &node);
    post(
        "/api/wallets/import",
        json!({"name":"Imported Bob","password":RESTORE_PW,"backup_password":BACKUP_PW,"data":backup_data.as_str()}),
    );
    let imported_state = until("encrypted backup import", 120, |v| spendable(v) == GNR);
    assert_eq!(imported_state["address"], address_b);
    let return_max = api("GET", &max_path, Value::Null);
    assert_eq!(return_max, single);
    let returned = post(
        "/api/send",
        json!({"expected_wallet_id":imported_state["active"]["id"],"to":address_a,"amount":return_max["max_text"],"password":RESTORE_PW,"fee":krypton_core::emission::format_amount(fee),"max_fee":fee.to_string()}),
    );
    assert!(returned["unconfirmed"].is_null());
    until("confirmed Max payment", 300, |v| {
        spendable(v) == 0
            && api("GET", "/api/history?kind=out&_poll=1", Value::Null)["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["txid"] == returned["txid"] && r["height"].is_u64() && r["fee"] == fee)
    });
    runtime::close().unwrap();
    // Alice now has change, the returned Max and further mining payouts. The
    // pool batches credits, so wait for the actual note count, not a balance.
    runtime::initialize(first.to_str().unwrap(), "devnet").unwrap();
    post("/api/wallets/use", json!({"id":id_a}));
    post("/api/unlock", json!({"password":PW_A}));
    let funded = until("multi-note Max payment plan", 600, |_| {
        api("GET", &max_path, Value::Null)["merge"] == true
            && api("GET", "/api/history?kind=in&_poll=1", Value::Null)["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["height"].is_u64() && r["amount"] == GNR - fee)
    });
    let maximum = api("GET", &max_path, Value::Null);
    let amount = maximum["max_text"].as_str().unwrap();
    let plan = api(
        "GET",
        &format!("/api/send-plan?amount={amount}&fee={fee}"),
        Value::Null,
    );
    let merges = plan["merges"].as_u64().unwrap();
    assert!(merges > 0);
    assert_eq!(plan["total_fee"], (merges + 1) * fee);
    assert_eq!(
        maximum["max"].as_u64().unwrap() + (merges + 1) * fee,
        spendable(&funded)
    );
    runtime::close().unwrap();
}
