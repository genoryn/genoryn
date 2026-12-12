//! The engine without any node: wallets, passwords, locking by time, backups, the desktop
//! wallet's files, contacts, settings checks and the refusal of plain-http nodes.

#![cfg(not(target_arch = "wasm32"))]

use anyhow::{Result, bail};
use krypton_web::Engine;
use krypton_web::host::{Host, HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// No network at all (every request fails), a store in memory, a clock the test moves.
#[derive(Clone)]
struct Offline {
    store: Rc<RefCell<HashMap<String, Vec<u8>>>>,
    now: Rc<Cell<u64>>,
    asked: Rc<RefCell<Vec<String>>>,
    /// Requests and stores take a moment (other requests run meanwhile).
    slow: Rc<Cell<bool>>,
}

impl Offline {
    fn new() -> Self {
        Self {
            store: Default::default(),
            now: Rc::new(Cell::new(1_800_000_000_000)),
            asked: Default::default(),
            slow: Default::default(),
        }
    }
}

impl Host for Offline {
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
        self.asked.borrow_mut().push(req.url);
        if self.slow.get() {
            // Longer than a key derivation: other requests run while this one waits.
            tokio::time::sleep(std::time::Duration::from_millis(4000)).await;
        }
        bail!("offline")
    }
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.store.borrow().get(key).cloned())
    }
    async fn set(&self, key: &str, value: &[u8]) -> Result<()> {
        if self.slow.get() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        self.store.borrow_mut().insert(key.into(), value.to_vec());
        Ok(())
    }
    async fn delete(&self, key: &str) -> Result<()> {
        self.store.borrow_mut().remove(key);
        Ok(())
    }
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
    async fn sleep(&self, _ms: u32) {}
}

/// Runs a test on a thread with the stack the extension's worker gets (the post-quantum
/// key generation of a new wallet takes more than a test thread's 2 MiB).
fn block_on<F: std::future::Future + 'static>(f: impl FnOnce() -> F + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(Box::pin(f()));
        })
        .unwrap()
        .join()
        .unwrap();
}

async fn ok(e: &Engine<Offline>, m: &str, p: &str, b: Value) -> Value {
    match e.handle(m, p, b).await {
        Ok(v) => v,
        Err(x) => panic!("{m} {p}: {x:#}"),
    }
}

async fn no(e: &Engine<Offline>, m: &str, p: &str, b: Value) -> String {
    match e.handle(m, p, b).await {
        Ok(v) => panic!("{m} {p} should fail, gave {v}"),
        Err(x) => format!("{x:#}"),
    }
}

const PW: &str = "correct horse battery staple 1";

fn devnet(h: Offline) -> Engine<Offline> {
    Engine::with_network(h, krypton_core::Network::Devnet)
}

#[test]
fn wallets_passwords_and_locking() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let r = ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let words = r["mnemonic"].as_str().unwrap().to_string();
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["unlocked"], true);
        assert_eq!(s["lock_minutes"], 15);
        let addr = s["address"].as_str().unwrap().to_string();

        // A second engine on the same storage (the extension started again) finds the
        // wallet locked and opens it with the password only.
        let e2 = devnet(h.clone());
        let s = ok(&e2, "GET", "/api/state", Value::Null).await;
        assert_eq!(
            (s["exists"].clone(), s["unlocked"].clone()),
            (json!(true), json!(false))
        );
        assert!(
            no(
                &e2,
                "POST",
                "/api/unlock",
                json!({"password": "not it at all"})
            )
            .await
            .contains("wrong password")
        );
        ok(&e2, "POST", "/api/unlock", json!({"password": PW})).await;
        assert_eq!(
            ok(&e2, "GET", "/api/state", Value::Null).await["address"],
            addr.as_str()
        );

        // Five wrong passwords bar every password check for five minutes.
        for _ in 0..5 {
            no(
                &e,
                "POST",
                "/api/reveal",
                json!({"password": "wrong wrong wrong"}),
            )
            .await;
        }
        let barred = no(&e, "POST", "/api/reveal", json!({"password": PW})).await;
        assert!(barred.contains("too many wrong passwords"), "{barred}");
        h.now.set(h.now.get() + 301_000);
        let m = ok(&e, "POST", "/api/reveal", json!({"password": PW})).await;
        assert_eq!(m["mnemonic"], words.as_str());

        // 15 minutes without use by default; each request of a page counts as use, the
        // background round does not.
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["lock_minutes"], 15);
        assert!(s["active"]["locks_in"].as_u64().unwrap() > 14 * 60);
        assert_eq!(
            ok(&e, "GET", "/api/wallets", Value::Null).await["lock_minutes"],
            15
        );
        h.now.set(h.now.get() + 14 * 60_000);
        e.tick().await.unwrap();
        ok(&e, "GET", "/api/history", Value::Null).await;
        h.now.set(h.now.get() + 14 * 60_000);
        e.tick().await.unwrap();
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            true
        );
        h.now.set(h.now.get() + 15 * 60_000);
        e.tick().await.unwrap();
        // The tick locked it; a request after the time does not keep it open either.
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            false
        );
        ok(&e, "POST", "/api/unlock", json!({"password": PW})).await;
        h.now.set(h.now.get() + 15 * 60_000);
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            false
        );
        ok(&e, "POST", "/api/unlock", json!({"password": PW})).await;

        // Shorter needs no password, longer does; there is no "never" and no week.
        let r = ok(&e, "POST", "/api/auto-lock", json!({"minutes": 5})).await;
        assert_eq!(r, json!({"ok": true, "minutes": 5}));
        for bad in [0, 1, 30, 1440, 10080] {
            let m = no(&e, "POST", "/api/auto-lock", json!({"minutes": bad})).await;
            assert!(m.contains("choose"), "{bad}: {m}");
        }
        assert!(
            no(&e, "POST", "/api/auto-lock", json!({"hours": 0}))
                .await
                .contains("choose")
        );
        let m = no(&e, "POST", "/api/auto-lock", json!({"minutes": 240})).await;
        assert!(m.contains("password"), "{m}");
        let m = no(
            &e,
            "POST",
            "/api/auto-lock",
            json!({"minutes": 240, "password": "nope nope"}),
        )
        .await;
        assert!(m.contains("wrong password"), "{m}");
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["lock_minutes"],
            5
        );
        let r = ok(
            &e,
            "POST",
            "/api/auto-lock",
            json!({"minutes": 240, "password": PW}),
        )
        .await;
        assert_eq!(r["minutes"], 240);
        let set = String::from_utf8(h.store.borrow()["devnet/settings"].clone()).unwrap();
        assert!(set.contains("\"lock_minutes\":240"), "{set}");
        h.now.set(h.now.get() + 239 * 60_000);
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            true
        );
        h.now.set(h.now.get() + 240 * 60_000);
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            false
        );
        // The time is the extension's: another engine on the same storage keeps it.
        let e3 = devnet(h.clone());
        assert_eq!(
            ok(&e3, "GET", "/api/state", Value::Null).await["lock_minutes"],
            240
        );
        ok(&e, "POST", "/api/auto-lock", json!({"minutes": 15})).await;
        ok(&e, "POST", "/api/unlock", json!({"password": PW})).await;

        // Strength checks.
        let weak = no(
            &e,
            "POST",
            "/api/wallets/add",
            json!({"name": "W", "password": "abc", "owner_password": PW}),
        )
        .await;
        assert!(weak.contains("12 characters"), "{weak}");
        let st = ok(
            &e,
            "POST",
            "/api/password/strength",
            json!({"password": "Zebra-Lantern-Fjord-77"}),
        )
        .await;
        assert_eq!(st["ok"], true);
    });
}

#[test]
fn backups_and_desktop_files() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let id = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(id.len() == 16 && id != "main", "{id}");
        let addr = ok(&e, "GET", "/api/state", Value::Null).await["address"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"name": "Me", "address": addr}),
        )
        .await;
        let weak = no(
            &e,
            "POST",
            "/api/wallets/export",
            json!({"id": id, "password": PW, "backup_password": "short"}),
        )
        .await;
        assert!(weak.contains("12 characters"), "{weak}");
        assert!(no(&e, "POST", "/api/wallets/export", json!({"id": id, "password": "wrong password!", "backup_password": "a backup password 1"})).await.contains("password is wrong"));
        let ex = ok(
            &e,
            "POST",
            "/api/wallets/export",
            json!({"id": id, "password": PW, "backup_password": "a backup password 1"}),
        )
        .await;
        let data = ex["data"].as_str().unwrap().to_string();

        // The backup is a wallet file the desktop wallet opens with the backup password.
        let dir = std::env::temp_dir().join(format!("gk-web-offline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("backup.krypton");
        std::fs::write(&p, &data).unwrap();
        let w = krypton_wallet_core::Wallet::open(&p, "a backup password 1").unwrap();
        assert_eq!(w.address().encode(), addr);
        assert!(
            w.app_data("contacts").is_some(),
            "the whole file, contacts included"
        );
        assert!(krypton_wallet_core::Wallet::open(&p, PW).is_err());

        // Another extension imports it under a new password.
        let e2 = devnet(Offline::new());
        assert!(no(&e2, "POST", "/api/wallets/import", json!({"name": "B", "data": "{}", "backup_password": "x", "password": "fresh lantern quarry 22"})).await.contains("not a Genoryn"));
        ok(&e2, "POST", "/api/wallets/import", json!({"name": "Backup", "data": data, "backup_password": "a backup password 1", "password": "fresh lantern quarry 22"})).await;
        let s = ok(&e2, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["address"], addr.as_str());
        assert_eq!(s["active"]["name"], "Backup");
        let c = ok(&e2, "GET", "/api/contacts", Value::Null).await;
        assert_eq!(c["contacts"][0]["name"], "Me");

        // A wallet file of another network is refused.
        let m = krypton_wallet_core::keys::new_mnemonic();
        let main = dir.join("mainnet.krypton");
        drop(
            krypton_wallet_core::Wallet::create(
                &main,
                "mainnet password 33",
                &m,
                "",
                krypton_core::Network::Mainnet,
                0,
                krypton_crypto::kdf::Argon2Params::TEST,
            )
            .unwrap(),
        );
        let other = no(&e2, "POST", "/api/wallets/import", json!({"name": "M", "data": std::fs::read_to_string(&main).unwrap(), "backup_password": "mainnet password 33", "password": "fresh lantern quarry 22", "owner_password": "fresh lantern quarry 22"})).await;
        assert!(other.contains("mainnet wallet"), "{other}");

        // Removed for good: no copy is left in storage.
        let r = ok(&e2, "POST", "/api/wallets/add", json!({"name": "Spare", "password": "spare password 444", "owner_password": "fresh lantern quarry 22"})).await;
        let id = r["id"].as_str().unwrap().to_string();
        ok(
            &e2,
            "POST",
            "/api/wallets/remove",
            json!({"id": id, "password": "spare password 444", "permanent": true}),
        )
        .await;
        assert!(!e2.host.store.borrow().keys().any(|k| k.contains(&id)));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn nodes_are_https_or_this_computer() {
    block_on(|| async {
        let h = Offline::new();
        let e = Engine::new(h.clone());
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(s["network"], "mainnet");
        assert_eq!(s["settings"]["nodes"][0], "https://genoryn.io");
        for bad in [
            "http://genoryn.io",
            "ftp://genoryn.io",
            "https://user:pass@genoryn.io",
            "http://192.168.1.2:30334",
            "javascript:alert(1)",
        ] {
            let m = no(
                &e,
                "POST",
                "/api/settings",
                json!({"mode": "light", "nodes": [bad]}),
            )
            .await;
            assert!(m.contains("https"), "{bad}: {m}");
        }
        assert!(
            no(
                &e,
                "POST",
                "/api/settings",
                json!({"mode": "light", "nodes": []})
            )
            .await
            .contains("between 1 and 8")
        );
        assert!(no(&e, "POST", "/api/settings", json!({"mode": "light", "nodes": ["https://a.example"], "proxy": "socks5h://127.0.0.1:9050"})).await.contains("proxy"));
        assert!(no(&e, "POST", "/api/settings", json!({"mode": "light", "nodes": ["https://a.example"], "btc_backend": "rpc:http://u:p@127.0.0.1:8332"})).await.contains("Esplora"));
        ok(&e, "POST", "/api/settings", json!({"mode": "light", "nodes": ["https://node.example/", "http://127.0.0.1:30334"], "btc_backend": "https://mempool.space/api", "currency": "EUR"})).await;
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(
            s["settings"]["nodes"],
            json!(["https://node.example", "http://127.0.0.1:30334"])
        );
        assert_eq!(
            s["settings"]["btc_backend"],
            "esplora:https://mempool.space/api"
        );
        assert_eq!(s["settings"]["currency"], "EUR");
        // Once a wallet exists, the nodes change only with its password.
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let m = no(
            &e,
            "POST",
            "/api/settings",
            json!({"mode": "light", "nodes": ["https://other.example"]}),
        )
        .await;
        assert!(m.contains("password"), "{m}");
        ok(
            &e,
            "POST",
            "/api/settings",
            json!({"mode": "light", "nodes": ["https://other.example"], "password": PW}),
        )
        .await;
        // Nothing but the configured nodes was ever asked.
        for u in h.asked.borrow().iter() {
            assert!(
                u.starts_with("https://genoryn.io/")
                    || u.starts_with("https://node.example/")
                    || u.starts_with("http://127.0.0.1:30334/")
                    || u.starts_with("https://other.example/"),
                "{u}"
            );
        }
        // Unknown paths and the desktop's own features are refused.
        for p in [
            "/api/miner/start",
            "/api/node/start",
            "/api/talks",
            "/api/console",
        ] {
            assert!(
                no(&e, "POST", p, Value::Null)
                    .await
                    .contains("not available")
            );
        }
        let q = ok(&e, "GET", "/api/qr?d=gnr1test", Value::Null).await;
        assert!(q.as_str().unwrap().contains("<svg"));
        assert!(
            no(
                &e,
                "GET",
                &format!("/api/qr?d={}", "a".repeat(3000)),
                Value::Null
            )
            .await
            .contains("too long")
        );
    });
}

/// A Bitcoin connection set through the Exchange (`/api/swap/settings`) is in the engine's
/// settings in memory too: a later `/api/settings` (which writes them whole) keeps it, and
/// an engine started again on the same storage reads it.
#[cfg(feature = "exchange")]
#[test]
fn the_exchange_backend_survives_a_settings_save() {
    use krypton_web::exchange::{ExchangeWallet, Settings};
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let s = Settings {
            btc_backend: Some("rpc:http://u:p@127.0.0.1:18443".into()),
            btc_network: Some("regtest".into()),
            share_prices: None,
        };
        e.set_exchange_settings(&s).await.unwrap();
        let got = e.exchange_settings().await;
        assert_eq!(got.btc_backend, s.btc_backend);
        assert_eq!(got.btc_network, s.btc_network);
        ok(
            &e,
            "POST",
            "/api/settings",
            json!({"mode": "light", "nodes": ["http://127.0.0.1:34501"], "currency": "EUR", "password": PW}),
        )
        .await;
        let st = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(
            st["settings"]["btc_backend"],
            "rpc:http://u:****@127.0.0.1:18443"
        );
        assert_eq!(st["settings"]["btc_network"], "regtest");
        assert_eq!(st["settings"]["currency"], "EUR");
        assert_eq!(e.exchange_settings().await.btc_backend, s.btc_backend);
        let e2 = devnet(h.clone());
        ok(&e2, "POST", "/api/unlock", json!({"password": PW})).await;
        assert_eq!(e2.exchange_settings().await.btc_backend, s.btc_backend);
        assert_eq!(
            e2.settings().nodes,
            vec!["http://127.0.0.1:34501".to_string()]
        );
    });
}

/// A desktop wallet file set to stay unlocked for a week, or for ever, locks after the
/// extension's own time; the extension neither reads nor writes that setting.
#[test]
fn a_desktop_files_lock_time_means_nothing_here() {
    block_on(|| async {
        let dir = std::env::temp_dir().join(format!("gk-web-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("never.krypton");
        let m = krypton_wallet_core::keys::new_mnemonic();
        let mut w = krypton_wallet_core::Wallet::create(
            &p,
            "desktop password 77",
            &m,
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap();
        w.set_app_data("auto_lock_hours", json!(0)).unwrap();
        w.set_app_data("proxy", json!("socks5h://127.0.0.1:9050"))
            .unwrap();
        drop(w);
        let h = Offline::new();
        let e = devnet(h.clone());
        ok(&e, "POST", "/api/wallets/import", json!({"name": "Desk", "data": std::fs::read_to_string(&p).unwrap(), "backup_password": "desktop password 77", "password": PW})).await;
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(
            (s["unlocked"].clone(), s["lock_minutes"].clone()),
            (json!(true), json!(15))
        );
        assert_eq!(s["settings"]["proxy"], Value::Null);
        ok(&e, "POST", "/api/auto-lock", json!({"minutes": 5})).await;
        h.now.set(h.now.get() + 5 * 60_000);
        assert_eq!(
            ok(&e, "GET", "/api/state", Value::Null).await["unlocked"],
            false
        );
        // The file still says what it said: the extension never wrote it.
        let id = ok(&e, "GET", "/api/wallets", Value::Null).await["active"]
            .as_str()
            .unwrap()
            .to_string();
        let stored = h.store.borrow()[&format!("devnet/wallet/{id}")].clone();
        let (w, _) = krypton_wallet_core::Wallet::open_bytes(&stored, PW).unwrap();
        assert_eq!(w.app_data("auto_lock_hours"), Some(&json!(0)));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// A page left open polls on a timer (`_poll=1`): that is not use, so the wallet still
/// locks after its minutes; a request of the owner counts again from then.
#[test]
fn polling_is_not_use() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        ok(&e, "POST", "/api/auto-lock", json!({"minutes": 5})).await;
        for _ in 0..4 {
            h.now.set(h.now.get() + 60_000);
            let s = ok(&e, "GET", "/api/state?_poll=1", Value::Null).await;
            assert_eq!(s["unlocked"], true);
            ok(&e, "GET", "/api/history?limit=5&_poll=1", Value::Null).await;
        }
        // A request of the owner at minute 4 restarts the five minutes.
        ok(&e, "GET", "/api/history?limit=5", Value::Null).await;
        for _ in 0..4 {
            h.now.set(h.now.get() + 60_000);
            let s = ok(&e, "GET", "/api/state?_poll=1", Value::Null).await;
            assert_eq!(s["unlocked"], true);
        }
        h.now.set(h.now.get() + 60_000);
        let s = ok(&e, "GET", "/api/state?_poll=1", Value::Null).await;
        assert_eq!(
            s["unlocked"], false,
            "five minutes of polling alone lock it"
        );
        assert_eq!(s["lock_minutes"], 5);
    });
}

/// The key derivation is the desktop wallet's to the bit (argon2's `zeroize`, on in this
/// build, only wipes its memory afterwards): known answers computed without it.
#[test]
fn the_key_derivation_is_unchanged() {
    use krypton_crypto::kdf::{Argon2Params, argon2id};
    let pw = b"genoryn kat password";
    let k = argon2id(pw, &[7; 32], Argon2Params::TEST).unwrap();
    assert_eq!(
        hex::encode(*k),
        "2259fa6c43e60498cf0c1a7a69c5860b5eab0b68cc4dec007313c97bc2e8d4c2"
    );
    block_on(|| async {
        let k = argon2id(b"genoryn kat password", &[7; 32], Argon2Params::STRONG).unwrap();
        assert_eq!(
            hex::encode(*k),
            "e86ede1ee91e3c1544e28ca26b9548f63c51c4c63673209d31d34f4bde87ef41"
        );
    });
}

/// One payment at a time: a second one while the first waits for the network is refused
/// at once, unlocking the wallet again meanwhile leaves it as it is, and once the first
/// ended (however) the next may start.
#[test]
fn one_payment_at_a_time() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let id = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let addr = ok(&e, "GET", "/api/state", Value::Null).await["address"]
            .as_str()
            .unwrap()
            .to_string();
        let pay = json!({"to": addr, "amount": "1", "password": PW});
        h.slow.set(true);
        let (first, second) = futures::join!(
            e.handle("POST", "/api/send", pay.clone()),
            e.handle("POST", "/api/send", pay.clone())
        );
        let second = format!("{:#}", second.unwrap_err());
        assert!(second.contains("another payment"), "{second}");
        let first = format!("{:#}", first.unwrap_err());
        assert!(!first.contains("another payment"), "{first}");
        let (first, (unlock, second)) =
            futures::join!(e.handle("POST", "/api/send", pay.clone()), async {
                let u = e
                    .handle(
                        "POST",
                        "/api/wallets/unlock",
                        json!({"id": id, "password": PW}),
                    )
                    .await;
                (u, e.handle("POST", "/api/send", pay.clone()).await)
            });
        assert!(unlock.is_ok(), "{unlock:?}");
        let second = format!("{:#}", second.unwrap_err());
        assert!(second.contains("another payment"), "kept busy: {second}");
        assert!(!format!("{:#}", first.unwrap_err()).contains("another payment"));
        let third = no(&e, "POST", "/api/send", pay).await;
        assert!(!third.contains("another payment"), "{third}");
    });
}

/// Stores run one at a time, each with the newest file: two writes at once both land.
#[test]
fn the_newest_file_is_stored() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let id = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let me = ok(&e, "GET", "/api/state", Value::Null).await["address"]
            .as_str()
            .unwrap()
            .to_string();
        let (other, _) = krypton_wallet_core::Wallet::create_in_memory(
            "another password 123",
            &krypton_wallet_core::keys::new_mnemonic(),
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap();
        let other = other.address().encode();
        h.slow.set(true);
        let (a, b) = futures::join!(
            e.handle(
                "POST",
                "/api/contacts/save",
                json!({"name": "Ann", "address": me})
            ),
            e.handle(
                "POST",
                "/api/contacts/save",
                json!({"name": "Bob", "address": other})
            )
        );
        a.unwrap();
        b.unwrap();
        h.slow.set(false);
        let stored = h.store.borrow()[&format!("devnet/wallet/{id}")].clone();
        let (w, _) = krypton_wallet_core::Wallet::open_bytes(&stored, PW).unwrap();
        assert_eq!(w.app_data("contacts").unwrap().as_array().unwrap().len(), 2);
    });
}

/// Wrong passwords and vault words are counted in storage: a worker started again still
/// refuses for the rest of the five minutes.
#[test]
fn wrong_passwords_are_remembered() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        for _ in 0..5 {
            no(
                &e,
                "POST",
                "/api/reveal",
                json!({"password": "wrong wrong wrong"}),
            )
            .await;
        }
        let e2 = devnet(h.clone());
        let m = no(&e2, "POST", "/api/unlock", json!({"password": PW})).await;
        assert!(m.contains("too many wrong passwords"), "{m}");
        h.now.set(h.now.get() + 301_000);
        ok(&e2, "POST", "/api/unlock", json!({"password": PW})).await;
        let f: Value = serde_json::from_slice(&h.store.borrow()["devnet/fails"]).unwrap();
        assert_eq!(f["passwords"][0], 0, "{f}");
    });
}

/// A wallet file that asks for more key-derivation memory or passes than the extension
/// writes is refused before any of that work (the desktop still opens it).
#[test]
fn a_backup_asking_for_too_much_memory_is_refused() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let id = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let ex = ok(
            &e,
            "POST",
            "/api/wallets/export",
            json!({"id": id, "password": PW, "backup_password": "a backup password 1"}),
        )
        .await;
        for (field, value) in [("m_cost_kib", 1 << 20), ("t_cost", 16), ("p_cost", 64)] {
            let mut v: Value = serde_json::from_str(ex["data"].as_str().unwrap()).unwrap();
            v["kdf"][field] = json!(value);
            let e2 = devnet(Offline::new());
            let t = std::time::Instant::now();
            let m = no(&e2, "POST", "/api/wallets/import", json!({"name": "Big", "data": v.to_string(), "backup_password": "a backup password 1", "password": PW})).await;
            assert!(m.contains("more key-derivation work"), "{field}: {m}");
            assert!(
                t.elapsed() < std::time::Duration::from_millis(500),
                "refused before deriving"
            );
        }
    });
}

/// Ids are never used twice: removing a wallet for good deletes its kept copies only, not
/// those of an earlier wallet removed before it.
#[test]
fn removing_for_good_keeps_another_wallets_copy() {
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let first = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &e,
            "POST",
            "/api/wallets/remove",
            json!({"id": first, "password": PW}),
        )
        .await;
        let kept = |h: &Offline| {
            h.store
                .borrow()
                .keys()
                .filter(|k| k.starts_with("devnet/removed/"))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(kept(&h).len(), 1);
        let second = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(first, second);
        ok(
            &e,
            "POST",
            "/api/wallets/remove",
            json!({"id": second, "password": PW, "permanent": true}),
        )
        .await;
        let k = kept(&h);
        assert_eq!(k.len(), 1, "{k:?}");
        assert!(k[0].contains(&first));
    });
}

/// Two addresses of devnet, for contacts.
fn two_addresses() -> (String, String) {
    let a = || {
        krypton_wallet_core::Wallet::create_in_memory(
            "another password 123",
            &krypton_wallet_core::keys::new_mnemonic(),
            "",
            krypton_core::Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap()
        .0
        .address()
        .encode()
    };
    (a(), a())
}

/// A contact cannot be named like an address; another address for a known contact, a
/// delete and an import take the password (a new contact does not); an import leaves out
/// names that look like addresses and counts them.
#[test]
fn contacts_guard_their_addresses() {
    block_on(|| async {
        let e = devnet(Offline::new());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let (a, b) = two_addresses();
        for name in [
            "dgnrs1abcdefghijklmnopqrstuvwxyz234567",
            "GNR1 ABCD EFGH IJKL MNOP QRST UVWX",
            "dgnr1\u{430}bcdefghijklmnopqrstuvwx",
        ] {
            let m = no(
                &e,
                "POST",
                "/api/contacts/save",
                json!({"name": name, "address": a}),
            )
            .await;
            assert_eq!(m, "a contact's name cannot look like an address", "{name}");
        }
        let c = ok(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"name": "Ann", "address": a}),
        )
        .await;
        let id = c["contact"]["id"].as_str().unwrap().to_string();
        // The same address with another note: no password.
        ok(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"id": id, "name": "Ann", "address": a, "note": "x"}),
        )
        .await;
        let m = no(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"id": id, "name": "Ann", "address": b}),
        )
        .await;
        assert!(m.contains("password"), "{m}");
        let m = no(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"id": id, "name": "Ann", "address": b, "password": "nope nope"}),
        )
        .await;
        assert!(m.contains("wrong password"), "{m}");
        let c = ok(
            &e,
            "POST",
            "/api/contacts/save",
            json!({"id": id, "name": "Ann", "address": b, "password": PW}),
        )
        .await;
        assert_eq!(c["contact"]["address"], b.as_str());
        assert!(
            no(&e, "POST", "/api/contacts/delete", json!({"id": id}))
                .await
                .contains("password")
        );
        ok(
            &e,
            "POST",
            "/api/contacts/delete",
            json!({"id": id, "password": PW}),
        )
        .await;
        let file =
            json!({"format": "genoryn-contacts", "version": 1, "network": "devnet", "contacts": [
                {"name": "Bob", "address": a},
                {"name": "dgnrs1bbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "address": b},
            ]})
            .to_string();
        assert!(
            no(&e, "POST", "/api/contacts/import", json!({"data": file}))
                .await
                .contains("password")
        );
        let r = ok(
            &e,
            "POST",
            "/api/contacts/import",
            json!({"data": file, "password": PW}),
        )
        .await;
        assert_eq!(
            (r["added"].clone(), r["address_names"].clone()),
            (json!(1), json!(1)),
            "{r}"
        );
    });
}

/// A fee above what the owner agreed to is refused before anything is built; the preview
/// tells how many transactions a payment takes and what they cost together.
#[test]
fn the_fee_is_never_more_than_agreed() {
    block_on(|| async {
        let e = devnet(Offline::new());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let (a, _) = two_addresses();
        let m = no(
            &e,
            "POST",
            "/api/send",
            json!({"to": a, "amount": "1", "fee": "0.00005120", "max_fee": "5000", "password": PW}),
        )
        .await;
        assert_eq!(m, "Network fee went up, review again");
        let p = ok(&e, "GET", "/api/send-plan?amount=1&fee=5120", Value::Null).await;
        assert_eq!(p, json!({"merge": false, "merges": 0, "total_fee": 5120}));
    });
}

/// The trades file is given only with the password.
#[cfg(feature = "exchange")]
#[test]
fn the_trades_file_takes_the_password() {
    block_on(|| async {
        let e = devnet(Offline::new());
        ok(&e, "POST", "/api/create", json!({"password": PW})).await;
        let m = no(&e, "POST", "/api/trades/export", json!({})).await;
        assert!(m.contains("password"), "{m}");
        let m = no(
            &e,
            "POST",
            "/api/trades/export",
            json!({"password": "nope nope"}),
        )
        .await;
        assert!(m.contains("wrong password"), "{m}");
        let m = no(&e, "POST", "/api/trades/export", json!({"password": PW})).await;
        assert!(m.contains("no completed swaps"), "{m}");
    });
}

/// A Bitcoin Core node's password never sits in the plain settings: they keep the URL
/// masked, the password lives in the active wallet's encrypted file. Settings written by an
/// earlier version are cleaned when the engine starts.
#[cfg(feature = "exchange")]
#[test]
fn a_bitcoin_nodes_password_stays_encrypted() {
    use krypton_web::exchange::{ExchangeWallet, Settings};
    block_on(|| async {
        let h = Offline::new();
        let e = devnet(h.clone());
        let id = ok(&e, "POST", "/api/create", json!({"password": PW})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let url = "rpc:http://alice:s3cret-pass@127.0.0.1:18443";
        e.set_exchange_settings(&Settings {
            btc_backend: Some(url.into()),
            btc_network: Some("regtest".into()),
            share_prices: None,
        })
        .await
        .unwrap();
        ok(&e, "GET", "/api/state", Value::Null).await;
        let plain = String::from_utf8(h.store.borrow()["devnet/settings"].clone()).unwrap();
        assert!(!plain.contains("s3cret"), "{plain}");
        assert!(
            plain.contains("rpc:http://alice:****@127.0.0.1:18443"),
            "{plain}"
        );
        let s = ok(&e, "GET", "/api/state", Value::Null).await;
        assert_eq!(
            s["settings"]["btc_backend"],
            "rpc:http://alice:****@127.0.0.1:18443"
        );
        assert_eq!(
            e.exchange_settings().await.btc_backend.as_deref(),
            Some(url)
        );
        let file = h.store.borrow()[&format!("devnet/wallet/{id}")].clone();
        assert!(!String::from_utf8_lossy(&file).contains("s3cret"));
        // Started again: the password comes from the wallet's file once it is unlocked.
        let e2 = devnet(h.clone());
        ok(&e2, "GET", "/api/state", Value::Null).await;
        assert_ne!(
            e2.exchange_settings().await.btc_backend.as_deref(),
            Some(url)
        );
        ok(&e2, "POST", "/api/unlock", json!({"password": PW})).await;
        assert_eq!(
            e2.exchange_settings().await.btc_backend.as_deref(),
            Some(url)
        );
        // Settings of an earlier version with the password in them.
        let h3 = Offline::new();
        let mut old: Value = serde_json::from_slice(&h.store.borrow()["devnet/settings"]).unwrap();
        old["btc_backend"] = json!(url);
        h3.store
            .borrow_mut()
            .insert("devnet/settings".into(), old.to_string().into_bytes());
        let e3 = devnet(h3.clone());
        ok(&e3, "GET", "/api/state", Value::Null).await;
        let plain = String::from_utf8(h3.store.borrow()["devnet/settings"].clone()).unwrap();
        assert!(!plain.contains("s3cret"), "{plain}");
        assert_eq!(
            e3.exchange_settings().await.btc_backend.as_deref(),
            Some(url)
        );
    });
}
