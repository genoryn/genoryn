//! Several wallets side by side (the desktop wallet's `vault.rs`): each is a wallet file
//! encrypted with its own password, one is active, any may be unlocked for the time the
//! owner chose.

use crate::host::Host;
use crate::util::{address_fingerprint, s, sanitize, secret, valid_name};
use crate::{Engine, Entry, LOCK_MINUTES};
use anyhow::{Context, Result, bail, ensure};
use krypton_crypto::kdf::Argon2Params;
use krypton_wallet_core::file::{FileKey, MemFile};
use krypton_wallet_core::{Balance, Wallet, keys};
use serde_json::{Value, json};

/// The most a backup file may hold.
pub const MAX_BACKUP: usize = 64 << 20;

/// A wallet file asking for more key-derivation memory or passes than the files this
/// engine writes is refused before any of that work: the browser would run out of memory
/// (or keep a buffer of up to 1 GiB). The desktop wallet still opens such files.
fn kdf_ok(file: &[u8]) -> Result<()> {
    let v: Value = serde_json::from_slice(file)
        .map_err(|_| anyhow::anyhow!("this is not a Genoryn Krypton wallet file"))?;
    let k = &v["kdf"];
    ensure!(k.is_object(), "this is not a Genoryn Krypton wallet file");
    let s = Argon2Params::STRONG;
    let within = |f: &str, max: u32| k[f].as_u64().is_some_and(|x| x <= u64::from(max));
    ensure!(
        within("m_cost_kib", s.m_cost_kib)
            && within("t_cost", s.t_cost)
            && within("p_cost", s.p_cost),
        "this wallet file asks for more key-derivation work than the extension allows; open it in the desktop wallet and export it from there"
    );
    Ok(())
}

pub fn fingerprint(w: &Wallet) -> String {
    address_fingerprint(&w.address().encode())
}

fn wrong_as(e: anyhow::Error, msg: &str) -> anyhow::Error {
    if crate::util::wrong_password(&e) {
        anyhow::anyhow!("{msg}")
    } else {
        e
    }
}

impl<H: Host> Engine<H> {
    /// Confirms an action with the active wallet's password and returns a copy of the
    /// wallet as it is stored now.
    pub(crate) async fn confirm_password(&self, password: &str) -> Result<(Wallet, MemFile)> {
        ensure!(!password.is_empty(), "confirm with this wallet's password");
        let bytes = {
            let st = self.st.borrow();
            st.open
                .get(&st.reg.active)
                .context("wallet locked")?
                .mem
                .bytes()
        };
        self.password_check(|| Wallet::open_bytes(&bytes, password))
            .map_err(|e| wrong_as(e, "wrong password"))
    }

    /// Where the wallet reads the chain from decides what it believes was paid: once a
    /// wallet exists, changing it takes the open wallet's password.
    pub(crate) async fn confirm_source_change(&self, password: &str) -> Result<()> {
        if self.st.borrow().reg.wallets.is_empty() {
            return Ok(());
        }
        ensure!(
            self.st.borrow().open.contains_key(&self.active_id()),
            "unlock the wallet to change where it reads the network from"
        );
        self.confirm_password(password).await.map(|_| ())
    }

    pub(crate) fn wallets_list(&self) -> Value {
        let ids: Vec<Entry> = self.st.borrow().reg.wallets.clone();
        let active = self.active_id();
        let mut total = Balance::default();
        let mut counted = 0;
        let wallets: Vec<Value> = ids
            .iter()
            .map(|e| {
                let (c, open) = {
                    let st = self.st.borrow();
                    (st.cache.get(&e.id).cloned(), st.open.contains_key(&e.id))
                };
                if let Some(c) = &c {
                    total.spendable += c.balance.spendable;
                    total.pending += c.balance.pending;
                    total.immature += c.balance.immature;
                    total.total += c.balance.total;
                    counted += 1;
                }
                json!({
                    "id": e.id,
                    "name": e.name,
                    "active": e.id == active,
                    "unlocked": open,
                    "locks_in": self.locks_in(&e.id),
                    "held": open && self.held(&e.id),
                    "balance": c.as_ref().map(|c| c.balance),
                    "balance_is_last_known": c.is_some() && !open,
                    "short": c.as_ref().map(|c| c.short.clone()),
                    "synced": c.as_ref().and_then(|c| c.synced),
                    "incoming": c.as_ref().map(|c| c.incoming).unwrap_or(0),
                })
            })
            .collect();
        json!({
            "active": active,
            "wallets": wallets,
            "total": total,
            "counted": counted,
            "unknown": ids.len() - counted,
            "lock_minutes": self.lock_minutes(),
        })
    }

    /// First-run wallet creation; later wallets come from `/api/wallets/add`.
    pub(crate) async fn create(&self, b: &Value) -> Result<Value> {
        let n = self.st.borrow().reg.wallets.len();
        let name = if n == 0 {
            "Main wallet".to_string()
        } else {
            format!("Wallet {}", n + 1)
        };
        let mut req = b.clone();
        req["name"] = json!(name);
        req["owner_password"] = json!("");
        let r = self.add(&req).await;
        crate::util::wipe(req);
        r
    }

    /// An id no wallet ever had here: neither a listed one nor a removed one whose copy is
    /// kept (removing for good deletes the copies by id).
    fn new_id(&self) -> String {
        let st = self.st.borrow();
        loop {
            let id = hex::encode(rand::random::<[u8; 8]>());
            let kept = self.key(&format!("removed/{id}-"));
            if st.reg.get(&id).is_none() && !st.reg.removed.iter().any(|k| k.starts_with(&kept)) {
                return id;
            }
        }
    }

    fn duplicate(&self, w: &Wallet) -> bool {
        let fp = fingerprint(w);
        let me = w.address();
        let st = self.st.borrow();
        st.reg.wallets.iter().any(|e| e.fp == fp)
            || st.open.values().any(|o| o.wallet.address() == me)
    }

    /// Registers a new wallet (stored first, then listed) and keeps it unlocked.
    async fn register(&self, id: String, name: String, w: Wallet, mem: MemFile) -> Result<()> {
        self.host
            .set(&self.key(&format!("wallet/{id}")), &mem.bytes())
            .await?;
        {
            let mut st = self.st.borrow_mut();
            if st.reg.wallets.is_empty() {
                st.reg.active = id.clone();
            }
            st.reg.wallets.push(Entry {
                id: id.clone(),
                name,
                created: self.now(),
                fp: fingerprint(&w),
                addr: w.address().encode(),
                work: false,
            });
        }
        if let Err(e) = self.save_registry().await {
            self.st.borrow_mut().reg.wallets.retain(|e| e.id != id);
            let _ = self.host.delete(&self.key(&format!("wallet/{id}"))).await;
            return Err(e);
        }
        self.insert_open(&id, w, mem, true);
        Ok(())
    }

    /// Adds a wallet (new or restored) with its own password; once there is a wallet,
    /// confirmed with the open wallet's password.
    pub(crate) async fn add(&self, b: &Value) -> Result<Value> {
        if !self.st.borrow().reg.wallets.is_empty() {
            ensure!(
                self.st.borrow().open.contains_key(&self.active_id()),
                "unlock your wallet first: adding a wallet is confirmed with its password"
            );
            self.confirm_password(&secret(b, "owner_password")).await?;
        }
        let name = valid_name(&s(b, "name"))?;
        let password = secret(b, "password");
        let st = krypton_wallet_core::password::strength(&password);
        ensure!(st.ok, "{}", st.hint);
        let mnemonic = secret(b, "mnemonic");
        let restoring = !mnemonic.trim().is_empty();
        let legacy = restoring && keys::is_legacy(&mnemonic);
        let m = if restoring {
            keys::validate_mnemonic(&mnemonic)?;
            keys::normalize(&mnemonic)?
        } else {
            keys::new_mnemonic()
        };
        let birthday = if restoring {
            b.get("birthday").and_then(Value::as_u64).unwrap_or(0)
        } else {
            self.tip_height().await.unwrap_or(0)
        };
        let id = self.new_id();
        let (w, mem) = Wallet::create_in_memory(
            &password,
            &m,
            "",
            self.network,
            birthday,
            Argon2Params::STRONG,
        )?;
        if self.duplicate(&w) {
            bail!("this recovery phrase is already open as another wallet");
        }
        self.register(id.clone(), name, w, mem).await?;
        Ok(if restoring {
            json!({"id": id, "legacy": legacy})
        } else {
            json!({"id": id, "mnemonic": m.as_str()})
        })
    }

    async fn open_stored(&self, id: &str, password: &str) -> Result<(Wallet, MemFile)> {
        let bytes = self.file_of(id).await?;
        kdf_ok(&bytes)?;
        self.password_check(|| Wallet::open_bytes(&bytes, password))
    }

    /// Takes a wallet just opened with its password in. One that is open already stays as
    /// it is (a payment of it may be under way): the password only proved its owner is
    /// here, which the request counts as use.
    fn after_unlock(&self, id: &str, w: Wallet, mem: MemFile) {
        if self.st.borrow().open.contains_key(id) {
            return;
        }
        let fp = fingerprint(&w);
        let addr = w.address().encode();
        {
            let mut st = self.st.borrow_mut();
            if let Some(e) = st.reg.wallets.iter_mut().find(|e| e.id == id) {
                e.fp = fp;
                e.addr = addr;
            }
        }
        self.insert_open(id, w, mem, true);
    }

    pub(crate) async fn unlock(&self, b: &Value) -> Result<Value> {
        let id = self.active_id();
        ensure!(!id.is_empty(), "no wallet yet");
        let pw = secret(b, "password");
        let (w, mem) = self.open_stored(&id, &pw).await?;
        let weak = !krypton_wallet_core::password::strength(&pw).ok;
        self.after_unlock(&id, w, mem);
        let _ = self.save_registry().await;
        Ok(json!({"ok": true, "weak_password": weak}))
    }

    pub(crate) async fn unlock_one(&self, b: &Value) -> Result<Value> {
        let id = s(b, "id");
        ensure!(self.st.borrow().reg.get(&id).is_some(), "no such wallet");
        let pw = secret(b, "password");
        let (w, mem) = self.open_stored(&id, &pw).await?;
        let weak = !krypton_wallet_core::password::strength(&pw).ok;
        self.after_unlock(&id, w, mem);
        let _ = self.save_registry().await;
        Ok(json!({"ok": true, "weak_password": weak}))
    }

    pub(crate) async fn use_wallet(&self, b: &Value) -> Result<Value> {
        let id = s(b, "id");
        {
            let mut st = self.st.borrow_mut();
            ensure!(st.reg.get(&id).is_some(), "no such wallet");
            if st.reg.active == id {
                return Ok(json!({"ok": true}));
            }
            st.reg.active = id;
        }
        self.vault.borrow_mut().forget_words();
        self.save_registry().await?;
        Ok(json!({"ok": true}))
    }

    pub(crate) async fn rename(&self, b: &Value) -> Result<Value> {
        let name = valid_name(&s(b, "name"))?;
        {
            let mut st = self.st.borrow_mut();
            let e = st
                .reg
                .wallets
                .iter_mut()
                .find(|e| e.id == s(b, "id"))
                .context("no such wallet")?;
            e.name = name;
        }
        self.save_registry().await?;
        Ok(json!({"ok": true}))
    }

    /// Removes a wallet. Its password must open its file, and a wallet with swap work is
    /// refused. By default its file is kept aside (the 24 words or that file bring it
    /// back); `permanent` deletes it together with every earlier removed copy.
    pub(crate) async fn remove(&self, b: &Value) -> Result<Value> {
        let id = s(b, "id");
        let entry = self
            .st
            .borrow()
            .reg
            .get(&id)
            .cloned()
            .context("no such wallet")?;
        ensure!(
            !self.st.borrow().open.get(&id).is_some_and(|s| s.busy),
            "the wallet is busy sending a payment; try again in a few seconds"
        );
        let pw = secret(b, "password");
        let bytes = self.file_of(&id).await?;
        let w = self
            .password_check(|| Wallet::open_bytes(&bytes, &pw))
            .map_err(|e| wrong_as(e, "the password is wrong"))?
            .0;
        let open_work = self
            .st
            .borrow()
            .open
            .get(&id)
            .is_some_and(|s| crate::xc::work(&s.wallet));
        ensure!(
            !(entry.work || open_work || crate::xc::work(&w)),
            "this wallet has a swap in progress or an offer on the board: finish or cancel them first, and wait for any refund. Only this wallet can take its coins back from them"
        );
        let permanent = b.get("permanent").and_then(Value::as_bool).unwrap_or(false);
        self.lock_wallet(&id);
        self.st.borrow_mut().cache.remove(&id);
        let key = self.key(&format!("wallet/{id}"));
        let prefix = self.key(&format!("removed/{id}-"));
        if permanent {
            let old: Vec<String> = self
                .st
                .borrow()
                .reg
                .removed
                .iter()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            for k in &old {
                self.host.delete(k).await?;
            }
            self.st
                .borrow_mut()
                .reg
                .removed
                .retain(|k| !k.starts_with(&prefix));
        } else {
            let dst = format!("{prefix}{}-{}", self.now(), sanitize(&entry.name));
            self.host.set(&dst, &bytes).await?;
            self.st.borrow_mut().reg.removed.push(dst);
        }
        {
            let mut st = self.st.borrow_mut();
            st.reg.wallets.retain(|e| e.id != id);
            if st.reg.active == id {
                st.reg.active = st
                    .reg
                    .wallets
                    .first()
                    .map(|e| e.id.clone())
                    .unwrap_or_default();
            }
        }
        self.save_registry().await?;
        self.host.delete(&key).await?;
        Ok(json!({"ok": true}))
    }

    /// Changes a wallet's password: the old one must open its file as stored; the file
    /// is encrypted again under the new one with a fresh salt.
    pub(crate) async fn change_password(&self, b: &Value) -> Result<Value> {
        // Not while a payment, a vault step or the Exchange may still write the file.
        let _writes = self.writes.lock().await;
        let (id, old, new) = (s(b, "id"), secret(b, "old"), secret(b, "new"));
        let st = krypton_wallet_core::password::strength(&new);
        ensure!(st.ok, "{}", st.hint);
        ensure!(*new != *old, "the new password is the same as the old one");
        let bytes = self.file_of(&id).await?;
        let (mut copy, mem) = self
            .password_check(|| Wallet::open_bytes(&bytes, &old))
            .map_err(|e| wrong_as(e, "the current password is wrong"))?;
        let changed_open = {
            let mut st = self.st.borrow_mut();
            match st.open.get_mut(&id) {
                Some(s) => {
                    ensure!(
                        !s.busy,
                        "the wallet is busy sending a payment; try again in a few seconds"
                    );
                    s.wallet.change_password(&new, Argon2Params::STRONG)?;
                    true
                }
                None => false,
            }
        };
        if !changed_open {
            copy.change_password(&new, Argon2Params::STRONG)?;
            self.host
                .set(&self.key(&format!("wallet/{id}")), &mem.bytes())
                .await?;
        }
        Ok(json!({"ok": true}))
    }

    /// The 24 words of one wallet, open or locked, for its own password.
    pub(crate) async fn reveal_one(&self, b: &Value) -> Result<Value> {
        let id = s(b, "id");
        let pw = secret(b, "password");
        let bytes = self.file_of(&id).await?;
        let (w, _) = self
            .password_check(|| Wallet::open_bytes(&bytes, &pw))
            .map_err(|e| wrong_as(e, "the password is wrong"))?;
        Ok(json!({"mnemonic": w.mnemonic().as_str()}))
    }

    pub(crate) async fn reveal(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        ensure!(
            self.st.borrow().open.contains_key(&self.active_id()),
            "wallet locked"
        );
        let id = self.active_id();
        let pw = secret(b, "password");
        let bytes = self.file_of(&id).await?;
        let (w, _) = self.password_check(|| Wallet::open_bytes(&bytes, &pw))?;
        Ok(json!({"mnemonic": w.mnemonic().as_str()}))
    }

    /// A backup of one wallet: its file encrypted again, in the same format, under a
    /// password the owner chooses. It opens like any wallet file (the desktop wallet's
    /// backups included).
    pub(crate) async fn export(&self, b: &Value) -> Result<Value> {
        let id = s(b, "id");
        let backup_password = secret(b, "backup_password");
        let st = krypton_wallet_core::password::strength(&backup_password);
        ensure!(st.ok, "{}", st.hint);
        let entry = self
            .st
            .borrow()
            .reg
            .get(&id)
            .cloned()
            .context("no such wallet")?;
        let bytes = self.file_of(&id).await?;
        let pw = secret(b, "password");
        let (_, plain) = self
            .password_check(|| FileKey::open_bytes(&bytes, &pw))
            .map_err(|e| wrong_as(e, "the password is wrong"))?;
        let data = FileKey::new(&backup_password, Argon2Params::STRONG)?.seal(&plain)?;
        drop(plain);
        FileKey::open_bytes(&data, &backup_password)
            .map_err(|e| e.context("the backup could not be read back"))?;
        let name = format!(
            "genoryn-{}-{}-{}-{}-{}.krypton",
            self.network.as_str(),
            sanitize(&entry.name),
            sanitize(&entry.id),
            self.now(),
            hex::encode(rand::random::<[u8; 4]>())
        );
        Ok(json!({"name": name, "file": name, "data": String::from_utf8(data)?}))
    }

    /// Adds a wallet from a backup file (the desktop wallet's included). Like `add`, once
    /// there is a wallet this is confirmed with the open wallet's password. The file is
    /// encrypted again under the wallet's new password.
    pub(crate) async fn import(&self, b: &Value) -> Result<Value> {
        if !self.st.borrow().reg.wallets.is_empty() {
            ensure!(
                self.st.borrow().open.contains_key(&self.active_id()),
                "unlock your wallet first: adding a wallet is confirmed with its password"
            );
            self.confirm_password(&secret(b, "owner_password")).await?;
        }
        let name = valid_name(&s(b, "name"))?;
        let password = secret(b, "password");
        let st = krypton_wallet_core::password::strength(&password);
        ensure!(st.ok, "{}", st.hint);
        let data = s(b, "data");
        ensure!(
            !data.is_empty() && data.len() <= MAX_BACKUP,
            "this is not a Genoryn Krypton wallet file"
        );
        kdf_ok(data.as_bytes())?;
        let backup_password = secret(b, "backup_password");
        let (mut w, mem) = self
            .password_check(|| Wallet::open_bytes(data.as_bytes(), &backup_password))
            .map_err(|e| {
                if crate::util::wrong_password(&e) {
                    anyhow::anyhow!("the password of the backup is wrong")
                } else {
                    anyhow::anyhow!("this is not a Genoryn Krypton wallet file, or it is damaged")
                }
            })?;
        ensure!(
            w.network() == self.network,
            "this backup is of a {} wallet, not {}",
            w.network().as_str(),
            self.network.as_str()
        );
        ensure!(
            !self.duplicate(&w),
            "this wallet is already on this computer"
        );
        w.change_password(&password, Argon2Params::STRONG)?;
        let id = self.new_id();
        self.register(id.clone(), name, w, mem).await?;
        Ok(json!({"id": id}))
    }

    /// How many minutes without use unlocked wallets stay open (one of [`LOCK_MINUTES`]).
    /// A longer time than now is confirmed with the open wallet's password; a shorter one
    /// is not. Kept in the extension's settings only, never in a wallet file.
    pub(crate) async fn auto_lock(&self, b: &Value) -> Result<Value> {
        let minutes = b.get("minutes").and_then(Value::as_u64).unwrap_or(0);
        ensure!(
            LOCK_MINUTES.contains(&minutes),
            "choose 5 minutes, 15 minutes, 1 hour or 4 hours"
        );
        if minutes > self.lock_minutes() {
            self.confirm_password(&secret(b, "password")).await?;
        }
        let was = {
            let mut st = self.st.borrow_mut();
            st.lock_minutes = minutes;
            st.settings.lock_minutes.replace(minutes)
        };
        if let Err(e) = self.save_settings().await {
            let mut st = self.st.borrow_mut();
            st.settings.lock_minutes = was;
            st.lock_minutes = crate::lock_minutes(was);
            return Err(e);
        }
        Ok(json!({"ok": true, "minutes": minutes}))
    }
}
