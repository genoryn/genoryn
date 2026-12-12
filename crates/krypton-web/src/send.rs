//! Payments: the zk-STARK proof is made here, in the engine; the nodes only relay it.

use crate::Engine;
use crate::host::Host;
use crate::node::{Chunk, Node};
use crate::source::{Need, Source};
use crate::util::{address_text, s, secret};
use anyhow::{Context, Result, anyhow, bail, ensure};
use krypton_core::Hash32;
use krypton_core::address::Address;
use krypton_core::emission::{format_amount, parse_amount};
use krypton_core::types::Transaction;
use krypton_wallet_core::{DEFAULT_FEE, MAX_FEE, MIN_FEE, SendProgress, Wallet};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Merges one round makes at most, and rounds before giving up (as the desktop wallet).
const MERGE_TXS: usize = 64;
const MERGE_ROUNDS: usize = 16;
const MERGE_POLL_MS: u32 = 3_000;

/// The most the owner agreed to pay a transaction (`max_fee`, base units, as the page
/// showed it): a fee above it is refused, so a node's estimate that rose while the owner
/// looked at the confirmation is never paid unseen. Empty: no limit given.
pub(crate) fn fee_within(fee: u64, max_fee: &str) -> Result<()> {
    let m = max_fee.trim();
    if m.is_empty() {
        return Ok(());
    }
    let max: u64 = m.parse().map_err(|_| anyhow!("invalid fee"))?;
    ensure!(fee <= max, "Network fee went up, review again");
    Ok(())
}

/// What a payment costs in fees: merges first (each a transaction at `fee`), then the
/// payment itself.
pub(crate) fn plan_fees(plan: &[usize], fee: u64) -> (u64, u64) {
    let merges = plan.iter().sum::<usize>() as u64;
    (merges, fee.saturating_mul(merges + 1))
}

impl<H: Host> Engine<H> {
    /// Every node a short address should resolve on: the public node (mainnet) and the
    /// configured ones. Only for what the owner chooses to make known (publishing the
    /// address, handing a vault to the watching nodes); looking up whom one pays asks the
    /// configured nodes alone, so a wallet set to private nodes tells genoryn.io nothing.
    pub(crate) fn publish_targets(&self) -> Vec<String> {
        let mut urls: Vec<String> = Vec::new();
        if self.network == krypton_core::Network::Mainnet {
            urls.push(crate::PUBLIC_NODE.into());
        }
        urls.extend(
            self.nodes()
                .iter()
                .map(|u| u.trim().trim_end_matches('/').to_string()),
        );
        let mut seen = std::collections::HashSet::new();
        urls.retain(|u| !u.is_empty() && seen.insert(u.clone()));
        urls
    }

    pub(crate) fn node_label(&self, url: &str) -> String {
        url.trim_start_matches("https://")
            .trim_start_matches("http://")
            .to_string()
    }

    /// The full address of one of this engine's wallets whose short form has id `id`.
    fn own_address(&self, id: &[u8]) -> Option<String> {
        self.st
            .borrow()
            .reg
            .wallets
            .iter()
            .filter(|e| !e.addr.is_empty())
            .find(|e| Address::decode(&e.addr).is_ok_and(|a| a.short_id().as_slice() == id))
            .map(|e| e.addr.clone())
    }

    fn own_name(&self, full: &str) -> Option<String> {
        self.st
            .borrow()
            .reg
            .wallets
            .iter()
            .find(|e| e.addr == full)
            .map(|e| e.name.clone())
    }

    /// The full address behind a short one: own wallets first, then the nodes' directory
    /// (checked against the short form's hash).
    async fn resolve_short_any(&self, short: &str) -> Result<String> {
        let (net, id) = Address::parse_short(short).context("this is not a valid short address")?;
        ensure!(
            net == self.network,
            "this short address is for {}, not {}",
            net.as_str(),
            self.network.as_str()
        );
        if let Some(full) = self.own_address(id.as_slice()) {
            return Ok(full);
        }
        for u in self.nodes() {
            if let Ok(n) = Node::new(&self.host, &u)
                && let Ok(full) = n.resolve_short(short).await
            {
                return Ok(full);
            }
        }
        bail!(
            "no node knows the full address for this short address yet. Ask the recipient to press \
             \"Publish short form\" in their wallet, or paste their full address instead"
        )
    }

    pub(crate) async fn recipient(&self, text: &str) -> Result<Address> {
        let to = address_text(text);
        ensure!(!to.is_empty(), "enter the recipient's address");
        let full = if to.contains("s1") && to.len() < 120 {
            self.resolve_short_any(&to).await?
        } else {
            to
        };
        Address::decode(&full)
            .map_err(|e| anyhow!("this is not a valid {} address: {e}", self.network.as_str()))
    }

    pub(crate) async fn resolve(&self, q: &HashMap<String, String>) -> Result<Value> {
        let addr = self
            .recipient(q.get("to").map(String::as_str).unwrap_or(""))
            .await?;
        ensure!(
            addr.network == self.network,
            "this address is for {}",
            addr.network.as_str()
        );
        Ok(json!({"short": addr.short(), "own": self.own_name(&addr.encode())}))
    }

    /// What a text is as an address, without sending anything.
    pub(crate) async fn address_check_api(&self, b: &Value) -> Result<Value> {
        let text = s(b, "text");
        if text.len() > 8_000 {
            return Ok(json!({"valid": false, "kind": "full", "why": "form"}));
        }
        let lookup = b.get("lookup").and_then(Value::as_bool).unwrap_or(false);
        let t = address_text(&text);
        if t.is_empty() {
            return Ok(json!({"empty": true, "valid": false}));
        }
        if t.contains("s1") && t.len() < 120 {
            let Ok((net, id)) = Address::parse_short(&t) else {
                return Ok(json!({"valid": false, "kind": "short", "why": "form"}));
            };
            if net != self.network {
                return Ok(
                    json!({"valid": false, "kind": "short", "why": "network", "network": net.as_str()}),
                );
            }
            let mine = self.own_address(id.as_slice());
            let own = mine.as_deref().and_then(|f| self.own_name(f));
            let found = if mine.is_some() {
                Some(true)
            } else if lookup {
                let mut any = false;
                for u in self.nodes() {
                    if let Ok(n) = Node::new(&self.host, &u)
                        && let Ok(full) = n.resolve_short(&t).await
                        && Address::decode(&full)
                            .is_ok_and(|x| x.short_id().as_slice() == id.as_slice())
                    {
                        any = true;
                        break;
                    }
                }
                Some(any)
            } else {
                None
            };
            return Ok(
                json!({"valid": true, "kind": "short", "network": net.as_str(), "short": t, "own": own, "found": found}),
            );
        }
        Ok(match Address::decode(&t) {
            Ok(a) if a.network != self.network => {
                json!({"valid": false, "kind": "full", "why": "network", "network": a.network.as_str()})
            }
            Ok(a) => json!({
                "valid": true, "kind": "full", "network": a.network.as_str(),
                "short": a.short(), "own": self.own_name(&t), "chars": t.len(),
            }),
            Err(e) => {
                json!({"valid": false, "kind": "full", "why": "form", "error": e.to_string()})
            }
        })
    }

    /// Fee suggestions for one transfer: economy, normal, fast, and whether they come
    /// from a node's estimate.
    pub(crate) async fn fee_options(&self) -> (u64, u64, u64, bool) {
        for u in self.nodes() {
            if let Ok(n) = Node::new(&self.host, &u)
                && let Ok(Some(r)) = n.fee_rates().await
            {
                return (
                    krypton_wallet_core::transfer_fee(r.economy_per_kb),
                    krypton_wallet_core::transfer_fee(r.normal_per_kb),
                    krypton_wallet_core::transfer_fee(
                        r.fast_per_kb.max(r.normal_per_kb.saturating_mul(2)),
                    ),
                    true,
                );
            }
        }
        (MIN_FEE, DEFAULT_FEE, DEFAULT_FEE * 2, false)
    }

    pub(crate) async fn fees(&self) -> Result<Value> {
        let (economy, normal, fast, live) = self.fee_options().await;
        Ok(json!({
            "economy": economy, "normal": normal, "fast": fast, "live": live,
            "min": MIN_FEE, "max": MAX_FEE,
        }))
    }

    pub(crate) fn send_plan(&self, q: &HashMap<String, String>) -> Result<Value> {
        self.check_open()?;
        let fee = crate::util::query_u64(q, "fee").unwrap_or(DEFAULT_FEE);
        if q.contains_key("max") {
            ensure!(
                (MIN_FEE..=MAX_FEE).contains(&fee),
                "choose a network fee first"
            );
            return self.with_active(|w| {
                let max = w.max_send(fee);
                Ok(json!({
                    "max": max,
                    "max_text": format_amount(max),
                    "merge": max > 0 && w.needs_consolidation(max, fee),
                }))
            });
        }
        let Some(amount) = parse_amount(q.get("amount").map(String::as_str).unwrap_or("")) else {
            return Ok(json!({"merge": false, "merges": 0, "total_fee": fee}));
        };
        let (merge, plan) = self
            .with_active(|w| {
                let merge = w.needs_consolidation(amount, fee);
                Ok((
                    merge,
                    if merge {
                        w.merge_plan(amount, fee)
                    } else {
                        vec![]
                    },
                ))
            })
            .unwrap_or((false, vec![]));
        let (merges, total_fee) = plan_fees(&plan, fee);
        Ok(json!({"merge": merge, "merges": merges, "total_fee": total_fee}))
    }

    /// Syncs a wallet all the way to the proven tip (a payment is built on it).
    pub(crate) async fn sync_full(&self, id: &str) -> Result<()> {
        for _ in 0..1000 {
            let tip = self.prove_tip(true).await?;
            self.sync_wallet(id).await?;
            let h = self
                .st
                .borrow()
                .open
                .get(id)
                .and_then(|s| s.wallet.synced_height());
            if h.is_some_and(|h| h >= tip.height) {
                return Ok(());
            }
        }
        bail!("the wallet could not catch up with the chain; try again")
    }

    /// Fetches the chunks of the note tree around the notes a payment may spend.
    async fn fetch_chunks(&self, id: &str) -> Result<()> {
        let wanted: Vec<u64> = {
            let st = self.st.borrow();
            let c = self.chain.borrow();
            let Some(s) = st.open.get(id) else {
                return Ok(());
            };
            let mut v: Vec<u64> = s
                .wallet
                .notes()
                .iter()
                .filter(|n| n.spent_height.is_none() && n.pending_spend.is_none())
                .filter_map(|n| n.position)
                .map(Chunk::index)
                .filter(|i| !c.chunks.contains_key(i))
                .collect();
            v.sort_unstable();
            v.dedup();
            v.truncate(64);
            v
        };
        self.fetch_needs(wanted.into_iter().map(Need::Chunk).collect())
            .await
    }

    /// One operation that spends notes (`f`), built against the synced wallet and sent.
    /// The wallet with what it sent is stored before anything goes out (a closed browser
    /// finds the payment again and sends it again). A transaction every node refused is
    /// undone, and only it ([`Wallet::undo_refused`]), as the desktop wallet undoes a
    /// payment its nodes refuse; after a timeout or an unreadable answer a node may have
    /// relayed it, so it stays as sent and the wallet sends it again while the pool does
    /// not have it. The caller holds [`Engine::writes`].
    pub(crate) async fn spend<T>(
        &self,
        id: &str,
        f: impl FnMut(&mut Wallet, &Source) -> Result<T>,
    ) -> Result<T> {
        let _busy = self.busy_guard(id);
        self.spend_inner(id, f).await
    }

    /// Why no node confirmed taking `txid` (it stays as sent and is sent again).
    fn note_unacknowledged(&self, txid: Hash32, e: &anyhow::Error) {
        let mut st = self.st.borrow_mut();
        if st.unacknowledged.len() >= 64 {
            st.unacknowledged.clear();
        }
        st.unacknowledged
            .insert(txid, e.to_string().chars().take(200).collect());
    }

    /// Why no node has confirmed taking this wallet's transaction `txid` yet, as the
    /// desktop wallet's `/api/send` reports it (`None` once one took it).
    fn unconfirmed(&self, id: &str, txid: &Hash32) -> Option<String> {
        let ours = self.st.borrow_mut().unacknowledged.remove(txid);
        ours.or_else(|| {
            self.with_wallet(id, |w| Ok(w.unacknowledged(txid)))
                .ok()
                .flatten()
        })
    }

    /// Stores the wallet with what it made, then sends each transaction to the nodes. One
    /// that every node refused is undone (and only it); after any other failure it stays
    /// as sent. An error when every one of them was refused.
    pub(crate) async fn send_out(&self, id: &str, outbox: &[Transaction]) -> Result<()> {
        self.persist().await?;
        let mut refused = Vec::new();
        let mut last = None;
        for tx in outbox {
            if let Err(e) = self.broadcast(std::slice::from_ref(tx)).await {
                if krypton_light::refused(&e) {
                    refused.push(tx);
                } else {
                    self.note_unacknowledged(tx.txid(), &e);
                }
                last = Some(e);
            }
        }
        if refused.is_empty() {
            return Ok(());
        }
        for tx in &refused {
            self.with_wallet(id, |w| w.undo_refused(tx))?;
        }
        self.persist().await?;
        match last {
            Some(e) if refused.len() == outbox.len() => Err(e),
            _ => Ok(()),
        }
    }

    async fn spend_inner<T>(
        &self,
        id: &str,
        mut f: impl FnMut(&mut Wallet, &Source) -> Result<T>,
    ) -> Result<T> {
        for attempt in 0..3 {
            self.fetch_chunks(id).await?;
            let (r, outbox) = self.run_with(id, &mut f).await;
            if !outbox.is_empty() {
                self.send_out(id, &outbox).await?;
                return r;
            }
            match r {
                Err(e)
                    if attempt < 2
                        && e.downcast_ref::<krypton_wallet_core::vaults::Retry>()
                            .is_some_and(|r| r.0 == krypton_wallet_core::vaults::ROOT_MOVED) =>
                {
                    // The chain moved on while the witnesses were fetched.
                    self.sync_full(id).await?;
                }
                r => return r,
            }
        }
        bail!("the chain kept moving while the payment was built; try again")
    }

    fn set_progress(&self, p: &SendProgress) {
        let mut st = self.st.borrow_mut();
        st.busy = p.text();
        st.progress = Some(p.clone());
    }

    /// The desktop wallet's `send_auto`: merges notes first, in rounds, when a payment
    /// needs more than two (one block per round), then sends.
    async fn send_auto(
        &self,
        id: &str,
        to: &Address,
        amount: u64,
        fee: u64,
        memo: &str,
    ) -> Result<Hash32> {
        let mut done = 0usize;
        for round in 1..=MERGE_ROUNDS {
            self.sync_full(id).await?;
            let needs = self.with_wallet(id, |w| Ok(w.needs_consolidation(amount, fee)))?;
            if !needs {
                if round > 1 {
                    self.set_progress(&SendProgress {
                        stage: SendProgress::SENDING,
                        round: round - 1,
                        rounds: round - 1,
                        total: done,
                        done,
                        ..Default::default()
                    });
                }
                return self
                    .spend(id, |w, src| w.send(src, to, amount, fee, memo))
                    .await;
            }
            let plan = self.with_wallet(id, |w| Ok(w.merge_plan(amount, fee)))?;
            let ahead: usize = plan.iter().sum();
            let mut p = SendProgress {
                stage: SendProgress::MERGING,
                round,
                rounds: (round - 1 + plan.len()).max(round),
                total: done + ahead,
                done,
                round_txs: plan.first().copied().unwrap_or(0),
                ..Default::default()
            };
            self.set_progress(&p);
            let mut ids: Vec<Hash32> = Vec::new();
            let r = self
                .spend(id, |w, src| {
                    let got = w.consolidate(src, fee, MERGE_TXS.saturating_sub(ids.len()));
                    if let Ok(v) = &got {
                        ids.extend(v.iter().copied());
                    }
                    got
                })
                .await;
            if ids.is_empty() {
                r?;
            }
            p.stage = SendProgress::WAITING;
            p.round_txs = ids.len();
            p.round_sent = ids.len();
            p.total = p.total.max(done + ids.len());
            self.set_progress(&p);
            let sent: Vec<String> = ids.iter().map(hex::encode).collect();
            let start = self.now_ms();
            loop {
                self.host.sleep(MERGE_POLL_MS).await;
                ensure!(
                    self.st.borrow().open.contains_key(id),
                    "the wallet was locked while the payment was prepared"
                );
                self.sync_full(id).await?;
                let (in_blocks, pending) = self.with_wallet(id, |w| {
                    Ok((
                        w.history()
                            .iter()
                            .filter(|h| h.height.is_some() && sent.contains(&h.txid))
                            .count(),
                        w.balance().pending,
                    ))
                })?;
                if in_blocks != p.round_done {
                    p.round_done = in_blocks;
                    p.done = done + in_blocks;
                    self.set_progress(&p);
                }
                if pending == 0 {
                    break;
                }
                ensure!(
                    self.now_ms().saturating_sub(start) <= 1_800_000,
                    "consolidation did not confirm within 30 minutes"
                );
            }
            done += ids.len();
        }
        bail!("too many consolidation rounds")
    }

    pub(crate) async fn send(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let id = self.active_id();
        {
            let st = self.st.borrow();
            let slot = st.open.get(&id).context("wallet locked")?;
            ensure!(
                !slot.busy,
                "another payment of this wallet is in progress; try again when it is done"
            );
        }
        // Taken before the first wait: a second payment, or anything else that writes the
        // wallet, cannot start in between.
        let _busy = self.busy_guard(&id);
        let _writes = self.writes.lock().await;
        self.confirm_password(&secret(b, "password")).await?;
        let amount = parse_amount(&s(b, "amount")).context("invalid amount")?;
        // An exact fee is checked against what the owner agreed to before anything else.
        let given = match s(b, "fee").trim() {
            "" => None,
            f => Some(parse_amount(f).context("invalid fee")?),
        };
        if let Some(fee) = given {
            fee_within(fee, &s(b, "max_fee"))?;
        }
        self.prove_tip(true).await?;
        let addr = self.recipient(&s(b, "to")).await?;
        let fee = match given {
            Some(f) => f,
            None => {
                let (economy, normal, fast, _) = self.fee_options().await;
                match s(b, "speed").as_str() {
                    "economy" => economy,
                    "fast" => fast,
                    _ => normal,
                }
            }
        };
        fee_within(fee, &s(b, "max_fee"))?;
        let memo = s(b, "memo");
        self.with_active(|w| {
            let held = crate::xc::reserved(w);
            let available = w.balance().spendable.saturating_sub(held);
            ensure!(
                held == 0 || available >= amount.saturating_add(fee),
                "{} GNR of this wallet is reserved for your open sell offers, so a buyer can take them at once. \
                 Send at most {} GNR, or cancel an offer in the Swap tab first.",
                format_amount(held),
                format_amount(available.saturating_sub(fee))
            );
            Ok(())
        })?;
        self.st.borrow_mut().busy = "Proving a zero-knowledge transfer...".into();
        let r = self.send_auto(&id, &addr, amount, fee, &memo).await;
        {
            let mut st = self.st.borrow_mut();
            st.busy.clear();
            st.progress = None;
            let c = st.open.get(&id).map(|s| crate::cached(&s.wallet));
            if let Some(c) = c {
                st.cache.insert(id.clone(), c);
            }
        }
        let txid = r?;
        // Sent, but no node confirmed taking it yet: it is sent again ("not confirmed yet").
        let unconfirmed = self.unconfirmed(&id, &txid);
        Ok(json!({"txid": hex::encode(txid), "unconfirmed": unconfirmed}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fee the owner agreed to (`max_fee`, base units) is the most a transaction pays.
    #[test]
    fn a_higher_fee_than_agreed_is_refused() {
        assert!(fee_within(5_120, "").is_ok());
        assert!(fee_within(5_120, "5120").is_ok());
        assert!(fee_within(5_000, " 5120 ").is_ok());
        let e = fee_within(5_121, "5120").unwrap_err();
        assert_eq!(e.to_string(), "Network fee went up, review again");
        assert_eq!(
            fee_within(1, "0.00005").unwrap_err().to_string(),
            "invalid fee"
        );
    }

    /// Merges before a payment are counted, and every one of them pays the fee.
    #[test]
    fn the_preview_counts_every_transaction() {
        assert_eq!(plan_fees(&[], 2_560), (0, 2_560));
        assert_eq!(plan_fees(&[3, 1], 2_560), (4, 12_800));
    }
}
