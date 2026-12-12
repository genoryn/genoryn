//! Refunds (1.0.68): every bitcoin of this wallet that came back, or stays in its Bitcoin
//! balance, with where it is now and a proof anyone can check on the Bitcoin chain.
//!
//! One list, from the wallet's own records (buy offers, purchases, swaps) and the Bitcoin
//! chain: the bitcoin sent back from offer deposits, the refunds of swap contracts after
//! their time lock (by this wallet, or by the seller's wallet or a watching node with the
//! refund this wallet signed), extra payments into contracts, bitcoin still in a contract
//! with the block it refunds after, and the coins in the balance. "Look and send back"
//! reads the same list, so it can say where every bitcoin is.
//!
//! The wallet's lock is held only to copy what the records say; the Bitcoin server is
//! asked without it.

use super::{FUND_WATCH_SECS, State, load};
use crate::{App, S, blocking, check_open, err};
use anyhow::{Context, Result};
use axum::Json;
use axum::extract::Query;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use krypton_swap::bitcoin::{Address, Network, OutPoint, Script, Transaction, Txid};
use krypton_swap::btc::{BtcChain, Located};
use krypton_swap::deposit;
use krypton_swap::engine::{self, Role, Stage};
use krypton_swap::refund::{self, Pasted, Proof};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a list is kept before the Bitcoin server is asked again (unless asked fresh).
const KEEP: Duration = Duration::from_secs(45);
/// The most transactions looked up for one list; rows past them say less.
const MAX_LOOKUPS: usize = 80;
/// Bitcoin blocks counted at ten minutes each for "in about".
const BLOCK_SECS: u64 = 600;
/// How long after its time lock a contract is still looked at for extra payments (as the
/// swap engine does: about two weeks).
const EXTRAS_BLOCKS: u32 = 2_016;

/// What a row's bitcoin was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    /// A buy offer that ran its time without a seller.
    OfferEnded,
    /// A buy offer cancelled by its owner (or never published).
    OfferCancelled,
    /// A buy offer the board took down.
    OfferDown,
    /// What was left at a buy offer's deposit after its swap.
    OfferLeft,
    /// The bitcoin of an open buy offer, at its deposit.
    OfferOpen,
    /// A purchase paid in advance that did not start.
    TakeReturned,
    /// A swap that did not happen: its contract refunded after the time lock.
    SwapRefund,
    /// A payment into a contract after its swap had ended, refunded.
    LateRefund,
    /// A payment into a contract besides the swap's own, sent back.
    ExtraRefund,
    /// Bitcoin in a contract, waiting for its time lock.
    ContractWaiting,
    /// A payment into a contract besides the swap's own, waiting for the time lock.
    ExtraWaiting,
    /// In the balance: bitcoin added from outside.
    BalanceAdded,
    /// In the balance: the change of a payment of this wallet's own.
    BalanceChange,
    /// In the balance: bitcoin a swap paid for GNR this wallet sold.
    SalePaid,
    /// In the balance: sent back from a deposit of this wallet that no record names.
    DepositReturned,
    /// In the balance: refunded from a swap contract that no record names.
    ContractReturned,
    /// Sent from a deposit address by "Look and send back".
    Recovered,
}

impl Kind {
    fn code(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }
    /// What the proof says it was.
    fn about(self) -> &'static str {
        match self {
            Kind::OfferEnded => {
                "A buy offer that ran its time without a seller. Its bitcoin went back from the offer's deposit address."
            }
            Kind::OfferCancelled => {
                "A buy offer that was cancelled. Its bitcoin went back from the offer's deposit address."
            }
            Kind::OfferDown => {
                "A buy offer the offer board took down. Its bitcoin went back from the offer's deposit address."
            }
            Kind::OfferLeft => {
                "What was left at a buy offer's deposit address after its swap, sent back."
            }
            Kind::OfferOpen => {
                "The bitcoin of an open buy offer, at the offer's deposit address. It goes back when the offer ends."
            }
            Kind::TakeReturned => {
                "A purchase that did not start. Its bitcoin went back from its deposit address."
            }
            Kind::SwapRefund => {
                "A swap that did not happen. The bitcoin paid into its contract came back by the contract's refund branch, after its time lock."
            }
            Kind::LateRefund => {
                "A payment into a swap's contract after the swap had ended (it bounced). It came back by the contract's refund branch, after its time lock."
            }
            Kind::ExtraRefund => {
                "Bitcoin paid into a swap's contract besides the swap's own payment. It was sent back by the contract's refund branch, after its time lock."
            }
            Kind::ContractWaiting => {
                "Bitcoin in the contract of a swap that did not complete. Only the refund branch can move it, to this wallet, after the block named below."
            }
            Kind::ExtraWaiting => {
                "Bitcoin paid into a swap's contract besides the swap's own payment. It goes back to this wallet by the refund branch after the block named below."
            }
            Kind::BalanceAdded => "Bitcoin paid into the wallet's Bitcoin balance from outside.",
            Kind::BalanceChange => {
                "The change of a payment the wallet made from its Bitcoin balance."
            }
            Kind::SalePaid => {
                "Bitcoin a swap paid into the wallet's Bitcoin balance for GNR it sold."
            }
            Kind::DepositReturned => {
                "Bitcoin sent back to the wallet's Bitcoin balance from a deposit address of the wallet."
            }
            Kind::ContractReturned => {
                "Bitcoin refunded to the wallet's Bitcoin balance from a swap contract."
            }
            Kind::Recovered => {
                "Bitcoin the wallet found at one of its deposit addresses and sent to the address its owner gave (Look and send back)."
            }
        }
    }
}

/// Where a row's bitcoin is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Where {
    /// In the Bitcoin balance, unspent.
    Balance,
    /// Spent since (see `spent`).
    Sent,
    /// Paid to an address of the user's choice (not the balance).
    Address,
    /// In a contract, before its time lock.
    Waiting,
    /// In a contract, its time lock over: the refund is sent by the wallet.
    Due,
    /// Its transaction waits for a block.
    Mempool,
    /// At a deposit address of an ended offer (see [`Going`]).
    Deposit,
    /// At the deposit of an open offer.
    Open,
    /// The Bitcoin server could not say.
    Unknown,
}

/// What becomes of bitcoin at the deposit of an ended offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Going {
    /// Its deposit is closed and watched: it is being sent back.
    Now,
    /// The background round closes the deposit, or tries again, the next time it runs.
    Next,
    /// The wallet no longer sends it back by itself: only "Look and send back" moves it.
    Stays,
    /// The deposit of a taken offer whose swap runs: the swap pays from it.
    Swap,
}

#[derive(Clone, Debug, Serialize)]
struct Row {
    key: String,
    kind: Kind,
    state: Where,
    sats: u64,
    /// Where it is (or was paid to), and whether that is the balance.
    address: String,
    at_balance: bool,
    /// Where it came from, and the output there the transaction spends (with its block).
    from: String,
    spends: String,
    spends_block: Option<u32>,
    /// A swap contract: the swap's own payment into it, and its block.
    funding: String,
    funding_block: Option<u32>,
    txid: Option<String>,
    vout: Option<u32>,
    block: Option<u32>,
    time: Option<u64>,
    /// Spent since: the transaction, and what it did (`send` to an address, `offer` into a
    /// buy offer's deposit, `swap` into a contract, `self` within the balance).
    spent: Option<Value>,
    refund_after: Option<u32>,
    blocks_left: Option<u32>,
    secs_left: Option<u64>,
    /// The refund this wallet signed in advance was sent by someone else (the seller's
    /// wallet or a watching node) while this wallet was closed.
    watcher: bool,
    /// In the contract of a swap that still runs: the seller may yet take it with the
    /// secret (and this wallet then claims the GNR), or it comes back after the time lock.
    running: bool,
    offer: Option<String>,
    swap: Option<String>,
    gnr: Option<u64>,
    /// When the record says it ended (Unix time).
    ended: Option<u64>,
    note: String,
    #[serde(skip)]
    script: String,
    #[serde(skip)]
    going: Going,
    proof: Option<String>,
}

impl Row {
    fn new(kind: Kind, key: String) -> Self {
        Row {
            key,
            kind,
            state: Where::Unknown,
            sats: 0,
            address: String::new(),
            at_balance: false,
            from: String::new(),
            spends: String::new(),
            spends_block: None,
            funding: String::new(),
            funding_block: None,
            txid: None,
            vout: None,
            block: None,
            time: None,
            spent: None,
            refund_after: None,
            blocks_left: None,
            secs_left: None,
            watcher: false,
            running: false,
            offer: None,
            swap: None,
            gnr: None,
            ended: None,
            note: String::new(),
            script: String::new(),
            going: Going::Next,
            proof: None,
        }
    }
}

/// A source of bitcoin that came back, as the records tell it.
struct Back {
    kind: Kind,
    offer: String,
    gnr: u64,
    deposit: String,
    to: String,
    returned: Vec<String>,
    open: bool,
    closed: Option<u64>,
    seen: u64,
    /// Tried again after its watch (`super::stuck`).
    retry: bool,
    status: String,
}

struct SwapRec {
    id: String,
    gnr: u64,
    stage: Stage,
    to: String,
    deposit: Option<(OutPoint, u64, Option<u32>)>,
    refund_after: Option<u32>,
    contract: Option<String>,
    script: String,
    learned: bool,
    /// The refund of the contract this wallet knows of (its own, or one it signed).
    refund_tx: Option<Txid>,
    presigned: Vec<Txid>,
    extras: Vec<Txid>,
    extras_done: bool,
    late: bool,
}

/// What the records say, copied under the wallet's lock.
struct Snap {
    net: Network,
    spec: String,
    balance: String,
    backs: Vec<Back>,
    swaps: Vec<SwapRec>,
    /// GNR sold, paid into the balance: the claim's transaction, and the swap.
    sales: HashMap<Txid, String>,
    /// The wallet's own addresses besides the balance (deposits), and its swaps' contracts.
    deposits: HashMap<String, String>,
    contracts: HashMap<String, String>,
}

fn snap(a: &App) -> Result<Snap> {
    let net = crate::swaps::btc_network(a);
    let spec = crate::swaps::backend_spec(a);
    let g = a.wallet.lock();
    let w = g.as_ref().context("wallet locked")?;
    let st: State = load(w);
    let seed = w.swap_seed();
    let balance = deposit::address(seed, deposit::BALANCE, net).to_string();
    let to_balance = super::balance_script(w);
    let t = krypton_core::now();
    let mut backs = Vec::new();
    for m in &st.offers {
        let Some(f) = m.fund.as_ref() else { continue };
        if f.handed || f.d == deposit::BALANCE {
            continue;
        }
        let open = f.closed.is_none() && !m.cancelled && !m.taken && m.offer.expires > t;
        let kind = if open {
            Kind::OfferOpen
        } else if m.taken {
            Kind::OfferLeft
        } else if m.stopped.is_some() {
            Kind::OfferDown
        } else if m.cancelled {
            Kind::OfferCancelled
        } else {
            Kind::OfferEnded
        };
        backs.push(Back {
            kind,
            offer: m.offer.id.clone(),
            gnr: m.offer.gnr,
            deposit: f.address.clone(),
            to: m.btc_address.clone(),
            returned: f.returned.clone(),
            open,
            closed: f.closed,
            seen: f.seen,
            retry: super::stuck(f, super::pays_to(&m.btc_address, &to_balance), t),
            status: f.status.clone(),
        });
    }
    for x in &st.takes {
        let Some(f) = x.fund.as_ref() else { continue };
        if f.d == deposit::BALANCE {
            continue;
        }
        backs.push(Back {
            kind: Kind::TakeReturned,
            offer: x.offer.id.clone(),
            gnr: x.amounts().0,
            deposit: f.address.clone(),
            to: x.btc_address.clone(),
            returned: f.returned.clone(),
            open: f.closed.is_none() && !x.gone,
            closed: f.closed,
            seen: f.seen,
            retry: super::stuck(f, super::pays_to(&x.btc_address, &to_balance), t),
            status: f.status.clone(),
        });
    }
    for x in recovered(w) {
        backs.push(Back {
            kind: Kind::Recovered,
            offer: String::new(),
            gnr: 0,
            deposit: x.from,
            to: x.to,
            returned: vec![x.txid],
            open: false,
            closed: Some(x.at),
            seen: 0,
            retry: false,
            status: String::new(),
        });
    }
    let mut deposits: HashMap<String, String> = backs
        .iter()
        .map(|b| (b.deposit.clone(), b.offer.clone()))
        .collect();
    // The deposit numbers a wallet restored from its phrase looks through (the list only
    // shows them, so the extension's are in it too).
    for d in lane_numbers(&st, 3, true) {
        deposits
            .entry(deposit::address(seed, d, net).to_string())
            .or_default();
    }
    let mut swaps = Vec::new();
    let mut sales = HashMap::new();
    let mut contracts = HashMap::new();
    for s in engine::load(w) {
        if let Ok(c) = s.htlc_address() {
            contracts.insert(c.to_string(), s.id.clone());
        }
        if s.role == Role::GnrSeller {
            if s.btc_address == balance
                && let Some(id) = s.btc_spend.as_deref().and_then(|x| Txid::from_str(x).ok())
            {
                sales.insert(id, s.id.clone());
            }
            continue;
        }
        let presigned: Vec<Txid> = s
            .btc_refunds
            .iter()
            .filter_map(|h| {
                krypton_swap::bitcoin::consensus::encode::deserialize_hex::<Transaction>(h).ok()
            })
            .map(|t| t.compute_txid())
            .collect();
        let extras = s
            .log
            .iter()
            .filter_map(|(_, m)| m.split("more was in the contract; sent back (").nth(1))
            .filter_map(|r| r.split(')').next())
            .filter_map(|x| Txid::from_str(x).ok())
            .collect();
        let late = s
            .log
            .iter()
            .any(|(_, m)| m.starts_with("A deposit arrived after the swap ended"));
        // A refund this wallet sent itself is not one someone else sent for it, also when
        // it came out the same as one it signed in advance.
        let own: Vec<Txid> = s
            .log
            .iter()
            .filter_map(|(_, m)| m.strip_prefix("Bitcoin refund sent ("))
            .filter_map(|r| r.split(')').next())
            .filter_map(|x| Txid::from_str(x).ok())
            .collect();
        let presigned: Vec<Txid> = presigned.into_iter().filter(|t| !own.contains(t)).collect();
        swaps.push(SwapRec {
            id: s.id.clone(),
            gnr: s.gnr.saturating_sub(s.claim_fee),
            stage: s.stage,
            to: s.btc_address.clone(),
            deposit: s.deposit.as_ref().and_then(|d| {
                Some((
                    OutPoint::new(Txid::from_str(&d.txid).ok()?, d.vout),
                    d.sats,
                    d.height,
                ))
            }),
            refund_after: s.btc_refund_height,
            contract: s.htlc_address().ok().map(|a| a.to_string()),
            script: s
                .htlc()
                .map(|h| hex::encode(h.script().as_bytes()))
                .unwrap_or_default(),
            learned: s.learned.is_some(),
            refund_tx: s
                .btc_spend
                .as_deref()
                .filter(|_| matches!(s.stage, Stage::Refunding | Stage::Refunded))
                .and_then(|x| Txid::from_str(x).ok()),
            presigned,
            extras,
            extras_done: s.extras_done,
            late,
        });
    }
    Ok(Snap {
        net,
        spec,
        balance,
        backs,
        swaps,
        sales,
        deposits,
        contracts,
    })
}

// Where the browser extension, restored from the same 24 words, numbers its buy offers'
// deposits, in the same lanes.
use krypton_swap::deposit::EXT_DEPOSITS;

/// The deposit numbers to look through: this copy's own lane in full, then the first
/// `per_lane` numbers of every lane (another copy of the wallet, or the file this one was
/// restored in place of), and of the browser extension's lanes with `extension`.
fn lane_numbers(st: &State, per_lane: u32, extension: bool) -> Vec<u32> {
    let own = st.lane.into_iter().flat_map(|l| {
        (0..st.deposits.saturating_add(3)).map(move |c| l + super::DEPOSIT_LANES * c)
    });
    let all = |base: u32| {
        (0..per_lane).flat_map(move |c| {
            (0..super::DEPOSIT_LANES).map(move |l| base + l + super::DEPOSIT_LANES * c)
        })
    };
    let mut seen = HashSet::new();
    own.chain(all(0))
        .chain(all(EXT_DEPOSITS).filter(move |_| extension))
        .filter(|d| seen.insert(*d))
        .collect()
}

/// The Bitcoin server, asked with a budget, and transactions it showed in a block kept for
/// the program's life (they do not change).
struct Ask<'a> {
    chain: &'a dyn BtcChain,
    net: Network,
    left: usize,
    /// A Bitcoin Core node finds what spent an output by reading the blocks since it: that
    /// is done only from a known block not far back.
    core: bool,
    tip: Option<u32>,
}

/// The most blocks a Bitcoin Core node is asked to read to find what spent an output.
const CORE_SCAN_BLOCKS: u32 = 300;

type TxCache = HashMap<Txid, (Transaction, Option<u32>, Option<u64>)>;
static TXS: Mutex<Option<TxCache>> = Mutex::new(None);

impl Ask<'_> {
    fn spend(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
    }
    fn tx(&mut self, id: &Txid, hint: Option<u32>) -> Option<Located> {
        if let Some((tx, block, time)) = TXS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(HashMap::new)
            .get(id)
        {
            return Some(Located {
                tx: tx.clone(),
                block: *block,
                time: *time,
                confirmed: Some(true),
            });
        }
        if !self.spend() {
            return None;
        }
        let f = self.chain.find_tx(id, hint).ok()??;
        if f.block.is_some() {
            let mut g = TXS.lock().unwrap_or_else(|e| e.into_inner());
            let m = g.get_or_insert_with(HashMap::new);
            if m.len() > 2_000 {
                m.clear();
            }
            m.insert(*id, (f.tx.clone(), f.block, f.time));
        }
        Some(f)
    }
    fn addr(&self, s: &Script) -> Option<String> {
        Address::from_script(s, self.net)
            .ok()
            .map(|a| a.to_string())
    }
    /// What spent `op` (`from`: a block at or below the one that paid it, 0 if unknown).
    fn spender(&mut self, op: &OutPoint, from: u32) -> Option<Transaction> {
        let far = self
            .tip
            .is_none_or(|t| from == 0 || from.saturating_add(CORE_SCAN_BLOCKS) < t);
        if (self.core && far) || !self.spend() {
            return None;
        }
        self.chain.spender(op, from).ok()?
    }
}

fn btc(s: u64) -> String {
    refund::btc(s)
}

fn parse_addr(s: &str, net: Network) -> Option<Address> {
    Address::from_str(s).ok()?.require_network(net).ok()
}

/// What became of the spent output `op`: the transaction that spent it and where it went.
fn spent_view(ask: &mut Ask, snap: &Snap, op: &OutPoint, from: u32) -> Option<Value> {
    let tx = ask.spender(op, from)?;
    let id = tx.compute_txid().to_string();
    let outs: Vec<(Option<String>, u64)> = tx
        .output
        .iter()
        .map(|o| (ask.addr(&o.script_pubkey), o.value.to_sat()))
        .collect();
    let find = |m: &HashMap<String, String>| {
        outs.iter().find_map(|(a, v)| {
            a.as_ref()
                .and_then(|a| m.get(a).map(|x| (a.clone(), *v, x.clone())))
        })
    };
    if let Some((a, v, swap)) = find(&snap.contracts) {
        return Some(json!({"txid": id, "how": "swap", "to": a, "sats": v, "swap": swap}));
    }
    if let Some((a, v, offer)) = find(&snap.deposits) {
        return Some(json!({"txid": id, "how": "offer", "to": a, "sats": v, "offer": offer}));
    }
    match outs
        .iter()
        .find(|(a, _)| a.as_deref() != Some(snap.balance.as_str()))
    {
        Some((a, v)) => Some(json!({"txid": id, "how": "send", "to": a, "sats": v})),
        None => Some(
            json!({"txid": id, "how": "self", "to": snap.balance, "sats": outs.first().map(|o| o.1)}),
        ),
    }
}

/// Fills in the output of transaction `id` paying `to` (the one numbered `row.vout`, if
/// set): amount, block, and where it is now. `f` is the transaction where the server shows
/// it; one that cannot show it or its block (Bitcoin Core without -txindex) is asked for
/// the outputs paying `to` instead. `from`: a block at or below the transaction's.
#[allow(clippy::too_many_arguments)]
fn place(
    ask: &mut Ask,
    snap: &Snap,
    row: &mut Row,
    f: Option<&Located>,
    id: Txid,
    to: &str,
    tip: Option<u32>,
    from: u32,
) {
    row.txid = Some(id.to_string());
    row.address = to.to_string();
    row.at_balance = to == snap.balance;
    let mut hit: Option<(u32, u64, String)> = None;
    if let Some(f) = f {
        row.block = f.block;
        row.time = f.time;
        hit = row
            .vout
            .and_then(|v| f.tx.output.get(v as usize).map(|o| (v, o)))
            .or_else(|| {
                f.tx.output
                    .iter()
                    .enumerate()
                    .find(|(_, o)| ask.addr(&o.script_pubkey).as_deref() == Some(to))
                    .map(|(i, o)| (i as u32, o))
            })
            .map(|(v, o)| {
                (
                    v,
                    o.value.to_sat(),
                    ask.addr(&o.script_pubkey).unwrap_or_default(),
                )
            });
    }
    let waiting = f.is_some_and(|f| f.confirmed == Some(false));
    if row.block.is_none()
        && !waiting
        && let Some(addr) = parse_addr(to, snap.net)
        && ask.spend()
        && let Ok(outs) = ask.chain.outputs(&addr)
        && let Some(u) = outs
            .iter()
            .find(|u| u.outpoint.txid == id && hit.as_ref().is_none_or(|h| h.0 == u.outpoint.vout))
    {
        hit = Some((u.outpoint.vout, u.value.to_sat(), to.to_string()));
        row.block = u.height;
    }
    let Some((v, sats, address)) = hit else {
        row.state = Where::Unknown;
        return;
    };
    row.vout = Some(v);
    row.sats = sats;
    row.address = address;
    row.at_balance = row.address == snap.balance;
    if waiting {
        row.state = Where::Mempool;
        return;
    }
    if !row.at_balance {
        row.state = Where::Address;
        return;
    }
    if !ask.spend() {
        return;
    }
    let op = OutPoint::new(id, v);
    row.state = match ask.chain.is_spent(&op) {
        Ok(false) => Where::Balance,
        Ok(true) => {
            row.spent = spent_view(
                ask,
                snap,
                &op,
                row.block.unwrap_or(from).min(tip.unwrap_or(u32::MAX)),
            );
            Where::Sent
        }
        Err(_) => Where::Unknown,
    };
}

/// The rows of every bitcoin that came back, waits to, or stays in the balance.
fn rows(snap: &Snap, chain: &dyn BtcChain) -> (Vec<Row>, Option<u32>) {
    let tip = chain.tip().ok();
    let mut ask = Ask {
        chain,
        net: snap.net,
        left: MAX_LOOKUPS,
        core: !chain.spender_direct(),
        tip,
    };
    let mut out: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // Swaps: refunds, extras, and bitcoin still in a contract.
    for s in snap.swaps.iter().rev() {
        let Some((funding, paid, paid_at)) = s.deposit else {
            continue;
        };
        let contract = s.contract.clone().unwrap_or_default();
        let base = |kind: Kind, key: String| {
            let mut r = Row::new(kind, key);
            r.swap = Some(s.id.clone());
            r.gnr = Some(s.gnr);
            r.from = contract.clone();
            r.funding = funding.to_string();
            r.funding_block = paid_at;
            r.refund_after = s.refund_after;
            r.script = s.script.clone();
            r
        };
        let main_kind = if s.late {
            Kind::LateRefund
        } else {
            Kind::SwapRefund
        };
        // Taken by the seller with the secret: the swap happened, nothing came back.
        if !s.learned && s.stage != Stage::Done {
            let spent = if ask.spend() {
                chain.is_spent(&funding).ok()
            } else {
                None
            };
            match spent {
                Some(false) => {
                    let mut r = base(Kind::ContractWaiting, funding.to_string());
                    r.sats = paid;
                    r.address = contract.clone();
                    r.txid = Some(funding.txid.to_string());
                    r.vout = Some(funding.vout);
                    r.block = paid_at;
                    if let Some(f) = ask.tx(&funding.txid, paid_at) {
                        r.block = f.block.or(paid_at);
                        r.time = f.time;
                        r.from = refund::input_addresses(&f.tx, snap.net)
                            .into_iter()
                            .flatten()
                            .map(|a| a.to_string())
                            .next()
                            .unwrap_or_default();
                    }
                    let n = s.refund_after.unwrap_or(0);
                    let left = tip.map(|t| n.saturating_add(1).saturating_sub(t));
                    r.blocks_left = left;
                    r.secs_left = left.map(|b| u64::from(b) * BLOCK_SECS);
                    r.state = if left == Some(0) {
                        Where::Due
                    } else {
                        Where::Waiting
                    };
                    r.running = matches!(
                        s.stage,
                        Stage::Deposited | Stage::Locked | Stage::AwaitDeposit
                    );
                    seen.insert(r.key.clone());
                    out.push(r);
                }
                Some(true) => {
                    let htlc = refund::parse_htlc(Script::from_bytes(
                        &hex::decode(&s.script).unwrap_or_default(),
                    ));
                    // What spent the contract: a refund, unless it shows the secret. Where
                    // the server cannot say, the refund this wallet knows of.
                    let refunded = match ask.spender(&funding, paid_at.unwrap_or(0)) {
                        Some(t) if htlc.as_ref().is_some_and(|h| h.find_secret(&t).is_some()) => {
                            None
                        }
                        Some(t) => Some((t.compute_txid(), Some(t))),
                        None => s.refund_tx.map(|id| (id, None)),
                    };
                    if let Some((id, t)) = refunded {
                        let mut r = base(main_kind, String::new());
                        r.watcher = s.presigned.contains(&id);
                        let f = ask.tx(&id, None).or_else(|| {
                            t.map(|tx| Located {
                                tx,
                                block: None,
                                time: None,
                                confirmed: None,
                            })
                        });
                        let from = s.refund_after.or(paid_at).unwrap_or(0);
                        place(&mut ask, snap, &mut r, f.as_ref(), id, &s.to, tip, from);
                        r.key = format!("{id}:{}", r.vout.unwrap_or(0));
                        if seen.insert(r.key.clone()) {
                            out.push(r);
                        }
                    }
                }
                None => {
                    let mut r = base(Kind::ContractWaiting, funding.to_string());
                    r.sats = paid;
                    r.address = contract.clone();
                    r.txid = Some(funding.txid.to_string());
                    r.vout = Some(funding.vout);
                    r.block = paid_at;
                    if seen.insert(r.key.clone()) {
                        out.push(r);
                    }
                }
            }
        }
        // Payments into the contract besides the swap's own: sent back, or waiting.
        for id in &s.extras {
            let mut r = base(Kind::ExtraRefund, String::new());
            let f = ask.tx(id, None);
            let from = s.refund_after.unwrap_or(0);
            place(&mut ask, snap, &mut r, f.as_ref(), *id, &s.to, tip, from);
            r.key = format!("{id}:{}", r.vout.unwrap_or(0));
            if seen.insert(r.key.clone()) {
                out.push(r);
            }
        }
        let fresh = s
            .refund_after
            .zip(tip)
            .is_some_and(|(n, t)| t <= n.saturating_add(EXTRAS_BLOCKS));
        if !s.extras_done
            && fresh
            && let Some(addr) = parse_addr(&contract, snap.net)
            && ask.spend()
        {
            let mut budget = krypton_swap::btc::STRANGER_LOOKUPS;
            if let Ok(Some(left)) = chain.unspent_within(&addr, &mut budget) {
                for u in left.into_iter().filter(|u| u.outpoint != funding) {
                    let mut r = base(Kind::ExtraWaiting, u.outpoint.to_string());
                    r.sats = u.value.to_sat();
                    r.address = contract.clone();
                    r.txid = Some(u.outpoint.txid.to_string());
                    r.vout = Some(u.outpoint.vout);
                    r.block = u.height;
                    // It came from whoever paid it, not from the contract.
                    r.from = ask
                        .tx(&u.outpoint.txid, u.height)
                        .and_then(|f| {
                            refund::input_addresses(&f.tx, snap.net)
                                .into_iter()
                                .flatten()
                                .next()
                        })
                        .map(|a| a.to_string())
                        .unwrap_or_default();
                    let n = s.refund_after.unwrap_or(0);
                    let left = tip.map(|t| n.saturating_add(1).saturating_sub(t));
                    r.blocks_left = left;
                    r.secs_left = left.map(|b| u64::from(b) * BLOCK_SECS);
                    r.state = if u.height.is_none() {
                        Where::Mempool
                    } else if left == Some(0) {
                        Where::Due
                    } else {
                        Where::Waiting
                    };
                    if seen.insert(r.key.clone()) {
                        out.push(r);
                    }
                }
            }
        }
    }
    // Offer and purchase deposits: what was sent back, and what is still there.
    for b in snap.backs.iter().rev() {
        for id in b.returned.iter().filter_map(|x| Txid::from_str(x).ok()) {
            let mut r = Row::new(b.kind, String::new());
            r.offer = (!b.offer.is_empty()).then(|| b.offer.clone());
            r.gnr = (b.gnr > 0).then_some(b.gnr);
            r.from = b.deposit.clone();
            r.ended = b.closed;
            r.note = b.status.clone();
            let f = ask.tx(&id, None);
            place(&mut ask, snap, &mut r, f.as_ref(), id, &b.to, tip, 0);
            r.key = format!("{id}:{}", r.vout.unwrap_or(0));
            if seen.insert(r.key.clone()) {
                out.push(r);
            }
        }
        // Coins at the deposit: an open offer's, or an ended one's not sent back yet.
        let t = krypton_core::now();
        let look = b.kind != Kind::Recovered
            && (b.open || b.seen > 0 || b.closed.is_some_and(|c| c + FUND_WATCH_SECS > t));
        if !look {
            continue;
        }
        let Some(addr) = parse_addr(&b.deposit, snap.net) else {
            continue;
        };
        if !ask.spend() {
            continue;
        }
        let Ok(coins) = chain.unspent(&addr) else {
            continue;
        };
        for u in coins {
            let mut r = Row::new(
                if b.open { Kind::OfferOpen } else { b.kind },
                u.outpoint.to_string(),
            );
            r.offer = Some(b.offer.clone());
            r.gnr = Some(b.gnr);
            r.sats = u.value.to_sat();
            r.address = b.deposit.clone();
            r.txid = Some(u.outpoint.txid.to_string());
            r.vout = Some(u.outpoint.vout);
            r.block = u.height;
            r.ended = b.closed;
            r.note = b.status.clone();
            r.state = if b.open { Where::Open } else { Where::Deposit };
            r.going = if b.kind == Kind::OfferLeft && b.closed.is_none() {
                Going::Swap
            } else {
                going(b.closed, b.retry, t)
            };
            if let Some(f) = ask.tx(&u.outpoint.txid, u.height) {
                r.time = f.time;
                r.from = refund::input_addresses(&f.tx, snap.net)
                    .into_iter()
                    .flatten()
                    .map(|a| a.to_string())
                    .next()
                    .unwrap_or_default();
            }
            if seen.insert(r.key.clone()) {
                out.push(r);
            }
        }
    }
    // The balance: every coin in it, each said where it came from.
    if let Some(bal) = parse_addr(&snap.balance, snap.net)
        && ask.spend()
        && let Ok(mut coins) = chain.unspent(&bal)
    {
        coins.sort_by_key(|u| std::cmp::Reverse(u.height.unwrap_or(u32::MAX)));
        for u in coins {
            let key = u.outpoint.to_string();
            if seen.contains(&key) {
                continue;
            }
            let f = ask.tx(&u.outpoint.txid, u.height);
            let from: Vec<String> = f
                .as_ref()
                .map(|f| {
                    refund::input_addresses(&f.tx, snap.net)
                        .into_iter()
                        .flatten()
                        .map(|a| a.to_string())
                        .collect()
                })
                .unwrap_or_default();
            let contract_in = f.as_ref().is_some_and(|f| {
                f.tx.input.iter().any(|i| {
                    i.witness
                        .last()
                        .is_some_and(|s| refund::parse_htlc(Script::from_bytes(s)).is_some())
                })
            });
            let kind = if snap.sales.contains_key(&u.outpoint.txid) {
                Kind::SalePaid
            } else if from.contains(&snap.balance) {
                Kind::BalanceChange
            } else if from.iter().any(|a| snap.deposits.contains_key(a)) {
                Kind::DepositReturned
            } else if contract_in {
                Kind::ContractReturned
            } else {
                Kind::BalanceAdded
            };
            let mut r = Row::new(kind, key.clone());
            r.sats = u.value.to_sat();
            r.address = snap.balance.clone();
            r.at_balance = true;
            r.txid = Some(u.outpoint.txid.to_string());
            r.vout = Some(u.outpoint.vout);
            r.block = u.height.or(f.as_ref().and_then(|f| f.block));
            r.time = f.as_ref().and_then(|f| f.time);
            r.from = from.into_iter().next().unwrap_or_default();
            r.swap = snap.sales.get(&u.outpoint.txid).cloned();
            r.state = if r.block.is_some() {
                Where::Balance
            } else {
                Where::Mempool
            };
            seen.insert(key);
            out.push(r);
        }
    }
    // The output each transaction spends where the row's bitcoin came from: an input
    // through a swap contract, or the input of that address (for its proof).
    for r in out
        .iter_mut()
        .filter(|r| r.spends.is_empty() && !r.from.is_empty())
    {
        let Some(id) = r.txid.as_deref().and_then(|t| Txid::from_str(t).ok()) else {
            continue;
        };
        let Some(f) = ask.tx(&id, r.block) else {
            continue;
        };
        let from_contract = !r.script.is_empty() && snap.contracts.contains_key(&r.from);
        let shown = refund::input_addresses(&f.tx, snap.net);
        let input = f.tx.input.iter().enumerate().find_map(|(i, x)| {
            let hit = if from_contract {
                x.witness
                    .last()
                    .is_some_and(|w| refund::parse_htlc(Script::from_bytes(w)).is_some())
            } else {
                shown[i].as_ref().is_some_and(|a| a.to_string() == r.from)
            };
            hit.then_some(x.previous_output)
        });
        if let Some(op) = input {
            r.spends = op.to_string();
            if r.spends == r.funding {
                r.spends_block = r.funding_block;
            }
        }
    }
    // Times of blocks the server listed without one (a coin's block from its list).
    let mut times: HashMap<u32, Option<u64>> = HashMap::new();
    for r in out.iter_mut().filter(|r| r.time.is_none()) {
        if let Some(h) = r.block {
            let t = *times.entry(h).or_insert_with(|| {
                if ask.left > 0 {
                    ask.left -= 1;
                    chain.block_time(h).ok().flatten()
                } else {
                    None
                }
            });
            r.time = t;
        }
    }
    (out, tip)
}

/// What becomes of bitcoin at a deposit closed at `closed` (`retry`: tried again after its
/// watch), as `settle_funds` decides.
fn going(closed: Option<u64>, retry: bool, now: u64) -> Going {
    match closed {
        Some(at) if at + FUND_WATCH_SECS > now => Going::Now,
        Some(_) if !retry => Going::Stays,
        _ => Going::Next,
    }
}

/// What a row's address is, for its proof.
fn note_of(snap: &Snap, a: &str) -> &'static str {
    if a == snap.balance {
        "this wallet's Bitcoin balance"
    } else if snap.contracts.contains_key(a) {
        "a swap contract of this wallet"
    } else if snap.deposits.contains_key(a) {
        "a deposit address of this wallet"
    } else {
        ""
    }
}

fn state_text(r: &Row, tip: Option<u32>) -> String {
    let at = tip
        .map(|t| format!(" as of Bitcoin block {t}"))
        .unwrap_or_default();
    match r.state {
        Where::Balance => format!("Not spent: in this wallet's Bitcoin balance{at}."),
        // Where it went after is not the proof's business (it would name the next address).
        Where::Sent => match r.spent.as_ref().and_then(|s| s["txid"].as_str()) {
            Some(id) => format!("Spent since, in transaction {id}."),
            None => "Spent since.".into(),
        },
        Where::Address => "Paid to that address.".into(),
        Where::Waiting => format!(
            "Still in the contract{at}. Its refund branch opens after block {}.",
            r.refund_after.unwrap_or(0)
        ),
        Where::Due => format!(
            "Still in the contract{at}. Its time lock is over (block {}): the refund is being sent.",
            r.refund_after.unwrap_or(0)
        ),
        Where::Mempool => "Waiting in the mempool for its first block.".into(),
        Where::Deposit => match r.going {
            Going::Now => format!("At the deposit address{at}, being sent back."),
            Going::Next => format!(
                "At the deposit address{at}. The wallet sends it back on its next round, while it is open."
            ),
            Going::Stays => format!(
                "At the deposit address{at}. The wallet no longer sends it back by itself; \"Look and send back\" can try."
            ),
            Going::Swap => {
                format!("At the deposit address{at}. The offer was taken; its swap pays from here.")
            }
        },
        Where::Open => format!("At the deposit address of an open buy offer{at}."),
        Where::Unknown => String::new(),
    }
}

fn prove(snap: &Snap, r: &Row, tip: Option<u32>, now: u64) -> Option<String> {
    let txid = r.txid.clone()?;
    let contract = matches!(r.kind, Kind::ContractWaiting | Kind::ExtraWaiting);
    let refunded = matches!(
        r.kind,
        Kind::SwapRefund | Kind::LateRefund | Kind::ExtraRefund
    );
    Some(
        Proof {
            network: snap.net.to_core_arg().to_string(),
            kind: r.kind.code(),
            about: if r.running {
                "Bitcoin in the contract of a swap that is still running. The seller can take it only with the secret, which lets this wallet claim the GNR; otherwise only the refund branch can move it, to this wallet, after the block named below."
            } else {
                r.kind.about()
            }
            .to_string(),
            sats: r.sats,
            txid,
            vout: r.vout,
            to: r.address.clone(),
            to_note: note_of(snap, &r.address).into(),
            from: r.from.clone(),
            from_note: note_of(snap, &r.from).into(),
            spends: r.spends.clone(),
            spends_block: r.spends_block,
            funding: if contract || refunded {
                r.funding.clone()
            } else {
                String::new()
            },
            funding_block: r.funding_block.filter(|_| contract || refunded),
            block: r.block,
            time: r.time,
            refund_after: if contract || refunded {
                r.refund_after
            } else {
                None
            },
            script: if contract || refunded {
                r.script.clone()
            } else {
                String::new()
            },
            state: state_text(r, tip),
            made: now,
            by: format!("Genoryn Krypton {}", env!("CARGO_PKG_VERSION")),
        }
        .text(),
    )
}

#[derive(Clone)]
struct Listed {
    at: Instant,
    who: String,
    v: Value,
}
static LISTED: Mutex<Option<Listed>> = Mutex::new(None);

/// The list, as the Refunds page and "Look and send back" read it.
fn list_json(a: &App, fresh: bool) -> Result<Value> {
    let s = snap(a)?;
    let who = format!("{}|{}", s.balance, s.spec);
    if !fresh
        && let Some(l) = LISTED.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && l.who == who
        && l.at.elapsed() < KEEP
    {
        return Ok(l.v.clone());
    }
    let chain = krypton_swap::btc::connect(&s.spec)?;
    let away = chain.tip().err().map(|e| e.to_string());
    let (mut rows, tip) = rows(&s, chain.as_ref());
    let now = krypton_core::now();
    for r in rows.iter_mut() {
        r.proof = prove(&s, r, tip, now);
    }
    rows.sort_by_key(|r| std::cmp::Reverse((r.block.unwrap_or(u32::MAX), r.time.unwrap_or(0))));
    let sum = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).map(|r| r.sats).sum::<u64>();
    let in_balance =
        sum(&|r| r.state == Where::Balance || (r.state == Where::Mempool && r.at_balance));
    let waiting = sum(&|r| matches!(r.state, Where::Waiting | Where::Due));
    let at_deposits = sum(&|r| matches!(r.state, Where::Deposit | Where::Open));
    let v = json!({
        "network": s.net.to_core_arg(),
        "explorer": refund::explorer(s.net),
        "backend": s.spec.split('@').next_back().unwrap_or(""),
        "balance": s.balance,
        "tip": tip,
        "now": now,
        "away": away,
        "rows": rows,
        "in_balance": in_balance, "in_balance_text": btc(in_balance),
        "waiting": waiting, "waiting_text": btc(waiting),
        "at_deposits": at_deposits, "at_deposits_text": btc(at_deposits),
    });
    *LISTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Listed {
        at: Instant::now(),
        who,
        v: v.clone(),
    });
    Ok(v)
}

#[derive(Deserialize)]
pub struct ListQ {
    #[serde(default)]
    fresh: Option<u8>,
}

pub async fn list(axum::extract::State(app): S, h: HeaderMap, Query(q): Query<ListQ>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || list_json(&a, q.fresh.unwrap_or(0) > 0)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct CheckReq {
    text: String,
}

/// Checks a proof someone sent, a transaction id or an address on the Bitcoin chain this
/// wallet reads. Proofs of anyone's wallet are checked; this wallet's own addresses are
/// named where it is open.
pub async fn check(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<CheckReq>,
) -> Response {
    if let Err(x) = crate::check(&app, &h) {
        return x;
    }
    // A wallet past its lock time names nothing of its own, as if it were locked already.
    let open = crate::check_open(&app, &h).is_ok();
    let a = app.clone();
    match blocking(move || {
        let pasted = refund::read_pasted(&r.text)?;
        let net = crate::swaps::btc_network(&a);
        let chain = krypton_swap::btc::connect(&crate::swaps::backend_spec(&a))?;
        let own = if open { snap(&a).ok() } else { None };
        let who = own.as_ref().map(|s| format!("{}|{}", s.balance, s.spec));
        let label = |addr: &str| -> Option<Value> {
            let s = own.as_ref()?;
            if addr == s.balance {
                Some(json!({"kind": "balance"}))
            } else if let Some(id) = s.contracts.get(addr) {
                Some(json!({"kind": "contract", "swap": id}))
            } else {
                s.deposits
                    .get(addr)
                    .map(|o| json!({"kind": "deposit", "offer": o}))
            }
        };
        Ok(match pasted {
            Pasted::Proof(p) => {
                let rep = refund::check(chain.as_ref(), net, &p);
                json!({"kind": "proof", "proof": p, "report": rep,
                       "mine_to": label(&p.to), "mine_from": label(&p.from)})
            }
            Pasted::Tx(id) => {
                // A transaction of this wallet's own list: its block helps a server that finds
                // confirmed transactions only in their block (Bitcoin Core without -txindex).
                let hint = LISTED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .filter(|l| who.as_deref() == Some(l.who.as_str()))
                    .and_then(|l| {
                        l.v["rows"].as_array()?.iter().find_map(|r| {
                            (r["txid"].as_str() == Some(id.to_string().as_str()))
                                .then(|| r["block"].as_u64().map(|b| b as u32))
                                .flatten()
                        })
                    });
                json!({"kind": "tx", "txid": id.to_string(), "tip": chain.tip().ok(),
                       "indexed": chain.spender_direct(),
                       "tx": refund::look_tx(chain.as_ref(), net, &id, hint, &label)?})
            }
            Pasted::Address(s) => {
                let addr = krypton_swap::engine::btc_address(&s, net)?;
                let mut v = refund::look_address(chain.as_ref(), &addr)?;
                v["mine"] = json!(label(&s));
                json!({"kind": "address", "tip": chain.tip().ok(), "address": v})
            }
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// For "Look and send back": where every bitcoin of the list is that the search did not
/// send (in the balance, in a contract, at a deposit), from a fresh list.
pub(super) fn whereabouts(a: &App) -> Value {
    match list_json(a, true) {
        Ok(v) => {
            let rows: Vec<Value> = v["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| {
                    matches!(
                        r["state"].as_str(),
                        Some("balance" | "waiting" | "due" | "deposit" | "open" | "mempool")
                    )
                })
                .cloned()
                .collect();
            json!({"rows": rows, "balance": v["balance"], "tip": v["tip"],
                   "in_balance": v["in_balance"], "in_balance_text": v["in_balance_text"],
                   "waiting": v["waiting"], "waiting_text": v["waiting_text"],
                   "network": v["network"], "explorer": v["explorer"],
                   "refunds": v["rows"].as_array().map(|r| r.len()).unwrap_or(0)})
        }
        Err(e) => json!({"rows": [], "error": e.to_string()}),
    }
}

/// The deposit numbers "Look and send back" looks through. The browser extension's only
/// when asked (`extension`): this wallet has no record of the extension's offers, and one
/// still open there needs its deposit.
pub(super) fn recover_numbers(st: &State, per_lane: u32, extension: bool) -> Vec<u32> {
    lane_numbers(st, per_lane, extension)
}

/// What "Look and send back" sent, so the list shows it too: the transaction, the deposit
/// address it came from, the address it went to, when.
const RECOVERED_KEY: &str = "btc_recovered";
const RECOVERED_MAX: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Recovered {
    txid: String,
    from: String,
    to: String,
    at: u64,
}

fn recovered(w: &krypton_wallet_core::Wallet) -> Vec<Recovered> {
    w.app_data(RECOVERED_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub(super) fn note_recovered(
    w: &mut krypton_wallet_core::Wallet,
    txid: &str,
    from: &str,
    to: &str,
) {
    let mut v = recovered(w);
    v.push(Recovered {
        txid: txid.into(),
        from: from.into(),
        to: to.into(),
        at: krypton_core::now(),
    });
    if v.len() > RECOVERED_MAX {
        v.drain(..v.len() - RECOVERED_MAX);
    }
    if let Ok(x) = serde_json::to_value(&v) {
        let _ = w.set_app_data(RECOVERED_KEY, x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_code_and_a_sentence() {
        for k in [
            Kind::OfferEnded,
            Kind::OfferCancelled,
            Kind::OfferDown,
            Kind::OfferLeft,
            Kind::OfferOpen,
            Kind::TakeReturned,
            Kind::SwapRefund,
            Kind::LateRefund,
            Kind::ExtraRefund,
            Kind::ContractWaiting,
            Kind::ExtraWaiting,
            Kind::BalanceAdded,
            Kind::BalanceChange,
            Kind::SalePaid,
            Kind::DepositReturned,
            Kind::ContractReturned,
            Kind::Recovered,
        ] {
            assert!(!k.code().is_empty() && k.code().contains(char::is_alphabetic));
            assert!(k.about().ends_with('.'));
        }
        assert_eq!(Kind::SwapRefund.code(), "swap-refund");
    }

    /// Review fix: a proof says that its bitcoin was spent since, and in which transaction,
    /// not where it went then.
    #[test]
    fn a_proof_does_not_say_where_the_bitcoin_went_next() {
        let mut r = Row::new(Kind::SwapRefund, "k".into());
        r.state = Where::Sent;
        r.spent = Some(json!({"txid": "ab".repeat(32), "how": "send",
                              "to": "bcrt1qthenextaddress", "sats": 12_345}));
        let s = state_text(&r, Some(10));
        assert_eq!(
            s,
            format!("Spent since, in transaction {}.", "ab".repeat(32))
        );
        assert!(!s.contains("bcrt1qthenextaddress") && !s.contains("12345"));
    }

    /// "Being sent back" only for a deposit the wallet closed and still watches; one it has
    /// yet to close says when, and one it let be says so.
    #[test]
    fn a_deposit_says_being_sent_back_only_while_it_is() {
        let t = 2_000_000_000;
        let text = |closed: Option<u64>, retry: bool| {
            let mut r = Row::new(Kind::OfferEnded, "k".into());
            r.state = Where::Deposit;
            r.going = going(closed, retry, t);
            state_text(&r, Some(979_850))
        };
        assert_eq!(
            text(Some(t - 60), false),
            "At the deposit address as of Bitcoin block 979850, being sent back."
        );
        let next = "At the deposit address as of Bitcoin block 979850. The wallet sends it back on its next round, while it is open.";
        assert_eq!(text(None, false), next);
        assert_eq!(text(Some(t - FUND_WATCH_SECS - 1), true), next);
        assert!(text(Some(t - FUND_WATCH_SECS - 1), false).contains("Look and send back"));
        let mut r = Row::new(Kind::OfferLeft, "k".into());
        (r.state, r.going) = (Where::Deposit, Going::Swap);
        assert!(state_text(&r, None).contains("its swap pays from here"));
    }

    #[test]
    fn the_numbers_looked_through_cover_the_own_lane_and_every_lane() {
        let st = State {
            lane: Some(5),
            deposits: 4,
            ..Default::default()
        };
        let n = lane_numbers(&st, 3, true);
        for c in 0..7 {
            assert!(n.contains(&(5 + super::super::DEPOSIT_LANES * c)));
        }
        for l in 0..super::super::DEPOSIT_LANES {
            assert!(n.contains(&l) && n.contains(&(EXT_DEPOSITS + l)));
        }
        let mut d = n.clone();
        d.sort_unstable();
        d.dedup();
        assert_eq!(d.len(), n.len(), "no number twice");
    }

    /// "Look and send back" leaves the browser extension's deposits alone unless asked: an
    /// offer still open there needs its deposit, and this wallet knows nothing of it.
    #[test]
    fn the_extensions_deposits_are_swept_only_when_asked() {
        let extension_deposit =
            |d: u32| (EXT_DEPOSITS..krypton_swap::deposit::BALANCE).contains(&d);
        let st = State {
            lane: Some(5),
            deposits: 4,
            ..Default::default()
        };
        let plain = recover_numbers(&st, 3, false);
        assert!(!plain.is_empty());
        assert!(plain.iter().all(|d| !extension_deposit(*d)), "{plain:?}");
        let asked = recover_numbers(&st, 3, true);
        let ext: Vec<u32> = asked
            .iter()
            .copied()
            .filter(|d| extension_deposit(*d))
            .collect();
        assert_eq!(ext.len(), 3 * super::super::DEPOSIT_LANES as usize);
        assert!(ext.contains(&EXT_DEPOSITS));
        assert_eq!(
            asked.iter().filter(|d| !extension_deposit(**d)).count(),
            plain.len(),
            "the desktop's numbers are the same either way"
        );
        assert!(!extension_deposit(krypton_swap::deposit::BALANCE));
        assert!(!extension_deposit(EXT_DEPOSITS - 1));
    }
}
