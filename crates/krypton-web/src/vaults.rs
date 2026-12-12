//! Vaults (the desktop wallet's `locks.rs`, `krypton_wallet_core::vaults`): the
//! `/api/vaults` requests, and a round that sends the refunds that are due, finishes
//! renewals and withdrawals, and hands transfers and inheritances to the watching nodes
//! when their date comes near.

use crate::Engine;
use crate::host::Host;
use crate::node::Node;
use crate::util::{s, secret};
use anyhow::{Context, Result, anyhow, ensure};
use krypton_core::Hash32;
use krypton_core::address::Address;
use krypton_core::emission::{format_amount, parse_amount};
use krypton_crypto::kdf::Argon2Params;
use krypton_wallet_core::Wallet;
use krypton_wallet_core::vaults::{
    self, Funding, Vault, VaultCode, VaultKind, VaultRole, VaultSpec, WordKey,
};
use serde_json::{Value, json};
use std::collections::HashMap;

const HANDOVER_BLOCKS: u64 = 18_000;
const HANDOVER_RETRY_MS: u64 = 600_000;
const RECIPIENT_DELAY: u64 = 2;
const WORD_KEPT_MS: u64 = 30 * 60_000;
const BLOCK_SECS: u64 = 60;
const PROOFS_A_ROUND: usize = 2;
const HARMLESS_IN_A_ROW: u32 = 5;

/// A vault word kept in memory for a step that follows a block later. Never stored,
/// wiped when dropped, dropped when its wallet is locked or another one made active.
struct Held {
    wallet: Hash32,
    owner: Hash32,
    key: WordKey,
    until: u64,
    sweep_to: Option<String>,
    renew: Option<String>,
}

struct Try {
    fails: u32,
    harmless: u32,
    next: u64,
    error: String,
}

/// What the vault part of the engine keeps in memory.
#[derive(Default)]
pub struct Mem {
    held: Vec<Held>,
    wrong: (u32, u64),
    wrong_dirty: bool,
    tries: HashMap<String, Try>,
    turn: usize,
    handed: HashMap<String, u64>,
}

impl Mem {
    pub fn forget_words(&mut self) {
        self.held.clear();
    }

    /// Wrong vault words in a row and when the last was given (kept in storage).
    pub fn wrong(&self) -> (u32, u64) {
        self.wrong
    }

    pub fn set_wrong(&mut self, w: (u32, u64)) {
        self.wrong = w;
    }

    /// Whether the count changed since it was last stored.
    pub fn take_wrong_dirty(&mut self) -> bool {
        std::mem::take(&mut self.wrong_dirty)
    }
}

fn backoff_ms(fails: u32) -> u64 {
    let secs = 60u64 << fails.clamp(1, 10).saturating_sub(1);
    secs.min(6 * 3600) * 1000
}

/// A failure that says nothing about the step: the chain moved on, or the node did not
/// send what was asked (told by the error's type, never by a node's words).
fn harmless(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<vaults::Retry>()) || crate::is_missing(e)
}

fn short_of(full: &str) -> Option<String> {
    Address::decode(full).ok().map(|a| a.short())
}

impl<H: Host> Engine<H> {
    fn may_try(&self, key: &str) -> bool {
        let now = self.now_ms();
        self.vault
            .borrow()
            .tries
            .get(key)
            .is_none_or(|t| now >= t.next)
    }

    fn failed(&self, key: &str, e: &anyhow::Error) {
        let now = self.now_ms();
        let mut m = self.vault.borrow_mut();
        let t = m.tries.entry(key.to_string()).or_insert(Try {
            fails: 0,
            harmless: 0,
            next: now,
            error: String::new(),
        });
        if harmless(e) {
            t.harmless += 1;
        }
        if !harmless(e) || t.harmless >= HARMLESS_IN_A_ROW {
            t.fails += 1;
            t.next = now + backoff_ms(t.fails);
        }
        t.error = format!("{e:#}");
    }

    fn succeeded(&self, key: &str) {
        self.vault.borrow_mut().tries.remove(key);
    }

    fn step_error(&self, key: &str) -> Option<String> {
        self.vault.borrow().tries.get(key).map(|t| t.error.clone())
    }

    /// The owners of the words kept for `w` that are still in time (the others dropped).
    fn words_of(&self, w: &Wallet) -> Vec<Hash32> {
        let me = w.address().owner_bytes();
        let now = self.now_ms();
        let mut m = self.vault.borrow_mut();
        m.held.retain(|x| x.wallet != me || x.until > now);
        m.held
            .iter()
            .filter(|x| x.wallet == me)
            .map(|x| x.owner)
            .collect()
    }

    fn hold_word(&self, w: &Wallet, key: WordKey, sweep_to: Option<String>, renew: Option<String>) {
        let until = self.now_ms() + WORD_KEPT_MS;
        self.vault.borrow_mut().held.push(Held {
            wallet: w.address().owner_bytes(),
            owner: key.owner(),
            key,
            until,
            sweep_to,
            renew,
        });
    }

    /// The keys of a vault word, whose vault wallet `opens` must accept; wrong words count
    /// towards a pause, as wrong passwords do.
    fn word_key(&self, w: &Wallet, word: &str, opens: impl Fn(&Hash32) -> bool) -> Result<WordKey> {
        let now = self.now_ms();
        {
            let m = self.vault.borrow();
            ensure!(
                !(m.wrong.0 >= 5 && now.saturating_sub(m.wrong.1) < 300_000),
                "too many wrong vault words; try again in a few minutes"
            );
        }
        let k = w.vault_word(word, Argon2Params::STRONG)?;
        let mut m = self.vault.borrow_mut();
        if !opens(&k.owner()) {
            m.wrong.0 = if now.saturating_sub(m.wrong.1) > 300_000 {
                1
            } else {
                m.wrong.0 + 1
            };
            m.wrong.1 = now;
            m.wrong_dirty = true;
            anyhow::bail!("wrong vault word");
        }
        if m.wrong != (0, 0) {
            m.wrong = (0, 0);
            m.wrong_dirty = true;
        }
        Ok(k)
    }

    fn inactive(&self, w: Option<&Wallet>) -> Option<String> {
        let at = self.network.params().lock_height;
        let tip = w.and_then(|w| w.synced_height()).unwrap_or(0);
        (tip.saturating_add(1) < at).then(|| {
            if at == u64::MAX {
                format!(
                    "Vaults use the lock notes of atomic swaps, which are not active on {} yet.",
                    self.network.as_str()
                )
            } else {
                format!("Vaults are possible from block {at}.")
            }
        })
    }

    fn vault_view(&self, v: &Vault, tip: u64, held: &[Hash32]) -> Value {
        let r = v.terms.refund_height;
        let left = r.saturating_sub(tip + 1);
        let due = tip + 1 >= r;
        let open = v.is_open();
        let owner = v.role == VaultRole::Owner;
        json!({
            "id": v.id(),
            "role": v.role,
            "kind": v.kind,
            "word": v.word,
            "early": v.early,
            "label": v.label,
            "value": v.value,
            "value_text": format_amount(v.value),
            "receive_text": format_amount(v.value - v.fee),
            "fee_text": format_amount(v.fee),
            "refund_height": r,
            "blocks_left": left,
            "secs_left": left * BLOCK_SECS,
            "due": due,
            "height": v.height,
            "confirmed": v.position.is_some(),
            "open": open,
            "spent_height": v.spent_height,
            "path": v.path,
            "pending": v.pending_spend.is_some(),
            "renew": v.renew,
            "next": v.next,
            "recipient": v.recipient.as_deref().and_then(short_of),
            "needs_address": owner && v.kind != VaultKind::Time && v.recipient.is_none() && open,
            "watched": v.watched,
            "keep_private": v.keep_private,
            "imported": v.imported,
            "dormant": v.dormant,
            "word_held": v.word && held.contains(&v.claim_to),
            "can_cancel": owner && open && !due && v.pending_spend.is_none() && v.position.is_some()
                && (v.kind != VaultKind::Time || v.early),
            "can_renew": owner && open && !due && v.pending_spend.is_none() && v.position.is_some()
                && v.kind == VaultKind::Inheritance && v.recipient.is_some(),
            "can_refund": open && due && v.pending_spend.is_none() && v.position.is_some()
                && (v.kind == VaultKind::Time || !owner || v.recipient.is_some()),
            "can_code": owner && open && v.kind != VaultKind::Time && v.position.is_some()
                && v.recipient.is_some(),
            "can_forget": !owner,
            "error": self.step_error(&v.id()),
            "renew_error": v.renew.then(|| self.step_error(&format!("renew:{}", v.id()))).flatten(),
        })
    }

    fn vaults_list(&self) -> Result<Value> {
        self.check_open()?;
        let id = self.active_id();
        let st = self.st.borrow();
        let w = &st.open.get(&id).context("wallet locked")?.wallet;
        let tip = w.synced_height().unwrap_or(0);
        let held = self.words_of(w);
        let s = w.vaults();
        let mut list: Vec<&Vault> = s.list.iter().collect();
        list.sort_by_key(|v| (!v.is_open(), v.terms.refund_height));
        let locked: u64 = s
            .list
            .iter()
            .filter(|v| v.role == VaultRole::Owner && v.is_open())
            .map(|v| v.value)
            .sum();
        let mut wallets: Vec<Value> = Vec::new();
        let mut owners: Vec<Hash32> = s.coins.iter().map(|c| c.owner).collect();
        owners.sort();
        owners.dedup();
        for o in owners {
            let mine: Vec<_> = s
                .coins
                .iter()
                .filter(|c| c.owner == o && c.spent_height.is_none())
                .collect();
            let total: u64 = mine.iter().map(|c| c.value).sum();
            if total == 0 {
                continue;
            }
            wallets.push(json!({
                "id": hex::encode(&o[..8]),
                "total": total,
                "total_text": format_amount(total),
                "notes": mine.len(),
                "ready": mine.iter().all(|c| c.position.is_some() && c.pending_spend.is_none()),
                "pending": mine.iter().any(|c| c.pending_spend.is_some()),
                "word_held": held.contains(&o),
            }));
        }
        Ok(json!({
            "active": self.inactive(Some(w)).is_none(),
            "reason": self.inactive(Some(w)),
            "tip": tip,
            "network": self.network.as_str(),
            "block_secs": BLOCK_SECS,
            "min_blocks": vaults::min_blocks(self.network),
            "max_blocks": vaults::MAX_BLOCKS,
            "spend_fee_text": format_amount(vaults::SPEND_FEE),
            "min_value_text": format_amount(vaults::MIN_VALUE),
            "locked": locked,
            "locked_text": format_amount(locked),
            "vaults": list.iter().map(|v| self.vault_view(v, tip, &held)).collect::<Vec<_>>(),
            "removed": s.removed.iter().rev().map(|v| json!({
                "id": v.id(),
                "role": v.role,
                "kind": v.kind,
                "label": v.label,
                "value_text": format_amount(v.value),
                "refund_height": v.terms.refund_height,
            })).collect::<Vec<_>>(),
            "vault_wallets": wallets,
        }))
    }

    /// The active wallet, caught up with the chain (a spend proves against the newest
    /// note tree), refused before vaults are active.
    async fn vault_ready(&self) -> Result<String> {
        let id = self.active_id();
        ensure!(self.st.borrow().open.contains_key(&id), "wallet locked");
        let _ = self.sync_full(&id).await;
        let why = self.with_wallet(&id, |w| Ok(self.inactive(Some(w))))?;
        if let Some(why) = why {
            anyhow::bail!(why);
        }
        Ok(id)
    }

    /// A recipient as typed, of this network.
    async fn vault_recipient(&self, text: &str) -> Result<Address> {
        let a = self.recipient(text).await?;
        ensure!(
            a.network == self.network,
            "this address is for {}",
            a.network.as_str()
        );
        Ok(a)
    }

    /// Where every node says `nf` was spent; marked as the verified chain shows it.
    async fn mark_if_spent(&self, id: &str, nf: &Hash32) {
        let mut heights = Vec::new();
        for u in self.nodes() {
            if let Ok(n) = Node::new(&self.host, &u)
                && let Ok(Some(h)) = n.nullifier_spent(nf).await
            {
                heights.push(h);
            }
        }
        heights.sort_unstable();
        heights.dedup();
        for h in heights {
            let (r, _) = self
                .run_with(id, |w, src| w.vault_mark_spent(src, nf, h))
                .await;
            if matches!(r, Ok(true)) {
                return;
            }
        }
    }

    async fn vault_create(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let kind: VaultKind =
            serde_json::from_value(b["kind"].clone()).context("choose the kind of vault")?;
        let value = parse_amount(&s(b, "amount")).context("invalid amount")?;
        let blocks = b["blocks"].as_u64().context("choose the date")?;
        let to = match kind {
            VaultKind::Time => None,
            _ => Some(self.vault_recipient(&s(b, "recipient")).await?),
        };
        let fee = self.fee_options().await.1;
        let id = self.vault_ready().await?;
        let word = secret(b, "word");
        let key = if word.trim().is_empty() {
            None
        } else {
            Some(self.with_wallet(&id, |w| {
                vaults::word_allowed(&word, &w.mnemonic())?;
                w.vault_word(&word, Argon2Params::STRONG)
            })?)
        };
        let tip = self.with_wallet(&id, |w| w.synced_height().context("sync the wallet first"))?;
        let spec = VaultSpec {
            kind,
            early: b["early"].as_bool().unwrap_or(false),
            value,
            refund_height: tip.saturating_add(blocks),
            fee,
            spend_fee: vaults::SPEND_FEE,
            recipient: to,
            label: s(b, "label").trim().to_string(),
            period: (kind == VaultKind::Inheritance).then_some(blocks),
            keep_private: b["keep_private"].as_bool().unwrap_or(false),
        };
        let (txid, vid) = self
            .spend(&id, |w, src| {
                w.create_vault(src, &spec, key.as_ref(), None, Funding::Notes)
            })
            .await?;
        let v = self.with_wallet(&id, |w| {
            Ok(self.vault_view(w.vault(&vid).context("vault")?, tip, &[]))
        })?;
        Ok(json!({"txid": hex::encode(txid), "vault": v}))
    }

    async fn vault_cancel(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let pw = secret(b, "password");
        self.confirm_password(&pw).await?;
        let to_text = s(b, "to");
        let to = if to_text.trim().is_empty() {
            None
        } else {
            Some(self.vault_recipient(&to_text).await?)
        };
        let id = self.vault_ready().await?;
        let vid = s(b, "id");
        let word = secret(b, "word");
        let key = self.with_wallet(&id, |w| {
            let v = w
                .vault(&vid)
                .cloned()
                .context("no such vault in this wallet")?;
            if v.word && (v.kind != VaultKind::Time || v.early) {
                Ok(Some(self.word_key(w, &word, |o| *o == v.claim_to)?))
            } else {
                Ok(None)
            }
        })?;
        let txid = self
            .spend(&id, |w, src| w.vault_cancel(src, &vid, key.as_ref()))
            .await?;
        if let Some(k) = key {
            self.with_wallet(&id, |w| {
                let to = to.clone().unwrap_or_else(|| w.address());
                self.hold_word(w, k, Some(to.encode()), None);
                Ok(())
            })?;
        }
        Ok(json!({"txid": hex::encode(txid)}))
    }

    async fn vault_renew(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let pw = secret(b, "password");
        self.confirm_password(&pw).await?;
        let fee = self.fee_options().await.1;
        let id = self.vault_ready().await?;
        let vid = s(b, "id");
        let word = secret(b, "word");
        let key = self.with_wallet(&id, |w| {
            let v = w
                .vault(&vid)
                .cloned()
                .context("no such vault in this wallet")?;
            if v.word {
                Ok(Some(self.word_key(w, &word, |o| *o == v.claim_to)?))
            } else {
                Ok(None)
            }
        })?;
        let txid = self
            .spend(&id, |w, src| w.vault_renew(src, &vid, key.as_ref(), fee))
            .await?;
        if let Some(k) = key {
            self.with_wallet(&id, |w| {
                self.hold_word(w, k, None, Some(vid.clone()));
                Ok(())
            })?;
        }
        Ok(json!({"txid": hex::encode(txid)}))
    }

    async fn vault_finish(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let vid = s(b, "id");
        let word = secret(b, "word");
        self.with_active(|w| {
            let v = w
                .vault(&vid)
                .cloned()
                .context("no such vault in this wallet")?;
            ensure!(v.renew && v.word, "this vault does not wait for its word");
            let k = self.word_key(w, &word, |o| *o == v.claim_to)?;
            self.hold_word(w, k, None, Some(vid.clone()));
            Ok(json!({"ok": true}))
        })
    }

    async fn vault_renew_stop(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let vid = s(b, "id");
        self.with_active(|w| w.vault_renew_stop(&vid))?;
        self.vault
            .borrow_mut()
            .held
            .retain(|h| h.renew.as_deref() != Some(vid.as_str()));
        Ok(json!({"ok": true}))
    }

    /// A refund that is due: it pays only what the vault's terms fix, so it needs no
    /// password.
    async fn vault_refund(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let id = self.vault_ready().await?;
        let vid = s(b, "id");
        let txid = self.refund_now(&id, &vid).await?;
        Ok(json!({"txid": hex::encode(txid)}))
    }

    /// Builds, proves (once) and sends a vault's refund.
    async fn refund_now(&self, id: &str, vid: &str) -> Result<Hash32> {
        let (job, _) = self
            .run_with(id, |w, src| w.vault_refund_job(src, vid))
            .await;
        let job = job?;
        let tx = job.prove()?;
        let (r, outbox) = self
            .run_with(id, |w, src| w.vault_spend_finish(src, &job, &tx))
            .await;
        self.send_out(id, &outbox).await?;
        r
    }

    async fn vault_sweep(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let pw = secret(b, "password");
        self.confirm_password(&pw).await?;
        let to_text = s(b, "to");
        let to = if to_text.trim().is_empty() {
            None
        } else {
            Some(self.vault_recipient(&to_text).await?)
        };
        let fee = self.fee_options().await.1;
        let id = self.vault_ready().await?;
        let word = secret(b, "word");
        let (key, check) = self.with_wallet(&id, |w| {
            let known = |o: &Hash32| {
                let s = w.vaults();
                s.list.iter().any(|v| v.word && v.claim_to == *o)
                    || s.coins.iter().any(|c| c.owner == *o)
            };
            let k = self.word_key(w, &word, known)?;
            w.vault_learn_word(&k);
            let check: Vec<Hash32> = w
                .vault_coins_to_check(&k.owner())
                .into_iter()
                .map(|(_, nf)| nf)
                .collect();
            Ok((k, check))
        })?;
        for nf in check {
            self.mark_if_spent(&id, &nf).await;
        }
        let to = match to {
            Some(t) => t,
            None => self.with_wallet(&id, |w| Ok(w.address()))?,
        };
        let txs = self
            .spend(&id, |w, src| w.vault_sweep(src, &key, &to, fee))
            .await?;
        Ok(json!({"txids": txs.iter().map(hex::encode).collect::<Vec<_>>()}))
    }

    async fn vault_set_recipient(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let to = self.vault_recipient(&s(b, "address")).await?;
        let id = self.vault_ready().await?;
        let vid = s(b, "id");
        self.with_wallet(&id, |w| w.vault_set_recipient(&vid, &to))?;
        Ok(json!({"ok": true}))
    }

    /// The code with which anyone can send a transfer's or inheritance's refund at its
    /// date. It names the recipient and the amount: shown only with the password.
    async fn vault_code(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let vid = s(b, "id");
        self.with_active(|w| Ok(json!({"code": w.vault_code(&vid)?.encode()})))
    }

    async fn vault_import(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let c = VaultCode::decode(&s(b, "code"))?;
        let id = self.vault_ready().await?;
        let nf = c.terms.nullifier(c.pos);
        let mut heights = Vec::new();
        for u in self.nodes() {
            if let Ok(n) = Node::new(&self.host, &u)
                && let Ok(Some(h)) = n.nullifier_spent(&nf).await
            {
                heights.push(h);
            }
        }
        heights.sort_unstable();
        heights.dedup();
        let mut found = None;
        let mut last = None;
        for h in heights {
            match self
                .run_with(&id, |w, src| w.vault_import(src, &c, Some(h)))
                .await
                .0
            {
                Ok(x) => {
                    found = Some(x);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let vid = match (found, last) {
            (Some(x), _) => x,
            (None, Some(e))
                if ["cancelled by its owner", "sent to its recipient already"]
                    .iter()
                    .any(|m| format!("{e}").contains(m)) =>
            {
                return Err(e);
            }
            _ => {
                self.run_with(&id, |w, src| w.vault_import(src, &c, None))
                    .await
                    .0?
            }
        };
        for j in 0..2 {
            let cm = c.terms.refund_outputs[j].0;
            let nf = self.with_wallet(&id, |w| {
                Ok(w.notes()
                    .iter()
                    .find(|n| n.cm == cm)
                    .and_then(|n| n.position)
                    .map(|p| w.note_nullifier(p)))
            })?;
            if let Some(nf) = nf {
                self.mark_if_spent(&id, &nf).await;
            }
        }
        self.with_wallet(&id, |w| {
            let v = w.vault(&vid).context("vault")?;
            Ok(json!({"id": vid, "role": v.role, "value_text": format_amount(v.value - v.fee), "refund_height": v.terms.refund_height}))
        })
    }

    async fn vault_forget(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let vid = s(b, "id");
        self.with_active(|w| w.vault_forget(&vid))?;
        self.succeeded(&vid);
        Ok(json!({"ok": true}))
    }

    async fn vault_restore(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let id = self.vault_ready().await?;
        let vid = s(b, "id");
        let nf = self.with_wallet(&id, |w| {
            w.vault_restore(&vid)?;
            Ok(w.vault(&vid).and_then(|v| v.lock_nf()))
        })?;
        if let Some(nf) = nf {
            self.mark_if_spent(&id, &nf).await;
        }
        Ok(json!({"ok": true}))
    }

    /// One round with the active wallet, if it is open and synced: refunds that are due,
    /// renewals and withdrawals that wait for a block, and the hand-over to the nodes.
    async fn vault_round(&self) -> Result<()> {
        let id = self.active_id();
        let ready = {
            let st = self.st.borrow();
            match st.open.get(&id) {
                Some(s) if !s.busy => {
                    s.wallet.synced_height().is_some()
                        && self.inactive(Some(&s.wallet)).is_none()
                        && !s.wallet.vaults().list.is_empty()
                }
                Some(_) => false,
                None => {
                    drop(st);
                    self.vault.borrow_mut().forget_words();
                    false
                }
            }
        };
        if !ready {
            return Ok(());
        }
        // Refunds that are due, in turns, at most two proofs a round.
        let due: Vec<String> = self.with_wallet(&id, |w| {
            let tip = w.synced_height().unwrap_or(0);
            let list = &w.vaults().list;
            let n = list.len();
            let start = self.vault.borrow().turn % n.max(1);
            let mut out = Vec::new();
            let mut last = None;
            for i in (0..n).map(|j| (start + j) % n) {
                if out.len() >= PROOFS_A_ROUND {
                    break;
                }
                let v = &list[i];
                if !v.is_open() || v.pending_spend.is_some() || v.position.is_none() {
                    continue;
                }
                let r = v.terms.refund_height;
                let due = match v.role {
                    VaultRole::Owner => tip + 1 >= r,
                    _ => tip + 1 >= r + RECIPIENT_DELAY,
                };
                let can = v.kind == VaultKind::Time
                    || v.role != VaultRole::Owner
                    || v.recipient.is_some();
                if due && can && self.may_try(&v.id()) {
                    last = Some(i);
                    out.push(v.id());
                }
            }
            if let Some(i) = last {
                self.vault.borrow_mut().turn = (i + 1) % n.max(1);
            }
            Ok(out)
        })?;
        for vid in due {
            match self.refund_now(&id, &vid).await {
                Ok(_) => self.succeeded(&vid),
                Err(e) => {
                    self.st.borrow_mut().last_error = format!("vaults: {e}");
                    self.failed(&vid, &e);
                }
            }
        }
        let mut fee = None;
        // Renewals whose cancel is in a block: locked again (one a round: it is a proof).
        let renewing: Vec<(String, bool, Hash32)> = self.with_wallet(&id, |w| {
            Ok(w.vaults()
                .list
                .iter()
                .filter(|v| v.renew)
                .map(|v| (v.id(), v.word, v.claim_to))
                .collect())
        })?;
        for (vid, word, claim_to) in renewing {
            let key = format!("renew:{vid}");
            if !self.may_try(&key) {
                continue;
            }
            let i = self
                .vault
                .borrow()
                .held
                .iter()
                .position(|h| h.owner == claim_to && h.renew.as_deref() == Some(vid.as_str()));
            if word && i.is_none() {
                continue;
            }
            let f = match fee {
                Some(f) => f,
                None => *fee.insert(self.fee_options().await.1),
            };
            let (r, outbox) = self
                .run_with(&id, |w, src| {
                    let m = self.vault.borrow();
                    let k = i.and_then(|i| m.held.get(i)).map(|h| &h.key);
                    w.vault_renew_next(src, &vid, k, f)
                })
                .await;
            let sent = self.send_out(&id, &outbox).await;
            match r.and_then(|x| sent.map(|_| x)) {
                Ok(Some(_)) => {
                    self.succeeded(&key);
                    self.vault
                        .borrow_mut()
                        .held
                        .retain(|h| h.renew.as_deref() != Some(vid.as_str()));
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    self.st.borrow_mut().last_error = format!("vaults: {e}");
                    self.failed(&key, &e);
                    break;
                }
            }
        }
        // Early withdrawals and cancels into a vault wallet: moved on once there.
        let ready: Option<Hash32> = self.with_wallet(&id, |w| {
            let renewing = w.vault_renewal_coins();
            let m = self.vault.borrow();
            Ok(m.held
                .iter()
                .filter(|h| h.sweep_to.is_some())
                .filter(|h| self.may_try(&format!("sweep:{}", hex::encode(h.owner))))
                .find(|h| {
                    let mine: Vec<_> = w
                        .vaults()
                        .coins
                        .iter()
                        .filter(|c| {
                            c.owner == h.owner
                                && c.spent_height.is_none()
                                && !renewing.contains(&c.cm)
                        })
                        .collect();
                    !mine.is_empty()
                        && mine
                            .iter()
                            .all(|c| c.position.is_some() && c.pending_spend.is_none())
                })
                .map(|h| h.owner))
        })?;
        if let Some(o) = ready {
            let key = format!("sweep:{}", hex::encode(o));
            let f = match fee {
                Some(f) => f,
                None => self.fee_options().await.1,
            };
            let (r, outbox) = self
                .run_with(&id, |w, src| {
                    let m = self.vault.borrow();
                    let h = m.held.iter().find(|h| h.owner == o).context("word")?;
                    let to = h
                        .sweep_to
                        .as_deref()
                        .and_then(|s| Address::decode(s).ok())
                        .context("bad address")?;
                    w.vault_sweep(src, &h.key, &to, f)
                })
                .await;
            let sent = self.send_out(&id, &outbox).await;
            match r.and_then(|x| sent.map(|_| x)) {
                Ok(_) => {
                    self.succeeded(&key);
                    self.vault
                        .borrow_mut()
                        .held
                        .retain(|h| h.owner != o || h.renew.is_some());
                }
                Err(e) => {
                    self.st.borrow_mut().last_error = format!("vaults: {e}");
                    self.failed(&key, &e);
                }
            }
        }
        self.hand_over(&id).await;
        Ok(())
    }

    /// Hands every transfer and inheritance whose date is near to the nodes (each that
    /// watches swaps takes it): they send it at the date while the browser is closed.
    async fn hand_over(&self, id: &str) {
        let now = self.now_ms();
        let due: Vec<(String, VaultCode)> = match self.with_wallet(id, |w| {
            let tip = w.synced_height().unwrap_or(0);
            Ok(w.vaults()
                .list
                .iter()
                .filter(|v| {
                    v.role == VaultRole::Owner
                        && v.kind != VaultKind::Time
                        && v.is_open()
                        && !v.watched
                        && !v.keep_private
                        && v.recipient.is_some()
                        && v.terms.refund_height <= tip + HANDOVER_BLOCKS
                })
                .filter_map(|v| Some((v.id(), w.vault_code(&v.id()).ok()?)))
                .collect())
        }) {
            Ok(d) => d,
            Err(_) => return,
        };
        for (vid, c) in due {
            {
                let mut m = self.vault.borrow_mut();
                m.handed
                    .retain(|_, at| now.saturating_sub(*at) < HANDOVER_RETRY_MS);
                if m.handed.contains_key(&vid) {
                    continue;
                }
                m.handed.insert(vid.clone(), now);
            }
            let body = json!([serde_json::to_value(&c).unwrap_or_default()]);
            let mut took = 0;
            for u in self.publish_targets() {
                if let Ok(n) = Node::new(&self.host, &u)
                    && n.post_json("/v1/swap/watch", &body).await.is_ok()
                {
                    took += 1;
                }
            }
            if took > 0 {
                let _ = self.with_wallet(id, |w| w.vault_watched(&vid));
            }
        }
    }
}

pub async fn handle<H: Host>(
    e: &Engine<H>,
    method: &str,
    path: &str,
    _q: &HashMap<String, String>,
    b: &Value,
) -> Result<Value> {
    // Every step that writes the wallet runs alone (see `Engine::writes`).
    let _writes = if method == "POST" && !path.starts_with("/api/vaults/word/") {
        Some(e.writes.lock().await)
    } else {
        None
    };
    match (method, path) {
        ("GET", "/api/vaults") => e.vaults_list(),
        ("POST", "/api/vaults/create") => e.vault_create(b).await,
        ("POST", "/api/vaults/word/check") => {
            e.check_open()?;
            let p = vaults::word_problem(&secret(b, "word"));
            Ok(json!({"ok": p.is_none(), "problem": p}))
        }
        ("POST", "/api/vaults/word/suggest") => {
            Ok(json!({"word": vaults::suggest_word().as_str()}))
        }
        ("POST", "/api/vaults/cancel") => e.vault_cancel(b).await,
        ("POST", "/api/vaults/renew") => e.vault_renew(b).await,
        ("POST", "/api/vaults/finish") => e.vault_finish(b).await,
        ("POST", "/api/vaults/renew-stop") => e.vault_renew_stop(b).await,
        ("POST", "/api/vaults/refund") => e.vault_refund(b).await,
        ("POST", "/api/vaults/sweep") => e.vault_sweep(b).await,
        ("POST", "/api/vaults/recipient") => e.vault_set_recipient(b).await,
        ("POST", "/api/vaults/code") => e.vault_code(b).await,
        ("POST", "/api/vaults/import") => e.vault_import(b).await,
        ("POST", "/api/vaults/forget") => e.vault_forget(b).await,
        ("POST", "/api/vaults/restore") => e.vault_restore(b).await,
        _ => Err(anyhow!("{path} is not available in the extension")),
    }
}

pub async fn tick<H: Host>(e: &Engine<H>) -> Result<()> {
    e.vault_round().await
}
