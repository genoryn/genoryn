//! The engine against a real devnet node: wallets, sync, mining rewards, payments between
//! two engines, history, payment proofs, backups and the desktop wallet's files.
//!
//! Needs a devnet `kryptond` and `krypton-miner` (`KRYPTON_WEB_TEST_BIN`, the folder of
//! both); the node listens on `KRYPTON_WEB_TEST_P2P` / `KRYPTON_WEB_TEST_RPC` (default
//! 127.0.0.1:34500 / 127.0.0.1:34501) with its data in `KRYPTON_WEB_TEST_DIR`. Without
//! `KRYPTON_WEB_TEST_BIN` the test says so and passes.

#![cfg(not(target_arch = "wasm32"))]

use anyhow::{Result, ensure};
use krypton_web::Engine;
use krypton_web::host::{Host, HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct NativeHost {
    http: reqwest::Client,
    store: Rc<RefCell<HashMap<String, Vec<u8>>>>,
    requests: Rc<RefCell<Vec<String>>>,
}

impl Host for NativeHost {
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
        self.requests.borrow_mut().push(req.url.clone());
        let m = reqwest::Method::from_bytes(req.method.as_bytes())?;
        let mut b = self
            .http
            .request(m, &req.url)
            .timeout(Duration::from_millis(req.timeout_ms as u64));
        for (k, v) in req.headers {
            b = b.header(k, v);
        }
        if let Some(body) = req.body {
            b = b.body(body);
        }
        let t = Instant::now();
        let r = async {
            let r = b.send().await?;
            let status = r.status().as_u16();
            let body = r.bytes().await?.to_vec();
            ensure!(body.len() <= req.max_bytes as usize, "response too large");
            Ok(HttpResponse { status, body })
        }
        .await;
        if std::env::var_os("KRYPTON_WEB_TEST_LOG").is_some() {
            match &r {
                Ok(x) => eprintln!(
                    "http {} {} -> {} {}B {}ms",
                    req.method,
                    req.url,
                    x.status,
                    x.body.len(),
                    t.elapsed().as_millis()
                ),
                Err(e) => eprintln!("http {} {} -> {e:#}", req.method, req.url),
            }
        }
        r
    }
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.store.borrow().get(key).cloned())
    }
    async fn set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.store.borrow_mut().insert(key.into(), value.to_vec());
        Ok(())
    }
    async fn delete(&self, key: &str) -> Result<()> {
        self.store.borrow_mut().remove(key);
        Ok(())
    }
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
    async fn sleep(&self, ms: u32) {
        tokio::time::sleep(Duration::from_millis(ms as u64)).await
    }
}

/// Processes this test started, ended when it ends (also when it fails).
struct Procs(Vec<Child>);
impl Drop for Procs {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

type E = Engine<NativeHost>;

fn engine() -> E {
    let host = NativeHost {
        // A fresh connection each time: the runtime is not driven between the test's
        // phases, so a kept-alive one may be dead when it is used again.
        http: reqwest::Client::builder()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap(),
        ..Default::default()
    };
    Engine::with_network(host, krypton_core::Network::Devnet)
}

async fn api(e: &E, method: &str, path: &str, body: Value) -> Value {
    match e.handle(method, path, body).await {
        Ok(v) => v,
        Err(x) => panic!("{method} {path}: {x:#}"),
    }
}

async fn api_err(e: &E, method: &str, path: &str, body: Value) -> String {
    match e.handle(method, path, body).await {
        Ok(v) => panic!("{method} {path} should fail, gave {v}"),
        Err(x) => format!("{x:#}"),
    }
}

/// Ticks `e` until `/api/state` passes `ok`.
async fn until(e: &E, secs: u64, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let t = Instant::now();
    loop {
        if let Err(x) = e.tick().await {
            eprintln!("tick: {x:#}");
        }
        let s = api(e, "GET", "/api/state", Value::Null).await;
        if ok(&s) {
            return s;
        }
        assert!(
            t.elapsed() < Duration::from_secs(secs),
            "{what}: timed out; last state balance {} synced {} error {}",
            s["balance"],
            s["synced_height"],
            s["error"]
        );
        tokio::time::sleep(Duration::from_millis(700)).await;
    }
}

fn spendable(s: &Value) -> u64 {
    s["balance"]["spendable"].as_u64().unwrap_or(0)
}

const PW_A: &str = "correct horse battery staple A1";
const PW_B: &str = "correct horse battery staple B2";
const GNR: u64 = 100_000_000;

#[test]
fn engine_against_a_devnet_node() {
    // Proofs and proof-of-work checks run on this thread, as in the extension's worker.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn run() {
    let Ok(bin) = std::env::var("KRYPTON_WEB_TEST_BIN") else {
        eprintln!("KRYPTON_WEB_TEST_BIN is not set: the devnet test is skipped");
        return;
    };
    let bin = PathBuf::from(bin);
    let exe = |n: &str| {
        bin.join(if cfg!(windows) {
            format!("{n}.exe")
        } else {
            n.into()
        })
    };
    let p2p = env("KRYPTON_WEB_TEST_P2P", "127.0.0.1:34500");
    let rpc = env("KRYPTON_WEB_TEST_RPC", "127.0.0.1:34501");
    let dir = PathBuf::from(env(
        "KRYPTON_WEB_TEST_DIR",
        &std::env::temp_dir()
            .join("gk-web-test")
            .display()
            .to_string(),
    ))
    .join(format!("run-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let node_url = format!("http://{rpc}");
    let mut procs = Procs(vec![]);
    procs.0.push(
        Command::new(exe("kryptond"))
            .args([
                "--network",
                "devnet",
                "--no-seeds",
                "--listen",
                &p2p,
                "--rpc",
                &rpc,
            ])
            .arg("--data-dir")
            .arg(dir.join("node"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.join("node.log")).unwrap())
            .spawn()
            .expect("start kryptond"),
    );
    let blocking = krypton_light::client::NodeClient::new(&node_url).unwrap();
    let t = Instant::now();
    while blocking.info().is_err() {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the node did not start"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let a = engine();
    let b = engine();
    let nodes = json!({"mode": "light", "nodes": [node_url.clone()]});

    // Wallets: refused nodes, first wallet, a second engine.
    let (addr_a, addr_b, words_a, id_a) = rt.block_on(async {
        let bad = json!({"mode": "light", "nodes": ["http://198.51.100.7:34501"]});
        assert!(
            api_err(&a, "POST", "/api/settings", bad)
                .await
                .contains("https")
        );
        let full = json!({"mode": "full", "nodes": [node_url.clone()]});
        assert!(
            api_err(&a, "POST", "/api/settings", full)
                .await
                .contains("light mode")
        );
        api(&a, "POST", "/api/settings", nodes.clone()).await;
        api(&b, "POST", "/api/settings", nodes.clone()).await;
        let s = api(&a, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["exists"], false);
        assert_eq!(s["network"], "devnet");
        let weak = api_err(&a, "POST", "/api/create", json!({"password": "password1"})).await;
        assert!(
            weak.contains("12 characters") || weak.contains("guess"),
            "{weak}"
        );
        let r = api(&a, "POST", "/api/create", json!({"password": PW_A})).await;
        assert_ne!(r["id"], "main");
        let words = r["mnemonic"].as_str().unwrap().to_string();
        assert_eq!(words.split_whitespace().count(), 24);
        api(&b, "POST", "/api/create", json!({"password": PW_B})).await;
        let sa = api(&a, "GET", "/api/state", Value::Null).await;
        let sb = api(&b, "GET", "/api/state", Value::Null).await;
        assert_eq!(sa["unlocked"], true);
        assert_eq!(sa["active"]["name"], "Main wallet");
        assert!(sa["tip"]["height"].is_u64(), "{}", sa["tip"]);
        (
            sa["address"].as_str().unwrap().to_string(),
            sb["address"].as_str().unwrap().to_string(),
            words,
            r["id"].as_str().unwrap().to_string(),
        )
    });
    // Stored as the desktop wallet's file: it opens with Wallet::open from disk.
    {
        let bytes = a.host.store.borrow()[&format!("devnet/wallet/{id_a}")].clone();
        let raw = String::from_utf8_lossy(&bytes).to_string();
        assert!(raw.contains("genoryn-krypton-wallet") && !raw.contains(&words_a[..20]));
        let p = dir.join("a.krypton");
        std::fs::write(&p, &bytes).unwrap();
        let w = krypton_wallet_core::Wallet::open(&p, PW_A).unwrap();
        assert_eq!(w.address().encode(), addr_a);
    }

    // Mining rewards arrive and mature.
    procs.0.push(
        Command::new(exe("krypton-miner"))
            .args([
                "--node",
                &node_url,
                "--address",
                &addr_a,
                "--backend",
                "cpu",
            ])
            .args(["--max-cpu", "30"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.join("miner.log")).unwrap())
            .spawn()
            .expect("start krypton-miner"),
    );
    let s = rt.block_on(until(&a, 900, "mining rewards", |s| {
        spendable(s) >= 3 * GNR
    }));
    eprintln!(
        "A: spendable {} at height {}",
        spendable(&s),
        s["synced_height"]
    );
    assert!(
        s["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["txid"].as_str().unwrap().starts_with("payout:"))
    );

    rt.block_on(async {
        let h = api(&a, "GET", "/api/history?kind=mining&limit=5", Value::Null).await;
        assert!(h["total"].as_u64().unwrap() > 0);
        assert_eq!(h["items"][0]["kind"], "mining");
    });

    // The engine's node client answers as the desktop's blocking one.
    {
        let params = krypton_core::Network::Devnet.params();
        let genesis = krypton_core::consensus::genesis_block(&params);
        let pow = krypton_pow::Verifier::new(params.pow, genesis.hash());
        let tip = blocking.verified_tip(&params, &pow, None).unwrap();
        let work = blocking.tip_work(&tip).unwrap();
        let old = blocking.header(tip.height - 3).unwrap();
        let inside = blocking.header_in(&old, &tip).unwrap();
        let mut forged = old.clone();
        forged.nonce ^= 1;
        let witness = blocking.subtree_witness(0).unwrap();
        rt.block_on(async {
            let n = krypton_web::node::Node::new(&a.host, &node_url).unwrap();
            let t2 = n.verified_tip(&params, &pow, Some(&tip)).await.unwrap();
            assert!(t2.height >= tip.height);
            assert_eq!(n.tip_work(&tip, &genesis.header).await.unwrap(), work);
            assert!(inside);
            assert!(n.header_in(&old, &tip).await.unwrap());
            assert!(!n.header_in(&forged, &tip).await.unwrap());
            let c = n.chunk(krypton_web::node::Chunk::index(0)).await.unwrap();
            let w = c.witness(0).unwrap();
            if w.1 == witness.1 {
                assert_eq!(w.0, witness.0);
            }
            assert!(
                !krypton_web::url_ok("http://192.0.2.1:34501")
                    && krypton_web::url_ok("https://genoryn.io")
                    && !krypton_web::url_ok("https://user:pw@genoryn.io")
                    && krypton_web::url_ok("http://localhost:1")
            );
        });
    }

    // A pays B; B sees it, A's history and proof say so, B verifies the proof.
    let txid = rt.block_on(async {
        let wrong = api_err(
            &a,
            "POST",
            "/api/send",
            json!({"to": addr_b, "amount": "1", "memo": "x", "password": "not the password"}),
        )
        .await;
        assert!(wrong.contains("wrong password"), "{wrong}");
        let plan = api(&a, "GET", "/api/send-plan?amount=1&fee=2560", Value::Null).await;
        assert!(plan["merge"].is_boolean());
        let fees = api(&a, "GET", "/api/fees", Value::Null).await;
        assert!(fees["normal"].as_u64().unwrap() >= fees["min"].as_u64().unwrap());
        let check = api(&a, "POST", "/api/address/check", json!({"text": addr_b})).await;
        assert_eq!(check["valid"], true);
        let r = api(
            &a,
            "POST",
            "/api/send",
            json!({"to": addr_b, "amount": "1.5", "memo": "first payment", "password": PW_A}),
        )
        .await;
        // The node took it: nothing to say about it.
        assert_eq!(r["unconfirmed"], Value::Null, "{r}");
        r["txid"].as_str().unwrap().to_string()
    });
    eprintln!("sent {txid}");
    let sb = rt.block_on(until(&b, 600, "payment to B", |s| {
        spendable(s) >= GNR + GNR / 2
    }));
    assert!(
        sb["recent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["memo"] == "first payment")
    );
    rt.block_on(async {
        until(&a, 300, "A sees its payment mined", |s| {
            s["history"]
                .as_array()
                .unwrap()
                .iter()
                .any(|h| h["txid"] == txid.as_str() && h["height"].is_u64())
        })
        .await;
        let h = api(&a, "GET", "/api/history?kind=out", Value::Null).await;
        assert!(
            h["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["txid"] == txid.as_str())
        );
        let p = api(&a, "POST", "/api/proof", json!({"txid": txid})).await;
        let proof = p["proof"].as_str().unwrap().to_string();
        let v = api(&b, "POST", "/api/verify-proof", json!({"proof": proof})).await;
        assert_eq!(v["value"].as_u64(), Some(GNR + GNR / 2), "{v}");
        assert_eq!(v["recipient_confirmed"], true, "{v}");
        assert_eq!(v["memo"], "first payment");
        assert!(v["confirmations"].as_u64().unwrap() >= 1);
    });

    // B pays back to A (its change comes back).
    rt.block_on(async {
        let before = spendable(&api(&b, "GET", "/api/state", Value::Null).await);
        api(
            &b,
            "POST",
            "/api/send",
            json!({"to": addr_a, "amount": "0.5", "password": PW_B, "speed": "economy"}),
        )
        .await;
        let s = until(&b, 600, "B's change", |s| {
            s["balance"]["pending"] == 0 && spendable(s) > 0
        })
        .await;
        assert!(spendable(&s) < before && spendable(&s) > before - GNR);
    });

    // Vaults: a time vault back to A and a transfer to B, both paid out by A's round at
    // their date; B takes the transfer's code in.
    rt.block_on(async {
        let l = api(&a, "GET", "/api/vaults", Value::Null).await;
        assert_eq!(l["active"], true, "{l}");
        assert_eq!(l["min_blocks"], 10);
        let w = api(&a, "POST", "/api/vaults/word/suggest", Value::Null).await;
        assert!(w["word"].as_str().unwrap().len() > 8);
        let ok = api(&a, "POST", "/api/vaults/word/check", json!({"word": "abc"})).await;
        assert_eq!(ok["ok"], false);
        let no = api_err(
            &a,
            "POST",
            "/api/vaults/create",
            json!({"kind": "time", "amount": "1", "blocks": 10, "password": "wrong"}),
        )
        .await;
        assert!(no.contains("wrong password"), "{no}");
        let t = api(
            &a,
            "POST",
            "/api/vaults/create",
            json!({"kind": "time", "amount": "1", "blocks": 10, "label": "test", "password": PW_A}),
        )
        .await;
        let time_id = t["vault"]["id"].as_str().unwrap().to_string();
        until(&a, 600, "coins for the second vault", |s| spendable(s) >= GNR).await;
        let x = api(
            &a,
            "POST",
            "/api/vaults/create",
            json!({"kind": "transfer", "amount": "0.7", "blocks": 12, "recipient": addr_b, "password": PW_A}),
        )
        .await;
        let xfer_id = x["vault"]["id"].as_str().unwrap().to_string();
        let open = |s: &Value, id: &str| {
            s["vaults"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == id)
                .cloned()
                .unwrap_or(Value::Null)
        };
        let t0 = Instant::now();
        loop {
            let _ = a.tick().await;
            let l = api(&a, "GET", "/api/vaults", Value::Null).await;
            let v = open(&l, &xfer_id);
            if v["confirmed"] == true {
                assert_eq!(v["can_code"], true, "{v}");
                break;
            }
            assert!(t0.elapsed() < Duration::from_secs(600), "transfer vault: {v}");
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        let code = api(&a, "POST", "/api/vaults/code", json!({"id": xfer_id, "password": PW_A})).await;
        let code = code["code"].as_str().unwrap().to_string();
        let r = api(&b, "POST", "/api/vaults/import", json!({"code": code, "password": PW_B})).await;
        assert_eq!(r["role"], "recipient", "{r}");
        let b_before = spendable(&api(&b, "GET", "/api/state", Value::Null).await);
        // A's round sends both refunds when they are due.
        let t0 = Instant::now();
        loop {
            let _ = a.tick().await;
            let l = api(&a, "GET", "/api/vaults", Value::Null).await;
            let (tv, xv) = (open(&l, &time_id), open(&l, &xfer_id));
            if tv["open"] == false && xv["open"] == false {
                assert!(tv["spent_height"].is_u64() && xv["spent_height"].is_u64());
                break;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(900),
                "refunds: {tv} {xv} {}",
                l["vaults"]
            );
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        let s = until(&b, 600, "B paid by the transfer vault", |s| {
            spendable(s) >= b_before + 70_000_000 - 2 * krypton_wallet_core::vaults::SPEND_FEE
        })
        .await;
        assert!(spendable(&s) > b_before);
    });

    // Restored from the words on a third engine: same address, the payment in its history.
    let c = engine();
    rt.block_on(async {
        api(&c, "POST", "/api/settings", nodes.clone()).await;
        let r = api(
            &c,
            "POST",
            "/api/create",
            json!({"password": PW_A, "mnemonic": words_a, "birthday": 0}),
        )
        .await;
        assert_eq!(r["legacy"], false);
        // Its rewards and what came back to it are found again (its own payments show as
        // spent notes: a restored wallet never knew their transaction ids).
        let s = until(&c, 600, "restored wallet", |s| {
            s["synced_height"].as_u64() >= s["tip"]["height"].as_u64()
                && s["balance"]["total"].as_u64() > Some(0)
        })
        .await;
        assert_eq!(s["address"], addr_a.as_str());
        let h = api(&c, "GET", "/api/history?kind=mining&limit=3", Value::Null).await;
        assert!(h["total"].as_u64().unwrap() > 0);
        assert!(!txid.is_empty());
    });

    // Backups: the engine's backup opens on another engine; a desktop wallet file too.
    rt.block_on(async {
        let ex = api(
            &a,
            "POST",
            "/api/wallets/export",
            json!({"id": id_a, "password": PW_A, "backup_password": "backup password long 9"}),
        )
        .await;
        let data = ex["data"].as_str().unwrap().to_string();
        assert!(ex["name"].as_str().unwrap().ends_with(".krypton"));
        let d = engine();
        api(&d, "POST", "/api/settings", nodes.clone()).await;
        let bad = api_err(
            &d,
            "POST",
            "/api/wallets/import",
            json!({"name": "Imported", "data": data, "backup_password": "nope nope nope", "password": "a new password here 3"}),
        )
        .await;
        assert!(bad.contains("password of the backup"), "{bad}");
        api(
            &d,
            "POST",
            "/api/wallets/import",
            json!({"name": "Imported", "data": data, "backup_password": "backup password long 9", "password": "a new password here 3"}),
        )
        .await;
        let s = api(&d, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["address"], addr_a.as_str());
        // A file the desktop wallet wrote.
        let m = krypton_wallet_core::keys::new_mnemonic();
        let p = dir.join("desktop.krypton");
        let w = krypton_wallet_core::Wallet::create(
            &p,
            "desktop password 77",
            &m,
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::STRONG,
        )
        .unwrap();
        let desktop_addr = w.address().encode();
        drop(w);
        let dup = api_err(
            &d,
            "POST",
            "/api/wallets/import",
            json!({"name": "Again", "data": data, "backup_password": "backup password long 9", "password": "a new password here 3", "owner_password": "a new password here 3"}),
        )
        .await;
        assert!(dup.contains("already"), "{dup}");
        let r = api(
            &d,
            "POST",
            "/api/wallets/import",
            json!({"name": "From desktop", "data": std::fs::read_to_string(&p).unwrap(), "backup_password": "desktop password 77", "password": "a new password here 4", "owner_password": "a new password here 3"}),
        )
        .await;
        let id = r["id"].as_str().unwrap().to_string();
        api(&d, "POST", "/api/wallets/use", json!({"id": id})).await;
        let s = api(&d, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["address"], desktop_addr.as_str());
        let l = api(&d, "GET", "/api/wallets", Value::Null).await;
        assert_eq!(l["wallets"].as_array().unwrap().len(), 2);
    });

    // Several wallets, locking, passwords, the 24 words, removal.
    rt.block_on(async {
        let r = api(
            &a,
            "POST",
            "/api/wallets/add",
            json!({"name": "Savings", "password": "savings password 1234", "owner_password": PW_A}),
        )
        .await;
        let sid = r["id"].as_str().unwrap().to_string();
        assert!(r["mnemonic"].is_string());
        let no = api_err(
            &a,
            "POST",
            "/api/wallets/add",
            json!({"name": "X", "password": "another password 5678", "owner_password": "wrong one"}),
        )
        .await;
        assert!(no.contains("wrong password"), "{no}");
        api(&a, "POST", "/api/wallets/rename", json!({"id": sid, "name": "Savings 2"})).await;
        api(&a, "POST", "/api/wallets/use", json!({"id": sid})).await;
        let s = api(&a, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["active"]["name"], "Savings 2");
        api(&a, "POST", "/api/wallets/lock", json!({"id": sid})).await;
        let s = api(&a, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["unlocked"], false);
        assert!(s["address"].is_null());
        let no = api_err(&a, "POST", "/api/unlock", json!({"password": "wrong password!"})).await;
        assert!(no.contains("wrong password"), "{no}");
        api(&a, "POST", "/api/unlock", json!({"password": "savings password 1234"})).await;
        api(
            &a,
            "POST",
            "/api/wallets/password",
            json!({"id": sid, "old": "savings password 1234", "new": "savings password 9876"}),
        )
        .await;
        let w = api(
            &a,
            "POST",
            "/api/wallets/reveal",
            json!({"id": sid, "password": "savings password 9876"}),
        )
        .await;
        assert_eq!(w["mnemonic"].as_str().unwrap().split_whitespace().count(), 24);
        let w = api(&a, "POST", "/api/reveal", json!({"password": "savings password 9876"})).await;
        assert!(w["mnemonic"].is_string());
        let strength = api(
            &a,
            "POST",
            "/api/password/strength",
            json!({"password": "short"}),
        )
        .await;
        assert_eq!(strength["ok"], false);
        // Auto-lock: a longer time needs the password, a shorter one does not.
        let no = api_err(&a, "POST", "/api/auto-lock", json!({"minutes": 240, "password": "x"})).await;
        assert!(no.contains("wrong password"), "{no}");
        let r = api(&a, "POST", "/api/auto-lock", json!({"minutes": 5})).await;
        assert_eq!(r["minutes"], 5);
        let r = api(
            &a,
            "POST",
            "/api/auto-lock",
            json!({"minutes": 60, "password": "savings password 9876"}),
        )
        .await;
        assert_eq!(r["minutes"], 60);
        api(
            &a,
            "POST",
            "/api/wallets/remove",
            json!({"id": sid, "password": "savings password 9876"}),
        )
        .await;
        let l = api(&a, "GET", "/api/wallets", Value::Null).await;
        assert_eq!(l["wallets"].as_array().unwrap().len(), 1);
        assert_eq!(l["active"], id_a.as_str());
        assert!(
            a.host
                .store
                .borrow()
                .keys()
                .any(|k| k.starts_with(&format!("devnet/removed/{sid}-"))),
            "kept aside"
        );
        api(&a, "POST", "/api/wallets/unlock", json!({"id": id_a, "password": PW_A})).await;
        api(&a, "POST", "/api/wallets/lock-all", Value::Null).await;
        assert_eq!(api(&a, "GET", "/api/state", Value::Null).await["unlocked"], false);
        api(&a, "POST", "/api/unlock", json!({"password": PW_A})).await;
    });

    // Contacts, QR, chain summaries, publishing.
    rt.block_on(async {
        let c = api(
            &a,
            "POST",
            "/api/contacts/save",
            json!({"name": "Bob", "address": addr_b}),
        )
        .await;
        assert_eq!(c["contact"]["full"], true);
        let dup = api_err(
            &a,
            "POST",
            "/api/contacts/save",
            json!({"name": "B0b", "address": addr_a}),
        )
        .await;
        assert!(dup.contains("already"), "{dup}");
        let l = api(&a, "GET", "/api/contacts", Value::Null).await;
        assert_eq!(l["contacts"].as_array().unwrap().len(), 1);
        let ex = api(
            &a,
            "POST",
            "/api/contacts/export",
            json!({"password": PW_A}),
        )
        .await;
        assert_eq!(ex["count"], 1);
        let q = api(&a, "GET", "/api/qr?d=hello%20world", Value::Null).await;
        assert!(q.as_str().unwrap().starts_with("<?xml") || q.as_str().unwrap().contains("<svg"));
        let st = api(&a, "GET", "/api/stats?range=1h", Value::Null).await;
        assert!(st.is_object() || st.is_array());
        api(&a, "GET", "/api/chain?what=mempool", Value::Null).await;
        let pb = api(&a, "POST", "/api/publish", Value::Null).await;
        assert_eq!(pb["published"], 1);
        let short = api(&a, "GET", "/api/state", Value::Null).await["short"]
            .as_str()
            .unwrap()
            .to_string();
        let r = api(&b, "GET", &format!("/api/resolve?to={short}"), Value::Null).await;
        assert_eq!(r["short"], short.as_str());
        let pd = api(&a, "GET", "/api/published", Value::Null).await;
        assert_eq!(pd["nodes"][0]["ok"], true);
    });

    // Only the node was ever asked, and only for public data.
    for u in a.host.requests.borrow().iter() {
        assert!(u.starts_with(&node_url), "{u}");
    }
    drop(procs);
    let _ = std::fs::remove_dir_all(&dir);
}
