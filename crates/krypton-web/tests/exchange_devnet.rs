//! The Exchange of the engine against a real devnet node and a real Bitcoin Core regtest
//! node: wallet A publishes a Quick Swap sell offer, wallet B buys it with Quick Swap and the
//! swap completes; B's buy offer runs its time and its bitcoin comes back to the balance;
//! Refunds lists that with a proof that checks; and so does C's, a wallet that never swapped. Both engines are dropped and made again
//! from their storage at every step (the service worker can be stopped at any moment), and
//! the first GNR transaction and the first Bitcoin payment are lost on their way once (the
//! worker stopped right after it wrote them down).
//!
//! Needs `GK_EXCH_TEST_BIN` (the folder of `kryptond` and `krypton-miner`) and
//! `GK_EXCH_BTC_BIN` (the folder of `bitcoind`). Ports: `GK_EXCH_P2P` / `GK_EXCH_RPC`
//! (default 127.0.0.1:34600 / 127.0.0.1:34601) for the node, `GK_EXCH_BTC_RPC` /
//! `GK_EXCH_BTC_P2P` (default 18843 / 18844) for bitcoind; data in `GK_EXCH_DIR`. Without
//! the two folders the test says so and passes.

#![cfg(all(not(target_arch = "wasm32"), feature = "exchange"))]

use anyhow::{Result, anyhow, ensure};
use krypton_web::Engine;
use krypton_web::exchange::ExchangeWallet;
use krypton_web::host::{Host, HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The host of a test engine: HTTP, memory as storage (it outlives the engine), and
/// requests made to fail on purpose (a URL or body part, how many times).
#[derive(Clone, Default)]
struct NativeHost {
    http: reqwest::Client,
    store: Rc<RefCell<HashMap<String, Vec<u8>>>>,
    lose: Rc<RefCell<Vec<(String, u32)>>>,
    lost: Rc<RefCell<Vec<String>>>,
}

impl Host for NativeHost {
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
        let seen = format!(
            "{} {}\n{}",
            req.method,
            req.url,
            req.body
                .as_ref()
                .map(|b| String::from_utf8_lossy(b).to_string())
                .unwrap_or_default()
        );
        {
            let mut lose = self.lose.borrow_mut();
            if let Some(l) = lose
                .iter_mut()
                .find(|(what, n)| *n > 0 && seen.contains(what.as_str()))
            {
                l.1 -= 1;
                self.lost.borrow_mut().push(l.0.clone());
                return Err(anyhow!("the service worker stopped (test)"));
            }
        }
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
        let r = b.send().await?;
        let status = r.status().as_u16();
        let body = r.bytes().await?.to_vec();
        ensure!(body.len() <= req.max_bytes as usize, "response too large");
        Ok(HttpResponse { status, body })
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

const PW_A: &str = "exchange test password A 71";
const PW_B: &str = "exchange test password B 72";
const PW_C: &str = "exchange test password C 73";
const GNR: u64 = 100_000_000;

async fn api(e: &E, method: &str, path: &str, body: Value) -> Value {
    match e.handle(method, path, body).await {
        Ok(v) => v,
        Err(x) => panic!("{method} {path}: {x:#}"),
    }
}

async fn try_api(e: &E, method: &str, path: &str, body: Value) -> Result<Value> {
    e.handle(method, path, body).await
}

/// A new engine on the storage of `e` (the service worker was stopped and started again),
/// with the wallet unlocked again.
async fn restart(e: &mut E, pw: &str) {
    let host = e.host.clone();
    *e = Engine::with_network(host, krypton_core::Network::Devnet);
    api(e, "POST", "/api/unlock", json!({"password": pw})).await;
}

struct Btc {
    url: String,
    http: reqwest::Client,
}

impl Btc {
    async fn call(&self, wallet: Option<&str>, method: &str, params: Value) -> Result<Value> {
        let url = match wallet {
            Some(w) => format!("{}/wallet/{w}", self.url),
            None => self.url.clone(),
        };
        let r: Value = self
            .http
            .post(url)
            .basic_auth("gk", Some("gk"))
            .json(&json!({"jsonrpc": "1.0", "id": "t", "method": method, "params": params}))
            .send()
            .await?
            .json()
            .await?;
        ensure!(r["error"].is_null(), "bitcoind {method}: {}", r["error"]);
        Ok(r["result"].clone())
    }
    async fn mine(&self, n: u32, to: &str) {
        self.call(None, "generatetoaddress", json!([n, to]))
            .await
            .expect("generatetoaddress");
    }
}

fn swap_of<'a>(list: &'a Value, id: Option<&str>) -> Option<&'a Value> {
    list["swaps"]
        .as_array()?
        .iter()
        .find(|s| id.is_none_or(|i| s["id"] == i))
}

#[test]
fn the_exchange_against_devnet_and_regtest() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

fn run() {
    let (Ok(bin), Ok(btc_bin)) = (
        std::env::var("GK_EXCH_TEST_BIN"),
        std::env::var("GK_EXCH_BTC_BIN"),
    ) else {
        eprintln!("GK_EXCH_TEST_BIN / GK_EXCH_BTC_BIN are not set: the exchange test is skipped");
        return;
    };
    let exe = |dir: &str, n: &str| {
        PathBuf::from(dir).join(if cfg!(windows) {
            format!("{n}.exe")
        } else {
            n.into()
        })
    };
    let p2p = env("GK_EXCH_P2P", "127.0.0.1:34600");
    let rpc = env("GK_EXCH_RPC", "127.0.0.1:34601");
    let btc_rpc = env("GK_EXCH_BTC_RPC", "18843");
    let btc_p2p = env("GK_EXCH_BTC_P2P", "18844");
    let dir = PathBuf::from(env(
        "GK_EXCH_DIR",
        &std::env::temp_dir()
            .join("gk-1069-exch")
            .display()
            .to_string(),
    ))
    .join(format!("run-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("btc")).unwrap();
    let node_url = format!("http://{rpc}");
    let backend = format!("rpc:http://gk:gk@127.0.0.1:{btc_rpc}");
    let mut procs = Procs(vec![]);
    procs.0.push(
        Command::new(exe(&btc_bin, "bitcoind"))
            .arg("-regtest")
            .arg(format!("-datadir={}", dir.join("btc").display()))
            .args([
                "-rpcuser=gk",
                "-rpcpassword=gk",
                "-fallbackfee=0.0002",
                "-listen=0",
            ])
            .arg(format!("-rpcport={btc_rpc}"))
            .arg(format!("-port={btc_p2p}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start bitcoind"),
    );
    procs.0.push(
        Command::new(exe(&bin, "kryptond"))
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
            .env("KRYPTON_BTC_API", &backend)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.join("node.log")).unwrap())
            .spawn()
            .expect("start kryptond"),
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let btc = Btc {
        url: format!("http://127.0.0.1:{btc_rpc}"),
        http: reqwest::Client::new(),
    };
    let http = reqwest::Client::new();
    let board = |path: &'static str| {
        let (http, u) = (http.clone(), format!("{node_url}{path}"));
        async move { http.get(u).send().await.ok()?.json::<Value>().await.ok() }
    };
    rt.block_on(async {
        let t = Instant::now();
        while btc.call(None, "getblockcount", json!([])).await.is_err()
            || http
                .get(format!("{node_url}/v1/info"))
                .send()
                .await
                .is_err()
        {
            assert!(
                t.elapsed() < Duration::from_secs(90),
                "bitcoind or kryptond did not start"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    let mine_to = rt.block_on(async {
        btc.call(None, "createwallet", json!(["buyer"]))
            .await
            .unwrap();
        let a = btc
            .call(Some("buyer"), "getnewaddress", json!([]))
            .await
            .unwrap();
        let a = a.as_str().unwrap().to_string();
        btc.mine(101, &a).await;
        a
    });

    let nodes = json!({"mode": "light", "nodes": [node_url.clone()]});
    let mut a = Engine::with_network(NativeHost::default(), krypton_core::Network::Devnet);
    let mut b = Engine::with_network(NativeHost::default(), krypton_core::Network::Devnet);
    let addr_a = rt.block_on(async {
        api(&a, "POST", "/api/settings", nodes.clone()).await;
        api(&b, "POST", "/api/settings", nodes.clone()).await;
        api(&a, "POST", "/api/create", json!({"password": PW_A})).await;
        api(&b, "POST", "/api/create", json!({"password": PW_B})).await;
        for (e, pw) in [(&a, PW_A), (&b, PW_B)] {
            let wrong = try_api(
                e,
                "POST",
                "/api/swap/settings",
                json!({"backend": backend, "network": "regtest", "password": "nope"}),
            )
            .await;
            assert!(
                wrong.is_err(),
                "the Bitcoin connection changes only with the password"
            );
            let r = api(
                e,
                "POST",
                "/api/swap/settings",
                json!({"backend": backend, "network": "regtest", "password": pw}),
            )
            .await;
            // Shown with the node's password taken out.
            assert_eq!(
                r["btc_backend"],
                krypton_web::exchange::split_secret(&backend).0
            );
            assert_eq!(r["btc_network"], "regtest");
        }
        let bad = try_api(
            &a,
            "POST",
            "/api/swap/settings",
            json!({"backend": "rpc:http://gk:gk@example.com:8332", "password": PW_A}),
        )
        .await;
        assert!(bad.unwrap_err().to_string().contains("esplora:https"));
        api(&a, "GET", "/api/state", Value::Null).await["address"]
            .as_str()
            .unwrap()
            .to_string()
    });
    procs.0.push(
        Command::new(exe(&bin, "krypton-miner"))
            .args([
                "--node",
                &node_url,
                "--address",
                &addr_a,
                "--backend",
                "cpu",
            ])
            .args(["--threads", "2"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.join("miner.log")).unwrap())
            .spawn()
            .expect("start krypton-miner"),
    );

    // The buyer's Bitcoin balance: its own address, not the desktop's of the same words.
    let (bal_b, bal_a) = rt.block_on(async {
        let i = api(&b, "GET", "/api/btc", Value::Null).await;
        assert_eq!(i["network"], "regtest");
        let addr = i["address"].as_str().unwrap().to_string();
        btc.call(Some("buyer"), "sendtoaddress", json!([addr, 0.05]))
            .await
            .unwrap();
        btc.mine(1, &mine_to).await;
        let t = Instant::now();
        loop {
            let i = api(&b, "GET", "/api/btc", Value::Null).await;
            if i["confirmed"].as_u64() == Some(5_000_000) {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(120), "B's balance: {i}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let ia = api(&a, "GET", "/api/btc", Value::Null).await;
        (addr, ia["address"].as_str().unwrap().to_string())
    });
    eprintln!("B's Bitcoin balance holds 0.05 BTC at {bal_b}");

    // A's mining rewards.
    rt.block_on(async {
        let t = Instant::now();
        loop {
            let _ = a.tick().await;
            let s = api(&a, "GET", "/api/state", Value::Null).await;
            if s["balance"]["spendable"].as_u64().unwrap_or(0) >= 3 * GNR {
                eprintln!(
                    "A: {} GNR spendable at {}",
                    s["balance"]["spendable"], s["synced_height"]
                );
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(1500),
                "mining rewards: {}",
                s["balance"]
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let _ = b.tick().await;
    });

    // A publishes a Quick Swap sell offer of 1 GNR for 0.001 BTC, paid into its balance.
    let offer = rt.block_on(async {
        let wrong = try_api(&a, "POST", "/api/board/publish", json!({"side": "sell_gnr", "gnr": "1", "btc": "0.001", "address": "", "balance": true, "auto": true, "password": "wrong"})).await;
        assert!(wrong.is_err());
        let r = api(&a, "POST", "/api/board/publish", json!({"side": "sell_gnr", "gnr": "1", "btc": "0.001", "address": "", "balance": true, "auto": true, "password": PW_A})).await;
        assert_eq!(r["lots"], 1, "{r}");
        r["id"].as_str().unwrap().to_string()
    });
    eprintln!("A published {offer}");
    rt.block_on(async {
        let t = Instant::now();
        loop {
            restart(&mut a, PW_A).await;
            let _ = a.tick().await;
            let listed = board("/v1/swap/offers").await.is_some_and(|v| {
                v["offers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|o| o["id"] == offer.as_str() && o["backed"] == true)
            });
            if listed {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(600),
                "the offer is not listed: {}",
                api(&a, "GET", "/api/board", Value::Null).await["my_offers"]
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let l = api(&a, "GET", "/api/board", Value::Null).await;
        let mine = &l["my_offers"][0];
        assert_eq!(mine["mine"], true);
        assert_eq!(mine["preparing"], false, "{mine}");
        let st = api(&a, "GET", "/api/state", Value::Null).await;
        assert!(
            st["reserved"].as_u64().unwrap() >= GNR,
            "the offer's GNR is set aside: {}",
            st["reserved"]
        );
    });
    eprintln!("the offer is on the board, its GNR proven");

    // B buys it with Quick Swap. The first GNR transaction A sends (its lock) and the first
    // Bitcoin payment B makes (into the contract) are lost on their way.
    rt.block_on(async {
        let _ = b.tick().await;
        let q = api(
            &b,
            "POST",
            "/api/quick/quote",
            json!({"side": "buy", "amount": "1", "unit": "gnr"}),
        )
        .await;
        assert_eq!(q["can"], true, "{q}");
        assert_eq!(q["parts"].as_array().unwrap().len(), 1);
        let limit = q["limit"].as_f64().unwrap();
        a.host
            .lose
            .borrow_mut()
            .push((format!("POST {node_url}/v1/tx\n"), 1));
        b.host
            .lose
            .borrow_mut()
            .push(("sendrawtransaction".into(), 1));
        let r = api(
            &b,
            "POST",
            "/api/quick/start",
            json!({"side": "buy", "amount": "1", "unit": "gnr", "limit": limit, "password": PW_B}),
        )
        .await;
        assert_eq!(r["parts"], 1, "{r}");
        let bi = api(&b, "GET", "/api/btc", Value::Null).await;
        assert_eq!(
            bi["committed"], 100_000,
            "the purchase is kept aside in the balance: {bi}"
        );
    });
    eprintln!("B started a Quick Swap");
    let (sa, sb) = rt.block_on(async {
        let t = Instant::now();
        let mut round = 0u32;
        let (mut last_a, mut last_b) = (String::new(), String::new());
        loop {
            round += 1;
            restart(&mut a, PW_A).await;
            restart(&mut b, PW_B).await;
            let _ = a.tick().await;
            let _ = b.tick().await;
            if round.is_multiple_of(4) {
                btc.mine(1, &mine_to).await;
            }
            if round.is_multiple_of(10) {
                let tip = board("/v1/info").await.map(|v| v["height"].clone());
                for (k, e) in [("A", &a), ("B", &b)] {
                    let s = api(e, "GET", "/api/state", Value::Null).await;
                    let locks = ExchangeWallet::with_wallet(e, |w: &mut krypton_wallet_core::Wallet| {
                        Ok(w.locks()
                            .iter()
                            .map(|l| format!("{:?}@{:?}/{:?}", l.role, l.height, l.position))
                            .collect::<Vec<_>>())
                    });
                    eprintln!(
                        "  .. {k}: synced {} (node {tip:?}) error {:?} locks {locks:?} exchange {:?}",
                        s["synced_height"],
                        s["error"],
                        krypton_web::exchange::last_error()
                    );
                }
            }
            let la = api(&a, "GET", "/api/swaps", Value::Null).await;
            let lb = api(&b, "GET", "/api/swaps", Value::Null).await;
            let (sa, sb) = (swap_of(&la, None).cloned(), swap_of(&lb, None).cloned());
            for (k, s, last) in [("A", &sa, &mut last_a), ("B", &sb, &mut last_b)] {
                if let Some(s) = s {
                    let now = format!("[{}] {}", s["stage"], s["status"]);
                    if now != *last {
                        eprintln!("  {k} {now}");
                        *last = now;
                    }
                }
            }
            if let (Some(x), Some(y)) = (&sa, &sb)
                && x["stage"] == "done"
                && y["stage"] == "done"
            {
                break (x.clone(), y.clone());
            }
            assert!(t.elapsed() < Duration::from_secs(1800), "the swap did not complete");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    assert_eq!(sa["id"], sb["id"]);
    assert_eq!(sa["role"], "gnr_seller");
    assert_eq!(sb["role"], "btc_seller");
    assert_eq!(sb["auto_pay"], true);
    assert!(sb["paid_tx"].is_string());
    eprintln!(
        "lost on the way and sent again from storage: A {:?}, B {:?}",
        a.host.lost.borrow(),
        b.host.lost.borrow()
    );
    assert_eq!(a.host.lost.borrow().len(), 1, "A's lost transaction");
    assert_eq!(b.host.lost.borrow().len(), 1, "B's lost payment");

    // What each side got, and the records of it.
    rt.block_on(async {
        btc.mine(1, &mine_to).await;
        let t = Instant::now();
        loop {
            restart(&mut a, PW_A).await;
            let _ = a.tick().await;
            let i = api(&a, "GET", "/api/btc", Value::Null).await;
            if i["confirmed"].as_u64().unwrap_or(0) > 90_000 {
                assert_eq!(i["address"], bal_a.as_str());
                eprintln!("A's balance got {} sat for its GNR", i["confirmed"]);
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(120), "A's bitcoin: {i}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        for (e, pw) in [(&a, PW_A), (&b, PW_B)] {
            let m = api(e, "GET", "/api/trades/mine", Value::Null).await;
            assert_eq!(m["trades"].as_array().unwrap().len(), 1, "{m}");
            let x = api(e, "POST", "/api/trades/export", json!({"password": pw})).await;
            assert!(x["csv"].as_str().unwrap().lines().count() == 2, "{x}");
        }
        let m = api(&b, "GET", "/api/trades/mine", Value::Null).await;
        assert_eq!(m["trades"][0]["side"], "buy");
        let bl = api(&b, "GET", "/api/board", Value::Null).await;
        assert_eq!(
            bl["quick"][0]["parts"][0]["state"], "done",
            "{}",
            bl["quick"]
        );
        let sb = api(&b, "GET", "/api/state", Value::Null).await;
        eprintln!("B: {} GNR", sb["balance"]["total"]);
        assert!(sb["balance"]["total"].as_u64().unwrap() >= GNR - 10_000_000);
    });

    // B publishes a buy offer for an hour; it runs its time unsold and its bitcoin comes back.
    let buy = rt.block_on(async {
        let r = api(&b, "POST", "/api/board/publish", json!({"side": "buy_gnr", "gnr": "1", "btc": "0.0005", "address": "", "password": PW_B, "hours": 1})).await;
        assert_eq!(r["from_balance"], true, "{r}");
        r["id"].as_str().unwrap().to_string()
    });
    rt.block_on(async {
        let t = Instant::now();
        let mut round = 0u32;
        loop {
            round += 1;
            restart(&mut b, PW_B).await;
            let _ = b.tick().await;
            if round.is_multiple_of(3) {
                btc.mine(1, &mine_to).await;
            }
            let listed = board("/v1/swap/offers").await.is_some_and(|v| {
                v["offers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|o| o["id"] == buy.as_str() && o["deposited"] == true)
            });
            if listed {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(300),
                "the buy offer is not listed"
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let rf = api(&b, "GET", "/api/refunds?fresh=1", Value::Null).await;
        assert!(
            rf["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["kind"] == "offer-open" && r["offer"] == buy.as_str()),
            "Refunds shows the open offer's bitcoin: {}",
            rf["rows"]
        );
        // Its hour is over (the clock of the record moved, as the clock would).
        ExchangeWallet::with_wallet(&b, |w: &mut krypton_wallet_core::Wallet| {
            let mut st = w.app_data("board").cloned().unwrap();
            for o in st["offers"].as_array_mut().unwrap() {
                if o["offer"]["id"] == buy.as_str() {
                    o["offer"]["expires"] = json!(krypton_core::now() - 1);
                }
            }
            w.set_app_data("board", st)
        })
        .unwrap();
        b.save_wallet().await.unwrap();
    });
    let refund = rt.block_on(async {
        let t = Instant::now();
        let mut round = 0u32;
        loop {
            round += 1;
            restart(&mut b, PW_B).await;
            let _ = b.tick().await;
            if round.is_multiple_of(3) {
                btc.mine(1, &mine_to).await;
            }
            let rf = api(&b, "GET", "/api/refunds?fresh=1", Value::Null).await;
            if let Some(r) = rf["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["kind"] == "offer-ended" && r["state"] == "balance")
            {
                assert_eq!(r["address"], bal_b.as_str());
                assert_eq!(r["offer"], buy.as_str());
                break r.clone();
            }
            assert!(
                t.elapsed() < Duration::from_secs(300),
                "the ended offer's bitcoin: {}",
                rf["rows"]
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    eprintln!(
        "the ended offer's {} sat are back in the balance ({})",
        refund["sats"], refund["txid"]
    );
    rt.block_on(async {
        let c = api(
            &b,
            "POST",
            "/api/refunds/check",
            json!({"text": refund["proof"]}),
        )
        .await;
        let checks = c["report"]["checks"].as_array().unwrap();
        assert!(!checks.iter().any(|x| x["level"] == "bad"), "{c}");
        assert!(
            checks
                .iter()
                .any(|x| x["code"] == "output" && x["level"] == "ok"),
            "{c}"
        );
        assert_ne!(c["report"]["verdict"], "mismatch");
        // Another amount does not match.
        let real = refund["proof"].as_str().unwrap();
        let sats = refund["sats"].as_u64().unwrap();
        let forged = real.replace(&format!("({sats} sat)"), &format!("({} sat)", sats + 1000));
        let c = try_api(&b, "POST", "/api/refunds/check", json!({"text": forged})).await;
        assert!(
            c.map(|c| c["report"]["verdict"] != "matches")
                .unwrap_or(true)
        );
        // A transaction id and an address are looked up; the balance is named as this
        // wallet's.
        let c = api(
            &b,
            "POST",
            "/api/refunds/check",
            json!({"text": refund["txid"]}),
        )
        .await;
        assert_eq!(c["kind"], "tx", "{c}");
        let c = api(&b, "POST", "/api/refunds/check", json!({"text": bal_b})).await;
        assert_eq!(c["address"]["mine"]["kind"], "balance", "{c}");
        let m = api(&b, "GET", "/api/board", Value::Null).await;
        let o = m["my_offers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == buy.as_str())
            .cloned()
            .unwrap();
        assert!(!o["fund"]["returned"].as_array().unwrap().is_empty(), "{o}");
        // The balance has it again; nothing is kept aside any more.
        let i = api(&b, "GET", "/api/btc", Value::Null).await;
        assert_eq!(i["committed"], 0, "{i}");
        eprintln!("B's balance: {} sat confirmed", i["confirmed"]);
    });

    // C has never swapped: its buy offer is its only business. When the offer runs its
    // time, nothing else keeps the round going, and its bitcoin must still come back.
    let mut c = Engine::with_network(NativeHost::default(), krypton_core::Network::Devnet);
    let bal_c = rt.block_on(async {
        api(&c, "POST", "/api/settings", nodes.clone()).await;
        api(&c, "POST", "/api/create", json!({"password": PW_C})).await;
        api(
            &c,
            "POST",
            "/api/swap/settings",
            json!({"backend": backend, "network": "regtest", "password": PW_C}),
        )
        .await;
        let addr = api(&c, "GET", "/api/btc", Value::Null).await["address"]
            .as_str()
            .unwrap()
            .to_string();
        btc.call(Some("buyer"), "sendtoaddress", json!([addr, 0.01]))
            .await
            .unwrap();
        btc.mine(1, &mine_to).await;
        let t = Instant::now();
        loop {
            let _ = c.tick().await;
            let i = api(&c, "GET", "/api/btc", Value::Null).await;
            if i["confirmed"].as_u64() == Some(1_000_000) {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(120), "C's balance: {i}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        addr
    });
    let buy_c = rt.block_on(async {
        let r = api(&c, "POST", "/api/board/publish", json!({"side": "buy_gnr", "gnr": "1", "btc": "0.0005", "address": "", "password": PW_C, "hours": 1})).await;
        r["id"].as_str().unwrap().to_string()
    });
    rt.block_on(async {
        let t = Instant::now();
        let mut round = 0u32;
        loop {
            round += 1;
            restart(&mut c, PW_C).await;
            let _ = c.tick().await;
            if round.is_multiple_of(3) {
                btc.mine(1, &mine_to).await;
            }
            let listed = board("/v1/swap/offers").await.is_some_and(|v| {
                v["offers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|o| o["id"] == buy_c.as_str() && o["deposited"] == true)
            });
            if listed {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(300),
                "C's buy offer is not listed"
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let s = api(&c, "GET", "/api/swaps", Value::Null).await;
        assert!(swap_of(&s, None).is_none(), "C has no swap: {s}");
        ExchangeWallet::with_wallet(&c, |w: &mut krypton_wallet_core::Wallet| {
            let mut st = w.app_data("board").cloned().unwrap();
            assert!(st["links"].as_array().is_none_or(|l| l.is_empty()));
            for o in st["offers"].as_array_mut().unwrap() {
                if o["offer"]["id"] == buy_c.as_str() {
                    o["offer"]["expires"] = json!(krypton_core::now() - 1);
                }
            }
            w.set_app_data("board", st)
        })
        .unwrap();
        c.save_wallet().await.unwrap();
        let t = Instant::now();
        let mut round = 0u32;
        let back = loop {
            round += 1;
            restart(&mut c, PW_C).await;
            let _ = c.tick().await;
            if round.is_multiple_of(3) {
                btc.mine(1, &mine_to).await;
            }
            let rf = api(&c, "GET", "/api/refunds?fresh=1", Value::Null).await;
            if let Some(r) = rf["rows"].as_array().unwrap().iter().find(|r| {
                r["kind"] == "offer-ended"
                    && r["offer"] == buy_c.as_str()
                    && r["state"] == "balance"
            }) {
                break r.clone();
            }
            assert!(
                t.elapsed() < Duration::from_secs(120),
                "C's ended offer's bitcoin: {}",
                rf["rows"]
            );
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        assert_eq!(back["address"], bal_c.as_str());
        eprintln!(
            "C's ended offer's {} sat are back in its balance after {:?} ({})",
            back["sats"],
            t.elapsed(),
            back["txid"]
        );
    });
    drop(procs);
    let _ = std::fs::remove_dir_all(&dir);
}
