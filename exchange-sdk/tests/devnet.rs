//! End to end on a private devnet with synthetic wallets only: two `kryptond` nodes on
//! loopback, CPU mining, an exchange wallet and a customer wallet made from fresh temporary
//! phrases (never printed). Covers deposits (credit after N confirmations, unknown memos,
//! restart idempotency), withdrawals with payment proofs, disputed deposits, the challenge
//! flow (replay and expiry), fail-closed behaviour with the node down, and a real chain
//! reorganisation between two nodes.
//!
//! Run (after building kryptond and krypton-miner in release into the same target dir):
//!   cargo test --test devnet -- --ignored --nocapture
//! `GX_BIN_DIR` points to the folder with the two programs (default: the release folder of
//! %TEMP%\gk-1069-sdk-target). Ports 34800-34803 (nodes) and 34810 (API) must be free.

use genoryn_exchange::Config;
use genoryn_exchange::db::{Deposit, DepositStatus};
use genoryn_exchange::service::Service;
use krypton_core::Network;
use krypton_light::client::NodeClient;
use krypton_wallet_core::proof::{self, PaymentProof};
use krypton_wallet_core::{DEFAULT_FEE, Wallet, keys};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const P2P_A: u16 = 34800;
const RPC_A: u16 = 34801;
const P2P_B: u16 = 34802;
const RPC_B: u16 = 34803;
const API: u16 = 34810;
const N: u64 = 4;
const GNR: u64 = 100_000_000;

fn log(m: impl AsRef<str>) {
    eprintln!(
        "[devnet {:>6.1}s] {}",
        start().elapsed().as_secs_f64(),
        m.as_ref()
    );
}

fn start() -> &'static Instant {
    static T: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T.get_or_init(Instant::now)
}

struct Proc(Child);
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bin(name: &str) -> PathBuf {
    let dir = std::env::var_os("GX_BIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir()
                .join("gk-1069-sdk-target")
                .join("release")
        });
    let p = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(
        p.exists(),
        "{} is missing: build kryptond and krypton-miner first",
        p.display()
    );
    p
}

fn free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn url(rpc: u16) -> String {
    format!("http://127.0.0.1:{rpc}")
}

fn info(rpc: u16) -> Option<Value> {
    NodeClient::quick(&url(rpc))
        .ok()?
        .view("/v1/info", 1 << 20)
        .ok()
}

fn height(rpc: u16) -> u64 {
    info(rpc).and_then(|v| v["height"].as_u64()).unwrap_or(0)
}

fn node(root: &Path, name: &str, p2p: u16, rpc: u16, peer: Option<u16>) -> Proc {
    assert!(free(rpc) && free(p2p), "port {rpc} or {p2p} is in use");
    let mut c = Command::new(bin("kryptond"));
    c.args(["--network", "devnet", "--no-seeds", "--data-dir"])
        .arg(root.join(name))
        .args(["--listen", &format!("127.0.0.1:{p2p}")])
        .args(["--rpc", &format!("127.0.0.1:{rpc}")]);
    if let Some(p) = peer {
        c.args(["--peer", &format!("127.0.0.1:{p}")]);
    }
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(format!("{name}.log")))
        .unwrap();
    c.env("APPDATA", root)
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out));
    let p = Proc(c.spawn().expect("start kryptond"));
    for _ in 0..120 {
        if info(rpc).is_some() {
            return p;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    panic!("node {name} did not start");
}

fn miner(root: &Path, rpc: u16, address: &str) -> Proc {
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("miner.log"))
        .unwrap();
    let c = Command::new(bin("krypton-miner"))
        .args(["--node", &url(rpc), "--address", address])
        .args(["--backend", "cpu", "--threads", "4", "--max-cpu", "50"])
        .env("APPDATA", root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .expect("start krypton-miner");
    Proc(c)
}

fn wait(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    panic!("timed out waiting for: {what}");
}

fn spendable_notes(w: &Wallet) -> usize {
    w.notes()
        .iter()
        .filter(|n| {
            n.position.is_some()
                && n.spent_height.is_none()
                && n.pending_spend.is_none()
                && n.value > GNR
                && n.coin.is_none()
        })
        .count()
}

fn find(svc: &Service, txid: &[u8; 32]) -> Option<Deposit> {
    let t = hex::encode(txid);
    svc.deposits(0, 1000, None)
        .unwrap()
        .into_iter()
        .find(|d| d.txid == t)
}

struct Http {
    base: String,
    token: String,
    c: reqwest::blocking::Client,
}

impl Http {
    fn call(
        &self,
        m: reqwest::Method,
        path: &str,
        body: Option<Value>,
        auth: bool,
    ) -> (u16, Value) {
        let mut r = self.c.request(m, format!("{}{}", self.base, path));
        if auth {
            r = r.bearer_auth(&self.token);
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r.send().expect("API request");
        let code = resp.status().as_u16();
        (code, resp.json().unwrap_or(Value::Null))
    }
    fn get(&self, path: &str) -> (u16, Value) {
        self.call(reqwest::Method::GET, path, None, true)
    }
    fn post(&self, path: &str, b: Value) -> (u16, Value) {
        self.call(reqwest::Method::POST, path, Some(b), true)
    }
}

struct Api {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Api {
    fn start(svc: Arc<Service>, token: &str) -> Self {
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let app =
            genoryn_exchange::api::router(svc, zeroize::Zeroizing::new(token.to_string())).unwrap();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(32 << 20)
                .build()
                .unwrap();
            rt.block_on(async move {
                let l = tokio::net::TcpListener::bind(("127.0.0.1", API))
                    .await
                    .unwrap();
                axum::serve(l, app)
                    .with_graceful_shutdown(async {
                        let _ = stop_rx.await;
                    })
                    .await
                    .unwrap();
            });
        });
        Self {
            stop: Some(stop_tx),
            thread: Some(thread),
        }
    }
    fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
#[ignore = "starts devnet nodes and a CPU miner; run with --ignored"]
fn exchange_sdk_end_to_end_on_devnet() {
    start();
    for p in [P2P_A, RPC_A, P2P_B, RPC_B, API] {
        assert!(
            free(p),
            "port {p} is in use; this test uses 34800-34803 and 34810"
        );
    }
    let root = std::env::temp_dir()
        .join("gk-1069-sdk")
        .join(format!("it-{}", krypton_core::now()));
    std::fs::create_dir_all(&root).unwrap();
    log(format!("working in {}", root.display()));
    let kdf = krypton_crypto::kdf::Argon2Params::TEST;

    let mut node_a = node(&root, "a", P2P_A, RPC_A, None);
    let ca = NodeClient::new(&url(RPC_A)).unwrap();

    // Synthetic wallets from fresh temporary phrases.
    let ex_path = root.join("exchange.wallet");
    let ex_pw = "exchange-test-password";
    let ex_phrase = keys::new_mnemonic();
    let ex_addr = Wallet::create(&ex_path, ex_pw, &ex_phrase, "", Network::Devnet, 0, kdf)
        .unwrap()
        .address();
    let mut cust = Wallet::create(
        &root.join("customer.wallet"),
        "customer-test-password",
        &keys::new_mnemonic(),
        "",
        Network::Devnet,
        0,
        kdf,
    )
    .unwrap();
    let cust_addr = cust.address();

    let mut mine = Some(miner(&root, RPC_A, &cust_addr.encode()));
    log("mining on node A for the customer");
    wait("customer funds", 900, || {
        cust.sync(&ca, |_, _| {}).is_ok() && spendable_notes(&cust) >= 6
    });
    log(format!(
        "customer has {} spendable GNR at block {}",
        cust.balance().spendable / GNR,
        height(RPC_A)
    ));

    // The SDK's config: N confirmations, devnet-only relaxations (no peers, no tip age).
    std::fs::write(root.join("wallet-password"), ex_pw).unwrap();
    genoryn_exchange::secrets::create_secret_file(&root.join("secret.key")).unwrap();
    let token = format!("{:0>64}", "it-token-0123456789abcdef0123456789abcdef");
    let mut cfg = Config {
        network: "devnet".into(),
        node_url: url(RPC_A),
        exchange_id: "itexchange".into(),
        wallet_file: ex_path.clone(),
        wallet_password_env: "GX_IT_NO_SUCH_VARIABLE".into(),
        wallet_password_file: Some(root.join("wallet-password")),
        data_dir: root.join("sdk"),
        secret_env: "GX_IT_NO_SUCH_VARIABLE".into(),
        secret_file: Some(root.join("secret.key")),
        ..Default::default()
    };
    cfg.deposits.confirmations = N;
    cfg.deposits.min_peers = 0;
    cfg.deposits.max_tip_age_secs = 0;
    cfg.deposits.poll_secs = 1;
    cfg.challenges.min_amount = 100_000;
    cfg.api.listen = format!("127.0.0.1:{API}");
    cfg.api.rate_per_sec = 1000;
    cfg.api.rate_burst = 1000;

    let svc = Service::open(cfg.clone()).unwrap();
    svc.recover().unwrap();
    assert!(
        Service::open(cfg.clone())
            .unwrap_err()
            .to_string()
            .contains("already uses"),
        "a second instance on the same data_dir is refused"
    );
    let (reference, created) = svc.reference("alice").unwrap();
    assert!(created && reference.starts_with("GX"));

    // 1. A deposit with the customer's reference (typed loosely) and one with a memo that
    //    names no reference.
    cust.sync(&ca, |_, _| {}).unwrap();
    let typed = format!("  {}  ", reference.to_lowercase());
    let tx1 = cust.send(&ca, &ex_addr, GNR, DEFAULT_FEE, &typed).unwrap();
    let tx2 = cust
        .send(&ca, &ex_addr, GNR / 2, DEFAULT_FEE, "please credit alice")
        .unwrap();
    log("customer sent a deposit with the reference and one with an unknown memo");
    let mut seen: Vec<(u64, DepositStatus)> = Vec::new();
    wait("deposit credited", 600, || {
        let _ = svc.cycle();
        if let Some(d) = find(&svc, &tx1) {
            seen.push((d.confirmations, d.status));
            d.status == DepositStatus::Credited
        } else {
            false
        }
    });
    for (c, s) in &seen {
        if *c < N {
            assert_eq!(*s, DepositStatus::Pending, "below N it is never credited");
        }
        if *s == DepositStatus::Credited {
            assert!(*c >= N);
        }
    }
    seen.dedup();
    assert!(
        seen.iter().any(|(_, s)| *s == DepositStatus::Pending),
        "the deposit was seen pending before it was credited"
    );
    log(format!(
        "credited after {N} confirmations; observed (confirmations, status): {seen:?}"
    ));
    let d1 = find(&svc, &tx1).unwrap();
    assert_eq!(d1.account.as_deref(), Some("alice"));
    assert_eq!(d1.reference.as_deref(), Some(reference.as_str()));
    assert_eq!(d1.amount, GNR);
    wait("unknown memo recorded", 120, || {
        let _ = svc.cycle();
        find(&svc, &tx2).is_some()
    });
    let d2 = find(&svc, &tx2).unwrap();
    assert_eq!(d2.status, DepositStatus::Unknown);
    assert_eq!(d2.memo, "please credit alice");
    assert!(d2.account.is_none());
    assert!(
        svc.unknown_deposits(100)
            .unwrap()
            .iter()
            .any(|d| d.key == d2.key)
    );
    let all = svc.deposits(0, 1000, None).unwrap();
    assert_eq!(
        all.len(),
        2,
        "only the two payments are deposits (no change, no rewards)"
    );

    // 2. Restart: the same records, nothing credited twice, no new events.
    let before = svc.deposits(0, 1000, None).unwrap();
    drop(svc);
    // A copy of the database as a backup would be, for step 6c.
    std::fs::copy(
        root.join("sdk").join("exchange.redb"),
        root.join("db-backup.redb"),
    )
    .unwrap();
    let svc = Arc::new(Service::open(cfg.clone()).unwrap());
    let rep = svc.recover().unwrap();
    assert_eq!((rep.deposits, rep.repaired_index_entries), (2, 0));
    for _ in 0..3 {
        svc.cycle().unwrap();
    }
    let after = svc.deposits(0, 1000, None).unwrap();
    assert_eq!(
        before
            .iter()
            .map(|d| (&d.key, d.status, d.seq))
            .collect::<Vec<_>>(),
        after
            .iter()
            .map(|d| (&d.key, d.status, d.seq))
            .collect::<Vec<_>>(),
        "restart is idempotent"
    );
    log("restart: same deposits, same sequence numbers");

    // 3. The local API.
    let api = Api::start(svc.clone(), &token);
    let http = Http {
        base: format!("http://127.0.0.1:{API}"),
        token: token.clone(),
        c: reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(120))
            .no_proxy()
            .build()
            .unwrap(),
    };
    wait("API up", 30, || {
        http.c.get(format!("{}/health", http.base)).send().is_ok()
    });
    assert_eq!(
        http.call(reqwest::Method::GET, "/health", None, false).0,
        401
    );
    let (c, h) = http.get("/health");
    assert_eq!(c, 200);
    assert_eq!(h["crediting"], true, "{h}");
    let (_, v) = http.get("/deposits?since=0");
    assert_eq!(v["deposits"].as_array().unwrap().len(), 2);
    let db_id0 = v["db_id"].as_str().unwrap().to_string();
    assert_eq!(h["db_id"], db_id0);
    assert!(h["database_locked"].is_null());
    let (_, v) = http.get(&format!("/deposits?since={}", v["next_since"]));
    assert!(v["deposits"].as_array().unwrap().is_empty());
    let (_, v) = http.get("/deposits/unknown");
    assert_eq!(v["deposits"][0]["key"], d2.key);
    assert_eq!(http.get("/deposits?status=bogus").0, 400);

    // 4. Withdrawals: idempotent by id, a payment proof that verifies.
    let wreq = json!({ "id": "w-1", "address": cust_addr.encode(), "amount": 30_000_000u64, "memo": "withdrawal w-1" });
    let (c, v) = http.post("/withdrawals", wreq.clone());
    assert_eq!((c, v["created"].clone()), (202, json!(true)), "{v}");
    let (c, v) = http.post("/withdrawals", wreq.clone());
    assert_eq!((c, v["created"].clone()), (200, json!(false)));
    let mut other = wreq.clone();
    other["amount"] = json!(30_000_001u64);
    assert_eq!(http.post("/withdrawals", other).0, 409);
    // `check` (inspect) is read-only: the queued withdrawal is not sent, nothing changes.
    let feed = svc.deposits(0, 1000, None).unwrap();
    let ins = svc.inspect().unwrap();
    assert_eq!(ins["queued_withdrawals"], 1, "{ins}");
    assert_eq!(
        svc.withdrawal("w-1").unwrap().status,
        genoryn_exchange::db::WithdrawalStatus::Queued
    );
    assert_eq!(svc.deposits(0, 1000, None).unwrap(), feed);
    assert_eq!(
        http.post(
            "/withdrawals",
            json!({ "id": "w-huge", "address": cust_addr.encode(), "amount": 1_001 * GNR, "memo": "" })
        )
        .0,
        400,
        "above the default limit of 1,000 GNR"
    );
    let (c, _) = http.post(
        "/withdrawals",
        json!({ "id": "w-big", "address": cust_addr.encode(), "amount": 900 * GNR, "memo": "" }),
    );
    assert_eq!(c, 202);
    assert_eq!(
        http.post(
            "/withdrawals",
            json!({ "id": "w-self", "address": ex_addr.encode(), "amount": 1, "memo": "" })
        )
        .0,
        400
    );
    let mut wd = Value::Null;
    wait("withdrawal confirmed", 600, || {
        let _ = svc.cycle();
        wd = http.get("/withdrawals/w-1").1["withdrawal"].clone();
        wd["status"] == "confirmed"
    });
    assert!(
        wd.get("raw_tx").is_none(),
        "the raw transaction is not shown"
    );
    let wproof = wd["proof"].as_str().unwrap().to_string();
    assert!(wproof.starts_with("dgnrpay1"));
    let pow = krypton_pow::Verifier::new(
        Network::Devnet.params().pow,
        krypton_core::consensus::genesis_block(&Network::Devnet.params()).hash(),
    );
    let r = proof::verify(
        &PaymentProof::decode(&wproof).unwrap(),
        &ca,
        Some(&cust_addr),
        &pow,
    )
    .unwrap();
    assert_eq!(
        (r.value, r.memo.as_str(), r.recipient_confirmed),
        (30_000_000, "withdrawal w-1", Some(true))
    );
    log(format!(
        "withdrawal {} confirmed, its payment proof verifies",
        wd["txid"]
    ));
    let big = http.get("/withdrawals/w-big").1["withdrawal"].clone();
    assert_eq!(big["status"], "queued");
    assert!(
        big["last_error"].as_str().unwrap().contains("insufficient"),
        "{big}"
    );
    let (c, v) = http.post(
        "/withdrawals/w-big/cancel",
        json!({ "operator": "it-operator" }),
    );
    assert_eq!(
        (c, v["withdrawal"]["status"].clone()),
        (200, json!("cancelled"))
    );
    assert_eq!(
        http.post("/withdrawals/w-1/cancel", json!({ "operator": "it" }))
            .0,
        409
    );
    assert_eq!(http.get("/withdrawals/nope").0, 404);

    // 5. Challenge flow.
    let (c, ch) = http.post("/challenges", json!({ "label": "alice" }));
    assert_eq!(c, 201, "{ch}");
    assert_eq!(ch["pay_to"], ex_addr.encode());
    let text = ch["challenge"].as_str().unwrap().to_string();
    assert!(
        ch["statement"]
            .as_str()
            .unwrap()
            .contains("does not prove identity")
    );
    cust.sync(&ca, |_, _| {}).unwrap();
    let txc = cust
        .send(&ca, &ex_addr, 200_000, DEFAULT_FEE, &text)
        .unwrap();
    wait("challenge payment mined", 300, || {
        let _ = svc.cycle();
        cust.sync(&ca, |_, _| {}).is_ok()
            && cust
                .history()
                .iter()
                .any(|h| h.txid == hex::encode(txc) && h.height.is_some())
    });
    let cproof = cust.payment_proof(&hex::encode(txc)).unwrap();
    let (_, other) = http.post("/challenges", json!({}));
    let (c, v) = http.post(
        "/challenges/verify",
        json!({ "challenge": other["challenge"], "proof": cproof }),
    );
    assert_eq!(c, 422, "a proof whose memo is another challenge: {v}");
    let mut tampered = text.clone();
    let last = tampered.pop().unwrap();
    tampered.push(if last == '0' { '1' } else { '0' });
    assert_eq!(
        http.post(
            "/challenges/verify",
            json!({ "challenge": tampered, "proof": cproof })
        )
        .0,
        422
    );
    let (c, v) = http.post(
        "/challenges/verify",
        json!({ "challenge": text, "proof": cproof }),
    );
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["verified"], true);
    assert_eq!(v["label"], "alice");
    let (c, v) = http.post(
        "/challenges/verify",
        json!({ "challenge": text, "proof": cproof }),
    );
    assert_eq!(
        (c, v["code"].clone()),
        (409, json!("REPLAY")),
        "replay refused"
    );
    let short = svc.issue_challenge_ttl(None, 1).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let (c, v) = http.post(
        "/challenges/verify",
        json!({ "challenge": short["challenge"], "proof": cproof }),
    );
    assert_eq!((c, v["code"].clone()), (410, json!("EXPIRED")), "{v}");
    wait("challenge payment filed", 120, || {
        let _ = svc.cycle();
        find(&svc, &txc).is_some()
    });
    assert_eq!(find(&svc, &txc).unwrap().status, DepositStatus::Challenge);
    log("challenge: verified once, replay and expiry refused, payment filed as a challenge");

    // 6. A disputed deposit: the customer's proof, then the operator's explicit decision.
    let p2 = cust.payment_proof(&hex::encode(tx2)).unwrap();
    let (c, v) = http.post("/proofs/verify", json!({ "proof": p2 }));
    assert_eq!(c, 200, "{v}");
    assert_eq!(v["paid_to_this_exchange"], true);
    assert_eq!(v["deposit"]["status"], "unknown");
    assert_eq!(v["memo"], "please credit alice");
    let (_, v) = http.post("/proofs/verify", json!({ "proof": wproof }));
    assert_eq!(
        v["paid_to_this_exchange"], false,
        "our own withdrawal paid the customer"
    );
    assert_eq!(
        http.post("/proofs/verify", json!({ "proof": "dgnrpay1garbage" }))
            .0,
        400
    );
    let mut assign = json!({ "txid": d2.txid, "output": d2.output, "account": "alice", "operator": "it-operator", "proof": cproof });
    let (c, v) = http.post("/deposits/assign", assign.clone());
    assert_eq!(
        (c, v["code"].clone()),
        (422, json!("REJECTED")),
        "a proof of another payment does not unlock this deposit: {v}"
    );
    let mut no_proof = assign.clone();
    no_proof.as_object_mut().unwrap().remove("proof");
    assert_eq!(
        http.post("/deposits/assign", no_proof).0,
        400,
        "the proof is required"
    );
    assign["proof"] = json!(p2);
    let (c, v) = http.post("/deposits/assign", assign.clone());
    assert_eq!(
        (c, v["deposit"]["status"].clone()),
        (200, json!("pending")),
        "{v}"
    );
    assert_eq!(
        http.post("/deposits/assign", assign).0,
        409,
        "assigned once"
    );
    svc.cycle().unwrap();
    let d2 = find(&svc, &tx2).unwrap();
    assert_eq!(
        (d2.status, d2.assigned_by.as_deref()),
        (DepositStatus::Credited, Some("it-operator"))
    );
    log("disputed deposit: proof verified, credited only after the operator assigned it");

    // 6b. The wallet's history lost (restored from its phrase, new database): the change
    //     of the exchange's own withdrawal is filed as `own`, never as an unknown deposit.
    let wtxid = wd["txid"].as_str().unwrap().to_string();
    let restored = root.join("restored.wallet");
    Wallet::create(&restored, ex_pw, &ex_phrase, "", Network::Devnet, 0, kdf).unwrap();
    let mut cfg_r = cfg.clone();
    cfg_r.wallet_file = restored;
    cfg_r.data_dir = root.join("sdk-restored");
    {
        let svc_r = Service::open(cfg_r).unwrap();
        svc_r.recover().unwrap();
        wait("restored wallet files its payments", 300, || {
            let _ = svc_r.cycle();
            svc_r
                .deposits(0, 1000, None)
                .unwrap()
                .iter()
                .any(|d| d.txid == wtxid)
        });
        let all = svc_r.deposits(0, 1000, None).unwrap();
        let change: Vec<_> = all.iter().filter(|d| d.txid == wtxid).collect();
        assert!(
            !change.is_empty() && change.iter().all(|d| d.status == DepositStatus::Own),
            "{change:?}"
        );
        assert!(
            svc_r
                .assign_deposit(&wtxid, change[0].output, "mallory", "it", &wproof)
                .is_err(),
            "the exchange's own change can never be assigned to a customer"
        );
        assert!(
            svc_r
                .unknown_deposits(100)
                .unwrap()
                .iter()
                .all(|d| d.txid != wtxid)
        );
        log(format!(
            "history lost: the withdrawal's change is filed as own ({} records in the new database)",
            all.len()
        ));
    }

    // 6c. The database replaced (deleted) or restored from an older backup while the wallet
    //     is current: nothing is sent or credited until an operator accepts it, and a
    //     withdrawal the old database does not know is not paid twice.
    api.stop();
    drop(svc);
    std::fs::rename(root.join("sdk"), root.join("sdk-current")).unwrap();
    {
        let fresh = Service::open(cfg.clone()).unwrap();
        let h = fresh.health().unwrap();
        assert!(
            h["database_locked"].as_str().unwrap().contains("replaced"),
            "{h}"
        );
        assert_ne!(h["db_id"], db_id0);
    }
    std::fs::remove_dir_all(root.join("sdk")).unwrap();
    std::fs::create_dir_all(root.join("sdk")).unwrap();
    std::fs::copy(
        root.join("db-backup.redb"),
        root.join("sdk").join("exchange.redb"),
    )
    .unwrap();
    let svc = Arc::new(Service::open(cfg.clone()).unwrap());
    svc.recover().unwrap();
    let api = Api::start(svc.clone(), &token);
    wait("API up again", 30, || {
        http.c.get(format!("{}/health", http.base)).send().is_ok()
    });
    let (_, h) = http.get("/health");
    assert!(
        h["database_locked"].as_str().unwrap().contains("older"),
        "{h}"
    );
    assert_eq!(
        http.get("/deposits").1["db_id"],
        db_id0,
        "a backup keeps its id"
    );
    assert_eq!(
        http.get("/withdrawals/w-1").0,
        404,
        "the backup predates w-1"
    );
    let (c, _) = http.post("/withdrawals", wreq.clone());
    assert_eq!(c, 202, "the back office posts w-1 again");
    let r = svc.cycle().unwrap();
    assert!(!r.crediting && r.gate.unwrap().contains("doubt"));
    assert_eq!(
        http.get("/withdrawals/w-1").1["withdrawal"]["status"],
        "queued",
        "nothing is sent while the database is in doubt"
    );
    let (c, v) = http.post(
        "/admin/accept-database",
        json!({ "operator": "it-operator" }),
    );
    assert_eq!((c, v["accepted"].clone()), (200, json!(true)), "{v}");
    svc.cycle().unwrap();
    let w1 = http.get("/withdrawals/w-1").1["withdrawal"].clone();
    assert_eq!(w1["status"], "needs_review", "{w1}");
    assert_eq!(
        w1["candidates"],
        json!([wtxid]),
        "the original payment is found"
    );
    let (c, v) = http.post(
        "/withdrawals/w-1/resolve",
        json!({ "operator": "it-operator", "paid_by": wtxid }),
    );
    assert_eq!(
        (c, v["withdrawal"]["status"].clone()),
        (200, json!("submitted")),
        "{v}"
    );
    wait("w-1 confirmed again", 120, || {
        let _ = svc.cycle();
        http.get("/withdrawals/w-1").1["withdrawal"]["status"] == "confirmed"
    });
    let w1 = http.get("/withdrawals/w-1").1["withdrawal"].clone();
    assert_eq!(
        (w1["txid"].clone(), w1["proof"].clone()),
        (json!(wtxid), json!(wproof))
    );
    log(
        "database replaced or restored: sending stopped until accepted; w-1 linked to its payment, not paid twice",
    );

    // 7. Fail-closed: with the node down nothing changes and health says so.
    drop(mine.take());
    let snapshot = svc.deposits(0, 1000, None).unwrap();
    drop(node_a);
    assert!(svc.cycle().is_err());
    let (_, h) = http.get("/health");
    assert_eq!(
        (h["ok"].clone(), h["crediting"].clone(), h["status"].clone()),
        (json!(false), json!(false), json!("failing"))
    );
    assert_eq!(svc.deposits(0, 1000, None).unwrap(), snapshot);
    log(format!("node down: cycle refused, health: {}", h["reason"]));

    // 8. A reorganisation: node B forks from a copy of A's chain, outmines it, and A
    //    follows B. A deposit credited on A's branch is reversed.
    copy_dir(&root.join("a"), &root.join("b"));
    node_a = node(&root, "a", P2P_A, RPC_A, None);
    wait("cycle after restart", 120, || svc.cycle().is_ok());
    cust.sync(&ca, |_, _| {}).unwrap();
    let tx3 = cust
        .send(&ca, &ex_addr, GNR * 7 / 10, DEFAULT_FEE, &reference)
        .unwrap();
    mine = Some(miner(&root, RPC_A, &cust_addr.encode()));
    wait("reorg deposit credited", 600, || {
        let _ = svc.cycle();
        find(&svc, &tx3).is_some_and(|d| d.status == DepositStatus::Credited)
    });
    drop(mine.take());
    std::thread::sleep(Duration::from_secs(2));
    let work = |rpc| {
        info(rpc)
            .and_then(|v| {
                v["cumulative_work"]
                    .as_str()
                    .and_then(|s| s.parse::<u128>().ok())
            })
            .unwrap_or(0)
    };
    let (ha, wa) = (height(RPC_A), work(RPC_A));
    log(format!("deposit credited on A's branch; A at block {ha}"));
    let node_b = node(&root, "b", P2P_B, RPC_B, None);
    let mine_b = miner(&root, RPC_B, &cust_addr.encode());
    wait("B outmines A", 900, || {
        work(RPC_B) > wa && height(RPC_B) > ha + 1
    });
    drop(mine_b);
    std::thread::sleep(Duration::from_secs(2));
    let tip_b = info(RPC_B).unwrap()["tip"].clone();
    log(format!(
        "B at block {} with more work; connecting A to B",
        height(RPC_B)
    ));
    drop(node_a);
    let node_a = node(&root, "a", P2P_A, RPC_A, Some(P2P_B));
    wait("A follows B", 300, || {
        info(RPC_A).is_some_and(|v| v["tip"] == tip_b)
    });
    let mut d3 = None;
    wait("reversal detected", 300, || {
        let _ = svc.cycle();
        d3 = find(&svc, &tx3);
        d3.as_ref()
            .is_some_and(|d| d.status == DepositStatus::Reversed)
    });
    let d3 = d3.unwrap();
    assert!(d3.reversed_at.is_some() && d3.credited_at.is_some());
    let (_, v) = http.get("/deposits?status=reversed");
    assert_eq!(v["deposits"][0]["key"], d3.key);
    let (_, h) = http.get("/health");
    assert_eq!(h["reversed_deposits"], 1);
    assert_eq!(
        svc.store.deposit(&d1.key).unwrap().unwrap().status,
        DepositStatus::Credited,
        "deposits below the fork stay credited"
    );
    log("reorganisation: the credit on the abandoned branch was reversed and flagged");

    api.stop();
    drop(svc);
    drop(node_a);
    drop(node_b);
    log("devnet end to end passed");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}
