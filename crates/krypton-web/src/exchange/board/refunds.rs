//! Refunds (1.0.68): every bitcoin of this wallet that came back, or stays in its Bitcoin
//! balance, with where it is now and a proof anyone can check on the Bitcoin chain. The
//! desktop's `board/refunds.rs`; its look at the chain runs as it is, against answers
//! fetched ahead ([`super::super::replay::read`]).

use super::{DEPOSIT_LANES, FUND_WATCH_SECS, State, balance_scripts, load, pays_to, stuck};
use crate::exchange::{Cx, EXT_BALANCE, EXT_DEPOSITS, ExchangeWallet, replay};
use crate::host::Host;
use anyhow::Result;
use krypton_swap::bitcoin::{Address, Network, OutPoint, Script, Transaction, Txid};
use krypton_swap::btc::{BtcChain, Located};
use krypton_swap::deposit;
use krypton_swap::engine::{self, Role, Stage};
use krypton_swap::refund::{self, Pasted, Proof};
use krypton_wallet_core::Wallet;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// How long a list is kept before the Bitcoin server is asked again (unless asked fresh).
const KEEP_MS: u64 = 45_000;
const MAX_LOOKUPS: usize = 80;
const BLOCK_SECS: u64 = 600;
const EXTRAS_BLOCKS: u32 = 2_016;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    OfferEnded,
    OfferCancelled,
    OfferDown,
    OfferLeft,
    OfferOpen,
    TakeReturned,
    SwapRefund,
    LateRefund,
    ExtraRefund,
    ContractWaiting,
    ExtraWaiting,
    BalanceAdded,
    BalanceChange,
    SalePaid,
    DepositReturned,
    ContractReturned,
    Recovered,
}

impl Kind {
    fn code(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Where {
    Balance,
    Sent,
    Address,
    Waiting,
    Due,
    Mempool,
    Deposit,
    Open,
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
    address: String,
    at_balance: bool,
    from: String,
    spends: String,
    spends_block: Option<u32>,
    funding: String,
    funding_block: Option<u32>,
    txid: Option<String>,
    vout: Option<u32>,
    block: Option<u32>,
    time: Option<u64>,
    spent: Option<Value>,
    refund_after: Option<u32>,
    blocks_left: Option<u32>,
    secs_left: Option<u64>,
    watcher: bool,
    running: bool,
    offer: Option<String>,
    swap: Option<String>,
    gnr: Option<u64>,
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
    refund_tx: Option<Txid>,
    presigned: Vec<Txid>,
    extras: Vec<Txid>,
    extras_done: bool,
    late: bool,
}

struct Snap {
    net: Network,
    spec: String,
    balance: String,
    backs: Vec<Back>,
    swaps: Vec<SwapRec>,
    sales: HashMap<Txid, String>,
    deposits: HashMap<String, String>,
    contracts: HashMap<String, String>,
}

fn snap_of(w: &Wallet, net: Network, spec: &str) -> Snap {
    let st: State = load(w);
    let seed = w.swap_seed();
    let balance = deposit::address(seed, EXT_BALANCE, net).to_string();
    let balances = balance_scripts(w);
    let t = krypton_light::clock::now();
    let mut backs = Vec::new();
    for m in &st.offers {
        let Some(f) = m.fund.as_ref() else { continue };
        if f.handed || f.d == EXT_BALANCE || f.d == deposit::BALANCE {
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
            retry: stuck(f, pays_to(&m.btc_address, &balances), t),
            status: f.status.clone(),
        });
    }
    for x in &st.takes {
        let Some(f) = x.fund.as_ref() else { continue };
        if f.d == EXT_BALANCE || f.d == deposit::BALANCE {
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
            retry: stuck(f, pays_to(&x.btc_address, &balances), t),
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
    for d in lane_numbers(&st, 3) {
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
    Snap {
        net,
        spec: spec.to_string(),
        balance,
        backs,
        swaps,
        sales,
        deposits,
        contracts,
    }
}

fn snap<X: ExchangeWallet>(cx: &Cx<'_, X>) -> Result<Snap> {
    let (net, spec) = (cx.net, cx.spec.clone());
    cx.w(|w| Ok(snap_of(w, net, &spec)))
}

/// The deposit numbers to look through: this copy's own lane in full, then the first
/// `per_lane` numbers of every lane, the extension's and the desktop's (the same 24 words
/// in a desktop wallet use those).
fn lane_numbers(st: &State, per_lane: u32) -> Vec<u32> {
    numbers(st, per_lane, true)
}

/// [`lane_numbers`] with or without the desktop's lanes (`other`).
fn numbers(st: &State, per_lane: u32, other: bool) -> Vec<u32> {
    let own = st.lane.into_iter().flat_map(|l| {
        (0..st.deposits.saturating_add(3)).map(move |c| EXT_DEPOSITS + l + DEPOSIT_LANES * c)
    });
    let all = |base: u32| {
        (0..per_lane)
            .flat_map(move |c| (0..DEPOSIT_LANES).map(move |l| base + l + DEPOSIT_LANES * c))
    };
    let desktop = other.then(|| all(0)).into_iter().flatten();
    let mut seen = HashSet::new();
    own.chain(all(EXT_DEPOSITS))
        .chain(desktop)
        .filter(|d| seen.insert(*d))
        .collect()
}

struct Ask<'a> {
    chain: &'a dyn BtcChain,
    net: Network,
    left: usize,
    core: bool,
    tip: Option<u32>,
}

const CORE_SCAN_BLOCKS: u32 = 300;

type TxCache = HashMap<Txid, (Transaction, Option<u32>, Option<u64>)>;

thread_local! {
    static TXS: RefCell<TxCache> = RefCell::new(HashMap::new());
}

impl Ask<'_> {
    fn spend(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
    }
    fn tx(&mut self, id: &Txid, hint: Option<u32>) -> Option<Located> {
        if let Some((tx, block, time)) = TXS.with(|m| m.borrow().get(id).cloned()) {
            return Some(Located {
                tx,
                block,
                time,
                confirmed: Some(true),
            });
        }
        if !self.spend() {
            return None;
        }
        let f = self.chain.find_tx(id, hint).ok()??;
        if f.block.is_some() {
            TXS.with(|m| {
                let mut m = m.borrow_mut();
                if m.len() > 2_000 {
                    m.clear();
                }
                m.insert(*id, (f.tx.clone(), f.block, f.time));
            });
        }
        Some(f)
    }
    fn addr(&self, s: &Script) -> Option<String> {
        Address::from_script(s, self.net)
            .ok()
            .map(|a| a.to_string())
    }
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
        let t = krypton_light::clock::now();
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
    at: u64,
    who: String,
    v: Value,
}

thread_local! {
    static LISTED: RefCell<Option<Listed>> = const { RefCell::new(None) };
}

async fn list_json<X: ExchangeWallet>(cx: &Cx<'_, X>, fresh: bool) -> Result<Value> {
    let s = snap(cx)?;
    let who = format!("{}|{}", s.balance, s.spec);
    let t_ms = cx.x.host().now_ms();
    if !fresh
        && let Some(v) = LISTED.with(|l| {
            l.borrow()
                .as_ref()
                .filter(|l| l.who == who && t_ms.saturating_sub(l.at) < KEEP_MS)
                .map(|l| l.v.clone())
        })
    {
        return Ok(v);
    }
    let away = cx.chain.tip(cx.x).await.err().map(|e| e.to_string());
    let (mut rows, tip) = replay::read(cx.x, &cx.chain, &cx.rp, |chain| rows(&s, chain)).await;
    let now = krypton_light::clock::now();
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
    LISTED.with(|l| {
        *l.borrow_mut() = Some(Listed {
            at: cx.x.host().now_ms(),
            who,
            v: v.clone(),
        })
    });
    Ok(v)
}

pub async fn list<X: ExchangeWallet>(cx: &Cx<'_, X>, fresh: bool) -> Result<Value> {
    list_json(cx, fresh).await
}

#[derive(Deserialize)]
pub struct CheckReq {
    text: String,
}

/// Checks a proof someone sent, a transaction id or an address on the Bitcoin chain this
/// wallet reads. Proofs of anyone's wallet are checked; this wallet's own addresses are
/// named while it is unlocked.
pub async fn check<X: ExchangeWallet>(x: &X, r: CheckReq) -> Result<Value> {
    let cx = Cx::new(x).await?;
    let pasted = refund::read_pasted(&r.text)?;
    let net = cx.net;
    let own = snap(&cx).ok();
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
            let rep = replay::read(cx.x, &cx.chain, &cx.rp, |chain| {
                refund::check(chain, net, &p)
            })
            .await;
            json!({"kind": "proof", "proof": p, "report": rep,
                   "mine_to": label(&p.to), "mine_from": label(&p.from)})
        }
        Pasted::Tx(id) => {
            let hint = LISTED.with(|l| {
                l.borrow()
                    .as_ref()
                    .filter(|l| who.as_deref() == Some(l.who.as_str()))
                    .and_then(|l| {
                        l.v["rows"].as_array()?.iter().find_map(|r| {
                            (r["txid"].as_str() == Some(id.to_string().as_str()))
                                .then(|| r["block"].as_u64().map(|b| b as u32))
                                .flatten()
                        })
                    })
            });
            let tip = cx.chain.tip(cx.x).await.ok();
            let tx = replay::read(cx.x, &cx.chain, &cx.rp, |chain| {
                refund::look_tx(chain, net, &id, hint, &label)
            })
            .await?;
            json!({"kind": "tx", "txid": id.to_string(), "tip": tip,
                   "indexed": cx.chain.spender_direct(), "tx": tx})
        }
        Pasted::Address(s) => {
            let addr = krypton_swap::engine::btc_address(&s, net)?;
            let mut v = replay::read(cx.x, &cx.chain, &cx.rp, |chain| {
                refund::look_address(chain, &addr)
            })
            .await?;
            v["mine"] = json!(label(&s));
            let tip = cx.chain.tip(cx.x).await.ok();
            json!({"kind": "address", "tip": tip, "address": v})
        }
    })
}

/// For "Look and send back": where every bitcoin of the list is that the search did not
/// send, from a fresh list.
pub(super) async fn whereabouts<X: ExchangeWallet>(cx: &Cx<'_, X>) -> Value {
    match list_json(cx, true).await {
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

/// The deposit numbers "Look and send back" looks through: the extension's own, and the
/// desktop's of the same 24 words only when asked (`other`): an open offer of the desktop
/// wallet may still need what is at those addresses. Never a balance.
pub(super) fn recover_numbers(st: &State, per_lane: u32, other: bool) -> Vec<u32> {
    numbers(st, per_lane, other)
        .into_iter()
        .filter(|d| *d != EXT_BALANCE && *d != deposit::BALANCE)
        .collect()
}

const RECOVERED_KEY: &str = "btc_recovered";
const RECOVERED_MAX: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Recovered {
    txid: String,
    from: String,
    to: String,
    at: u64,
}

fn recovered(w: &Wallet) -> Vec<Recovered> {
    w.app_data(RECOVERED_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub(super) fn note_recovered(w: &mut Wallet, txid: &str, from: &str, to: &str) {
    let mut v = recovered(w);
    v.push(Recovered {
        txid: txid.into(),
        from: from.into(),
        to: to.into(),
        at: krypton_light::clock::now(),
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
    fn the_numbers_looked_through_cover_both_ranges() {
        let st = State {
            lane: Some(5),
            deposits: 4,
            ..Default::default()
        };
        let n = lane_numbers(&st, 3);
        for c in 0..7 {
            assert!(n.contains(&(EXT_DEPOSITS + 5 + DEPOSIT_LANES * c)));
        }
        for l in 0..DEPOSIT_LANES {
            assert!(n.contains(&l) && n.contains(&(EXT_DEPOSITS + l)));
        }
        let mut d = n.clone();
        d.sort_unstable();
        d.dedup();
        assert_eq!(d.len(), n.len(), "no number twice");
    }
}
