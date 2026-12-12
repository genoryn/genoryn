//! The offer board from the wallet's side: publish and take offers, and let the wallets
//! pass the three swap codes through the board's sealed mailboxes by themselves. Also
//! reports completed swaps for the market price and caches that price.
//!
//! The desktop's `board.rs`, step for step; the records are the desktop's (`board` in the
//! wallet's application data), so a wallet carries them between the two.

use super::{Cx, EXT_BALANCE, EXT_DEPOSITS, ExchangeWallet, PUBLIC_NODE, btc_text, now};
use crate::host::Host;
use anyhow::{Context, Result, anyhow, bail, ensure};
use krypton_core::Network;
use krypton_core::emission::{format_amount, parse_amount};
use krypton_swap::bitcoin::{Amount, Denomination, ScriptBuf};
use krypton_swap::board::{self, MAX_OFFER_SATS, Note, Offer, Side, Trade, offer_key};
use krypton_swap::deposit;
use krypton_swap::engine::{self, Msg, Role, Stage};
use krypton_wallet_core::Wallet;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;

mod quick;
mod refunds;
use quick::{advance_quick, end_promises, list_rests, part_answers};
pub use quick::{btc_info, btc_send, btc_speedup, quote as quick_quote, start as quick_start};
pub use refunds::{check as refunds_check, list as refunds_list};

const STORE_KEY: &str = "board";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MyOffer {
    n: u32,
    offer: Offer,
    cancel_secret: String,
    btc_address: String,
    taken: bool,
    cancelled: bool,
    #[serde(default)]
    republished: bool,
    #[serde(default)]
    pending_sent: bool,
    #[serde(default)]
    pending_cleared: bool,
    #[serde(default)]
    pending_at: u64,
    #[serde(default)]
    reserve: Option<Reserve>,
    #[serde(default)]
    funded_sent: bool,
    #[serde(default)]
    fund: Option<Fund>,
    #[serde(default)]
    prepaid_only: bool,
    #[serde(default)]
    follow: Option<Follow>,
    #[serde(default)]
    was: Vec<String>,
    #[serde(default)]
    auto: Option<AutoCfg>,
    #[serde(default)]
    part: Option<(u64, u64)>,
    #[serde(default)]
    rest_deposit: Option<u32>,
    #[serde(default)]
    rest_done: bool,
    #[serde(default)]
    promise: Option<(String, String)>,
    #[serde(default)]
    stopped: Option<String>,
}

/// A Quick Swap offer's setting: the least GNR one part may be for, and the group of
/// offers it was published with.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct AutoCfg {
    min: u64,
    group: String,
}

/// An offer that follows the market (1.0.44): see the desktop's `Follow`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Follow {
    limit: f64,
    #[serde(default)]
    at: u64,
    #[serde(default)]
    moves: u32,
    #[serde(default)]
    margin: f64,
    #[serde(default)]
    trigger: Option<f64>,
}

const FOLLOW_MAX_MARGIN: f64 = 0.25;

fn triggered(side: Side, f: &Follow, market: f64) -> bool {
    f.trigger.is_some_and(|t| match side {
        Side::SellGnr => market <= t,
        Side::BuyGnr => market >= t,
    })
}

const FOLLOW_EVERY_SECS: u64 = 10 * 60;
const FOLLOW_MIN_MOVE: f64 = 0.01;
const FOLLOW_MAX_STEP: f64 = 0.05;
const FOLLOW_MIN_SWAPS: u64 = 1;

fn market_price(m: &Value) -> Option<f64> {
    let p = m["price"].as_f64()?;
    (m["priced"].as_u64().unwrap_or(0) >= FOLLOW_MIN_SWAPS && p.is_finite() && p > 0.0).then_some(p)
}

fn follow_price(side: Side, f: &Follow, market: f64) -> f64 {
    within_limit(side, f, market * (1.0 + f.margin))
}

fn within_limit(side: Side, f: &Follow, price: f64) -> f64 {
    match side {
        Side::SellGnr => price.max(f.limit),
        Side::BuyGnr => price.min(f.limit),
    }
}

fn amounts_at(side: Side, gnr: u64, sats: u64, price: f64) -> Option<(u64, u64)> {
    if !(price.is_finite() && price > 0.0) {
        return None;
    }
    let (g, s) = match side {
        Side::SellGnr => (gnr as f64, (gnr as f64 / 1e8 * price).round()),
        Side::BuyGnr => ((sats as f64 / price * 1e8).round(), sats as f64),
    };
    let ok = g > (2 * krypton_wallet_core::DEFAULT_FEE) as f64
        && g < 2.1e15
        && s >= 10_000.0
        && s <= board::MAX_OFFER_SATS as f64;
    ok.then_some((g as u64, s as u64))
}

fn follow_target(o: &Offer, f: &Follow, market: f64) -> Option<(u64, u64)> {
    let at = o.price();
    if !(at.is_finite() && at > 0.0) {
        return None;
    }
    let want = market * (1.0 + f.margin);
    let step = want.clamp(at * (1.0 - FOLLOW_MAX_STEP), at * (1.0 + FOLLOW_MAX_STEP));
    let to = within_limit(o.side, f, step);
    if (to - at).abs() / at < FOLLOW_MIN_MOVE {
        return None;
    }
    amounts_at(o.side, o.gnr, o.sats, to).filter(|x| *x != (o.gnr, o.sats))
}

/// Moves the prices of this wallet's following offers to the market.
async fn follow_market<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &mut State) {
    let Some(market) = market_price(&cached_market()["market"]) else {
        return;
    };
    let t = now();
    let every = if cx.x.network() == Network::Devnet {
        20
    } else {
        FOLLOW_EVERY_SECS
    };
    for m in st.offers.iter_mut() {
        let Some(f) = m.follow.clone() else { continue };
        if m.taken || m.cancelled || m.offer.expires <= t + 900 {
            continue;
        }
        if triggered(m.offer.side, &f, market) {
            let why = format!(
                "Taken off the board by itself: the market price reached your trigger price of {} BTC per GNR.",
                btc_text(f.trigger.unwrap_or_default().round() as u64)
            );
            if take_down(cx, m, &why).await.is_ok() {
                m.stopped = Some(why);
            }
            continue;
        }
        if f.at + every > t {
            continue;
        }
        let listed = m
            .reserve
            .as_ref()
            .is_none_or(|r| r.posted && !r.released && r.cm.is_some())
            && m.fund
                .as_ref()
                .is_none_or(|x| x.posted && x.closed.is_none() && !x.handed);
        if !listed {
            continue;
        }
        let Some((gnr, sats)) = follow_target(&m.offer, &f, market) else {
            continue;
        };
        let secret: [u8; 32] = rand::random();
        let next = Offer {
            id: hex::encode(rand::random::<[u8; 16]>()),
            gnr,
            sats,
            cancel: board::cancel_hash(&secret),
            nonce: 0,
            ..m.offer.clone()
        };
        if m.reserve.is_none() && m.fund.is_none() {
            continue;
        }
        let down = json!({"id": m.offer.id, "secret": m.cancel_secret});
        if cx.post("/v1/swap/offers/cancel", &down).await.is_err() {
            continue;
        }
        let moving = "Following the market: publishing at the new price.";
        if let Some(r) = m.reserve.as_mut() {
            if let Some(cm) = r.note() {
                let id = next.id.clone();
                let _ = cx.w(|w| w.hold(cm, &id));
            }
            r.posted = false;
            r.last_try = 0;
            r.tries = 0;
            r.status = moving.into();
        }
        if let Some(x) = m.fund.as_mut() {
            x.posted = false;
            x.marked = false;
            x.last_check = 0;
            x.tries = 0;
            x.status = moving.into();
        }
        m.was.push(std::mem::replace(&mut m.offer, next).id);
        if m.was.len() > 50 {
            m.was.remove(0);
        }
        m.cancel_secret = hex::encode(secret);
        m.follow = Some(Follow {
            at: t,
            moves: f.moves + 1,
            ..f
        });
        advance(cx, m).await;
        advance_buy(cx, m).await;
    }
}

/// The bitcoin behind a buy offer, at an address of this wallet's own made for the offer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Fund {
    d: u32,
    address: String,
    need: u64,
    #[serde(default)]
    since: u64,
    #[serde(default)]
    seen: u64,
    #[serde(default)]
    confirmed: u64,
    #[serde(default)]
    posted: bool,
    #[serde(default)]
    marked: bool,
    #[serde(default)]
    status: String,
    #[serde(default)]
    last_check: u64,
    #[serde(default)]
    tries: u32,
    #[serde(default)]
    reposts: u32,
    #[serde(default)]
    closed: Option<u64>,
    #[serde(default)]
    handed: bool,
    #[serde(default)]
    returned: Vec<String>,
    #[serde(default)]
    from_balance: bool,
    /// Tries to send back what was still at the address after its watch (see [`stuck`]).
    #[serde(default)]
    stuck_tries: u32,
}

enum Pay {
    Selling,
    Deposit,
    Reuse(Fund),
}

const FUND_WATCH_SECS: u64 = 3 * 24 * 3600;
/// After that, a deposit that goes back to a balance and still held at least this much
/// when last looked at (less may not pay for its own transaction) is tried again: after a
/// pause that doubles from an hour up to a day, at most `STUCK_TRIES` times, for at most
/// `STUCK_SECS`, and at most `STUCK_PER_ROUND` deposits in one round.
const STUCK_MIN_SATS: u64 = deposit::MIN_FEE_RESERVE;
const STUCK_RETRY_SECS: u64 = 3600;
const STUCK_RETRY_MAX_SECS: u64 = 24 * 3600;
const STUCK_TRIES: u32 = 40;
const STUCK_SECS: u64 = 30 * 24 * 3600;
const STUCK_PER_ROUND: usize = 3;

/// The extension's balance, or the desktop's of the same 24 words: never swept.
fn is_balance(d: u32) -> bool {
    d == EXT_BALANCE || d == deposit::BALANCE
}

/// The scripts of both balances (the same on every Bitcoin network).
fn balance_scripts(w: &Wallet) -> [ScriptBuf; 2] {
    [EXT_BALANCE, deposit::BALANCE].map(|d| {
        deposit::address(w.swap_seed(), d, krypton_swap::bitcoin::Network::Bitcoin).script_pubkey()
    })
}

/// Whether `address` pays to one of `scripts`.
fn pays_to(address: &str, scripts: &[ScriptBuf]) -> bool {
    use krypton_swap::bitcoin::{Address, address::NetworkUnchecked};
    address
        .trim()
        .parse::<Address<NetworkUnchecked>>()
        .is_ok_and(|a| scripts.contains(&a.assume_checked().script_pubkey()))
}

/// A buy offer that ran its time with its deposit still open: the next round closes it.
fn ran_out(m: &MyOffer, t: u64) -> bool {
    !m.taken
        && !m.cancelled
        && m.offer.expires <= t
        && m.fund
            .as_ref()
            .is_some_and(|f| f.closed.is_none() && !f.handed)
}

/// A purchase called off before its swap started (the seller's wallet said the offer is
/// gone) with its deposit still open: the next round closes it.
fn called_off(x: &MyTake) -> bool {
    x.gone
        && x.swap_id.is_none()
        && x.fund
            .as_ref()
            .is_some_and(|f| f.closed.is_none() && !is_balance(f.d))
}

/// A closed deposit past its watch that still held bitcoin when last looked at and goes
/// back to a balance of this wallet (`to_balance`), while it is tried again.
fn stuck(f: &Fund, to_balance: bool, t: u64) -> bool {
    to_balance
        && !f.handed
        && !is_balance(f.d)
        && f.seen >= STUCK_MIN_SATS
        && f.stuck_tries < STUCK_TRIES
        && f.closed.is_some_and(|at| {
            let end = at + FUND_WATCH_SECS;
            end <= t && t <= end + STUCK_SECS
        })
}

/// The pause before the next try of a stuck deposit.
fn stuck_wait(f: &Fund) -> u64 {
    (STUCK_RETRY_SECS << f.stuck_tries.min(5)).min(STUCK_RETRY_MAX_SECS)
}

/// Closes the deposits of buy offers that ran their time and of purchases called off: from
/// then on what is at them goes back. A deposit that goes back to an address its owner gave
/// is closed as of when it ended, so one that ended long ago is not sent there by itself now
/// ("Look and send back" lets its owner choose).
fn end_ran_out(st: &mut State, t: u64, balances: &[ScriptBuf]) {
    for m in st.offers.iter_mut().filter(|m| ran_out(m, t)) {
        close_fund(
            m,
            false,
            "The offer ran its time without a seller. Your bitcoin is sent back to you.",
        );
        if !pays_to(&m.btc_address, balances)
            && let Some(f) = m.fund.as_mut()
        {
            let ended = m.offer.expires.min(t);
            f.closed = Some(ended);
            if ended + FUND_WATCH_SECS <= t {
                f.status = LEFT_TO_LOOK.into();
            }
        }
    }
    for x in st.takes.iter_mut().filter(|x| called_off(x)) {
        let ended = if pays_to(&x.btc_address, balances) {
            t
        } else {
            x.ended.max(x.at).min(t)
        };
        if let Some(f) = x.fund.as_mut() {
            f.closed = Some(ended);
            f.last_check = 0;
            f.status = if ended + FUND_WATCH_SECS <= t {
                LEFT_TO_LOOK
            } else {
                "The purchase was called off before it started. What is at its deposit address is sent back to you."
            }
            .into();
        }
    }
}

/// The status of a deposit closed as of long ago, to an address its owner gave.
const LEFT_TO_LOOK: &str =
    "The wallet no longer sends this bitcoin back by itself; \"Look and send back\" can try.";

/// Whether this wallet's buy offer `m` can still be taken at `t`.
fn takeable(m: &MyOffer, t: u64) -> bool {
    !m.taken
        && !m.cancelled
        && m.offer.expires > t
        && m.fund.as_ref().is_none_or(|f| f.closed.is_none())
}

/// Deposit numbers that a swap still running pays from or leaves change at.
fn held_by_swaps(w: &Wallet) -> std::collections::HashSet<u32> {
    engine::load(w)
        .iter()
        .filter(|s| !s.stage.finished())
        .flat_map(|s| [s.fund, s.change_to])
        .flatten()
        .collect()
}

/// Deposit numbers come in lanes: number = base + lane + `DEPOSIT_LANES` × count (the
/// desktop counts from 0, the extension from [`EXT_DEPOSITS`]).
const DEPOSIT_LANES: u32 = 64;

/// The number of a fresh deposit address of the extension. An address that has been paid
/// before belongs to another copy of this wallet and is passed over.
async fn next_deposit<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &mut State) -> u32 {
    let lane = *st
        .lane
        .get_or_insert_with(|| rand::random::<u32>() % DEPOSIT_LANES);
    loop {
        let d = EXT_DEPOSITS + lane + DEPOSIT_LANES * st.deposits;
        st.deposits += 1;
        let used = match cx.deposit_address(d) {
            Ok(a) => cx
                .chain
                .outputs(cx.x, &a)
                .await
                .map(|v| !v.is_empty())
                .unwrap_or(false),
            Err(_) => false,
        };
        if !used || st.deposits >= 100_000 {
            return d;
        }
    }
}

/// Deposit numbers that an offer, a purchase or a swap still needs, and both balances
/// (the extension's, and the desktop's of the same 24 words, which "Look and send back"
/// must never empty).
fn deposits_in_use(w: &Wallet, st: &State) -> std::collections::HashSet<u32> {
    st.offers
        .iter()
        .filter_map(|m| m.fund.as_ref())
        .filter(|f| f.closed.is_none() && !f.handed)
        .chain(
            st.takes
                .iter()
                .filter_map(|x| x.fund.as_ref())
                .filter(|f| f.closed.is_none()),
        )
        .map(|f| f.d)
        .chain(held_by_swaps(w))
        .chain(
            st.offers
                .iter()
                .filter(|m| !m.rest_done)
                .filter_map(|m| m.rest_deposit),
        )
        .chain([EXT_BALANCE, deposit::BALANCE])
        .collect()
}

fn fresh_n(st: &State) -> u32 {
    loop {
        let n = rand::random::<u32>() % 0x7000_0000 + 0x8000_0000;
        let used = st.offers.iter().any(|o| o.n == n)
            || st.takes.iter().any(|x| x.n == n)
            || st.links.iter().any(|l| l.n == n);
        if !used {
            return n;
        }
    }
}

/// The GNR behind a sell offer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Reserve {
    #[serde(default)]
    cm: Option<String>,
    #[serde(default)]
    txid: Option<String>,
    #[serde(default)]
    posted: bool,
    #[serde(default)]
    status: String,
    #[serde(default)]
    merges: u32,
    #[serde(default)]
    tries: u32,
    #[serde(default)]
    reposts: u32,
    #[serde(default)]
    last_try: u64,
    #[serde(default)]
    released: bool,
    #[serde(default)]
    free_at: Option<u64>,
    #[serde(default)]
    listed: u64,
}

pub const CANCEL_HOLD_SECS: u64 = 24 * 3600;
pub const COMMIT_SECS: u64 = 7 * 24 * 3600;

fn commit_until(r: &Reserve, expires: u64, t: u64) -> Option<u64> {
    let until = if r.listed > 0 {
        r.listed + COMMIT_SECS
    } else if r.posted {
        (t + CANCEL_HOLD_SECS).min(expires)
    } else {
        return None;
    };
    (until > t).then_some(until)
}

fn commit_text(until: Option<u64>) -> &'static str {
    if until.is_some() {
        "Its GNR can go into a new offer now; it can be sent again 7 days after the offer was published."
    } else {
        "Its GNR is free again."
    }
}

const TAKE_ANSWER_SECS: u64 = 10 * 60;
const ASIDE_FEE: u64 = krypton_wallet_core::DEFAULT_FEE;

fn h32(s: &str) -> Option<krypton_core::Hash32> {
    hex::decode(s).ok()?.try_into().ok()
}

impl Reserve {
    fn note(&self) -> Option<krypton_core::Hash32> {
        self.cm.as_deref().and_then(h32)
    }
}

/// Frees GNR that is set aside for an offer that is over.
pub fn reconcile_holds(w: &mut Wallet) {
    let holds: Vec<_> = w
        .holds()
        .into_iter()
        .filter(|h| h.until.is_none())
        .collect();
    if holds.is_empty() {
        return;
    }
    let mut st = load(w);
    let swaps = engine::load(w);
    let t = now();
    let mut changed = false;
    for h in holds {
        let runs = st
            .links
            .iter()
            .filter(|l| l.offer == h.tag)
            .filter_map(|l| swaps.iter().find(|s| s.id == l.swap_id))
            .any(|s| !s.stage.finished());
        let mut m = st.offers.iter_mut().find(|m| m.offer.id == h.tag);
        let over = match held_for(m.as_deref(), runs, t) {
            Held::Keep => continue,
            Held::Free => false,
            Held::Over => true,
        };
        let mut until = None;
        if let Some(m) = m.as_mut() {
            let (expires, taken) = (m.offer.expires, m.taken);
            if let Some(r) = m.reserve.as_mut() {
                until = commit_until(r, expires, t);
                if over {
                    r.released = true;
                    r.free_at = until;
                    if !taken {
                        r.status = format!("The offer ran its time. {}", commit_text(until));
                    }
                    changed = true;
                }
            }
        }
        let _ = w.release(&h.cm, until);
    }
    if changed {
        let _ = save(w, &st);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Held {
    Keep,
    Free,
    Over,
}

fn held_for(m: Option<&MyOffer>, swap_runs: bool, t: u64) -> Held {
    match m {
        None => Held::Free,
        Some(m) if m.cancelled || m.reserve.as_ref().is_none_or(|r| r.released) => Held::Free,
        Some(m) if m.taken => {
            if swap_runs {
                Held::Keep
            } else {
                Held::Over
            }
        }
        Some(m) if m.offer.expires <= t => Held::Over,
        Some(_) => Held::Keep,
    }
}

fn reserve_ready(w: &Wallet, r: &Reserve) -> bool {
    r.note()
        .and_then(|cm| w.note(&cm).cloned())
        .is_some_and(|n| n.position.is_some() && n.pending_spend.is_none())
}

const PENDING_REFRESH_SECS: u64 = 10 * 60;

async fn announce_pending<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    m: &MyOffer,
    funded: bool,
) -> Result<()> {
    let mut body =
        json!({"id": m.offer.id, "offer": m.offer, "secret": m.cancel_secret, "funded": funded});
    if let Some((g, s)) = m.part {
        body["part"] = json!({"id": m.offer.id, "gnr": g, "sats": s});
    }
    cx.post("/v1/swap/progress", &body).await.map(|_| ())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MyTake {
    n: u32,
    offer: Offer,
    btc_address: String,
    swap_id: Option<String>,
    gone: bool,
    #[serde(default)]
    fund: Option<Fund>,
    #[serde(default)]
    at: u64,
    #[serde(default)]
    ended: u64,
    #[serde(default)]
    why: String,
    #[serde(default)]
    part: Option<(u64, u64)>,
    #[serde(default)]
    quick: Option<String>,
    #[serde(default)]
    promise: Option<(String, String)>,
}

impl MyTake {
    fn amounts(&self) -> (u64, u64) {
        self.part.unwrap_or((self.offer.gnr, self.offer.sats))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct QuickOrder {
    id: String,
    buying: bool,
    want: board::Want,
    limit: f64,
    created: u64,
    takes: Vec<u32>,
    tried: Vec<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    last_plan: u64,
    /// One offer the user picked: exactly that one part, never topped up or replaced.
    #[serde(default)]
    picked: bool,
}

const QUICK_FILL_SECS: u64 = 10 * 60;
const QUICK_ANSWER_SECS: u64 = 2 * 60;
const PART_ANSWER_SECS: u64 = 3 * 60;
pub const QUICK_SLIP: f64 = 0.01;
const TAKE_FUND_SECS: u64 = 2 * 3600;
const TAKE_START_SECS: u64 = 6 * 3600;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Link {
    swap_id: String,
    offer: String,
    n: u32,
    peer: String,
    sent: Vec<String>,
    #[serde(default)]
    gone_sent: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct State {
    next: u32,
    #[serde(default)]
    deposits: u32,
    #[serde(default)]
    lane: Option<u32>,
    offers: Vec<MyOffer>,
    takes: Vec<MyTake>,
    links: Vec<Link>,
    seen: Vec<String>,
    reported: Vec<String>,
    #[serde(default)]
    report_tries: Vec<(String, u64, u32)>,
    #[serde(default)]
    device: String,
    #[serde(default)]
    mirror: Vec<Mirrored>,
    #[serde(default)]
    mirror_sent: Vec<(String, String)>,
    #[serde(default)]
    mirror_beat: u64,
    #[serde(default)]
    quick: Vec<QuickOrder>,
}

// One wallet on several computers (the extension is one more copy): every copy reports its
// swaps to a mailbox on the board that only copies of this wallet can find and read.

const MIRROR_N: u32 = 0xF000_0001;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Mirrored {
    device: String,
    at: u64,
    swap: engine::Swap,
    #[serde(default)]
    link: Option<Link>,
}

#[derive(Serialize, Deserialize)]
struct MirrorMsg {
    device: String,
    at: u64,
    #[serde(default)]
    swap: Option<engine::Swap>,
    #[serde(default)]
    link: Option<Link>,
    tag: String,
}

fn mirror_tag(w: &Wallet, m: &MirrorMsg) -> String {
    let body = serde_json::to_vec(&(&m.device, m.at, &m.swap, &m.link)).unwrap_or_default();
    hex::encode(krypton_crypto::hash::tagged_parts(
        "Krypton/board/mirror/v1",
        &[w.swap_seed().as_slice(), &body],
    ))
}

fn mirror_digest(s: &engine::Swap) -> String {
    format!(
        "{:?}|{}|{}|{}|{}",
        s.stage,
        s.deposit.is_some(),
        s.lock_cm.is_some(),
        s.btc_spend.is_some(),
        s.paid_tx.is_some()
    )
}

async fn mirror_post<X: ExchangeWallet>(cx: &Cx<'_, X>, mut m: MirrorMsg) -> Result<()> {
    let env = cx.w(|w| {
        let key = key_of(w, MIRROR_N);
        m.tag = mirror_tag(w, &m);
        board::seal(key.public(), &key, &serde_json::to_vec(&m)?)
    })?;
    cx.post("/v1/swap/inbox", &env).await?;
    Ok(())
}

async fn mirror_publish<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &mut State, swaps: &[engine::Swap]) {
    let t = now();
    if st.device.is_empty() {
        st.device = hex::encode(rand::random::<[u8; 8]>());
    }
    let mut sent = 0;
    for s in swaps {
        let d = mirror_digest(s);
        let known = st.mirror_sent.iter().position(|(id, _)| *id == s.id);
        if known.is_some_and(|i| st.mirror_sent[i].1 == d)
            || (known.is_none() && s.stage.finished())
        {
            continue;
        }
        if sent >= 3 {
            break;
        }
        let mut copy = s.clone();
        copy.log.clear();
        let msg = MirrorMsg {
            device: st.device.clone(),
            at: t,
            swap: Some(copy),
            link: st.links.iter().find(|l| l.swap_id == s.id).cloned(),
            tag: String::new(),
        };
        if mirror_post(cx, msg).await.is_err() {
            break;
        }
        match known {
            Some(i) => st.mirror_sent[i].1 = d,
            None => st.mirror_sent.push((s.id.clone(), d)),
        }
        sent += 1;
    }
    if swaps.iter().any(|s| !s.stage.finished()) && st.mirror_beat + 3600 < t {
        let beat = MirrorMsg {
            device: st.device.clone(),
            at: t,
            swap: None,
            link: None,
            tag: String::new(),
        };
        if mirror_post(cx, beat).await.is_ok() {
            st.mirror_beat = t;
        }
    }
    let n = st.mirror_sent.len();
    if n > 300 {
        st.mirror_sent.drain(..n - 300);
    }
}

thread_local! {
    static MIRROR_LAST: RefCell<std::collections::HashMap<String, u64>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Reads what other copies of this wallet reported, at most every two minutes.
pub async fn mirror_read<X: ExchangeWallet>(cx: &Cx<'_, X>) {
    let Ok(who) = cx.w(|w| Ok(w.address().short())) else {
        return;
    };
    let t_ms = cx.x.host().now_ms();
    let fresh = MIRROR_LAST.with(|m| {
        let mut m = m.borrow_mut();
        if m.get(&who)
            .is_some_and(|at| t_ms.saturating_sub(*at) < 120_000)
        {
            return true;
        }
        m.insert(who, t_ms);
        false
    });
    if fresh {
        return;
    }
    let Ok(inbox) = cx.w(|w| Ok(board::inbox_of(key_of(w, MIRROR_N).public()))) else {
        return;
    };
    let Ok(v) = cx.get(&format!("/v1/swap/inbox/{inbox}")).await else {
        return;
    };
    let _ = cx.w(|w| {
        let key = key_of(w, MIRROR_N);
        let mut st = load(w);
        let t = now();
        let mut changed = false;
        if st.device.is_empty() {
            st.device = hex::encode(rand::random::<[u8; 8]>());
            changed = true;
        }
        for m in v["messages"].as_array().cloned().unwrap_or_default() {
            let Some(data) = m["data"].as_str() else {
                continue;
            };
            let id = hash(data);
            if st.seen.contains(&id) {
                continue;
            }
            st.seen.push(id);
            changed = true;
            let Ok((_, body)) = board::open(&key, data) else {
                continue;
            };
            let Ok(msg) = serde_json::from_slice::<MirrorMsg>(&body) else {
                continue;
            };
            if msg.tag != mirror_tag(w, &msg) || msg.device == st.device || msg.at > t + 600 {
                continue;
            }
            let Some(s) = msg.swap else { continue };
            let new = Mirrored {
                device: msg.device,
                at: msg.at,
                swap: s,
                link: msg.link,
            };
            match st.mirror.iter_mut().find(|x| x.swap.id == new.swap.id) {
                Some(x) if x.at <= new.at => *x = new,
                Some(_) => {}
                None => st.mirror.push(new),
            }
        }
        let local: std::collections::HashSet<String> =
            engine::load(w).into_iter().map(|s| s.id).collect();
        let before = st.mirror.len();
        st.mirror
            .retain(|x| !local.contains(&x.swap.id) && x.at + 7 * 24 * 3600 > t);
        let n = st.mirror.len();
        if n > 50 {
            st.mirror.drain(..n - 50);
        }
        if changed || st.mirror.len() != before {
            let _ = save(w, &st);
        }
        Ok(())
    });
}

/// Swaps of this wallet that run on another computer, and the numbers of those in which
/// this wallet sells.
pub fn mirrored(w: &Wallet) -> (Vec<Value>, Vec<u32>) {
    let st = load(w);
    let t = now();
    let local: std::collections::HashSet<String> =
        engine::load(w).into_iter().map(|s| s.id).collect();
    let list: Vec<&Mirrored> = st
        .mirror
        .iter()
        .filter(|m| !local.contains(&m.swap.id))
        .filter(|m| !m.swap.stage.finished() || m.at + 24 * 3600 > t)
        .collect();
    let sells = list
        .iter()
        .filter(|m| m.swap.role == Role::GnrSeller)
        .map(|m| m.swap.index)
        .collect();
    let v = list
        .iter()
        .rev()
        .take(20)
        .map(|m| {
            let s = &m.swap;
            json!({
                "id": s.id, "role": s.role, "stage": s.stage, "status": s.status,
                "finished": s.stage.finished(),
                "gnr_text": format_amount(s.gnr), "btc_text": btc_text(s.sats),
                "age": t.saturating_sub(m.at),
                "device": m.device.chars().take(6).collect::<String>(),
            })
        })
        .collect();
    (v, sells)
}

fn adopt_swap(w: &mut Wallet, id: &str) -> Result<()> {
    let mut st = load(w);
    let i = st
        .mirror
        .iter()
        .position(|x| x.swap.id == id)
        .context("this swap is not known from another computer")?;
    ensure!(!st.mirror[i].swap.stage.finished(), "this swap is over");
    let mut swaps = engine::load(w);
    ensure!(
        !swaps
            .iter()
            .any(|s| s.id == id || s.index == st.mirror[i].swap.index),
        "this wallet already has this swap"
    );
    let m = st.mirror.remove(i);
    let mut s = m.swap;
    s.log
        .push((now(), "Carried on at this computer.".to_string()));
    swaps.push(s);
    engine::save(w, &swaps)?;
    if let Some(l) = m.link
        && !st.links.iter().any(|x| x.swap_id == l.swap_id)
    {
        st.links.push(l);
    }
    save(w, &st)
}

#[derive(Deserialize)]
pub struct AdoptReq {
    id: String,
    #[serde(default)]
    password: String,
}

pub async fn adopt<X: ExchangeWallet>(cx: &Cx<'_, X>, r: AdoptReq) -> Result<Value> {
    confirm(cx, &r.password).await?;
    cx.w(|_| Ok(()))?;
    cx.require_active()?;
    cx.w(|w| adopt_swap(w, &r.id))?;
    cx.save().await?;
    Ok(json!({"ok": true}))
}

fn load(w: &Wallet) -> State {
    w.app_data(STORE_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn save(w: &mut Wallet, s: &State) -> Result<()> {
    w.set_app_data(STORE_KEY, serde_json::to_value(s)?)
}

async fn store<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &State) -> Result<()> {
    cx.w(|w| save(w, st))?;
    cx.save().await
}

fn swap_id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

/// The password check of every action that commits or pays.
pub(super) async fn confirm<X: ExchangeWallet>(cx: &Cx<'_, X>, password: &str) -> Result<()> {
    ensure!(!password.is_empty(), "confirm with this wallet's password");
    cx.w(|_| Ok(()))?;
    cx.x.confirm_password(password).await
}

async fn send_note<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    to_key_hex: &str,
    from: &krypton_crypto::kem::SecretKey,
    note: &Note,
) -> Result<()> {
    let to = krypton_crypto::kem::PublicKey::from_bytes(&hex::decode(to_key_hex)?)?;
    let env = board::seal(&to, from, &serde_json::to_vec(note)?)?;
    cx.post("/v1/swap/inbox", &env).await?;
    Ok(())
}

thread_local! {
    /// Market price and BTC/USD, and when they were fetched (milliseconds of the host's
    /// clock).
    static MARKET: RefCell<(Option<u64>, Value)> = const { RefCell::new((None, Value::Null)) };
}

pub fn cached_market() -> Value {
    MARKET.with(|m| m.borrow().1.clone())
}

/// Refreshes the cached market (at most once a minute). BTC/USD through genoryn.io on
/// mainnet (it fetches mempool.space prices, so this wallet's address is not shown to a
/// third party), mempool.space directly if that fails; a test network shows none.
pub async fn refresh_market<X: ExchangeWallet>(cx: &Cx<'_, X>) {
    let t = cx.x.host().now_ms();
    if MARKET.with(|m| m.borrow().0.is_some_and(|at| t.saturating_sub(at) < 60_000)) {
        return;
    }
    let mut v = cx.get("/v1/swap/market").await.unwrap_or(Value::Null);
    if cx.x.network() == Network::Mainnet {
        let price = |u: String| async move {
            super::http::get_url(cx.x, &u)
                .await
                .filter(|p| p["USD"].is_number())
        };
        let p = match price(format!("{PUBLIC_NODE}/v1/btc-price")).await {
            Some(p) => Some(p),
            None => price("https://mempool.space/api/v1/prices".into()).await,
        };
        if let Some(p) = p {
            v["btc_usd"] = p["USD"].clone();
        }
    }
    MARKET.with(|m| *m.borrow_mut() = (Some(t), v));
}

#[allow(clippy::too_many_arguments)]
async fn publish_offer<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    side: Side,
    gnr: u64,
    sats: u64,
    btc_address: &str,
    secs: u64,
    pay: Pay,
    follow: Option<Follow>,
    auto: Option<AutoCfg>,
) -> Result<Offer> {
    engine::btc_address(btc_address, cx.net)?;
    ensure!(
        side == Side::SellGnr || !matches!(pay, Pay::Selling),
        "a buy offer needs its bitcoin first: add bitcoin to your balance"
    );
    let secs = secs.clamp(15 * 60, board::MAX_OFFER_SECS);
    ensure!(sats >= 10_000, "offer at least 10,000 sat");
    ensure!(
        gnr > 2 * krypton_wallet_core::DEFAULT_FEE,
        "the GNR amount is too small"
    );
    let mut st = cx.w(|w| Ok(load(w)))?;
    let n = fresh_n(&st);
    let key = cx.w(|w| Ok(key_of(w, n)))?;
    let secret: [u8; 32] = rand::random();
    let mut offer = Offer {
        id: hex::encode(rand::random::<[u8; 16]>()),
        network: cx.x.network().as_str().into(),
        btc_network: cx.net.to_core_arg().into(),
        side,
        gnr,
        sats,
        key: hex::encode(key.public().to_bytes()),
        expires: now() + secs,
        cancel: board::cancel_hash(&secret),
        nonce: 0,
    };
    let mut mine = MyOffer {
        n,
        offer: offer.clone(),
        cancel_secret: hex::encode(secret),
        btc_address: btc_address.trim().into(),
        taken: false,
        cancelled: false,
        republished: false,
        pending_sent: false,
        pending_cleared: false,
        pending_at: 0,
        reserve: None,
        funded_sent: false,
        fund: None,
        prepaid_only: side == Side::SellGnr,
        follow,
        was: Vec::new(),
        auto: auto.clone(),
        part: None,
        rest_deposit: None,
        rest_done: false,
        promise: None,
        stopped: None,
    };
    if let Some(a) = &auto {
        board::auto_ok(&offer, &board::Auto { min: a.min })?;
    }
    let fund = match pay {
        _ if side == Side::SellGnr => None,
        Pay::Selling => None,
        Pay::Reuse(f) => Some(f),
        Pay::Deposit => {
            let rate = cx
                .chain
                .fee_rate(cx.x)
                .await
                .context("the Bitcoin server did not answer; try again in a moment")?;
            let need = sats
                .checked_add(deposit::fee_reserve(rate))
                .context("amount overflow")?;
            let d = next_deposit(cx, &mut st).await;
            Some(Fund {
                d,
                status: "Paying the offer's bitcoin from your Bitcoin balance.".into(),
                address: cx.deposit_address(d)?.to_string(),
                need,
                since: now(),
                ..Default::default()
            })
        }
    };
    if side == Side::SellGnr {
        let _ = cx.x.sync_wallet().await;
        let mut r = Reserve::default();
        aside(cx, &mine.offer, &mut r).await?;
        mine.reserve = Some(r);
        advance(cx, &mut mine).await;
        offer = mine.offer.clone();
    } else {
        mine.fund = Some(fund.context("a buy offer needs its bitcoin first")?);
        advance_buy(cx, &mut mine).await;
        offer = mine.offer.clone();
    }
    st.offers.push(mine);
    store(cx, &st).await?;
    Ok(offer)
}

fn auto_json(a: Option<&AutoCfg>) -> Option<Value> {
    a.map(|a| json!({ "min": a.min }))
}

const MAX_LOTS: usize = 3;

fn lots_for(sats: u64) -> usize {
    match sats {
        0..200_000 => 1,
        200_000..2_000_000 => 2,
        _ => MAX_LOTS,
    }
}

fn split_lots(side: Side, gnr: u64, sats: u64, k: usize) -> Vec<(u64, u64)> {
    let k = k.max(1) as u64;
    let whole = Offer {
        id: String::new(),
        network: String::new(),
        btc_network: String::new(),
        side,
        gnr,
        sats,
        key: String::new(),
        expires: 0,
        cancel: String::new(),
        nonce: 0,
    };
    let each = gnr / k;
    let mut v: Vec<(u64, u64)> = (0..k)
        .map(|i| {
            let g = if i == 0 { gnr - each * (k - 1) } else { each };
            (g, board::part_sats(&whole, g).unwrap_or(0))
        })
        .collect();
    if side == Side::BuyGnr {
        let total = v.iter().fold(0u64, |a, x| a.saturating_add(x.1));
        if total > sats {
            v[0].1 = v[0].1.saturating_sub(total - sats);
        }
    }
    v
}

#[allow(clippy::too_many_arguments)]
fn new_lot(
    w: &Wallet,
    st: &State,
    btc_network: krypton_swap::bitcoin::Network,
    side: Side,
    gnr: u64,
    sats: u64,
    btc_address: &str,
    expires: u64,
    follow: Option<Follow>,
    auto: AutoCfg,
) -> MyOffer {
    let n = fresh_n(st);
    let key = key_of(w, n);
    let secret: [u8; 32] = rand::random();
    let offer = Offer {
        id: hex::encode(rand::random::<[u8; 16]>()),
        network: w.network().as_str().into(),
        btc_network: btc_network.to_core_arg().into(),
        side,
        gnr,
        sats,
        key: hex::encode(key.public().to_bytes()),
        expires,
        cancel: board::cancel_hash(&secret),
        nonce: 0,
    };
    MyOffer {
        n,
        offer,
        cancel_secret: hex::encode(secret),
        btc_address: btc_address.trim().into(),
        taken: false,
        cancelled: false,
        republished: false,
        pending_sent: false,
        pending_cleared: false,
        pending_at: 0,
        reserve: (side == Side::SellGnr).then(|| Reserve {
            status: "Waiting to set this lot's GNR aside: the lot before it goes first (about a minute each).".into(),
            ..Default::default()
        }),
        funded_sent: false,
        fund: None,
        prepaid_only: side == Side::SellGnr,
        follow,
        was: Vec::new(),
        auto: Some(auto),
        part: None,
        rest_deposit: None,
        rest_done: false,
        promise: None,
        stopped: None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn publish_lots<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    side: Side,
    gnr: u64,
    sats: u64,
    btc_address: &str,
    secs: u64,
    follow: Option<Follow>,
    min: Option<u64>,
) -> Result<Vec<String>> {
    engine::btc_address(btc_address, cx.net)?;
    let secs = secs.clamp(15 * 60, board::MAX_OFFER_SECS);
    let lots = split_lots(side, gnr, sats, lots_for(sats));
    ensure!(
        lots.iter()
            .all(|(g, s)| *s >= 10_000 && *g > 2 * krypton_wallet_core::DEFAULT_FEE),
        "the offer is too small: each lot needs at least 10,000 sat"
    );
    let (g0, s0) = lots[lots.len() - 1];
    let floor = ((board::MIN_PART_SATS as u128 * g0 as u128).div_ceil(s0.max(1) as u128)) as u64;
    let min = min
        .unwrap_or(floor)
        .max(floor)
        .max(board::MIN_PART_GNR)
        .min(g0);
    let group = hex::encode(rand::random::<[u8; 8]>());
    let auto = AutoCfg { min, group };
    let expires = now() + secs;
    let net = cx.net;
    match side {
        Side::SellGnr => {
            let need: u64 = lots
                .iter()
                .map(|(g, _)| g + board::RESERVE_FEE + ASIDE_FEE)
                .sum();
            let have = cx.w(|w| Ok(available(w)))?;
            ensure!(
                have >= need,
                "this wallet has {} GNR free; the offer needs {} (its amount and the fees). GNR in your other open offers, in swaps or still maturing does not count",
                format_amount(have),
                format_amount(need)
            );
            let (g, s) = lots[0];
            let first = publish_offer(
                cx,
                side,
                g,
                s,
                btc_address,
                secs,
                Pay::Selling,
                follow.clone(),
                Some(auto.clone()),
            )
            .await?;
            let mut ids = vec![first.id];
            cx.w(|w| {
                let mut st = load(w);
                for (g, s) in lots.iter().copied().skip(1) {
                    let mut m = new_lot(
                        w,
                        &st,
                        net,
                        side,
                        g,
                        s,
                        btc_address,
                        expires,
                        follow.clone(),
                        auto.clone(),
                    );
                    m.offer.expires = st
                        .offers
                        .iter()
                        .find(|o| o.offer.id == ids[0])
                        .map(|o| o.offer.expires)
                        .unwrap_or(expires);
                    ids.push(m.offer.id.clone());
                    st.offers.push(m);
                }
                save(w, &st)
            })?;
            cx.save().await?;
            Ok(ids)
        }
        Side::BuyGnr => {
            let rate = cx
                .chain
                .fee_rate(cx.x)
                .await
                .context("the Bitcoin server did not answer; try again in a moment")?;
            let reserve = deposit::fee_reserve(rate);
            let mut st = cx.w(|w| Ok(load(w)))?;
            let mut made = Vec::new();
            for (g, s) in &lots {
                let mut m = cx.w(|w| {
                    Ok(new_lot(
                        w,
                        &st,
                        net,
                        side,
                        *g,
                        *s,
                        btc_address,
                        expires,
                        follow.clone(),
                        auto.clone(),
                    ))
                })?;
                let d = next_deposit(cx, &mut st).await;
                m.fund = Some(Fund {
                    d,
                    address: cx.deposit_address(d)?.to_string(),
                    need: s + reserve,
                    since: now(),
                    from_balance: true,
                    status: "Paid from your Bitcoin balance; the lot is published once that has one confirmation (about ten minutes).".into(),
                    ..Default::default()
                });
                st.offers.push(m.clone());
                made.push(m);
            }
            let mut to: Vec<(krypton_swap::bitcoin::Address, u64)> = Vec::new();
            for f in made.iter().filter_map(|m| m.fund.as_ref()) {
                to.push((cx.deposit_address(f.d)?, f.need));
            }
            let total: u64 = to.iter().map(|x| x.1).sum();
            let b = quick::balance(cx, &st).await?;
            let free = b
                .confirmed
                .saturating_add(b.change)
                .saturating_sub(b.committed);
            ensure!(
                free >= total + reserve,
                "your Bitcoin balance has {} BTC free and confirmed; this offer needs {} BTC and the network fee. Add bitcoin to your balance first",
                btc_text(free),
                btc_text(total)
            );
            // Saved before the payment: a payment whose record was lost would leave
            // bitcoin at deposits nothing watches.
            store(cx, &st).await?;
            if let Err(x) = cx.run(|e| e.pay_from(EXT_BALANCE, &to, EXT_BALANCE)).await {
                cx.w(|w| {
                    let mut st = load(w);
                    st.offers
                        .retain(|o| !made.iter().any(|m| m.offer.id == o.offer.id));
                    save(w, &st)
                })?;
                cx.save().await?;
                return Err(x);
            }
            Ok(made.into_iter().map(|m| m.offer.id).collect())
        }
    }
}

/// One step of setting the GNR of a sell offer aside.
async fn aside<X: ExchangeWallet>(cx: &Cx<'_, X>, offer: &Offer, r: &mut Reserve) -> Result<()> {
    use krypton_wallet_core::Aside;
    let need = offer
        .gnr
        .checked_add(board::RESERVE_FEE)
        .context("amount overflow")?;
    let id = offer.id.clone();
    match cx
        .run(|e| e.wallet.set_aside(e.gnr, need, ASIDE_FEE, &id))
        .await
    {
        Ok(Aside::Ready(cm)) => {
            r.cm = Some(hex::encode(cm));
            r.txid = None;
            r.status = "Proving your GNR to the board.".into();
        }
        Ok(Aside::Pending { cm, txid }) => {
            r.cm = Some(hex::encode(cm));
            r.txid = Some(hex::encode(txid));
            r.status = "Setting your GNR aside (one transfer to yourself). The offer is published by itself after the next block.".into();
        }
        Err(x) if x.to_string().contains("NEEDS_CONSOLIDATION") => {
            ensure!(
                r.merges < 16,
                "your GNR is spread over too many small notes to gather for this offer"
            );
            let ids = cx
                .run(|e| e.wallet.consolidate(e.gnr, ASIDE_FEE, 64))
                .await?;
            r.merges += 1;
            r.status = format!(
                "Your GNR is in many small notes: merging them first (step {}, {} transactions). The offer is published by itself when that is done.",
                r.merges,
                ids.len()
            );
        }
        Err(x) => {
            let have = cx.w(|w| Ok(w.balance().spendable))?;
            if x.to_string().contains("insufficient") {
                bail!(
                    "this wallet has {} GNR free; the offer needs {} (its amount and the fees). GNR in your other open offers, in swaps or still maturing does not count",
                    format_amount(have),
                    format_amount(need + ASIDE_FEE)
                );
            }
            return Err(x);
        }
    }
    Ok(())
}

fn give_up(w: &mut Wallet, m: &mut MyOffer, why: String) {
    m.cancelled = true;
    let expires = m.offer.expires;
    if let Some(r) = m.reserve.as_mut() {
        let until = commit_until(r, expires, now());
        if let Some(cm) = r.note() {
            let _ = w.release(&cm, until);
        }
        r.released = true;
        r.free_at = until;
        r.status = why.replace("Its GNR is free again.", commit_text(until));
    }
}

/// Whether a board's error is its own answer (not a restart or a refusal of too many
/// requests behind its proxy).
fn board_answer(msg: &str) -> bool {
    msg.starts_with("board: ")
        && !msg.contains("429")
        && !msg.contains("try again")
        && !matches!(
            msg.trim_start_matches("board: "),
            "500" | "502" | "503" | "504"
        )
}

/// Carries a sell offer one step further towards the board.
async fn advance<X: ExchangeWallet>(cx: &Cx<'_, X>, m: &mut MyOffer) {
    let Some(mut r) = m.reserve.clone() else {
        return;
    };
    if r.posted || m.cancelled || m.taken {
        return;
    }
    let t = now();
    if m.offer.expires <= t + 60 {
        let _ = cx.w(|w| {
            give_up(
                w,
                m,
                "The offer ran out before it could be published. Its GNR is free again.".into(),
            );
            Ok(())
        });
        return;
    }
    let step = async {
        let Some(cm) = r.note() else {
            if cx.w(|w| Ok(w.balance().pending))? == 0 {
                aside(cx, &m.offer, &mut r).await?;
            }
            return Ok(false);
        };
        if !cx.w(|w| Ok(reserve_ready(w, &r)))? {
            let known = cx.w(|w| {
                Ok(w.note(&cm).is_some()
                    || r.txid
                        .as_deref()
                        .is_some_and(|id| w.history().iter().any(|h| h.txid == id)))
            })?;
            if !known {
                let _ = cx.w(|w| w.release(&cm, None));
                r.cm = None;
                r.txid = None;
                r.status =
                    "The transfer that set your GNR aside did not confirm; trying again.".into();
            }
            return Ok(false);
        }
        if r.last_try + 20 > t {
            return Ok(false);
        }
        r.last_try = t;
        let id = m.offer.id.clone();
        cx.w(|w| {
            if !w
                .holds()
                .iter()
                .any(|h| h.cm == cm && h.until.is_none() && h.tag == id)
            {
                w.hold(cm, &id)?;
            }
            Ok(())
        })?;
        let (owner, rcm) = board::reserve_output(&m.offer);
        let gnr = m.offer.gnr;
        let tx = cx
            .run(|e| {
                e.wallet.prove_reserve(
                    e.gnr,
                    &cm,
                    owner,
                    gnr,
                    rcm,
                    board::RESERVE_FEE,
                    board::RESERVE_EXPIRY,
                )
            })
            .await?;
        if !m.offer.pow_ok_at(now()) {
            m.offer.seal_pow();
        }
        let mut body = serde_json::to_value(&m.offer)?;
        body["reserve"] = json!(hex::encode(tx.to_bytes()));
        body["prepaid"] = json!(true);
        if let Some(a) = auto_json(m.auto.as_ref()) {
            body["auto"] = a;
        }
        cx.post("/v1/swap/offers", &body).await?;
        anyhow::Ok(true)
    };
    match step.await {
        Ok(true) => {
            r.posted = true;
            if r.listed == 0 {
                r.listed = now();
            }
            r.tries = 0;
            r.status.clear();
        }
        Ok(false) => {}
        Err(x) => {
            let msg = x.to_string();
            if msg.contains("an offer with this id exists") {
                r.posted = true;
                if r.listed == 0 {
                    r.listed = now();
                }
                r.tries = 0;
                r.status.clear();
            } else if board_answer(&msg) {
                r.tries += 1;
                r.status = format!("Not published yet: {}", msg.trim_start_matches("board: "));
                if r.tries >= 8 {
                    m.reserve = Some(r);
                    let _ = cx.w(|w| {
                        give_up(
                            w,
                            m,
                            format!(
                                "The board did not accept this offer: {}. Its GNR is free again.",
                                msg.trim_start_matches("board: ")
                            ),
                        );
                        Ok(())
                    });
                    return;
                }
            } else if r.cm.is_none() && !msg.contains("sync") {
                m.reserve = Some(r);
                let _ = cx.w(|w| {
                    give_up(w, m, format!("Not published: {msg}."));
                    Ok(())
                });
                return;
            } else {
                r.status = format!("Not published yet: {msg}");
            }
        }
    }
    m.reserve = Some(r);
}

fn close_fund(m: &mut MyOffer, cancel: bool, why: &str) {
    if cancel {
        m.cancelled = true;
    }
    if let Some(f) = m.fund.as_mut()
        && f.closed.is_none()
        && !f.handed
    {
        f.closed = Some(now());
        f.last_check = 0;
        f.status = why.to_string();
    }
}

async fn fund_step<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    offer: &mut Offer,
    f: &mut Fund,
    auto: Option<&AutoCfg>,
) -> Result<bool> {
    let d = f.d;
    let coins = cx.run(|e| e.deposit_coins(d)).await?;
    f.seen = coins.iter().map(|c| c.value.to_sat()).sum();
    f.confirmed = coins
        .iter()
        .filter(|c| c.height.is_some())
        .map(|c| c.value.to_sat())
        .sum();
    let enough = offer.sats + f.need.saturating_sub(offer.sats) / 2;
    if f.confirmed < enough {
        f.status = if f.seen >= enough {
            "The offer's bitcoin is on its way to its address. The offer is published by itself after its first confirmation (about ten minutes).".into()
        } else if f.seen > 0 {
            format!(
                "{} BTC of the offer's {} BTC is at its address. The offer is published once all of it is there and confirmed.",
                btc_text(f.seen),
                btc_text(f.need)
            )
        } else {
            "Waiting for the offer's bitcoin at its address. The offer is published by itself once it is there with one confirmation.".into()
        };
        return Ok(false);
    }
    f.status = "Your bitcoin is confirmed. Publishing the offer.".into();
    if !offer.pow_ok_at(now()) {
        offer.seal_pow();
    }
    let mut body = serde_json::to_value(&*offer)?;
    let funding = cx.w(|w| Ok(board::sign_funding(offer, &deposit::key(w.swap_seed(), d))))?;
    body["funding"] = serde_json::to_value(funding)?;
    if let Some(a) = auto_json(auto) {
        body["auto"] = a;
    }
    let r = cx.post("/v1/swap/offers", &body).await?;
    f.marked = r["deposited"].as_bool().unwrap_or(false);
    Ok(true)
}

/// Carries a buy offer with a deposit one step further towards the board.
async fn advance_buy<X: ExchangeWallet>(cx: &Cx<'_, X>, m: &mut MyOffer) {
    let Some(mut f) = m.fund.clone() else {
        return;
    };
    if f.posted || f.closed.is_some() || f.handed || m.cancelled || m.taken {
        return;
    }
    let t = now();
    if m.offer.expires <= t + 60 {
        close_fund(
            m,
            true,
            "The offer ran out before it could be published. What is at its address is sent back to you.",
        );
        return;
    }
    let every = if f.seen == 0 && f.since + 600 < t {
        60
    } else {
        20
    };
    if f.last_check + every > t {
        return;
    }
    f.last_check = t;
    let auto = m.auto.clone();
    match fund_step(cx, &mut m.offer, &mut f, auto.as_ref()).await {
        Ok(true) => {
            f.posted = true;
            f.tries = 0;
            f.status.clear();
        }
        Ok(false) => {}
        Err(x) => {
            let msg = x.to_string();
            if msg.contains("an offer with this id exists") {
                f.posted = true;
                f.tries = 0;
                f.status.clear();
            } else if board_answer(&msg) {
                f.tries += 1;
                f.status = format!("Not published yet: {}", msg.trim_start_matches("board: "));
                if f.tries >= 30 {
                    m.fund = Some(f);
                    close_fund(
                        m,
                        true,
                        &format!(
                            "The board did not accept this offer: {}. Your bitcoin is sent back to you.",
                            msg.trim_start_matches("board: ")
                        ),
                    );
                    return;
                }
            } else {
                f.status = format!("Not published yet: {msg}");
            }
        }
    }
    m.fund = Some(f);
}

/// Sends the bitcoin of buy offers that are over back to their owners' addresses.
async fn settle_funds<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &mut State) -> bool {
    let t = now();
    let mut changed = false;
    let offers = st.offers.iter_mut().filter_map(|m| {
        let MyOffer {
            fund, btc_address, ..
        } = m;
        fund.as_mut().map(|f| (f, btc_address.clone()))
    });
    let takes = st.takes.iter_mut().filter_map(|x| {
        let MyTake {
            fund, btc_address, ..
        } = x;
        fund.as_mut().map(|f| (f, btc_address.clone()))
    });
    let all: Vec<(&mut Fund, String)> = offers.chain(takes).collect();
    let Ok((balances, held)) = cx.w(|w| Ok((balance_scripts(w), held_by_swaps(w)))) else {
        return false;
    };
    let mut stuck_left = STUCK_PER_ROUND;
    for (f, back) in all {
        let Some(at) = f.closed else { continue };
        // The balances stay where they are, and a running swap's deposit is the swap's.
        if is_balance(f.d) || held.contains(&f.d) {
            continue;
        }
        let watched = t <= at + FUND_WATCH_SECS;
        let retry = !watched && stuck(f, pays_to(&back, &balances), t);
        if f.handed || !(watched || retry) {
            continue;
        }
        let every = if t < at + 3600 {
            30
        } else if watched {
            600
        } else {
            stuck_wait(f)
        };
        if f.last_check + every > t {
            continue;
        }
        if retry {
            if stuck_left == 0 {
                continue;
            }
            stuck_left -= 1;
            f.stuck_tries += 1;
        }
        f.last_check = t;
        changed = true;
        let d = f.d;
        match cx.run(|e| e.sweep_deposit_leaving(d, &back)).await {
            Ok((Some(id), left)) => {
                f.returned.push(id.to_string());
                // What one transaction could not take is tried again.
                f.seen = if left >= STUCK_MIN_SATS { left } else { 0 };
                f.confirmed = 0;
                f.status = format!("Your bitcoin was sent back to {back} ({id}).");
            }
            Ok((None, _)) => {
                f.seen = 0;
                f.confirmed = 0;
                if f.returned.is_empty() {
                    f.status = if watched {
                        "No bitcoin is at the deposit address. If a payment still arrives there in the next three days, it is sent back to you."
                    } else {
                        "No bitcoin is at the deposit address any more."
                    }
                    .into();
                }
            }
            Err(x) => {
                f.status =
                    format!("Sending your bitcoin back did not work yet ({x}); trying again.")
            }
        }
    }
    changed
}

/// GNR held back for this wallet's open sell offers that have no note of their own.
pub fn reserved(w: &Wallet) -> u64 {
    let t = now();
    load(w)
        .offers
        .iter()
        .filter(|m| m.reserve.is_none())
        .filter(|m| {
            m.offer.side == Side::SellGnr && !m.taken && !m.cancelled && m.offer.expires > t
        })
        .map(|m| m.offer.gnr.saturating_add(krypton_wallet_core::DEFAULT_FEE))
        .fold(0u64, u64::saturating_add)
}

/// GNR set aside in notes of their own.
pub fn held(w: &Wallet) -> (u64, Vec<(u64, u64)>) {
    let (mut open, mut cooling) = (0u64, Vec::new());
    for h in w.holds() {
        let Some(n) = w.note(&h.cm) else { continue };
        match h.until {
            None => open = open.saturating_add(n.value),
            Some(t) => cooling.push((n.value, t)),
        }
    }
    cooling.sort_by_key(|c| c.1);
    (open, cooling)
}

pub fn available(w: &Wallet) -> u64 {
    w.balance().spendable.saturating_sub(reserved(w))
}

thread_local! {
    static PING_LAST: RefCell<std::collections::HashMap<String, u64>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Tells the board this wallet is online for its open offers (at most every 45 s).
async fn ping<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &State) -> Vec<String> {
    let t = now();
    let open: Vec<&MyOffer> = st
        .offers
        .iter()
        .filter(|m| !m.taken && !m.cancelled && m.offer.expires > t)
        .filter(|m| m.reserve.as_ref().is_none_or(|r| r.posted))
        .filter(|m| m.fund.as_ref().is_none_or(|f| f.posted))
        .collect();
    let Some(first) = open.first() else {
        return vec![];
    };
    let key = format!("{}|{}", cx.base, first.offer.id);
    let t_ms = cx.x.host().now_ms();
    if PING_LAST.with(|m| {
        m.borrow()
            .get(&key)
            .is_some_and(|at| t_ms.saturating_sub(*at) < 45_000)
    }) {
        return vec![];
    }
    let items: Vec<Value> = open
        .iter()
        .take(500)
        .map(|m| json!({"id": m.offer.id, "secret": m.cancel_secret}))
        .collect();
    match cx
        .post("/v1/swap/offers/ping", &json!({ "items": items }))
        .await
    {
        Ok(v) => {
            PING_LAST.with(|m| m.borrow_mut().insert(key, cx.x.host().now_ms()));
            v["missing"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        }
        Err(_) => vec![],
    }
}

fn key_of(w: &Wallet, n: u32) -> krypton_crypto::kem::SecretKey {
    offer_key(w.swap_seed(), 1_000_000u32.wrapping_add(n))
}

#[derive(Clone, Copy, PartialEq)]
enum Paying {
    Purchase,
    Deposit,
}

async fn short_of<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    st: &State,
    sats: u64,
    paying: Paying,
) -> Result<Option<String>> {
    let b = quick::balance(cx, st).await?;
    let fee = quick::btc_fee(cx).await;
    Ok(short_text(&b, sats.saturating_add(fee), paying))
}

fn short_text(b: &quick::Balance, need: u64, paying: Paying) -> Option<String> {
    let with_change = b
        .confirmed
        .saturating_add(b.change)
        .saturating_sub(b.committed);
    let free = match paying {
        Paying::Purchase => b.confirmed.saturating_sub(b.committed),
        Paying::Deposit => with_change,
    };
    if free >= need {
        return None;
    }
    if with_change >= need {
        let text = format!(
            "your Bitcoin balance covers this, but {} BTC of it is change from your own payment and is not in a Bitcoin block yet. A seller's wallet counts bitcoin once it is in a block, usually within about ten minutes. Try again then: nothing needs to be added",
            btc_text(b.change)
        );
        return Some(text);
    }
    let waiting = b.total.saturating_sub(b.confirmed);
    if waiting > 0 {
        let text = format!(
            "your Bitcoin balance has {} BTC free and confirmed; this needs {} BTC with the network fee, so {} BTC more. Add bitcoin to your balance first (it counts after one confirmation); {} BTC there is still waiting for its first block",
            btc_text(free),
            btc_text(need),
            btc_text(need - free),
            btc_text(waiting)
        );
        return Some(text);
    }
    let text = format!(
        "your Bitcoin balance has {} BTC free and confirmed; this needs {} BTC with the network fee, so {} BTC more. Add bitcoin to your balance first (it counts after one confirmation)",
        btc_text(free),
        btc_text(need),
        btc_text(need - free)
    );
    Some(text)
}

/// Takes offer `id`.
/// The terms of an offer the owner confirmed: GNR and sat in base units (as the board
/// lists them) and the side.
pub struct Confirmed {
    pub gnr: String,
    pub sats: String,
    pub side: String,
}

/// Refuses an offer whose terms are not the ones the owner confirmed (its maker changed
/// it, or the board shows another one under its id). Missing terms are refused too.
pub fn terms_confirmed(offer: &Offer, c: &Confirmed) -> Result<()> {
    let num = |s: &str| s.trim().parse::<u64>().ok();
    let side = serde_json::to_value(offer.side).unwrap_or_default();
    ensure!(
        num(&c.gnr) == Some(offer.gnr)
            && num(&c.sats) == Some(offer.sats)
            && side.as_str() == Some(c.side.trim()),
        "The offer changed. Check the new terms."
    );
    Ok(())
}

async fn take_offer<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    id: &str,
    payout: &str,
    confirmed: &Confirmed,
) -> Result<(String, Option<Fund>)> {
    let raw = cx.get("/v1/swap/offers").await?["offers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .find(|o| o["id"].as_str() == Some(id))
        .context("this offer is no longer on the board")?;
    let offer: Offer = serde_json::from_value(raw.clone())?;
    terms_confirmed(&offer, confirmed)?;
    let own = cx.balance_address()?;
    if offer.side == Side::SellGnr || payout.trim().is_empty() {
        take_listed(cx, &raw, &own, None, None).await
    } else {
        take_listed(cx, &raw, payout, None, None).await
    }
}

/// Starts a swap by codes that buys `gnr` for `sats`, paid from the Bitcoin balance.
pub async fn request_from_balance<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    gnr: u64,
    sats: u64,
) -> Result<engine::Swap> {
    let st = cx.w(|w| Ok(load(w)))?;
    if let Some(why) = short_of(cx, &st, sats, Paying::Purchase).await? {
        bail!(why);
    }
    let own = cx.balance_address()?;
    cx.run(|e| e.request_from(gnr, sats, &own, Some(EXT_BALANCE)))
        .await
}

/// Accepts a request made by codes only when this wallet sees the buyer's bitcoin itself.
pub async fn accept_shown<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    code: &str,
    payout: &str,
) -> Result<engine::Swap> {
    cx.run(|e| e.accept_seen(code, payout, None)).await
}

async fn take_listed<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    raw: &Value,
    btc_address: &str,
    part: Option<(u64, u64)>,
    quick: Option<String>,
) -> Result<(String, Option<Fund>)> {
    ensure!(
        raw["online"].as_bool().unwrap_or(true),
        "the maker of this offer is offline right now, so the swap could not start at once; pick an online offer"
    );
    let proven = raw["backed"].as_bool().unwrap_or(false);
    let deposited = raw["deposited"].as_bool().unwrap_or(false);
    let auto: Option<board::Auto> = serde_json::from_value(raw["auto"].clone()).ok();
    let offer: Offer = serde_json::from_value(raw.clone())?;
    let id = offer.id.clone();
    offer.validate(cx.x.network().as_str(), now())?;
    ensure!(
        offer.side != Side::SellGnr || proven,
        "this offer does not prove that its GNR is there (the board it is on runs older software), so it cannot be taken"
    );
    ensure!(
        offer.side != Side::BuyGnr || deposited,
        "this offer does not show that its bitcoin is there (the board it is on runs older software, or cannot read the Bitcoin chain), so it cannot be taken"
    );
    ensure!(
        offer.btc_network == cx.net.to_core_arg(),
        "the offer is for Bitcoin {}",
        offer.btc_network
    );
    if let Some((g, s)) = part {
        board::part_ok(&offer, auto.as_ref(), g, s)?;
    }
    let (gnr, sats) = part.unwrap_or((offer.gnr, offer.sats));
    let part = part.filter(|p| *p != (offer.gnr, offer.sats));
    let mut st = cx.w(|w| Ok(load(w)))?;
    ensure!(
        !st.offers.iter().any(|m| m.offer.id == id),
        "this is your own offer"
    );
    ensure!(
        !st.takes.iter().any(|t| t.offer.id == id && !t.gone),
        "you already took this offer"
    );
    engine::btc_address(btc_address, cx.net)?;
    let n = fresh_n(&st);
    let key = cx.w(|w| Ok(key_of(w, n)))?;
    let mut take = MyTake {
        n,
        offer: offer.clone(),
        btc_address: btc_address.trim().into(),
        swap_id: None,
        gone: false,
        fund: None,
        at: now(),
        ended: 0,
        why: String::new(),
        part,
        quick,
        promise: None,
    };
    match offer.side {
        Side::SellGnr => {
            let own = cx.balance_address()?;
            ensure!(
                btc_address.trim() == own,
                "buying pays from the wallet's Bitcoin balance"
            );
            if let Some(why) = short_of(cx, &st, sats, Paying::Purchase).await? {
                bail!(why);
            }
            let s = cx
                .run(|e| e.request_from(gnr, sats, btc_address, Some(EXT_BALANCE)))
                .await?;
            let code = s.code.clone().context("request code")?;
            send_note(
                cx,
                &offer.key,
                &key,
                &Note::Code {
                    offer: offer.id.clone(),
                    code: code.clone(),
                },
            )
            .await?;
            take.fund = Some(Fund {
                d: EXT_BALANCE,
                address: own,
                need: sats,
                since: now(),
                posted: true,
                ..Default::default()
            });
            take.swap_id = Some(s.id.clone());
            st.links.push(Link {
                swap_id: s.id,
                offer: offer.id.clone(),
                n,
                peer: offer.key.clone(),
                sent: vec![hash(&code)],
                gone_sent: false,
            });
        }
        Side::BuyGnr => {
            let have = cx.w(|w| Ok(available(w)))?.saturating_sub(selling_now(&st));
            ensure!(
                have >= gnr + krypton_wallet_core::DEFAULT_FEE,
                "this wallet has {} GNR free (the rest is spoken for by your open sell offers and swaps)",
                format_amount(have)
            );
            send_note(
                cx,
                &offer.key,
                &key,
                &Note::Take {
                    offer: offer.id.clone(),
                    gnr: part.map(|p| p.0),
                    sats: part.map(|p| p.1),
                },
            )
            .await?;
        }
    }
    let fund = take.fund.clone();
    st.takes.push(take);
    store(cx, &st).await?;
    Ok((offer.id, fund))
}

fn selling_now(st: &State) -> u64 {
    st.takes
        .iter()
        .filter(|x| x.offer.side == Side::BuyGnr && !x.gone && x.swap_id.is_none())
        .map(|x| x.amounts().0 + krypton_wallet_core::DEFAULT_FEE)
        .fold(0, u64::saturating_add)
}

/// Carries purchases whose bitcoin is paid in advance one step further.
async fn advance_takes<X: ExchangeWallet>(cx: &Cx<'_, X>, st: &mut State) {
    let t = now();
    let mut links = Vec::new();
    let mut listing: Option<Option<Value>> = None;
    for tk in st.takes.iter_mut() {
        let Some(mut f) = tk.fund.clone() else {
            continue;
        };
        if tk.gone || tk.swap_id.is_some() || f.closed.is_some() {
            continue;
        }
        let every = if f.seen == 0 && f.since + 600 < t {
            60
        } else {
            20
        };
        if f.last_check + every > t {
            continue;
        }
        f.last_check = t;
        let end = |tk: &mut MyTake, f: &mut Fund, why: &str| {
            tk.gone = true;
            f.closed = Some(t);
            f.last_check = 0;
            f.status = why.to_string();
        };
        if listing.is_none() {
            listing = Some(cx.get("/v1/swap/offers").await.ok());
        }
        let board = listing.clone().flatten();
        let seller = board.as_ref().map(|v| {
            v["offers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["id"].as_str() == Some(tk.offer.id.as_str()))
                .map(|o| {
                    o["backed"].as_bool().unwrap_or(false) && o["online"].as_bool().unwrap_or(true)
                })
        });
        if seller == Some(None) {
            end(
                tk,
                &mut f,
                "The offer is no longer on the board: someone else took it, or its seller withdrew it. What you sent goes back to you.",
            );
            tk.fund = Some(f);
            continue;
        }
        let d = f.d;
        match cx.run(|e| e.deposit_coins(d)).await {
            Ok(coins) => {
                f.seen = coins.iter().map(|c| c.value.to_sat()).sum();
                f.confirmed = coins
                    .iter()
                    .filter(|c| c.height.is_some())
                    .map(|c| c.value.to_sat())
                    .sum();
            }
            Err(x) => {
                f.status = format!("The Bitcoin server did not answer ({x}); trying again.");
                tk.fund = Some(f);
                continue;
            }
        }
        let (tk_gnr, tk_sats) = tk.amounts();
        let enough = tk_sats + f.need.saturating_sub(tk_sats) / 2;
        if f.confirmed < enough {
            if f.seen == 0 && f.since + TAKE_FUND_SECS < t {
                end(
                    tk,
                    &mut f,
                    "No bitcoin arrived within two hours, so the purchase was called off. If a payment still arrives at the address in the next three days, it is sent back to you.",
                );
            } else {
                f.status = if f.seen >= enough {
                    "Your bitcoin arrived. The swap starts by itself after its first confirmation (about ten minutes).".into()
                } else if f.seen > 0 {
                    format!(
                        "{} BTC arrived; send {} BTC more to {}.",
                        btc_text(f.seen),
                        btc_text(f.need - f.seen),
                        f.address
                    )
                } else {
                    format!(
                        "Waiting for your bitcoin: send {} BTC to {}. The swap starts by itself once it has one confirmation.",
                        btc_text(f.need),
                        f.address
                    )
                };
            }
            tk.fund = Some(f);
            continue;
        }
        if seller != Some(Some(true)) {
            if f.since + TAKE_START_SECS < t {
                end(
                    tk,
                    &mut f,
                    "The swap could not start for six hours (the seller's wallet or the board could not be reached), so the purchase was called off. Your bitcoin goes back to you.",
                );
            } else {
                f.status = "Your bitcoin is confirmed. The seller's wallet (or the board) cannot be reached right now; the swap starts by itself when it is back.".into();
            }
            tk.fund = Some(f);
            continue;
        }
        let addr = tk.btc_address.clone();
        match cx
            .run(|e| e.request_from(tk_gnr, tk_sats, &addr, Some(d)))
            .await
        {
            Ok(s) => {
                let code = s.code.clone().unwrap_or_default();
                let note = Note::Code {
                    offer: tk.offer.id.clone(),
                    code: code.clone(),
                };
                let sent = match cx.w(|w| Ok(key_of(w, tk.n))) {
                    Ok(key) => send_note(cx, &tk.offer.key, &key, &note).await.is_ok(),
                    Err(_) => false,
                };
                tk.swap_id = Some(s.id.clone());
                f.posted = true;
                f.status.clear();
                links.push(Link {
                    swap_id: s.id,
                    offer: tk.offer.id.clone(),
                    n: tk.n,
                    peer: tk.offer.key.clone(),
                    sent: if sent { vec![hash(&code)] } else { vec![] },
                    gone_sent: false,
                });
            }
            Err(x) => f.status = format!("The swap could not start yet: {x}"),
        }
        tk.fund = Some(f);
    }
    st.links.extend(links);
}

const REPORT_RETRY_SECS: u64 = 5 * 60;
const REPORT_TRIES: u32 = 288;

fn swap_proof(
    w: &Wallet,
    net: krypton_swap::bitcoin::Network,
    s: &engine::Swap,
    tr: &Trade,
) -> Option<board::Paid> {
    use krypton_swap::bitcoin::{OutPoint, Txid};
    use std::str::FromStr;
    let htlc = s.htlc().ok()?;
    let d = s.deposit.as_ref()?;
    let funding = OutPoint::new(Txid::from_str(&d.txid).ok()?, d.vout);
    let key = krypton_swap::derive_key(w.swap_seed(), s.index);
    let ours = krypton_swap::public_key(&key);
    if ours != htlc.claim && ours != htlc.refund {
        return None;
    }
    Some(board::sign_paid(tr, &htlc, net, &funding, d.height?, &key))
}

fn hash(code: &str) -> String {
    hex::encode(krypton_crypto::hash::tagged(
        "Krypton/board/sent",
        code.as_bytes(),
    ))
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The last thing a background round of the board could not do (the desktop shows it as
/// the wallet's last error).
pub fn last_error() -> String {
    LAST_ERROR.with(|e| e.borrow().clone())
}

pub(crate) fn note_error(msg: String) {
    LAST_ERROR.with(|e| *e.borrow_mut() = msg);
}

/// One round: read every inbox we own, answer, forward new codes, report finished swaps.
pub async fn poll<X: ExchangeWallet>(cx: &Cx<'_, X>) -> Result<()> {
    let mut st = cx.w(|w| Ok(load(w)))?;
    let t = now();
    for m in st.offers.iter_mut() {
        advance(cx, m).await;
        advance_buy(cx, m).await;
    }
    advance_takes(cx, &mut st).await;
    let gone = ping(cx, &st).await;
    for m in st
        .offers
        .iter_mut()
        .filter(|m| !m.taken && !m.cancelled && gone.contains(&m.offer.id))
    {
        let again = m.reserve.as_ref().is_some_and(|r| {
            r.posted && r.reposts < 20 && cx.w(|w| Ok(reserve_ready(w, r))).unwrap_or(false)
        });
        let (sats, mut asked) = (m.offer.sats, true);
        if again {
            if let Some(r) = m.reserve.as_mut() {
                r.posted = false;
                r.reposts += 1;
                r.last_try = 0;
                r.status = "The board no longer lists this offer; publishing it again.".into();
            }
        } else if m.reserve.is_some() {
            let why = "The board took this offer down: its GNR was no longer there, or it could not be proven again. The offer has ended; its GNR is free again.";
            let _ = cx.w(|w| {
                give_up(w, m, why.into());
                Ok(())
            });
            m.stopped = Some(why.into());
        } else {
            let mut repost = false;
            if let Some(f) = m
                .fund
                .as_ref()
                .filter(|f| f.posted && f.closed.is_none() && !f.handed && f.reposts < 20)
            {
                let d = f.d;
                repost = match cx.run(|e| e.deposit_coins(d)).await {
                    Ok(coins) => {
                        asked = true;
                        coins
                            .iter()
                            .filter(|c| c.height.is_some())
                            .fold(0u64, |a, c| a.saturating_add(c.value.to_sat()))
                            >= sats
                    }
                    Err(_) => {
                        asked = false;
                        true
                    }
                };
            }
            if repost {
                if asked && let Some(f) = m.fund.as_mut() {
                    f.posted = false;
                    f.reposts += 1;
                    f.last_check = 0;
                    f.status = "The board no longer lists this offer; publishing it again.".into();
                }
            } else {
                let why = if m.fund.is_some() {
                    "The board took this offer down: it no longer found the offer's bitcoin at its address. The offer has ended; what is at the address is sent back to you."
                } else {
                    "The board took this offer down: since 1.0.56 a buy offer is listed only with its bitcoin deposited, and this one had none. The offer has ended; nothing was locked or paid. To buy, add bitcoin to your balance and publish the offer again."
                };
                close_fund(m, true, why);
                m.cancelled = true;
                m.stopped = Some(why.into());
            }
        }
    }
    for m in st.offers.iter_mut().filter(|m| {
        !m.taken
            && !m.cancelled
            && m.offer.expires <= t
            && m.reserve.as_ref().is_some_and(|r| !r.released)
    }) {
        let expires = m.offer.expires;
        if let Some(r) = m.reserve.as_mut() {
            let until = commit_until(r, expires, t);
            if let Some(cm) = r.note() {
                let _ = cx.w(|w| w.release(&cm, until));
            }
            r.released = true;
            r.free_at = until;
            r.status = format!("The offer ran its time. {}", commit_text(until));
        }
    }
    for tk in st
        .takes
        .iter_mut()
        .filter(|x| x.fund.is_none() && x.swap_id.is_none() && !x.gone)
    {
        if tk.at + TAKE_ANSWER_SECS < t {
            tk.gone = true;
            tk.ended = t;
            tk.why = "The other wallet did not answer within ten minutes, so nothing was started. Nothing was locked or paid.".into();
            if tk.at > 0
                && let Ok(key) = cx.w(|w| Ok(key_of(w, tk.n)))
            {
                let note = Note::Gone {
                    offer: tk.offer.id.clone(),
                };
                let _ = send_note(cx, &tk.offer.key, &key, &note).await;
            }
        }
    }
    let balances = cx.w(|w| Ok(balance_scripts(w)))?;
    end_ran_out(&mut st, t, &balances);
    let mut keys: Vec<u32> = st
        .offers
        .iter()
        .filter(|o| !o.cancelled && (o.offer.expires + 3600 > t || o.taken))
        .map(|o| o.n)
        .collect();
    keys.extend(st.takes.iter().filter(|x| !x.gone).map(|x| x.n));
    keys.extend(st.links.iter().map(|l| l.n));
    keys.sort_unstable();
    keys.dedup();
    let swaps = cx.w(|w| Ok(engine::load(w)))?;
    let active: std::collections::HashSet<String> = swaps
        .iter()
        .filter(|s| !s.stage.finished())
        .map(|s| s.id.clone())
        .collect();
    keys.retain(|n| {
        let links: Vec<&Link> = st.links.iter().filter(|l| l.n == *n).collect();
        links.is_empty() || links.iter().any(|l| active.contains(&l.swap_id))
    });
    for n in keys {
        let key = cx.w(|w| Ok(key_of(w, n)))?;
        let inbox = board::inbox_of(key.public());
        let Ok(v) = cx.get(&format!("/v1/swap/inbox/{inbox}")).await else {
            continue;
        };
        for m in v["messages"].as_array().cloned().unwrap_or_default() {
            let Some(data) = m["data"].as_str() else {
                continue;
            };
            let id = hash(data);
            if st.seen.contains(&id) {
                continue;
            }
            st.seen.push(id);
            let Ok((from, body)) = board::open(&key, data) else {
                continue;
            };
            let Ok(note) = serde_json::from_slice::<Note>(&body) else {
                continue;
            };
            let from_hex = hex::encode(from.to_bytes());
            if let Err(x) = handle(cx, &mut st, n, &key, &from_hex, note).await {
                note_error(format!("swap board: {x}"));
            }
        }
    }
    let swaps = cx.w(|w| Ok(engine::load(w)))?;
    for l in st.links.iter_mut() {
        let Some(s) = swaps.iter().find(|s| s.id == l.swap_id) else {
            continue;
        };
        let Some(code) = &s.code else { continue };
        let fresh = matches!(s.stage, Stage::Requested | Stage::Accepted)
            || (s.gnr_first() && s.role == Role::GnrSeller && s.stage == Stage::Locked)
            || (s.role == Role::BtcSeller && s.stage == Stage::Deposited);
        if fresh && !l.sent.contains(&hash(code)) {
            let key = cx.w(|w| Ok(key_of(w, l.n)))?;
            if send_note(
                cx,
                &l.peer,
                &key,
                &Note::Code {
                    offer: l.offer.clone(),
                    code: code.clone(),
                },
            )
            .await
            .is_ok()
            {
                l.sent.push(hash(code));
            }
        }
    }
    let share = cx.settings.share_prices.unwrap_or(true);
    let gnr_net = cx.x.network();
    for s in swaps.iter().filter(|s| s.stage == Stage::Done) {
        let h = hex::encode(s.hash);
        if !share || st.reported.contains(&h) {
            continue;
        }
        let tried = st.report_tries.iter().position(|(x, _, _)| *x == h);
        let wait = if gnr_net == Network::Devnet {
            10
        } else {
            REPORT_RETRY_SECS
        };
        if tried.is_some_and(|k| st.report_tries[k].1 + wait > t) {
            continue;
        }
        let mut tr = Trade {
            network: gnr_net.as_str().into(),
            hash: h.clone(),
            gnr: s.gnr,
            sats: s.sats,
            nonce: 0,
        };
        tr.seal_pow();
        let net = cx.net;
        let proof = cx.w(|w| Ok(swap_proof(w, net, s, &tr)))?;
        let mut body = serde_json::to_value(&tr)?;
        if let Some(p) = &proof {
            body["paid"] = serde_json::to_value(p)?;
        }
        match cx.post("/v1/swap/trade", &body).await {
            Ok(_) => {
                st.reported.push(h.clone());
                st.report_tries.retain(|(x, _, _)| *x != h);
            }
            Err(x) => {
                let n = match tried {
                    Some(k) => {
                        st.report_tries[k].1 = t;
                        st.report_tries[k].2 += 1;
                        st.report_tries[k].2
                    }
                    None => {
                        st.report_tries.push((h.clone(), t, 1));
                        1
                    }
                };
                if n >= REPORT_TRIES || x.to_string().contains("bad swap proof") {
                    st.reported.push(h.clone());
                    st.report_tries.retain(|(x, _, _)| *x != h);
                }
            }
        }
    }
    for m in st
        .offers
        .iter_mut()
        .filter(|m| m.taken && !m.pending_cleared)
    {
        let Some(l) = st.links.iter().find(|l| l.offer == m.offer.id) else {
            continue;
        };
        let swap = swaps.iter().find(|s| s.id == l.swap_id);
        let over = swap.is_none_or(|s| {
            s.stage.finished()
                || (s.deposit.is_none()
                    && (l.gone_sent || s.created + engine::DEPOSIT_TIMEOUT_SECS + 3600 < t))
        });
        let funded = swap.is_some_and(|s| s.deposit.is_some());
        if over {
            let gone = cx
                .post(
                    "/v1/swap/offers/cancel",
                    &json!({"id": m.offer.id, "secret": m.cancel_secret}),
                )
                .await;
            m.pending_cleared = gone.is_ok();
        } else if !m.pending_sent
            || m.pending_at + PENDING_REFRESH_SECS <= t
            || (funded && !m.funded_sent)
        {
            match announce_pending(cx, m, funded).await {
                Ok(()) => {
                    m.pending_sent = true;
                    m.pending_at = t;
                    m.funded_sent = funded;
                }
                Err(x) if x.to_string().contains("no such offer") => m.pending_cleared = true,
                Err(_) => {}
            }
        }
    }
    let mut again: Vec<MyOffer> = Vec::new();
    for l in st.links.iter_mut() {
        let Some(s) = swaps.iter().find(|s| s.id == l.swap_id) else {
            continue;
        };
        if !s.ended_unlocked() {
            continue;
        }
        if !l.gone_sent {
            let key = cx.w(|w| Ok(key_of(w, l.n)))?;
            if send_note(
                cx,
                &l.peer,
                &key,
                &Note::Gone {
                    offer: l.offer.clone(),
                },
            )
            .await
            .is_ok()
            {
                l.gone_sent = true;
            }
        }
        if let Some(m) = st
            .offers
            .iter_mut()
            .find(|m| m.offer.id == l.offer && m.taken && !m.republished)
        {
            m.republished = true;
            let expires = m.offer.expires;
            if let Some(r) = m.reserve.as_mut()
                && !r.released
            {
                let until = commit_until(r, expires, t);
                if let Some(cm) = r.note() {
                    let _ = cx.w(|w| w.release(&cm, until));
                }
                r.released = true;
                r.free_at = until;
            }
            if m.offer.expires > t + 900 {
                if let Some(f) = m.fund.as_mut().filter(|f| f.closed.is_none()) {
                    f.handed = true;
                }
                again.push(m.clone());
            }
        }
    }
    for m in st.offers.iter_mut().filter(|m| m.taken) {
        if m.fund
            .as_ref()
            .is_none_or(|f| f.closed.is_some() || f.handed)
        {
            continue;
        }
        let mut links = st.links.iter().filter(|l| l.offer == m.offer.id).peekable();
        if links.peek().is_none() {
            continue;
        }
        let over = links.all(|l| {
            swaps
                .iter()
                .find(|s| s.id == l.swap_id)
                .is_none_or(|s| s.stage.finished())
        });
        if over {
            close_fund(
                m,
                false,
                "The swap of this offer is over. What is left at its deposit address is sent back to you.",
            );
        }
    }
    for tk in st.takes.iter_mut() {
        let (Some(f), Some(id)) = (tk.fund.as_mut(), tk.swap_id.as_ref()) else {
            continue;
        };
        if f.closed.is_none()
            && swaps
                .iter()
                .find(|s| s.id == *id)
                .is_none_or(|s| s.stage.finished())
        {
            f.closed = Some(t);
            f.last_check = 0;
            f.status =
                "The swap is over. What is left at its deposit address is sent back to you.".into();
        }
    }
    list_rests(cx, &mut st, &swaps).await;
    end_promises(cx, &mut st, &swaps).await;
    part_answers(cx, &st, &swaps, t).await;
    advance_quick(cx, &mut st).await;
    follow_market(cx, &mut st).await;
    settle_funds(cx, &mut st).await;
    mirror_publish(cx, &mut st, &swaps).await;
    let n = st.seen.len();
    if n > 1000 {
        st.seen.drain(..n - 1000);
    }
    store(cx, &st).await?;
    for m in again {
        let pay = match &m.fund {
            Some(f) if f.handed => Pay::Reuse(Fund {
                d: f.d,
                address: f.address.clone(),
                need: f.need,
                since: now(),
                status: "Publishing the offer again with the bitcoin you deposited.".into(),
                ..Default::default()
            }),
            _ if m.offer.side == Side::SellGnr => Pay::Selling,
            _ => continue,
        };
        let handed = matches!(pay, Pay::Reuse(_));
        let r = publish_offer(
            cx,
            m.offer.side,
            m.offer.gnr,
            m.offer.sats,
            &m.btc_address,
            m.offer.expires.saturating_sub(now()),
            pay,
            m.follow.clone(),
            m.auto.clone(),
        )
        .await;
        if r.is_err() && handed {
            cx.w(|w| {
                let mut st = load(w);
                if let Some(o) = st.offers.iter_mut().find(|o| o.offer.id == m.offer.id) {
                    if let Some(f) = o.fund.as_mut() {
                        f.handed = false;
                    }
                    close_fund(
                        o,
                        false,
                        "The offer could not be published again. Your bitcoin is sent back to you.",
                    );
                }
                save(w, &st)
            })?;
            cx.save().await?;
        }
    }
    Ok(())
}

async fn handle<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    st: &mut State,
    n: u32,
    key: &krypton_crypto::kem::SecretKey,
    from: &str,
    note: Note,
) -> Result<()> {
    match note {
        Note::Code { offer, code } => {
            if st.links.iter().any(|l| l.n == n && l.peer == from) {
                let id = Msg::decode(&code)?.id().to_string();
                ensure!(
                    st.links
                        .iter()
                        .any(|l| l.n == n && l.peer == from && l.swap_id == id),
                    "a code for another swap"
                );
                cx.run(|e| e.receive(&code)).await?;
                return Ok(());
            }
            let msg = Msg::decode(&code)?;
            let (rid, gnr, sats) = match msg {
                Msg::Request2 { id, gnr, sats, .. } => (id, gnr, sats),
                Msg::Request { .. } => {
                    let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                    bail!(engine::UPDATE_HINT)
                }
                _ => bail!("unexpected code"),
            };
            if let Some(mo) = st
                .offers
                .iter_mut()
                .find(|o| o.n == n && o.offer.id == offer && o.offer.side == Side::SellGnr)
            {
                let note = mo.reserve.as_ref().and_then(Reserve::note);
                let links = &st.links;
                let known = cx.w(|w| {
                    Ok(engine::load(w).into_iter().find(|s| {
                        s.id == rid
                            && s.role == Role::GnrSeller
                            && !s.stage.finished()
                            && (s.gnr, s.sats) == (gnr, sats)
                            && s.from_note == note.map(hex::encode)
                            && !links.iter().any(|l| l.swap_id == s.id)
                    }))
                })?;
                let s = match known {
                    Some(s) => s,
                    None => {
                        if mo.taken || mo.cancelled {
                            return send_note(cx, from, key, &Note::Gone { offer }).await;
                        }
                        let auto = mo.auto.as_ref().map(|a| board::Auto { min: a.min });
                        if let Err(x) = board::part_ok(&mo.offer, auto.as_ref(), gnr, sats) {
                            let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                            return Err(x.context("a request with other amounts than the offer"));
                        }
                        ensure!(
                            mo.reserve.as_ref().is_none_or(|r| r.posted),
                            "a request for an offer that is not published yet"
                        );
                        let (shown, promise) = deposit_promised(
                            cx,
                            &code,
                            sats,
                            &mo.offer.id,
                            Some(mo.cancel_secret.as_str()),
                        )
                        .await;
                        if !shown {
                            release_promise(cx, promise.as_ref()).await;
                            let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                            bail!(
                                "a request whose bitcoin this wallet could not see at an address of the buyer's wallet"
                            );
                        }
                        let payout = mo.btc_address.clone();
                        match cx.run(|e| e.accept_seen(&code, &payout, note)).await {
                            Ok(s) => {
                                mo.promise = promise;
                                s
                            }
                            Err(x) => {
                                release_promise(cx, promise.as_ref()).await;
                                let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                                return Err(x);
                            }
                        }
                    }
                };
                mo.part = ((gnr, sats) != (mo.offer.gnr, mo.offer.sats)).then_some((gnr, sats));
                mo.taken = true;
                if announce_pending(cx, mo, false).await.is_ok() {
                    mo.pending_sent = true;
                    mo.pending_at = now();
                }
                st.links.push(Link {
                    swap_id: s.id,
                    offer,
                    n,
                    peer: from.into(),
                    sent: vec![],
                    gone_sent: false,
                });
                return Ok(());
            }
            if let Some(tk) = st.takes.iter_mut().find(|x| {
                x.n == n
                    && x.offer.id == offer
                    && x.swap_id.is_none()
                    && !x.gone
                    && x.offer.side == Side::BuyGnr
            }) {
                ensure!(
                    from == tk.offer.key,
                    "a request from someone other than the maker"
                );
                if (gnr, sats) != tk.amounts() {
                    tk.gone = true;
                    tk.ended = now();
                    tk.why = "The other wallet asked for other amounts than you took, so nothing was started. Nothing was locked or paid.".into();
                    let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                    bail!("a request with other amounts than the offer");
                }
                let addr = tk.btc_address.clone();
                let (shown, promise) = deposit_promised(cx, &code, sats, &offer, None).await;
                if !shown {
                    release_promise(cx, promise.as_ref()).await;
                    tk.gone = true;
                    tk.ended = now();
                    tk.why =
                        "The buyer's bitcoin was not where its wallet said, so nothing was locked."
                            .into();
                    let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                    bail!("a buyer whose bitcoin is not there");
                }
                let s = match cx.run(|e| e.accept_seen(&code, &addr, None)).await {
                    Ok(s) => s,
                    Err(x) => {
                        release_promise(cx, promise.as_ref()).await;
                        return Err(x);
                    }
                };
                tk.promise = promise;
                tk.swap_id = Some(s.id.clone());
                st.links.push(Link {
                    swap_id: s.id,
                    offer,
                    n,
                    peer: from.into(),
                    sent: vec![],
                    gone_sent: false,
                });
                return Ok(());
            }
            if st.offers.iter().any(|o| o.n == n && o.was.contains(&offer)) {
                return send_note(cx, from, key, &Note::Gone { offer }).await;
            }
            bail!("a code for an offer this wallet does not know")
        }
        Note::Take {
            offer,
            gnr: part_gnr,
            sats: part_sats,
        } => {
            let Some(i) = st
                .offers
                .iter()
                .position(|o| o.n == n && o.offer.id == offer && o.offer.side == Side::BuyGnr)
            else {
                if st.offers.iter().any(|o| o.n == n && o.was.contains(&offer)) {
                    return send_note(cx, from, key, &Note::Gone { offer }).await;
                }
                bail!("a take for an unknown offer");
            };
            if !takeable(&st.offers[i], now()) {
                return send_note(cx, from, key, &Note::Gone { offer }).await;
            }
            ensure!(
                st.offers[i].fund.as_ref().is_none_or(|f| f.posted),
                "a take for an offer that is not published yet"
            );
            let fund = st.offers[i]
                .fund
                .as_ref()
                .filter(|f| f.closed.is_none() && !f.handed)
                .map(|f| f.d);
            let whole = (st.offers[i].offer.gnr, st.offers[i].offer.sats);
            let (gnr, sats) = match (part_gnr, part_sats) {
                (Some(g), Some(s)) => (g, s),
                _ => whole,
            };
            let auto = st.offers[i]
                .auto
                .as_ref()
                .map(|a| board::Auto { min: a.min });
            if let Err(x) = board::part_ok(&st.offers[i].offer, auto.as_ref(), gnr, sats) {
                let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                return Err(x.context("a take for other amounts than the offer"));
            }
            let part = (gnr, sats) != whole;
            if part && fund.is_none() {
                let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                bail!("a part of an offer whose bitcoin is not deposited");
            }
            let rest = if part {
                Some(next_deposit(cx, st).await)
            } else {
                None
            };
            let addr = st.offers[i].btc_address.clone();
            let s = match cx
                .run(|e| e.request_with(gnr, sats, &addr, fund, rest))
                .await
            {
                Ok(s) => s,
                Err(x) => {
                    let _ = send_note(cx, from, key, &Note::Gone { offer }).await;
                    return Err(x);
                }
            };
            let mo = &mut st.offers[i];
            mo.part = part.then_some((gnr, sats));
            mo.rest_deposit = rest;
            mo.taken = true;
            if announce_pending(cx, mo, false).await.is_ok() {
                mo.pending_sent = true;
                mo.pending_at = now();
            }
            st.links.push(Link {
                swap_id: s.id,
                offer,
                n,
                peer: from.into(),
                sent: vec![],
                gone_sent: false,
            });
            Ok(())
        }
        Note::Gone { offer } => {
            for tk in st
                .takes
                .iter_mut()
                .filter(|x| x.n == n && x.offer.id == offer)
            {
                tk.gone = true;
            }
            let ids: Vec<String> = st
                .links
                .iter_mut()
                .filter(|l| l.n == n && l.peer == from && l.offer == offer)
                .map(|l| {
                    l.gone_sent = true;
                    l.swap_id.clone()
                })
                .collect();
            for id in ids {
                let _ = cx
                    .run(|e| {
                        e.cancel(
                            &id,
                            "The other side cancelled the swap. Nothing was locked.",
                        )
                    })
                    .await;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub async fn tick<X: ExchangeWallet>(cx: &Cx<'_, X>) {
    if let Err(x) = poll(cx).await {
        note_error(format!("swap board: {x}"));
    }
}

/// The address a request says its bitcoin waits at, and what the chain has there,
/// confirmed and unspent.
async fn deposit_seen<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    code: &str,
) -> Option<(krypton_swap::bitcoin::Address, u64)> {
    let Ok(Some(a)) = engine::prepaid_address(code, cx.net) else {
        return None;
    };
    for attempt in 0..3 {
        let mut budget = krypton_swap::btc::STRANGER_LOOKUPS;
        match cx.chain.unspent_within(cx.x, &a, &mut budget).await {
            Ok(None) => return None,
            Ok(Some(v)) => {
                let have = v
                    .iter()
                    .filter(|u| u.height.is_some())
                    .map(|u| u.value.to_sat())
                    .sum::<u64>();
                return Some((a, have));
            }
            Err(_) if attempt < 2 => cx.x.sleep(2_000).await,
            Err(_) => {}
        }
    }
    None
}

async fn deposit_promised<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    code: &str,
    sats: u64,
    offer: &str,
    cancel_secret: Option<&str>,
) -> (bool, Option<(String, String)>) {
    let Some((_, have)) = deposit_seen(cx, code).await else {
        return (false, None);
    };
    if have < sats {
        return (false, None);
    }
    let secret: [u8; 32] = rand::random();
    let Ok(Some(p)) = engine::promise_of(code, board::release_hash(&secret)) else {
        return (true, None);
    };
    let id = p.id.clone();
    let mut body = serde_json::to_value(&p).unwrap_or_default();
    body["offer"] = json!(offer);
    if let Some(s) = cancel_secret {
        body["secret"] = json!(s);
    }
    match cx.post("/v1/swap/promise", &body).await {
        Ok(v) => {
            let Some(promised) = v["promised"].as_u64() else {
                return (false, None);
            };
            let made = Some((id, hex::encode(secret)));
            if promised > have {
                release_promise(cx, made.as_ref()).await;
                (false, None)
            } else {
                (true, made)
            }
        }
        Err(x) if x.to_string().contains("404") || x.to_string().contains("Not Found") => {
            (true, None)
        }
        Err(_) => (false, None),
    }
}

async fn release_promise<X: ExchangeWallet>(cx: &Cx<'_, X>, p: Option<&(String, String)>) {
    if let Some((id, secret)) = p {
        let _ = cx
            .post(
                "/v1/swap/promise/release",
                &json!({"id": id, "secret": secret}),
            )
            .await;
    }
}

pub fn linked_ids(w: &Wallet) -> std::collections::HashSet<String> {
    load(w).links.into_iter().map(|l| l.swap_id).collect()
}

pub fn gone_ids(w: &Wallet) -> std::collections::HashSet<String> {
    load(w)
        .links
        .into_iter()
        .filter(|l| l.gone_sent)
        .map(|l| l.swap_id)
        .collect()
}

pub fn open_offers(w: &Wallet) -> usize {
    let st = load(w);
    let t = now();
    st.offers
        .iter()
        .filter(|o| !o.cancelled && !o.taken && o.offer.expires > t)
        .count()
        + st.takes
            .iter()
            .filter(|x| !x.gone && x.swap_id.is_none())
            .count()
}

pub fn has_work(w: &Wallet) -> bool {
    let st = load(w);
    let t = now();
    st.offers
        .iter()
        .any(|o| !o.cancelled && !o.taken && o.offer.expires > t)
        || st.takes.iter().any(|x| !x.gone && x.swap_id.is_none())
        || !st.links.is_empty()
        || quick::busy(&st)
        || st.offers.iter().any(|o| ran_out(o, t))
        || st.takes.iter().any(called_off)
        || {
            let balances = balance_scripts(w);
            st.offers
                .iter()
                .filter_map(|o| o.fund.as_ref().map(|f| (f, &o.btc_address)))
                .chain(
                    st.takes
                        .iter()
                        .filter_map(|x| x.fund.as_ref().map(|f| (f, &x.btc_address))),
                )
                .any(|(f, back)| {
                    (!f.handed
                        && !is_balance(f.d)
                        && f.closed.is_some_and(|at| at + FUND_WATCH_SECS > t))
                        || stuck(f, pays_to(back, &balances), t)
                })
        }
}

pub fn quick_work(w: &Wallet) -> bool {
    let st = load(w);
    let t = now();
    let done: std::collections::HashSet<String> = engine::load(w)
        .into_iter()
        .filter(|s| {
            s.stage.finished()
                || !matches!(
                    s.stage,
                    Stage::Requested | Stage::Accepted | Stage::AwaitDeposit
                )
        })
        .map(|s| s.id)
        .collect();
    let n = st
        .offers
        .iter()
        .filter(|o| !o.cancelled && !o.taken && o.offer.expires > t)
        .count()
        + st.takes
            .iter()
            .filter(|x| !x.gone && x.swap_id.is_none())
            .count()
        + st.links
            .iter()
            .filter(|l| !done.contains(&l.swap_id))
            .count();
    (n > 0 && n <= 20) || quick::busy(&st)
}

// The requests of the Swap tab.

pub async fn list<X: ExchangeWallet>(cx: &Cx<'_, X>) -> Result<Value> {
    let raw = cx.get("/v1/swap/offers").await.unwrap_or_default();
    let offers: Vec<Offer> = raw["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| {
            o[if o["side"] == "sell_gnr" {
                "backed"
            } else {
                "deposited"
            }]
            .as_bool()
            .unwrap_or(false)
        })
        .filter_map(|o| serde_json::from_value::<Offer>(o.clone()).ok())
        .filter(|o| swap_id_ok(&o.id))
        .collect();
    let online: std::collections::HashMap<String, bool> = raw["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            Some((
                o["id"].as_str()?.to_string(),
                o["online"].as_bool().unwrap_or(true),
            ))
        })
        .collect();
    let deposited: std::collections::HashSet<String> = raw["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["deposited"].as_bool().unwrap_or(false))
        .filter_map(|o| o["id"].as_str().map(String::from))
        .collect();
    let proven: std::collections::HashSet<String> = raw["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["backed"].as_bool().unwrap_or(false))
        .filter_map(|o| o["id"].as_str().map(String::from))
        .collect();
    let t0 = now();
    let in_progress: Vec<Value> = raw["in_progress"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let id = p["id"].as_str().filter(|id| swap_id_ok(id))?;
            let side: Side = serde_json::from_value(p["side"].clone()).ok()?;
            let (g, s) = (
                p["gnr"].as_u64().unwrap_or(0),
                p["sats"].as_u64().unwrap_or(0).min(MAX_OFFER_SATS),
            );
            let since = p["since"].as_u64().unwrap_or(t0);
            Some(json!({
                "id": id, "side": side, "gnr": g, "sats": s, "since": since,
                "funded": p["funded"].as_bool().unwrap_or(false),
                "part": p["part"].as_bool().unwrap_or(false),
                "gnr_text": format_amount(g),
                "btc_text": Amount::from_sat(s).to_string_in(Denomination::Bitcoin),
                "price": if g > 0 { s as f64 / (g as f64 / 1e8) } else { 0.0 },
                "age": t0.saturating_sub(since),
            }))
        })
        .collect();
    let (st, quick_list) = cx
        .w(|w| {
            let st = load(w);
            let q = quick::quick_view(w, &st);
            Ok((st, q))
        })
        .unwrap_or_default();
    let mine: Vec<&String> = st.offers.iter().map(|o| &o.offer.id).collect();
    let autos: std::collections::HashMap<String, u64> = raw["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| Some((o["id"].as_str()?.to_string(), o["auto"]["min"].as_u64()?)))
        .collect();
    let t = now();
    let view = |o: &Offer| {
        json!({
            "id": o.id, "side": o.side, "gnr": o.gnr, "sats": o.sats,
            "gnr_text": format_amount(o.gnr),
            "btc_text": Amount::from_sat(o.sats).to_string_in(Denomination::Bitcoin),
            "price": o.price(), "expires_in": o.expires.saturating_sub(t),
            "mine": mine.contains(&&o.id),
            "online": mine.contains(&&o.id) || online.get(&o.id).copied().unwrap_or(false),
            "backed": proven.contains(&o.id),
            "deposited": deposited.contains(&o.id),
            "auto": autos.get(&o.id).map(|m| json!({"min": m, "min_text": format_amount(*m)})),
        })
    };
    let mut market = match cx.get("/v1/swap/market").await {
        Ok(m) => m,
        Err(_) => cached_market(),
    };
    market["btc_usd"] = cached_market()["btc_usd"].clone();
    if market["quick"].is_object()
        && let Some(listing) = raw["offers"].as_array()
    {
        let mp = market_price(&market["market"]);
        let band = quick::guard_band(&market["market"]);
        let mut q = market["quick"].take();
        quick::guard_summary(&mut q, listing, mp, band, &mine);
        market["quick"] = q;
    }
    Ok(json!({
        "board": cx.base,
        "offers": offers.iter().map(view).collect::<Vec<_>>(),
        "in_progress": in_progress,
        "my_offers": st.offers.iter().rev().take(200).map(|m| {
            let mut v = view(&m.offer);
            if let Some(f) = &m.follow {
                v["follow"] = json!({"limit": f.limit, "moves": f.moves, "at": f.at, "margin": f.margin * 100.0, "trigger": f.trigger});
            }
            if let Some(why) = &m.stopped {
                v["stopped"] = json!(why);
            }
            if let Some(x) = &m.auto {
                v["auto"] = json!({"min": x.min, "min_text": format_amount(x.min), "group": x.group});
            }
            if let Some((g, s)) = m.part {
                v["part"] = json!({"gnr_text": format_amount(g), "btc_text": btc_text(s)});
            }
            v["taken"] = json!(m.taken); v["cancelled"] = json!(m.cancelled);
            v["expired"] = json!(m.offer.expires <= t);
            if let Some(r) = &m.reserve {
                v["preparing"] = json!(!r.posted && !m.cancelled && !m.taken && m.offer.expires > t);
                v["status"] = json!(r.status);
                v["free_at"] = json!(r.free_at.filter(|u| *u > t));
            }
            if let Some(f) = &m.fund {
                v["preparing"] = json!(!f.posted && f.closed.is_none() && !f.handed && !m.cancelled && !m.taken && m.offer.expires > t);
                v["status"] = json!(f.status);
                v["fund"] = json!({
                    "address": f.address, "need": f.need, "need_text": btc_text(f.need),
                    "seen": f.seen, "seen_text": btc_text(f.seen), "confirmed": f.confirmed,
                    "posted": f.posted, "marked": f.marked, "from_balance": f.from_balance,
                    "closed": f.closed.is_some(), "handed": f.handed, "returned": f.returned,
                    "recent": f.closed.is_some_and(|at| at + 24 * 3600 > t),
                    "back_to": m.btc_address,
                });
            }
            v
        }).collect::<Vec<_>>(),
        "my_takes": st.takes.iter().rev().filter_map(|x| {
            let Some(f) = x.fund.as_ref() else {
                let waiting = !x.gone && x.swap_id.is_none();
                let recent = x.gone && x.swap_id.is_none() && x.ended + 24 * 3600 > t;
                return (waiting || recent).then(|| json!({
                    "id": x.offer.id, "sats": x.offer.sats,
                    "gnr_text": format_amount(x.offer.gnr),
                    "btc_text": btc_text(x.offer.sats),
                    "sell": x.offer.side == Side::BuyGnr,
                    "waiting": waiting,
                    "status": if waiting {
                        "Waiting for the other wallet to answer. It answers within seconds when it is online; if it does not within ten minutes, this ends by itself. Nothing is locked or paid yet."
                    } else {
                        x.why.as_str()
                    },
                }));
            };
            let waiting = !x.gone && x.swap_id.is_none() && f.closed.is_none();
            let recent = f.closed.is_some_and(|at| at + 24 * 3600 > t) && x.swap_id.is_none();
            (waiting || recent).then(|| json!({
                "id": x.offer.id, "sats": x.offer.sats,
                "gnr_text": format_amount(x.offer.gnr),
                "btc_text": btc_text(x.offer.sats),
                "waiting": waiting, "status": f.status,
                "fund": {
                    "address": f.address, "need": f.need, "need_text": btc_text(f.need),
                    "seen": f.seen, "seen_text": btc_text(f.seen), "confirmed": f.confirmed,
                    "closed": f.closed.is_some(), "returned": f.returned,
                    "back_to": x.btc_address, "take": true,
                },
            }))
        }).take(20).collect::<Vec<_>>(),
        "quick": quick_list,
        "for_sale_gnr": raw["for_sale_gnr"].as_u64(),
        "wanted_sats": raw["wanted_sats"].as_u64(),
        "issued": raw["issued"].as_u64(),
        "hold_secs": COMMIT_SECS,
        "follow": {"every_secs": FOLLOW_EVERY_SECS, "min_move": FOLLOW_MIN_MOVE, "max_step": FOLLOW_MAX_STEP, "min_swaps": FOLLOW_MIN_SWAPS},
        "market": market,
    }))
}

#[derive(Deserialize)]
pub struct PublishReq {
    side: Side,
    gnr: String,
    btc: String,
    address: String,
    #[serde(default)]
    hours: Option<u64>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    follow: Option<bool>,
    #[serde(default)]
    limit: Option<f64>,
    #[serde(default)]
    margin: Option<f64>,
    #[serde(default)]
    trigger: Option<f64>,
    #[serde(default)]
    auto: Option<bool>,
    #[serde(default)]
    min: Option<String>,
    #[serde(default)]
    balance: bool,
}

async fn fund_from_balance<X: ExchangeWallet>(cx: &Cx<'_, X>, id: &str) -> Result<()> {
    let mut st = cx.w(|w| Ok(load(w)))?;
    let i = st
        .offers
        .iter()
        .position(|m| m.offer.id == id)
        .context("offer record")?;
    let f = st.offers[i]
        .fund
        .clone()
        .context("the offer has no deposit")?;
    let short = short_of(cx, &st, f.need, Paying::Deposit).await;
    let ok = matches!(short, Ok(None));
    let to = cx.deposit_address(f.d)?;
    let paid = if ok {
        let pay = [(to, f.need)];
        Some(cx.run(|e| e.pay_from(EXT_BALANCE, &pay, EXT_BALANCE)).await)
    } else {
        None
    }
    .transpose();
    if !ok || paid.is_err() {
        st.offers.remove(i);
        store(cx, &st).await?;
        if let Some(why) = short? {
            bail!(why);
        }
        paid?;
    }
    if let Some(fund) = st.offers[i].fund.as_mut() {
        fund.from_balance = true;
        fund.status = "Paid from your Bitcoin balance; the offer is published once that has one confirmation (about ten minutes).".into();
    }
    store(cx, &st).await
}

pub async fn publish<X: ExchangeWallet>(cx: &Cx<'_, X>, r: PublishReq) -> Result<Value> {
    confirm(cx, &r.password).await?;
    let btc = |s: &str| -> Result<u64> {
        Ok(Amount::from_str_in(s.trim(), Denomination::Bitcoin)
            .map_err(|e| anyhow!("invalid BTC amount: {e}"))?
            .to_sat())
    };
    let (gnr, sats, follow) = if r.follow.unwrap_or(false) {
        let limit = r
            .limit
            .filter(|l| l.is_finite() && *l > 0.0)
            .context(match r.side {
                Side::SellGnr => "say the lowest price this offer may go to",
                Side::BuyGnr => "say the highest price this offer may go to",
            })?;
        let market = cx
            .get("/v1/swap/market")
            .await
            .ok()
            .and_then(|m| market_price(&m["market"]))
            .or_else(|| market_price(&cached_market()["market"]))
            .context("there is no market price to follow yet: no swap has completed lately. Publish at a price of your own")?;
        let margin = r.margin.unwrap_or(0.0) / 100.0;
        ensure!(
            margin.is_finite() && margin.abs() <= FOLLOW_MAX_MARGIN + 1e-9,
            "the offer may stand at most 25 % above or below the market price"
        );
        let trigger = r.trigger.filter(|t| *t > 0.0);
        if let Some(t) = trigger {
            ensure!(t.is_finite(), "invalid trigger price");
            ensure!(
                match r.side {
                    Side::SellGnr => t < market,
                    Side::BuyGnr => t > market,
                },
                match r.side {
                    Side::SellGnr =>
                        "the trigger price of a sell offer must be below the market price, or the offer would come down at once",
                    Side::BuyGnr =>
                        "the trigger price of a buy offer must be above the market price, or the offer would come down at once",
                }
            );
        }
        let f = Follow {
            limit,
            at: now(),
            moves: 0,
            margin,
            trigger,
        };
        let (gnr, sats) = match r.side {
            Side::SellGnr => (parse_amount(&r.gnr).context("invalid GNR amount")?, 0),
            Side::BuyGnr => (0, btc(&r.btc)?),
        };
        let (gnr, sats) = amounts_at(r.side, gnr, sats, follow_price(r.side, &f, market))
            .context("the amount is too small or too large for an offer at this price")?;
        (gnr, sats, Some(f))
    } else {
        (
            parse_amount(&r.gnr).context("invalid GNR amount")?,
            btc(&r.btc)?,
            None,
        )
    };
    let secs = r.hours.unwrap_or(24).clamp(1, board::MAX_OFFER_SECS / 3600) * 3600;
    if r.auto.unwrap_or(false) {
        let min = match r.min.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(m) => Some(parse_amount(m).context("invalid smallest part")?),
            None => None,
        };
        cx.w(|_| Ok(()))?;
        let to = if r.balance || r.side == Side::BuyGnr {
            cx.balance_address()?
        } else {
            r.address.clone()
        };
        let ids = publish_lots(cx, r.side, gnr, sats, &to, secs, follow, min).await?;
        return Ok(
            json!({"id": ids[0], "ids": ids, "lots": ids.len(), "listed": false, "fund": null, "auto": true}),
        );
    }
    cx.w(|_| Ok(()))?;
    let buying = r.side == Side::BuyGnr;
    let to = if r.balance || buying {
        cx.balance_address()?
    } else {
        r.address.trim().to_string()
    };
    if buying {
        let st = cx.w(|w| Ok(load(w)))?;
        if let Some(why) = short_of(cx, &st, sats, Paying::Deposit).await? {
            bail!(why);
        }
    }
    let o = publish_offer(
        cx,
        r.side,
        gnr,
        sats,
        &to,
        secs,
        if buying { Pay::Deposit } else { Pay::Selling },
        follow,
        None,
    )
    .await?;
    if buying {
        fund_from_balance(cx, &o.id).await?;
        return Ok(json!({"id": o.id, "listed": false, "fund": null, "from_balance": true}));
    }
    let st = cx.w(|w| Ok(load(w)))?;
    let mine = st.offers.iter().find(|m| m.offer.id == o.id);
    let listed = mine.is_none_or(|m| {
        m.reserve.as_ref().is_none_or(|r| r.posted) && m.fund.as_ref().is_none_or(|f| f.posted)
    });
    let fund = mine.and_then(|m| m.fund.as_ref()).map(|f| {
        json!({"address": f.address, "need": f.need, "need_text": btc_text(f.need),
               "fee_text": btc_text(f.need.saturating_sub(o.sats)), "back_to": to})
    });
    Ok(json!({"id": o.id, "listed": listed, "fund": fund}))
}

#[derive(Deserialize)]
pub struct RecoverReq {
    address: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    count: Option<u32>,
    /// Also look through the desktop wallet's deposit addresses of the same 24 words. An
    /// open offer of the desktop wallet may still need what is there.
    #[serde(default)]
    other_program: bool,
}

/// Looks for bitcoin left at this wallet's deposit addresses for buy offers (the
/// extension's, and the desktop's of the same 24 words when asked) and sends it to
/// `address`; then sends back bitcoin left in the contracts of ended swaps, and says where
/// the rest is. Neither balance is ever emptied here.
pub async fn recover_btc<X: ExchangeWallet>(cx: &Cx<'_, X>, r: RecoverReq) -> Result<Value> {
    confirm(cx, &r.password).await?;
    let net = cx.net;
    engine::btc_address(&r.address, net)?;
    let per_lane = r.count.unwrap_or(3).clamp(1, 50);
    let numbers: Vec<(u32, krypton_swap::bitcoin::Address)> = cx.w(|w| {
        let st = load(w);
        let in_use = deposits_in_use(w, &st);
        Ok(refunds::recover_numbers(&st, per_lane, r.other_program)
            .into_iter()
            .filter(|d| !in_use.contains(d))
            .map(|d| (d, deposit::address(w.swap_seed(), d, net)))
            .collect())
    })?;
    let (mut sent, mut errors) = (Vec::new(), Vec::new());
    let mut full = Vec::new();
    for (d, addr) in &numbers {
        match cx.chain.unspent(cx.x, addr).await {
            Ok(coins) if !coins.is_empty() => full.push(*d),
            Ok(_) => {}
            Err(x) => {
                if errors.len() < 5 {
                    errors.push(format!("{addr}: {x}"));
                }
            }
        }
        cx.x.sleep(100).await;
    }
    for d in &full {
        let to = r.address.clone();
        match cx.run(|e| e.sweep_deposit(*d, &to)).await {
            Ok(Some(id)) => {
                let from = cx.deposit_address(*d)?.to_string();
                cx.w(|w| {
                    refunds::note_recovered(w, &id.to_string(), &from, &r.address);
                    Ok(())
                })?;
                cx.save().await?;
                sent.push(id.to_string());
            }
            Ok(None) => {}
            Err(x) => {
                if errors.len() < 5 {
                    errors.push(format!("{}: {x}", cx.deposit_address(*d)?));
                }
            }
        }
    }
    let contracts: Vec<String> = match cx.chain.tip(cx.x).await {
        Ok(_) => match cx.run(|e| e.refund_left()).await {
            Ok(left) => {
                errors.extend(left.errors);
                left.sent
                    .iter()
                    .filter_map(|m| m.split("sent back (").nth(1)?.split(')').next())
                    .map(str::to_string)
                    .collect()
            }
            Err(x) => {
                errors.push(format!("swap contracts: {x}"));
                vec![]
            }
        },
        Err(x) => {
            errors.push(format!("swap contracts: {x}"));
            vec![]
        }
    };
    let mut v = json!({"checked": numbers.len(), "sent": sent, "errors": errors,
                       "to": r.address, "contracts": contracts});
    v["where"] = refunds::whereabouts(cx).await;
    Ok(v)
}

#[derive(Deserialize)]
pub struct TakeReq {
    id: String,
    address: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    balance: bool,
    /// The terms the owner confirmed (base units, as `/api/board` lists them).
    #[serde(default, deserialize_with = "units")]
    gnr: String,
    #[serde(default, deserialize_with = "units")]
    sats: String,
    #[serde(default)]
    side: Option<String>,
}

/// A number in base units, sent as text or as a JSON number.
fn units<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

#[derive(Deserialize)]
pub struct UntakeReq {
    id: String,
}

pub async fn untake<X: ExchangeWallet>(cx: &Cx<'_, X>, r: UntakeReq) -> Result<Value> {
    cx.w(|w| {
        let mut st = load(w);
        let tk = st
            .takes
            .iter_mut()
            .find(|x| x.offer.id == r.id && !x.gone && x.swap_id.is_none())
            .context("this has started or is over; see Your swaps")?;
        tk.gone = true;
        tk.ended = now();
        tk.why = "Called off by you. Nothing was locked or paid.".into();
        let back = tk.btc_address.clone();
        if let Some(f) = tk.fund.as_mut() {
            f.closed = Some(now());
            f.last_check = 0;
            f.status = format!("Called off. What arrives at the address is sent back to {back}.");
        }
        save(w, &st)
    })?;
    cx.save().await?;
    Ok(json!({"ok": true}))
}

pub async fn take<X: ExchangeWallet>(cx: &Cx<'_, X>, r: TakeReq) -> Result<Value> {
    confirm(cx, &r.password).await?;
    cx.require_active()?;
    let confirmed = Confirmed {
        gnr: r.gnr.clone(),
        sats: r.sats.clone(),
        side: r.side.clone().unwrap_or_default(),
    };
    let (id, _) = take_offer(
        cx,
        &r.id,
        if r.balance { "" } else { &r.address },
        &confirmed,
    )
    .await?;
    Ok(json!({"id": id, "fund": null}))
}

#[derive(Deserialize)]
pub struct CancelReq {
    id: String,
}

/// Takes this wallet's offer `m` off the board for good.
async fn take_down<X: ExchangeWallet>(
    cx: &Cx<'_, X>,
    m: &mut MyOffer,
    fund_status: &str,
) -> Result<()> {
    let listed =
        m.reserve.as_ref().is_none_or(|r| r.posted) && m.fund.as_ref().is_none_or(|f| f.posted);
    if listed {
        cx.post(
            "/v1/swap/offers/cancel",
            &json!({"id": m.offer.id, "secret": m.cancel_secret}),
        )
        .await?;
    }
    m.cancelled = true;
    let expires = m.offer.expires;
    if let Some(r) = m.reserve.as_mut()
        && !r.released
    {
        let until = commit_until(r, expires, now());
        if let Some(cm) = r.note() {
            cx.w(|w| w.release(&cm, until))?;
        }
        r.released = true;
        r.free_at = until;
        r.status.clear();
    }
    close_fund(m, true, fund_status);
    Ok(())
}

pub async fn cancel<X: ExchangeWallet>(cx: &Cx<'_, X>, r: CancelReq) -> Result<Value> {
    let mut st = cx.w(|w| Ok(load(w)))?;
    let m = st
        .offers
        .iter_mut()
        .find(|o| o.offer.id == r.id)
        .context("not your offer")?;
    ensure!(
        !m.taken,
        "this offer was already taken; the swap continues in Your swaps"
    );
    let back = m.btc_address.clone();
    take_down(
        cx,
        m,
        &format!("Cancelled. Sending your bitcoin back to {back}."),
    )
    .await?;
    store(cx, &st).await?;
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchange::replay::Replay;
    use crate::exchange::{Chain, Settings};
    use crate::host::{HttpRequest, HttpResponse};
    use krypton_core::Hash32;
    use krypton_core::types::Transaction as GnrTx;
    use krypton_crypto::field::Digest;
    use krypton_swap::bitcoin::consensus::encode::{deserialize_hex, serialize_hex};
    use krypton_swap::bitcoin::{
        self, OutPoint, Transaction, TxIn, TxOut, absolute::LockTime, transaction::Version,
    };

    const NET: bitcoin::Network = bitcoin::Network::Regtest;
    const BASE: &str = "http://127.0.0.1:3/api";

    /// An Esplora server in memory: one confirmed payment to a deposit address, and every
    /// transaction broadcast (a broadcast spends that payment).
    struct Esplora {
        funding: Transaction,
        to: String,
        sent: RefCell<Vec<Transaction>>,
    }

    impl Host for Esplora {
        async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
            let path = req.url.strip_prefix(BASE).unwrap_or_default();
            let id = self.funding.compute_txid().to_string();
            let spent = !self.sent.borrow().is_empty();
            let body = match (req.method.as_str(), path) {
                ("POST", "/tx") => {
                    let hex = String::from_utf8(req.body.unwrap_or_default())?;
                    let tx: Transaction = deserialize_hex(&hex)?;
                    let txid = tx.compute_txid().to_string();
                    self.sent.borrow_mut().push(tx);
                    txid
                }
                (_, "/fee-estimates") => r#"{"3": 2.0, "6": 2.0}"#.into(),
                (_, "/blocks/tip/height") => "979850".into(),
                (_, p) if p == format!("/address/{}/utxo", self.to) && !spent => json!([{
                    "txid": id, "vout": 0, "value": 32_820,
                    "status": {"confirmed": true, "block_height": 978_322}
                }])
                .to_string(),
                (_, p) if p.starts_with("/address/") && p.ends_with("/utxo") => "[]".into(),
                (_, p) if p == format!("/tx/{id}/hex") => serialize_hex(&self.funding),
                (_, p) if p.contains("/outspend/") => json!({ "spent": spent }).to_string(),
                _ => {
                    return Ok(HttpResponse {
                        status: 404,
                        body: b"not found".to_vec(),
                    });
                }
            };
            Ok(HttpResponse {
                status: 200,
                body: body.into_bytes(),
            })
        }
        async fn get(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn set(&self, _: &str, _: &[u8]) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn now_ms(&self) -> u64 {
            now() * 1000
        }
        async fn sleep(&self, _: u32) {}
    }

    /// The extension with one unlocked wallet, reading the Esplora server above.
    struct Web {
        host: Esplora,
        w: RefCell<Wallet>,
    }

    impl ExchangeWallet for Web {
        type H = Esplora;
        fn host(&self) -> &Esplora {
            &self.host
        }
        fn network(&self) -> Network {
            Network::Devnet
        }
        fn wallet_id(&self) -> Option<String> {
            Some("test".into())
        }
        fn has_wallets(&self) -> bool {
            true
        }
        fn with_wallet<T>(&self, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
            f(&mut self.w.borrow_mut())
        }
        async fn save_wallet(&self) -> Result<()> {
            Ok(())
        }
        async fn sync_wallet(&self) -> Result<()> {
            Ok(())
        }
        async fn confirm_password(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn node_urls(&self) -> Vec<String> {
            vec![]
        }
        async fn gnr_witness(&self, _: u64) -> Result<(Vec<Digest>, Digest)> {
            Err(anyhow!("no node"))
        }
        async fn gnr_submit(&self, _: &GnrTx) -> Result<Hash32> {
            Err(anyhow!("no node"))
        }
        async fn gnr_block_txs(&self, _: u64) -> Result<Vec<GnrTx>> {
            Ok(vec![])
        }
        async fn gnr_mempool(&self) -> Result<Vec<GnrTx>> {
            Ok(vec![])
        }
        async fn sleep(&self, _: u32) {}
    }

    fn test_wallet() -> (std::path::PathBuf, Wallet) {
        let dir = std::env::temp_dir().join(format!("gk-web-board-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = Wallet::create(
            &dir.join("w.krypton"),
            "a test password 123",
            &krypton_wallet_core::keys::new_mnemonic(),
            "",
            Network::Devnet,
            0,
            krypton_crypto::kdf::Argon2Params::TEST,
        )
        .unwrap();
        (dir, w)
    }

    /// A buy offer published from the balance as Evo's was: its bitcoin confirmed at deposit
    /// `d`, the offer on the board, its deposit not closed.
    fn evo(w: &Wallet, d: u32, expires: u64) -> MyOffer {
        let seed = w.swap_seed();
        serde_json::from_value(json!({
            "n": 1,
            "offer": {
                "id": "ab".repeat(16), "network": "devnet", "btc_network": "regtest",
                "side": "buy_gnr", "gnr": 1_000_000_000u64, "sats": 31_820, "key": "",
                "expires": expires, "cancel": "", "nonce": 0
            },
            "cancel_secret": "",
            "btc_address": deposit::address(seed, EXT_BALANCE, NET).to_string(),
            "taken": false,
            "cancelled": false,
            "fund": {
                "d": d, "address": deposit::address(seed, d, NET).to_string(), "need": 32_820,
                "seen": 32_820, "confirmed": 32_820, "posted": true, "marked": true,
                "from_balance": true
            }
        }))
        .unwrap()
    }

    fn fund(st: &State) -> &Fund {
        st.offers[0].fund.as_ref().unwrap()
    }

    /// Evo's state in the extension: a buy offer that ran its time without a seller and no
    /// swap ever. The round goes on, one round closes the deposit, and its bitcoin goes back
    /// to the extension's balance.
    #[test]
    fn an_expired_buy_offer_with_no_other_work_is_closed_and_swept_to_the_balance() {
        let (dir, mut w) = test_wallet();
        let t = now();
        let d = EXT_DEPOSITS + 7;
        let mut st = State {
            offers: vec![evo(&w, d, t - 1)],
            lane: Some(7),
            deposits: 1,
            ..Default::default()
        };
        save(&mut w, &st).unwrap();
        assert!(has_work(&w) && crate::exchange::swaps::has_work(&w));
        end_ran_out(&mut st, t, &balance_scripts(&w));
        assert!(fund(&st).closed.is_some() && !ran_out(&st.offers[0], t));
        let dep = deposit::address(w.swap_seed(), d, NET);
        let bal = deposit::address(w.swap_seed(), EXT_BALANCE, NET);
        let funding = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn::default()],
            output: vec![TxOut {
                value: Amount::from_sat(32_820),
                script_pubkey: dep.script_pubkey(),
            }],
        };
        let coin = OutPoint::new(funding.compute_txid(), 0);
        let web = Web {
            host: Esplora {
                funding,
                to: dep.to_string(),
                sent: RefCell::new(vec![]),
            },
            w: RefCell::new(w),
        };
        let spec = format!("esplora:{BASE}");
        let chain = Chain::connect(&spec).unwrap();
        let cx = Cx {
            x: &web,
            rp: Replay::new(&chain),
            chain,
            net: NET,
            spec,
            base: BASE.into(),
            settings: Settings::default(),
        };
        // While a swap still runs from the deposit, it is the swap's.
        let swap = |stage: &str| {
            let z = "00".repeat(32);
            json!([{
                "id": "s1", "index": 1, "role": "btc_seller",
                "gnr_network": Network::Devnet, "btc_network": "regtest",
                "gnr": 100_000_000u64, "sats": 31_820, "hash": z,
                "claim_fee": 1000, "claim_outputs": [z, z],
                "btc_refund_pub": "", "btc_claim_pub": null, "gnr_refund_height": null,
                "refund_outputs": null, "refund_fee": null, "btc_refund_height": null,
                "deposit": null, "btc_address": "", "stage": stage, "code": null,
                "lock_cm": null, "btc_spend": null, "status": "", "log": [], "created": 0,
                "fund": d, "paid_tx": null,
            }])
        };
        let held = |stage: &str| {
            let mut w = web.w.borrow_mut();
            w.set_app_data("swaps", swap(stage)).unwrap();
            assert_eq!(engine::load(&w).len(), 1);
        };
        held("locked");
        assert!(!futures::executor::block_on(settle_funds(&cx, &mut st)));
        assert!(web.host.sent.borrow().is_empty());
        held("done");
        assert!(futures::executor::block_on(settle_funds(&cx, &mut st)));
        {
            let sent = web.host.sent.borrow();
            assert_eq!(sent.len(), 1);
            let tx = &sent[0];
            assert_eq!(tx.input[0].previous_output, coin);
            assert_eq!(tx.output.len(), 1);
            assert_eq!(tx.output[0].script_pubkey, bal.script_pubkey());
            let back = tx.output[0].value.to_sat();
            assert!(back < 32_820 && back > 32_820 - 1_000, "{back}");
            assert_eq!(fund(&st).returned, vec![tx.compute_txid().to_string()]);
        }
        assert_eq!(fund(&st).seen, 0);
        assert!(!futures::executor::block_on(settle_funds(&cx, &mut st)));
        assert_eq!(web.host.sent.borrow().len(), 1, "not sent twice");
        drop(cx);
        let mut w = web.w.into_inner();
        save(&mut w, &st).unwrap();
        assert!(has_work(&w), "watched for late payments");
        assert!(!deposits_in_use(&w, &st).contains(&d));
        drop(w);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Open offers and handed deposits are left as they were; an unfunded expired offer
    /// counts only until closed and watched; a deposit still holding bitcoin after its watch
    /// counts (dust does not); a purchase called off with its deposit open is closed.
    #[test]
    fn what_keeps_the_round_going_and_what_stops_it() {
        let (dir, mut w) = test_wallet();
        let t = now();
        let open = evo(&w, EXT_DEPOSITS + 1, t + 600);
        let bal = balance_scripts(&w);
        let ext = deposit::address(w.swap_seed(), EXT_BALANCE, NET).to_string();
        let elsewhere = deposit::address(w.swap_seed(), EXT_DEPOSITS + 99, NET).to_string();
        let mut check = |st: &State| {
            save(&mut w, st).unwrap();
            has_work(&w)
        };
        let mut st = State {
            offers: vec![open],
            ..Default::default()
        };
        assert!(check(&st));
        assert!(takeable(&st.offers[0], t));
        end_ran_out(&mut st, t, &bal);
        assert!(fund(&st).closed.is_none(), "an open offer stays open");

        st.offers[0].offer.expires = t - 1;
        assert!(
            !takeable(&st.offers[0], t),
            "a take after its time finds it gone"
        );
        st.offers[0].fund.as_mut().unwrap().handed = true;
        assert!(!check(&st));
        end_ran_out(&mut st, t, &bal);
        assert!(fund(&st).closed.is_none(), "a handed deposit is not closed");
        st.offers[0].fund.as_mut().unwrap().closed = Some(t - 10 * 86_400);
        assert!(!check(&st), "nor counted when closed long ago");

        let f = st.offers[0].fund.as_mut().unwrap();
        (f.handed, f.closed, f.posted, f.seen, f.confirmed) = (false, None, false, 0, 0);
        assert!(check(&st), "unfunded and expired: one round closes it");
        end_ran_out(&mut st, t, &bal);
        assert!(fund(&st).closed.is_some());
        st.offers[0].offer.expires = t + 600;
        assert!(
            !takeable(&st.offers[0], t),
            "nor after its deposit was closed"
        );
        st.offers[0].offer.expires = t - 1;
        assert!(check(&st), "watched for three days");
        st.offers[0].fund.as_mut().unwrap().closed = Some(t - FUND_WATCH_SECS - 1);
        assert!(!check(&st), "then nothing keeps the round going");

        st.offers[0].fund.as_mut().unwrap().seen = 32_820;
        assert!(check(&st), "still holding bitcoin after its watch");
        assert!(stuck(fund(&st), true, t));
        st.offers[0].fund.as_mut().unwrap().stuck_tries = STUCK_TRIES;
        assert!(!check(&st), "given up after its tries");
        st.offers[0].fund.as_mut().unwrap().stuck_tries = 0;
        st.offers[0].fund.as_mut().unwrap().closed = Some(t - FUND_WATCH_SECS - STUCK_SECS - 1);
        assert!(!check(&st), "and after `STUCK_SECS`");
        st.offers[0].fund.as_mut().unwrap().closed = Some(t - FUND_WATCH_SECS - 1);
        st.offers[0].btc_address = elsewhere.clone();
        assert!(
            !check(&st),
            "not tried by itself towards an address its owner gave"
        );
        st.offers[0].btc_address = ext.clone();
        st.offers[0].fund.as_mut().unwrap().seen = STUCK_MIN_SATS - 1;
        assert!(!check(&st), "too little to send back");

        let take = |d: u32, to: &str| -> MyTake {
            serde_json::from_value(json!({
                "n": 2, "offer": st.offers[0].offer, "btc_address": to, "swap_id": null,
                "gone": true, "at": t - 40 * 86_400,
                "fund": {"d": d, "address": "", "need": 20_000, "seen": 20_000}
            }))
            .unwrap()
        };
        let mut st2 = State {
            takes: vec![take(EXT_DEPOSITS + 2, &ext)],
            ..Default::default()
        };
        assert!(check(&st2));
        end_ran_out(&mut st2, t, &bal);
        assert_eq!(st2.takes[0].fund.as_ref().unwrap().closed, Some(t));
        let mut st3 = State {
            takes: vec![take(EXT_BALANCE, &ext)],
            ..Default::default()
        };
        assert!(!check(&st3));
        end_ran_out(&mut st3, t, &bal);
        assert!(st3.takes[0].fund.as_ref().unwrap().closed.is_none());
        // A purchase paid from the balance whose swap is over is not watched as a deposit.
        let mut paid = take(EXT_BALANCE, &ext);
        paid.swap_id = Some("s1".into());
        paid.fund.as_mut().unwrap().closed = Some(t - 60);
        assert!(!check(&State {
            takes: vec![paid],
            ..Default::default()
        }));
        // Called off long ago towards an address its owner gave: closed as of then.
        let mut st4 = State {
            takes: vec![take(EXT_DEPOSITS + 3, &elsewhere)],
            ..Default::default()
        };
        end_ran_out(&mut st4, t, &bal);
        assert_eq!(
            st4.takes[0].fund.as_ref().unwrap().closed,
            Some(t - 40 * 86_400)
        );
        assert_eq!(st4.takes[0].fund.as_ref().unwrap().status, LEFT_TO_LOOK);
        // An offer of an address its owner gave, ended long ago: the same.
        let mut old = evo(&w, EXT_DEPOSITS + 4, t - 40 * 86_400);
        old.btc_address = elsewhere.clone();
        let mut st5 = State {
            offers: vec![old],
            ..Default::default()
        };
        end_ran_out(&mut st5, t, &bal);
        assert_eq!(fund(&st5).closed, Some(t - 40 * 86_400));
        assert_eq!(fund(&st5).status, LEFT_TO_LOOK);
        drop(w);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A take goes ahead only on exactly the terms the owner confirmed: the GNR, the
    /// bitcoin and the side; missing terms are refused as well.
    #[test]
    fn a_take_needs_the_confirmed_terms() {
        let offer = Offer {
            id: "o1".into(),
            network: "devnet".into(),
            btc_network: "regtest".into(),
            side: Side::SellGnr,
            gnr: 500_000_000,
            sats: 25_000,
            key: String::new(),
            expires: 0,
            cancel: String::new(),
            nonce: 0,
        };
        let c = |gnr: &str, sats: &str, side: &str| Confirmed {
            gnr: gnr.into(),
            sats: sats.into(),
            side: side.into(),
        };
        assert!(terms_confirmed(&offer, &c("500000000", "25000", "sell_gnr")).is_ok());
        assert!(terms_confirmed(&offer, &c(" 500000000", "25000 ", " sell_gnr")).is_ok());
        for (gnr, sats, side) in [
            ("500000000", "25001", "sell_gnr"),
            ("499999999", "25000", "sell_gnr"),
            ("500000000", "25000", "buy_gnr"),
            ("500000000", "25000", ""),
            ("", "25000", "sell_gnr"),
            ("500000000", "", "sell_gnr"),
            ("5 GNR", "25000", "sell_gnr"),
        ] {
            let e = terms_confirmed(&offer, &c(gnr, sats, side)).unwrap_err();
            assert_eq!(
                e.to_string(),
                "The offer changed. Check the new terms.",
                "{gnr} {sats} {side}"
            );
        }
        // Numbers are read as base units too; a body without the side has none.
        let r: TakeReq = serde_json::from_value(
            json!({"id": "o1", "address": "", "gnr": 500000000u64, "sats": 25000, "side": null}),
        )
        .unwrap();
        assert_eq!((r.gnr.as_str(), r.sats.as_str()), ("500000000", "25000"));
        assert_eq!(r.side, None);
    }

    #[test]
    fn deposit_numbers_of_the_extension_never_meet_the_desktops() {
        let st = State {
            lane: Some(63),
            deposits: 99_999,
            ..Default::default()
        };
        let desktop_max = 63 + DEPOSIT_LANES * 100_000;
        let ext_min = EXT_DEPOSITS;
        assert!(desktop_max < ext_min);
        let ext_max = EXT_DEPOSITS + st.lane.unwrap() + DEPOSIT_LANES * st.deposits;
        assert!(
            ext_max < deposit::BALANCE,
            "below both balances and the mirror's key"
        );
        assert_ne!(EXT_BALANCE, deposit::BALANCE);
    }

    #[test]
    fn look_and_send_back_keeps_to_the_extensions_own_addresses_unless_asked() {
        let st = State {
            lane: Some(5),
            deposits: 4,
            ..Default::default()
        };
        let own = refunds::recover_numbers(&st, 3, false);
        assert!(
            !own.is_empty()
                && own
                    .iter()
                    .all(|d| *d >= EXT_DEPOSITS && *d < deposit::BALANCE)
        );
        assert!(
            own.contains(&(EXT_DEPOSITS + 5 + DEPOSIT_LANES * 6)),
            "its own lane in full"
        );
        let both = refunds::recover_numbers(&st, 3, true);
        assert!(
            both.iter().any(|d| *d < DEPOSIT_LANES),
            "the desktop's lanes only when asked"
        );
        assert!(own.iter().all(|d| both.contains(d)));
        for v in [&own, &both] {
            assert!(
                !v.contains(&EXT_BALANCE) && !v.contains(&deposit::BALANCE),
                "never a balance"
            );
        }
        let r: RecoverReq =
            serde_json::from_value(json!({"address": "x", "password": "p"})).unwrap();
        assert!(!r.other_program, "off unless the request says so");
        let r: RecoverReq =
            serde_json::from_value(json!({"address": "x", "other_program": true})).unwrap();
        assert!(r.other_program);
    }

    #[test]
    fn the_board_state_reads_as_the_desktop_writes_it() {
        let v =
            json!({"next": 0, "offers": [], "takes": [], "links": [], "seen": [], "reported": []});
        let st: State = serde_json::from_value(v).unwrap();
        assert!(st.offers.is_empty() && st.lane.is_none());
    }
}
