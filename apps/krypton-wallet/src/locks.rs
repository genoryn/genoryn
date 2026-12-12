//! Vaults in the desktop wallet (`docs/spec/vaults.md`, `krypton_wallet_core::vaults`): the
//! HTTP API of the Vaults card under Security, and a round every 15 seconds that sends the
//! refunds that are due, finishes renewals and withdrawals, and hands transfers and
//! inheritances to the nodes that watch swaps when their date comes near.
//!
//! (Not `vault.rs`: that is the registry of wallet files and their passwords.)

use crate::{App, Multi, S, blocking, check, check_open, err};
use anyhow::{Context, Result, anyhow};
use axum::Json;
use axum::Router;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use krypton_core::Hash32;
use krypton_core::address::Address;
use krypton_core::emission::{format_amount, parse_amount};
use krypton_crypto::kdf::Argon2Params;
use krypton_wallet_core::Wallet;
use krypton_wallet_core::vaults::{
    self, Funding, Vault, VaultCode, VaultKind, VaultRole, VaultSpec, WordKey,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroize;

/// Blocks before its date that a vault is handed to the nodes: they take locks that end
/// within 20,000 blocks (`MAX_AHEAD` in kryptond's watcher).
const HANDOVER_BLOCKS: u64 = 18_000;
/// Minutes between two tries to hand one vault to the nodes.
const HANDOVER_RETRY: Duration = Duration::from_secs(600);
/// A recipient's wallet sends the refund this many blocks after the date, so that the
/// owner's goes first.
const RECIPIENT_DELAY: u64 = 2;
/// How long a vault word stays in memory for a step that waits for a block.
const WORD_KEPT: Duration = Duration::from_secs(30 * 60);
/// Seconds a block takes on average (`difficulty::TARGET_SPACING`).
const BLOCK_SECS: u64 = 60;

/// A vault word kept in memory for a step that follows a block later: the move out of the
/// vault wallet after an early withdrawal or a cancel, or the new lock of a renewal.
/// Never written anywhere, wiped when dropped, and dropped as soon as its wallet is locked
/// or another wallet is made active ([`forget_words`]).
struct Held {
    /// The wallet it belongs to (its owner tag).
    wallet: Hash32,
    owner: Hash32,
    key: WordKey,
    until: Instant,
    /// Move what the vault wallet receives to this address.
    sweep_to: Option<String>,
    /// Finish the renewal of this vault.
    renew: Option<String>,
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

/// Wrong vault words in a row, and since when: five bar further tries for five minutes.
static WRONG: Mutex<(u32, Option<Instant>)> = Mutex::new((0, None));

/// The keys of a vault word, whose vault wallet `opens` must accept. Wrong words count
/// towards a pause, as wrong passwords do.
fn word_key(w: &Wallet, word: &str, opens: impl Fn(&Hash32) -> bool) -> Result<WordKey> {
    {
        let f = WRONG.lock();
        anyhow::ensure!(
            !(f.0 >= 5 && f.1.is_some_and(|t| t.elapsed() < Duration::from_secs(300))),
            "too many wrong vault words; try again in a few minutes"
        );
    }
    let k = w.vault_word(word, Argon2Params::STRONG)?;
    let mut f = WRONG.lock();
    if !opens(&k.owner()) {
        f.0 = if f.1.is_some_and(|t| t.elapsed() > Duration::from_secs(300)) {
            1
        } else {
            f.0 + 1
        };
        f.1 = Some(Instant::now());
        anyhow::bail!("wrong vault word");
    }
    *f = (0, None);
    Ok(k)
}

/// The keys of the word of a vault being made: any word is right then, so it neither counts
/// as a wrong word nor clears the count of wrong ones.
fn new_word_key(w: &Wallet, word: &str, kdf: Argon2Params) -> Result<WordKey> {
    w.vault_word(word, kdf)
}

/// Whether `owner` is the vault wallet of a word of this wallet's vaults.
fn known_word(w: &Wallet, owner: &Hash32) -> bool {
    let s = w.vaults();
    s.list.iter().any(|v| v.word && v.claim_to == *owner)
        || s.coins.iter().any(|c| c.owner == *owner)
}

/// Drops every vault word kept in memory (their keys are wiped as they drop). Called when
/// a wallet is locked or another one is made active; a step that waited for one then asks
/// for the word again.
pub fn forget_words() {
    HELD.lock().clear();
}

/// The words kept for `w` that are still in time; all others are dropped.
fn words_of(w: &Wallet) -> parking_lot::MutexGuard<'static, Vec<Held>> {
    let me = w.address().owner_bytes();
    let mut h = HELD.lock();
    h.retain(|x| x.wallet == me && x.until > Instant::now());
    h
}

fn hold_word(w: &Wallet, key: WordKey, sweep_to: Option<String>, renew: Option<String>) {
    let mut h = words_of(w);
    h.push(Held {
        wallet: w.address().owner_bytes(),
        owner: key.owner(),
        key,
        until: Instant::now() + WORD_KEPT,
        sweep_to,
        renew,
    });
}

/// The vault routes, and the vault round in the background.
pub fn start(app: &Arc<App>) -> Router<Arc<App>> {
    let a = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let a = a.clone();
            let _ = tokio::task::spawn_blocking(move || round(&a)).await;
        }
    });
    Router::new()
        .route("/api/vaults", get(list))
        .route("/api/vaults/create", post(create))
        .route("/api/vaults/word/check", post(word_check))
        .route("/api/vaults/word/suggest", post(word_suggest))
        .route("/api/vaults/cancel", post(cancel))
        .route("/api/vaults/renew", post(renew))
        .route("/api/vaults/finish", post(finish))
        .route("/api/vaults/renew-stop", post(renew_stop))
        .route("/api/vaults/refund", post(refund))
        .route("/api/vaults/sweep", post(sweep))
        .route("/api/vaults/recipient", post(set_recipient))
        .route("/api/vaults/code", post(code))
        .route("/api/vaults/import", post(import))
        .route("/api/vaults/forget", post(forget))
        .route("/api/vaults/restore", post(restore))
}

/// Why vaults cannot be used on this network yet, if they cannot.
fn inactive(a: &App, w: Option<&Wallet>) -> Option<String> {
    let at = a.network.params().lock_height;
    if at == u64::MAX {
        return Some(format!(
            "Vaults use the lock notes of atomic swaps, which are not active on {} yet.",
            a.network.as_str()
        ));
    }
    // Before the first sync the height is unknown, which is not a chain below the upgrade.
    match w.and_then(|w| w.synced_height()) {
        _ if at <= 1 => None,
        None => Some("The wallet is still syncing. Vaults can be used once it has caught up with the network.".into()),
        Some(tip) if tip.saturating_add(1) < at => Some(format!("Vaults are possible from block {at}.")),
        Some(_) => None,
    }
}

fn short_of(full: &str) -> Option<String> {
    Address::decode(full).ok().map(|a| a.short())
}

fn view(v: &Vault, tip: u64, held: &[Hash32]) -> Value {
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
        // Why its refund failed last (it is tried again later), and why its renewal has
        // not locked it again yet.
        "error": step_error(&v.id()),
        "renew_error": v.renew.then(|| step_error(&format!("renew:{}", v.id()))).flatten(),
    })
}

pub async fn list(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let g = app.wallet.lock();
    let Some(w) = g.as_ref() else {
        return err("wallet locked");
    };
    let tip = w.synced_height().unwrap_or(0);
    let held: Vec<Hash32> = words_of(w).iter().map(|x| x.owner).collect();
    let s = w.vaults();
    let mut list: Vec<&Vault> = s.list.iter().collect();
    list.sort_by_key(|v| (!v.is_open(), v.terms.refund_height));
    let locked: u64 = s
        .list
        .iter()
        .filter(|v| v.role == VaultRole::Owner && v.is_open())
        .map(|v| v.value)
        .sum();
    // What each vault wallet holds (one per vault word).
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
    Json(json!({
        "active": inactive(&app, Some(w)).is_none(),
        "reason": inactive(&app, Some(w)),
        "tip": tip,
        "network": app.network.as_str(),
        "block_secs": BLOCK_SECS,
        "min_blocks": vaults::min_blocks(app.network),
        "max_blocks": vaults::MAX_BLOCKS,
        "spend_fee_text": format_amount(vaults::SPEND_FEE),
        "min_value_text": format_amount(vaults::MIN_VALUE),
        "locked": locked,
        "locked_text": format_amount(locked),
        "vaults": list.iter().map(|v| view(v, tip, &held)).collect::<Vec<_>>(),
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
    .into_response()
}

/// Runs `f` with the active wallet and the nodes, refusing before activation. The wallet
/// catches up first: a spend proves against the node's newest note tree.
fn with_wallet<T>(a: &App, f: impl FnOnce(&mut Wallet, &Multi) -> Result<T>) -> Result<T> {
    let src = Multi(a.sources()?);
    let mut g = a.wallet.lock();
    let w = g.as_mut().context("wallet locked")?;
    if let Some(why) = inactive(a, Some(w)) {
        anyhow::bail!(why);
    }
    if src.cross_check().is_ok() {
        let _ = w.sync(&src, |_, _| {});
    }
    f(w, &src)
}

/// A recipient as typed: a full address, or a short one found through the nodes.
fn recipient(a: &App, text: &str) -> Result<Address> {
    let to = crate::address_text(text);
    let full = if to.contains("s1") && to.len() < 120 {
        crate::resolve_short_any(a, &to)?
    } else {
        to
    };
    let addr = Address::decode(&full)
        .map_err(|e| anyhow!("this is not a valid {} address: {e}", a.network.as_str()))?;
    anyhow::ensure!(
        addr.network == a.network,
        "this address is for {}",
        addr.network.as_str()
    );
    Ok(addr)
}

#[derive(Deserialize)]
pub struct CreateReq {
    kind: VaultKind,
    amount: String,
    /// Blocks from now to the date (an inheritance's period).
    blocks: u64,
    #[serde(default)]
    word: String,
    #[serde(default)]
    early: bool,
    #[serde(default)]
    recipient: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    keep_private: bool,
    #[serde(default)]
    password: String,
}

impl Drop for CreateReq {
    fn drop(&mut self) {
        self.word.zeroize();
        self.password.zeroize();
    }
}

pub async fn create(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<CreateReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let value = parse_amount(&r.amount).context("invalid amount")?;
        let to = match r.kind {
            VaultKind::Time => None,
            _ => Some(recipient(&a, &r.recipient)?),
        };
        let fee = crate::fee_options(&Multi(a.sources()?)).1;
        with_wallet(&a, |w, src| {
            let tip = w.synced_height().context("sync the wallet first")?;
            let key = if r.word.trim().is_empty() {
                None
            } else {
                // Only here, with the password given, is the word held against the
                // recovery phrase (and then only as "choose another").
                vaults::word_allowed(&r.word, &w.mnemonic())?;
                Some(new_word_key(w, &r.word, Argon2Params::STRONG)?)
            };
            let spec = VaultSpec {
                kind: r.kind,
                early: r.early,
                value,
                refund_height: tip.saturating_add(r.blocks),
                fee,
                spend_fee: vaults::SPEND_FEE,
                recipient: to,
                label: r.label.trim().to_string(),
                period: (r.kind == VaultKind::Inheritance).then_some(r.blocks),
                keep_private: r.keep_private,
            };
            let (txid, id) = w.create_vault(src, &spec, key.as_ref(), None, Funding::Notes)?;
            let held: Vec<Hash32> = vec![];
            let v = view(w.vault(&id).context("vault")?, tip, &held);
            Ok(json!({"txid": hex::encode(txid), "vault": v}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct WordReq {
    #[serde(default)]
    word: String,
}

impl Drop for WordReq {
    fn drop(&mut self) {
        self.word.zeroize();
    }
}

/// Whether a new vault word is strong enough: its strength alone (nothing is derived,
/// nothing is kept, and nothing of the wallet is compared with it).
pub async fn word_check(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<WordReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let p = vaults::word_problem(&r.word);
    Json(json!({"ok": p.is_none(), "problem": p})).into_response()
}

pub async fn word_suggest(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    Json(json!({"word": vaults::suggest_word().as_str()})).into_response()
}

#[derive(Deserialize)]
pub struct ActReq {
    #[serde(default)]
    id: String,
    #[serde(default)]
    word: String,
    #[serde(default)]
    password: String,
    /// After an early withdrawal or the cancel of a word vault: where the vault wallet of
    /// that word is emptied to a block later (this wallet if empty). Everything in that
    /// vault wallet goes, not only what this vault paid into it.
    #[serde(default)]
    to: String,
}

impl Drop for ActReq {
    fn drop(&mut self) {
        self.word.zeroize();
        self.password.zeroize();
    }
}

fn vault_of(w: &Wallet, id: &str) -> Result<Vault> {
    w.vault(id).cloned().context("no such vault in this wallet")
}

/// Cancels a transfer or an inheritance, or opens a time vault early with its word. What a
/// word vault pays goes to the vault wallet, and a block later the whole vault wallet of
/// that word (what this vault paid and anything else in it) goes to this wallet (or `to`),
/// while the word is kept in memory.
pub async fn cancel(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let to = (!r.to.trim().is_empty())
            .then(|| recipient(&a, &r.to))
            .transpose()?;
        with_wallet(&a, |w, src| {
            let v = vault_of(w, &r.id)?;
            // A time vault without early withdrawal is refused as it is, word or not.
            let key = if v.word && (v.kind != VaultKind::Time || v.early) {
                Some(word_key(w, &r.word, |o| *o == v.claim_to)?)
            } else {
                None
            };
            let txid = w.vault_cancel(src, &r.id, key.as_ref())?;
            if let Some(k) = key {
                let to = to.unwrap_or_else(|| w.address());
                hold_word(w, k, Some(to.encode()), None);
            }
            Ok(json!({"txid": hex::encode(txid)}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Renews an inheritance: cancels it now and locks it again for its period once the cancel
/// is in a block (with the word in memory meanwhile, for a word inheritance).
pub async fn renew(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let fee = crate::fee_options(&Multi(a.sources()?)).1;
        with_wallet(&a, |w, src| {
            let v = vault_of(w, &r.id)?;
            let key = if v.word {
                Some(word_key(w, &r.word, |o| *o == v.claim_to)?)
            } else {
                None
            };
            let txid = w.vault_renew(src, &r.id, key.as_ref(), fee)?;
            if let Some(k) = key {
                hold_word(w, k, None, Some(r.id.clone()));
            }
            Ok(json!({"txid": hex::encode(txid)}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Gives the word again to a renewal that waits for it (the wallet was closed between its
/// cancel and its new lock): the round locks again.
pub async fn finish(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let g = a.wallet.lock();
        let w = g.as_ref().context("wallet locked")?;
        let v = vault_of(w, &r.id)?;
        anyhow::ensure!(v.renew && v.word, "this vault does not wait for its word");
        let k = word_key(w, &r.word, |o| *o == v.claim_to)?;
        hold_word(w, k, None, Some(r.id.clone()));
        Ok(json!({"ok": true}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Gives up a renewal that waits: what its cancel paid back stays in the wallet (or in the
/// vault wallet), and the inheritance is over.
pub async fn renew_stop(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ActReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let mut g = a.wallet.lock();
        let w = g.as_mut().context("wallet locked")?;
        w.vault_renew_stop(&r.id)?;
        HELD.lock()
            .retain(|h| h.renew.as_deref() != Some(r.id.as_str()));
        Ok(json!({"ok": true}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Sends a refund that is due now. It pays only what the vault's terms fix, so it needs no
/// password.
pub async fn refund(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        with_wallet(&a, |w, src| {
            Ok(json!({"txid": hex::encode(w.vault_refund(src, &r.id)?)}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Moves what is in the vault wallet of a word to this wallet (or `to`).
pub async fn sweep(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let to = (!r.to.trim().is_empty())
            .then(|| recipient(&a, &r.to))
            .transpose()?;
        let fee = crate::fee_options(&Multi(a.sources()?)).1;
        with_wallet(&a, |w, src| {
            let k = word_key(w, &r.word, |o| known_word(w, o))?;
            w.vault_learn_word(&k);
            forget_spent(w, src, &k.owner());
            let to = to.unwrap_or_else(|| w.address());
            let txs = w.vault_sweep(src, &k, &to, fee)?;
            Ok(json!({"txids": txs.iter().map(hex::encode).collect::<Vec<_>>()}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// A wallet restored from its phrase learns a vault wallet's nullifiers only with its
/// word: notes spent before then are looked up at the nodes. A node's answer is only a
/// height to look at; the note is marked spent only if the verified block there has its
/// nullifier (`Wallet::vault_mark_spent`).
fn forget_spent(w: &mut Wallet, src: &Multi, owner: &Hash32) {
    for (_, nf) in w.vault_coins_to_check(owner) {
        mark_if_spent(w, src, &nf);
    }
}

/// Asks every node where `nf` was spent and marks it as the verified chain shows it.
fn mark_if_spent(w: &mut Wallet, src: &Multi, nf: &Hash32) {
    let mut heights: Vec<u64> = src
        .0
        .iter()
        .filter_map(|c| c.nullifier_spent(nf).ok().flatten())
        .collect();
    heights.sort_unstable();
    heights.dedup();
    for h in heights {
        if matches!(w.vault_mark_spent(src, nf, h), Ok(true)) {
            return;
        }
    }
}

#[derive(Deserialize)]
pub struct RecipientReq {
    id: String,
    address: String,
    #[serde(default)]
    password: String,
}

impl Drop for RecipientReq {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

/// The recipient's full address for a vault this wallet found from its phrase: once, and
/// with the password (the vault's refund is encrypted to it).
pub async fn set_recipient(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<RecipientReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let to = recipient(&a, &r.address)?;
        with_wallet(&a, |w, _| {
            w.vault_set_recipient(&r.id, &to)?;
            Ok(json!({"ok": true}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// The code with which anyone can send a transfer's or inheritance's refund at its date.
/// It names the recipient's address and the amount: shown only with the password.
pub async fn code(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let g = a.wallet.lock();
        let w = g.as_ref().context("wallet locked")?;
        Ok(json!({"code": w.vault_code(&r.id)?.encode()}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct ImportReq {
    code: String,
    #[serde(default)]
    password: String,
}

impl Drop for ImportReq {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

/// Takes in a vault code, with the password: this wallet sends the refund at the date.
/// The lock must be on the chain where the code says (`Wallet::vault_import`). A vault
/// already sent to this wallet is taken in too: its GNR is found where the verified chain
/// has it, also if whoever sent it encrypted it to another key.
pub async fn import(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ImportReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let c = VaultCode::decode(&r.code)?;
        with_wallet(&a, |w, src| {
            // Each node's answer is checked against the verified block it names.
            let nf = c.terms.nullifier(c.pos);
            let mut heights: Vec<u64> = src
                .0
                .iter()
                .filter_map(|n| n.nullifier_spent(&nf).ok().flatten())
                .collect();
            heights.sort_unstable();
            heights.dedup();
            let mut last = None;
            let mut id = None;
            for h in heights {
                match w.vault_import(src, &c, Some(h)) {
                    Ok(x) => {
                        id = Some(x);
                        break;
                    }
                    Err(e) => last = Some(e),
                }
            }
            let id = match (id, last) {
                (Some(id), _) => id,
                // A cancel, or a vault already sent to someone else, is said as it is.
                (None, Some(e))
                    if ["cancelled by its owner", "sent to its recipient already"]
                        .iter()
                        .any(|m| format!("{e}").contains(m)) =>
                {
                    return Err(e);
                }
                // No node shows a spend the verified chain confirms: taken as open.
                _ => w.vault_import(src, &c, None)?,
            };
            // What it paid this wallet may have been spent since (from another copy of it).
            for j in 0..2 {
                let cm = c.terms.refund_outputs[j].0;
                if let Some(p) = w.notes().iter().find(|n| n.cm == cm).and_then(|n| n.position) {
                    let nf = w.note_nullifier(p);
                    mark_if_spent(w, src, &nf);
                }
            }
            let v = w.vault(&id).context("vault")?;
            Ok(json!({"id": id, "role": v.role, "value_text": format_amount(v.value - v.fee), "refund_height": v.terms.refund_height}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Removes a vault that is not this wallet's own (for it, or someone else's from a code)
/// from the list, with the password: until it is paid it is not this wallet's coins.
pub async fn forget(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<ActReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let mut g = a.wallet.lock();
        let w = g.as_mut().context("wallet locked")?;
        w.vault_forget(&r.id)?;
        succeeded(&r.id);
        Ok(json!({"ok": true}))
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Puts a removed vault back in the list, with the password.
pub async fn restore(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ActReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        with_wallet(&a, |w, src| {
            w.vault_restore(&r.id)?;
            // Spent while it was removed: found where the verified chain has it.
            if let Some(nf) = w.vault(&r.id).and_then(|v| v.lock_nf()) {
                mark_if_spent(w, src, &nf);
            }
            Ok(json!({"ok": true}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// Proofs one round makes at most for refunds (each takes seconds of work).
const PROOFS_A_ROUND: usize = 2;

/// Harmless failures in a row of one step that are tried again at once; past that it
/// backs off like any other, so a node that keeps failing the same way costs no proofs.
const HARMLESS_IN_A_ROW: u32 = 5;

/// A vault step that failed: how often in a row (and how often harmlessly), when it may
/// be tried next, and why.
struct Try {
    fails: u32,
    harmless: u32,
    next: Instant,
    error: String,
}

/// Where the refunds of a round start in the list: after the last vault that had its
/// turn, so that one failing every round does not keep the others waiting.
#[derive(Default)]
struct Turns(usize);

impl Turns {
    fn order(&self, n: usize) -> impl Iterator<Item = usize> + use<> {
        let s = self.0 % n.max(1);
        (0..n).map(move |j| (s + j) % n)
    }
    fn taken(&mut self, i: usize, n: usize) {
        self.0 = (i + 1) % n.max(1);
    }
}

static TURN: Mutex<Turns> = Mutex::new(Turns(0));

static TRIES: Mutex<Option<std::collections::HashMap<String, Try>>> = Mutex::new(None);

/// How long a step waits after `fails` failures in a row: a minute, doubling each time,
/// at most six hours. A step that cannot succeed (a vault nobody can pay) does not cost
/// a proof every round.
fn backoff(fails: u32) -> Duration {
    let secs = 60u64 << fails.clamp(1, 10).saturating_sub(1);
    Duration::from_secs(secs.min(6 * 3600))
}

fn may_try(key: &str) -> bool {
    TRIES
        .lock()
        .as_ref()
        .and_then(|m| m.get(key))
        .is_none_or(|t| Instant::now() >= t.next)
}

/// A failure that says nothing about the step itself, told by the error's own type and
/// never by its words (those can be a node's): this wallet's request reached no node or
/// had no answer in time, or the chain moved on under the step ([`vaults::Retry`]).
fn harmless(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.is::<vaults::Retry>()
            || c.downcast_ref::<reqwest::Error>()
                .is_some_and(|r| r.is_connect() || r.is_timeout())
    })
}

/// Records why step `key` failed. A proof that failed or a transaction the node refused
/// waits longer every time ([`backoff`]); a harmless failure does not, unless it is the
/// [`HARMLESS_IN_A_ROW`]th in a row.
fn failed(key: &str, e: &anyhow::Error) {
    let mut g = TRIES.lock();
    let m = g.get_or_insert_with(Default::default);
    let t = m.entry(key.to_string()).or_insert(Try {
        fails: 0,
        harmless: 0,
        next: Instant::now(),
        error: String::new(),
    });
    if harmless(e) {
        t.harmless += 1;
    }
    if !harmless(e) || t.harmless >= HARMLESS_IN_A_ROW {
        t.fails += 1;
        t.next = Instant::now() + backoff(t.fails);
    }
    t.error = format!("{e:#}");
}

fn succeeded(key: &str) {
    if let Some(m) = TRIES.lock().as_mut() {
        m.remove(key);
    }
}

/// Why step `key` failed last, while it waits to be tried again.
fn step_error(key: &str) -> Option<String> {
    TRIES
        .lock()
        .as_ref()
        .and_then(|m| m.get(key))
        .map(|t| t.error.clone())
}

/// One round with the active wallet, if it is open and synced: refunds that are due,
/// renewals and withdrawals that wait for a block, and the hand-over to the nodes. The
/// refunds are proven without the wallet's lock (taken to prepare them, and again to send
/// them if their vaults are still as they were), at most [`PROOFS_A_ROUND`] a round; a step
/// that failed waits longer every time ([`backoff`]).
fn round(a: &App) {
    let Ok(sources) = a.sources() else { return };
    let src = Multi(sources);
    let jobs: Vec<vaults::SpendJob> = {
        let Some(mut g) = a.wallet.try_lock() else {
            return;
        };
        let Some(w) = g.as_mut() else {
            forget_words();
            return;
        };
        let Some(tip) = w.synced_height() else { return };
        if inactive(a, Some(w)).is_some() || w.vaults().list.is_empty() {
            return;
        }
        drop(words_of(w));
        let mut jobs = Vec::new();
        let list = &w.vaults().list;
        let mut turn = TURN.lock();
        let mut last = None;
        for i in turn.order(list.len()) {
            if jobs.len() >= PROOFS_A_ROUND {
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
            let can =
                v.kind == VaultKind::Time || v.role != VaultRole::Owner || v.recipient.is_some();
            if !(due && can && may_try(&v.id())) {
                continue;
            }
            last = Some(i);
            match w.vault_refund_job(&src, &v.id()) {
                Ok(j) => jobs.push(j),
                Err(e) => failed(&v.id(), &e),
            }
        }
        if let Some(i) = last {
            turn.taken(i, list.len());
        }
        jobs
    };
    let proven: Vec<_> = jobs
        .into_iter()
        .map(|j| {
            let tx = j.prove();
            (j, tx)
        })
        .collect();
    let Some(mut g) = a.wallet.try_lock_for(Duration::from_secs(10)) else {
        return;
    };
    let Some(w) = g.as_mut() else { return };
    let Some(tip) = w.synced_height() else { return };
    for (j, tx) in proven {
        match tx.and_then(|tx| w.vault_spend_finish(&src, &j, &tx)) {
            Ok(_) => succeeded(&j.id),
            Err(e) => {
                *a.last_error.lock() = format!("vaults: {e}");
                failed(&j.id, &e);
            }
        }
    }
    let mut fee = None;
    let mut fee_now = || *fee.get_or_insert_with(|| crate::fee_options(&src).1);
    let list = w.vaults().list.clone();
    // A renewal whose cancel is in a block: locked again (a word renewal needs its word).
    // If that fails it is tried again, and the vault's card says why.
    for v in list.iter().filter(|v| v.renew) {
        let key = format!("renew:{}", v.id());
        if !may_try(&key) {
            continue;
        }
        let held = HELD.lock();
        let word = held
            .iter()
            .find(|h| h.owner == v.claim_to && h.renew.as_deref() == Some(v.id().as_str()))
            .map(|h| &h.key);
        if v.word && word.is_none() {
            continue;
        }
        // One new lock a round at most (it is a proof).
        match w.vault_renew_next(&src, &v.id(), word, fee_now()) {
            Ok(Some(_)) => {
                drop(held);
                succeeded(&key);
                HELD.lock()
                    .retain(|h| h.renew.as_deref() != Some(v.id().as_str()));
                break;
            }
            Ok(None) => {}
            Err(e) => {
                *a.last_error.lock() = format!("vaults: {e}");
                failed(&key, &e);
                break;
            }
        }
    }
    // Early withdrawals and cancels into a vault wallet: moved on once there (everything in
    // that vault wallet goes, one transaction a note).
    let ready: Vec<Hash32> = {
        let held = HELD.lock();
        let renewing = w.vault_renewal_coins();
        held.iter()
            .filter(|h| h.sweep_to.is_some())
            .filter(|h| may_try(&format!("sweep:{}", hex::encode(h.owner))))
            .filter(|h| {
                let mine: Vec<_> = w
                    .vaults()
                    .coins
                    .iter()
                    .filter(|c| {
                        c.owner == h.owner && c.spent_height.is_none() && !renewing.contains(&c.cm)
                    })
                    .collect();
                !mine.is_empty()
                    && mine
                        .iter()
                        .all(|c| c.position.is_some() && c.pending_spend.is_none())
            })
            .map(|h| h.owner)
            .take(1)
            .collect()
    };
    for o in ready {
        let key = format!("sweep:{}", hex::encode(o));
        let held = HELD.lock();
        let Some(h) = held.iter().find(|h| h.owner == o) else {
            continue;
        };
        let to = h.sweep_to.as_deref().and_then(|s| Address::decode(s).ok());
        let result = to
            .context("bad address")
            .and_then(|to| w.vault_sweep(&src, &h.key, &to, fee_now()));
        drop(held);
        match result {
            Ok(_) => {
                succeeded(&key);
                HELD.lock().retain(|h| h.owner != o || h.renew.is_some());
            }
            Err(e) => {
                *a.last_error.lock() = format!("vaults: {e}");
                failed(&key, &e);
            }
        }
    }
    hand_over(a, w, tip);
}
/// Hands every transfer and inheritance of this wallet whose date is near to the nodes it
/// uses (each one that watches swaps takes it as a swap's refund): they send it at the
/// date while this wallet is closed.
fn hand_over(a: &App, w: &mut Wallet, tip: u64) {
    use std::collections::HashMap;
    static TRIED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let due: Vec<(String, VaultCode)> = w
        .vaults()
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
        .collect();
    if due.is_empty() {
        return;
    }
    for (id, c) in due {
        {
            let mut t = TRIED.lock();
            let m = t.get_or_insert_with(HashMap::new);
            m.retain(|_, at| at.elapsed() < HANDOVER_RETRY);
            if m.contains_key(&id) {
                continue;
            }
            m.insert(id.clone(), Instant::now());
        }
        let body = [serde_json::to_value(&c).unwrap_or_default()];
        let took = a
            .publish_targets()
            .iter()
            .filter(|u| crate::board::post_json(u, "/v1/swap/watch", &body).is_ok())
            .count();
        if took > 0 {
            let _ = w.vault_watched(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_core::Network;

    /// A step that fails (a refund the mempool refuses, say) is not tried again every
    /// round: it waits a minute, then twice as long each time, at most six hours.
    #[test]
    fn a_failing_step_backs_off() {
        assert_eq!(backoff(1), Duration::from_secs(60));
        assert_eq!(backoff(2), Duration::from_secs(120));
        assert_eq!(backoff(5), Duration::from_secs(960));
        assert_eq!(backoff(40), Duration::from_secs(6 * 3600));
        let key = "test-step";
        assert!(may_try(key));
        failed(key, &anyhow!("fee below the relay floor"));
        assert!(!may_try(key), "not again at once");
        assert_eq!(
            step_error(key).as_deref(),
            Some("fee below the relay floor")
        );
        succeeded(key);
        assert!(may_try(key) && step_error(key).is_none());
    }

    /// A new block or an unreachable node is no reason to wait hours: only a proof that
    /// failed or a node that refused the transaction makes a step back off.
    #[test]
    fn harmless_failures_do_not_back_off() {
        let key = "harmless";
        for _ in 0..HARMLESS_IN_A_ROW - 1 {
            failed(key, &vaults::Retry(vaults::ROOT_MOVED).into());
            assert!(may_try(key));
        }
        succeeded(key);
        let key = "refused";
        failed(key, &anyhow!("node: fee below the relay floor"));
        assert!(!may_try(key));
        succeeded(key);
    }

    /// What a node answers is never taken as harmless, whatever its words; and harmless
    /// failures too back off after a few in a row.
    #[test]
    fn a_node_cannot_word_its_way_out_of_the_backoff() {
        for e in [
            "connection reset by peer",
            "operation timed out",
            "the node's tree root differs from our verified chain; sync and retry",
            "this vault was spent meanwhile",
            "error sending request",
            "no node reachable",
        ] {
            let key = format!("node:{e}");
            failed(&key, &anyhow!("{e}"));
            assert!(!may_try(&key), "{e}");
            succeeded(&key);
        }
        let key = "stuck";
        for _ in 0..HARMLESS_IN_A_ROW {
            failed(key, &vaults::Retry(vaults::ROOT_MOVED).into());
        }
        assert!(
            !may_try(key),
            "backs off after {HARMLESS_IN_A_ROW} in a row"
        );
        succeeded(key);
    }

    /// The proofs of a round go to the vaults in turn: one that fails every round does not
    /// keep the others waiting.
    #[test]
    fn refunds_take_turns() {
        let mut seen = std::collections::HashSet::new();
        let mut turn = Turns::default();
        for _ in 0..3 {
            let picked: Vec<usize> = turn.order(5).take(PROOFS_A_ROUND).collect();
            turn.taken(*picked.last().unwrap(), 5);
            seen.extend(picked);
        }
        assert_eq!(seen.len(), 5);
    }

    /// Making a vault does not clear the count of wrong vault words.
    #[test]
    fn a_new_vault_word_keeps_the_wrong_word_count() {
        let dir = std::env::temp_dir().join(format!("gk-vault-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("w");
        let _ = std::fs::remove_file(&p);
        let w = Wallet::create(
            &p,
            "password-x",
            &krypton_wallet_core::keys::new_mnemonic(),
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        let before = *WRONG.lock();
        *WRONG.lock() = (4, Some(Instant::now()));
        new_word_key(&w, "velvet harbor quiet engine", Argon2Params::TEST).unwrap();
        let after = WRONG.lock().0;
        *WRONG.lock() = before;
        assert_eq!(after, 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A word kept for a step that waits is only ever the active wallet's: switching to
    /// another wallet drops it, locking drops them all, and its key is wiped as it drops.
    #[test]
    fn vault_words_are_forgotten_when_their_wallet_is_not_open() {
        fn wiped<T: zeroize::ZeroizeOnDrop>() {}
        wiped::<WordKey>();
        let dir = std::env::temp_dir().join(format!("gk-vault-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str| {
            let p = dir.join(n);
            let _ = std::fs::remove_file(&p);
            Wallet::create(
                &p,
                "password-x",
                &krypton_wallet_core::keys::new_mnemonic(),
                "",
                Network::Devnet,
                0,
                Argon2Params::TEST,
            )
            .unwrap()
        };
        let (a, b) = (mk("a"), mk("b"));
        let key = || {
            a.vault_word("velvet harbor quiet engine", Argon2Params::TEST)
                .unwrap()
        };
        hold_word(&a, key(), None, Some("x".into()));
        assert_eq!(words_of(&a).len(), 1);
        assert_eq!(words_of(&b).len(), 0, "another wallet does not see it");
        assert_eq!(words_of(&a).len(), 0, "and it is gone");
        hold_word(&a, key(), Some("to".into()), None);
        forget_words();
        assert!(HELD.lock().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A node that watches swaps reads a vault code as a swap watch with the refund's
    /// help only, and checks it as one.
    #[test]
    fn a_vault_code_is_a_watch() {
        use krypton_core::lock::{HexCm, LockTerms};
        let terms = LockTerms {
            hash: [1; 32],
            refund_height: 500,
            claim_outputs: [HexCm([2; 32]), HexCm([3; 32])],
            refund_outputs: [HexCm([4; 32]), HexCm([5; 32])],
        };
        let c = VaultCode {
            network: Network::Devnet,
            terms: terms.clone(),
            value: 1_000_000,
            pos: 9,
            refund: krypton_wallet_core::swap::SpendHelp {
                address: "dgnr1x".into(),
                rcm0: [6; 32],
                rcm1: [7; 32],
                fee: 2_000,
            },
            kind: Some(VaultKind::Inheritance),
        };
        let w: krypton_swap::watch::Watch =
            serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
        assert_eq!(w.terms, terms);
        assert_eq!((w.value, w.pos), (1_000_000, 9));
        assert!(w.claim.is_none() && w.btc.is_none());
        assert_eq!(w.refund, Some(c.refund.clone()));
        assert_eq!(w.key(), hex::encode(terms.commitment(1_000_000)));
    }
}
