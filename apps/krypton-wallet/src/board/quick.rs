//! Quick Swap (1.0.46) from the wallet's side.
//!
//! * **Taking**: buy or sell an amount of GNR at the best prices on the board in one step.
//!   The wallet spreads it over up to `board::MAX_PARTS` Quick Swap offers whose makers
//!   are online and whose coins are there, each part its own atomic swap. Buying pays from
//!   the wallet's Bitcoin balance at once; selling is paid into it. A part that does not
//!   start is replaced by another, never at a worse price than the one the user accepted.
//! * **Making**: a Quick Swap offer is swapped in parts by itself. After a part, what is
//!   left of the offer goes back on the board as soon as its coins are in a block again.
//! * **The Bitcoin balance**: one address of the wallet's own (`deposit::BALANCE`).

use super::*;
pub mod stop;
use std::collections::{HashMap, HashSet};

/// A Quick Swap offer on the board: as listed, as an offer, and its setting.
pub(super) struct Listed {
    raw: Value,
    offer: Offer,
    auto: board::Auto,
    /// Its price is beyond the price guard: Quick Swap never takes it.
    far: bool,
}

/// The Quick Swap price guard (1.0.48): a part is never more than this much worse for the
/// taker than the market price (dearer when buying GNR, cheaper when selling it), when the
/// price rests on enough verified swaps. Anyone can post an offer at any price; one click
/// must not buy at a price far from what GNR trades at.
pub const QUICK_GUARD: f64 = 0.20;
/// The guard while the price is still forming or the market is thin.
pub const QUICK_GUARD_THIN: f64 = 0.10;

/// The guard for the board's market `m` (`/v1/swap/market` → `market`).
pub(super) fn guard_band(m: &Value) -> f64 {
    if m["status"] == "verified" && m["depth"] != "thin" {
        QUICK_GUARD
    } else {
        QUICK_GUARD_THIN
    }
}

/// Whether the board says the swaps are running away from the published price: Quick Swap
/// waits until the price has caught up (the offer board works as usual meanwhile).
pub(super) fn paused(m: &Value) -> bool {
    m["volatile"].as_bool().unwrap_or(false)
}

/// The worst price (sat per GNR) Quick Swap takes from offers of `side`: the market price,
/// or without one the best of `prices` (that side's offers), `band` worse for the taker.
/// `None` when there is nothing to measure against.
pub(super) fn guard_limit(
    side: Side,
    market: Option<f64>,
    prices: &[f64],
    band: f64,
) -> Option<f64> {
    let ok = prices.iter().copied().filter(|p| p.is_finite() && *p > 0.0);
    let best = match side {
        Side::SellGnr => ok.min_by(f64::total_cmp),
        Side::BuyGnr => ok.max_by(f64::total_cmp),
    };
    let reference = market.filter(|m| m.is_finite() && *m > 0.0).or(best)?;
    Some(match side {
        Side::SellGnr => reference * (1.0 + band),
        Side::BuyGnr => reference * (1.0 - band),
    })
}

/// Screen the book against the market band, without widening it by an epsilon.
/// The user's separate execution limit is checked against integer amounts below.
pub(super) fn near(side: Side, price: f64, limit: Option<f64>) -> bool {
    limit.is_none_or(|l| match side {
        Side::SellGnr => price <= l,
        Side::BuyGnr => price >= l,
    })
}

/// Marks the offers of `book` beyond the price guard of their side.
fn mark_far(book: &mut [Listed], market: Option<f64>, band: f64) {
    for side in [Side::SellGnr, Side::BuyGnr] {
        let prices: Vec<f64> = book
            .iter()
            .filter(|l| l.offer.side == side)
            .map(|l| l.offer.price())
            .collect();
        let limit = guard_limit(side, market, &prices, band);
        for l in book.iter_mut().filter(|l| l.offer.side == side) {
            l.far = !near(side, l.offer.price(), limit);
        }
    }
}

/// The board's Quick Swap summary (`/v1/swap/market` → `quick`) with the price guard
/// applied: each side counts only the offers Quick Swap takes, and says how many it leaves
/// out. `offers` is the board's listing (`/v1/swap/offers` → `offers`). This wallet's own
/// offers (`mine`) are not counted (it cannot swap with itself) but said (`mine` per side).
pub(super) fn guard_summary(
    quick: &mut Value,
    offers: &[Value],
    market: Option<f64>,
    band: f64,
    mine: &[&String],
) {
    /// An offer as the summary counts it: GNR, sat, price.
    type Live = (u64, u64, f64);
    let own = |o: &Value| {
        o["id"]
            .as_str()
            .is_some_and(|id| mine.iter().any(|m| m.as_str() == id))
    };
    for (key, side) in [("sell", Side::SellGnr), ("buy", Side::BuyGnr)] {
        let of_side =
            |o: &&Value| serde_json::from_value::<Side>(o["side"].clone()).ok() == Some(side);
        let mine_n = offers
            .iter()
            .filter(of_side)
            .filter(|o| o["auto"].is_object() && own(o))
            .count();
        let live: Vec<Live> = offers
            .iter()
            .filter(|o| !own(o))
            .filter(|o| o["auto"].is_object() && o["online"].as_bool().unwrap_or(false))
            .filter(|o| serde_json::from_value::<Side>(o["side"].clone()).ok() == Some(side))
            .filter(|o| match side {
                Side::SellGnr => o["backed"].as_bool().unwrap_or(false),
                Side::BuyGnr => o["deposited"].as_bool().unwrap_or(false),
            })
            .filter_map(|o| {
                let (g, s) = (o["gnr"].as_u64()?, o["sats"].as_u64()?);
                (g > 0).then(|| (g, s, price_of(g, s)))
            })
            .collect();
        let prices: Vec<f64> = live.iter().map(|x| x.2).collect();
        let limit = guard_limit(side, market, &prices, band);
        let (ok, far): (Vec<Live>, Vec<Live>) =
            live.into_iter().partition(|x| near(side, x.2, limit));
        let best = match side {
            Side::SellGnr => ok.iter().map(|x| x.2).min_by(f64::total_cmp),
            Side::BuyGnr => ok.iter().map(|x| x.2).max_by(f64::total_cmp),
        };
        let s = &mut quick[key];
        if !s.is_object() {
            *s = json!({});
        }
        s["offers"] = json!(ok.len());
        s["gnr"] = json!(ok.iter().map(|x| x.0).sum::<u64>());
        s["sats"] = json!(ok.iter().map(|x| x.1).sum::<u64>());
        s["best"] = json!(best);
        s["mine"] = json!(mine_n);
        s["far_offers"] = json!(far.len());
        s["far_gnr"] = json!(far.iter().map(|x| x.0).sum::<u64>());
        s["far_sats"] = json!(far.iter().map(|x| x.1).sum::<u64>());
        s["guard"] = json!(limit);
    }
    quick["guard_pct"] = json!((band * 100.0).round());
}

/// The Quick Swap offers that can be swapped with right now: their makers are online,
/// their coins are there (sell offers: GNR proven and unmoved; buy offers: bitcoin found
/// at the deposit), they run long enough for a swap, and they are not this wallet's own
/// or already taken by it.
fn book(e: &Engine<'_, Multi>, base: &str, st: &State) -> Result<Vec<Listed>> {
    let v = get(base, "/v1/swap/offers")?;
    Ok(book_from(e, &v, st))
}

/// The best parts for `want` among `book`, leaving out the offers in `skip`.
fn plan_in(
    book: &[Listed],
    buying: bool,
    want: board::Want,
    skip: &[String],
    max: usize,
) -> Vec<board::Part> {
    let v: Vec<(Offer, board::Auto)> = book
        .iter()
        .filter(|l| !l.far && !skip.contains(&l.offer.id))
        .map(|l| (l.offer.clone(), l.auto.clone()))
        .collect();
    board::plan(&v, buying, want, max)
}

/// Every offer of `book` that can swap `want` (or as much of it as it holds), one part
/// each, best price first, with whether it is beyond the price guard: the user picks one,
/// whatever its distance from the market price.
fn options_in(book: &[Listed], buying: bool, want: board::Want) -> Vec<(board::Part, bool)> {
    let mut v: Vec<(board::Part, bool)> = book
        .iter()
        .filter(|l| (l.offer.side == Side::SellGnr) == buying)
        .filter_map(|l| {
            board::plan(&[(l.offer.clone(), l.auto.clone())], buying, want, 1)
                .into_iter()
                .next()
                .map(|p| (p, l.far))
        })
        .collect();
    v.sort_by(|a, b| {
        let (pa, pb) = (price_of(a.0.gnr, a.0.sats), price_of(b.0.gnr, b.0.sats));
        let by = if buying {
            pa.total_cmp(&pb)
        } else {
            pb.total_cmp(&pa)
        };
        by.then(b.0.gnr.cmp(&a.0.gnr))
    });
    v
}

/// The part of offer `id` for `want`, only when it is exactly what the user confirmed
/// (`gnr`, `sats`): a maker that changed its price lists a new offer, and a part that
/// came out otherwise is refused.
fn pick(
    book: &[Listed],
    buying: bool,
    want: board::Want,
    id: &str,
    gnr: u64,
    sats: u64,
) -> Result<board::Part> {
    let p = options_in(book, buying, want)
        .into_iter()
        .map(|x| x.0)
        .find(|p| p.id == id)
        .context("this offer is no longer on the board")?;
    ensure!(
        (p.gnr, p.sats) == (gnr, sats),
        "prices moved since you looked: look at the new quote and swap again"
    );
    Ok(p)
}

/// The most offers a quote lists to pick from.
const MAX_OPTIONS: usize = 20;

fn price_of(gnr: u64, sats: u64) -> f64 {
    if gnr == 0 {
        0.0
    } else {
        sats as f64 / (gnr as f64 / 1e8)
    }
}

/// The quote already includes the approved slippage. Check the actual whole
/// satoshis for each initial or replacement part, after maker-side rounding.
fn within(buying: bool, p: &board::Part, limit: f64) -> bool {
    board::within_price_limit(buying, p.gnr, p.sats, limit)
}

/// The Bitcoin balance: what is there, confirmed and in all (less what this wallet
/// spent itself moments ago), and what running Quick Swap purchases will still pay.
pub(super) struct Balance {
    pub confirmed: u64,
    pub total: u64,
    pub committed: u64,
    /// Of what is not in a block yet: the change of the wallet's own payments. It is the
    /// wallet's own bitcoin on its way back, not a deposit someone sent.
    pub change: u64,
    /// Coins still in the Bitcoin mempool, and when this program first saw the oldest.
    pub pending_coins: usize,
    pub pending_since: Option<u64>,
    pub pending_ids: Vec<krypton_swap::bitcoin::OutPoint>,
}

/// When this program first saw each coin that is not in a block yet (Unix time). Only the
/// page reads it, to show how long a deposit has waited for its first block; it is not
/// kept when the program ends.
static FIRST_SEEN: std::sync::Mutex<Vec<(krypton_swap::bitcoin::OutPoint, u64)>> =
    std::sync::Mutex::new(Vec::new());

fn pending_since(coins: &[krypton_swap::btc::Utxo]) -> Option<u64> {
    let now = krypton_core::now();
    let mut seen = FIRST_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    // Other wallets of this program have coins of their own in the list: drop by age only.
    seen.retain(|(_, t)| now.saturating_sub(*t) < 14 * 86_400);
    let mut oldest = None;
    for c in coins.iter().filter(|c| c.height.is_none()) {
        let t = match seen.iter().find(|(op, _)| *op == c.outpoint) {
            Some((_, t)) => *t,
            None => {
                seen.push((c.outpoint, now));
                now
            }
        };
        oldest = Some(oldest.map_or(t, |o: u64| o.min(t)));
    }
    oldest
}

/// What the balance is promised to and has not paid yet: purchases taken on the board,
/// and swaps by codes that pay from it. The same bitcoin is never promised twice.
fn committed(w: &Wallet, st: &State) -> u64 {
    committed_in(&engine::load(w), st)
}

fn committed_in(swaps: &[engine::Swap], st: &State) -> u64 {
    // A swap that still has to pay: running, nothing paid, not ended before it paid.
    let owes = |s: &engine::Swap| !s.stage.finished() && s.paid_tx.is_none() && !s.ended_unlocked();
    let takes: Vec<&MyTake> = st
        .takes
        .iter()
        .filter(|x| x.fund.as_ref().is_some_and(|f| f.d == deposit::BALANCE))
        .collect();
    let taken = takes
        .iter()
        .filter(|x| !x.gone)
        .filter(|x| match &x.swap_id {
            None => true,
            Some(id) => swaps.iter().find(|s| s.id == *id).is_some_and(owes),
        })
        .map(|x| x.amounts().1)
        .fold(0u64, u64::saturating_add);
    // Swaps that pay from the balance without a purchase on the board behind them.
    let direct = swaps
        .iter()
        .filter(|s| s.role == engine::Role::BtcSeller && s.fund == Some(deposit::BALANCE))
        .filter(|s| owes(s))
        .filter(|s| {
            !takes
                .iter()
                .any(|x| x.swap_id.as_deref() == Some(s.id.as_str()))
        })
        .map(|s| s.sats)
        .fold(0u64, u64::saturating_add);
    taken.saturating_add(direct)
}

/// Whether each waiting coin is change of the wallet's own payments, as last found, and
/// when: what a payment spends never changes, so a coin found to be change is not asked
/// about again, and one that was not is asked about once a minute at most.
type ChangeSeen = (krypton_swap::bitcoin::OutPoint, bool, u64);
static CHANGE_SEEN: std::sync::Mutex<Vec<ChangeSeen>> = std::sync::Mutex::new(Vec::new());
/// The most waiting coins looked at in one go (anyone can send dust to an address).
const CHANGE_LOOKS: usize = 4;

/// How much of the waiting bitcoin in `coins` is change of the wallet's own payments.
fn change_in(e: &Engine<'_, Multi>, coins: &[krypton_swap::btc::Utxo]) -> u64 {
    let now = krypton_core::now();
    let known: Vec<ChangeSeen> = {
        let mut k = CHANGE_SEEN.lock().unwrap_or_else(|e| e.into_inner());
        k.retain(|(_, _, t)| now.saturating_sub(*t) < 14 * 86_400);
        k.clone()
    };
    let (mut sum, mut looked, mut found) = (0u64, 0usize, Vec::new());
    for c in coins.iter().filter(|c| c.height.is_none()) {
        let own = match known.iter().find(|(op, _, _)| *op == c.outpoint) {
            Some((_, true, _)) => true,
            Some((_, false, t)) if now.saturating_sub(*t) < 60 => false,
            _ if looked < CHANGE_LOOKS => {
                looked += 1;
                let own = e.is_change(deposit::BALANCE, c);
                found.push((c.outpoint, own, now));
                own
            }
            _ => false,
        };
        if own {
            sum = sum.saturating_add(c.value.to_sat());
        }
    }
    if !found.is_empty() {
        let mut k = CHANGE_SEEN.lock().unwrap_or_else(|e| e.into_inner());
        k.retain(|(op, _, _)| !found.iter().any(|(f, _, _)| f == op));
        k.extend(found);
    }
    sum
}

pub(super) fn balance(e: &Engine<'_, Multi>, st: &State) -> Result<Balance> {
    let coins = e.deposit_coins(deposit::BALANCE)?;
    Ok(Balance {
        confirmed: coins
            .iter()
            .filter(|c| c.height.is_some())
            .map(|c| c.value.to_sat())
            .sum(),
        total: coins.iter().map(|c| c.value.to_sat()).sum(),
        committed: committed(e.wallet, st),
        change: change_in(e, &coins),
        pending_coins: coins.iter().filter(|c| c.height.is_none()).count(),
        pending_since: pending_since(&coins),
        pending_ids: {
            let mut v: Vec<_> = coins
                .iter()
                .filter(|c| c.height.is_none())
                .map(|c| c.outpoint)
                .collect();
            v.sort();
            v
        },
    })
}

/// How long an answer about waiting bitcoin is kept: the page asks every few seconds, the
/// Bitcoin server is asked once in this time.
const WAIT_NOTE_SECS: u64 = 60;

type WaitNote = (u64, Vec<krypton_swap::bitcoin::OutPoint>, Value);
static WAIT_NOTE: std::sync::Mutex<Option<WaitNote>> = std::sync::Mutex::new(None);

/// The plan to speed up the waiting bitcoin of the balance, with the one check the engine
/// cannot make: what running Quick Swaps still pay must stay whole after the fee.
fn bump_for(
    e: &Engine<'_, Multi>,
    b: &Balance,
) -> Result<std::result::Result<engine::Bump, &'static str>> {
    Ok(match e.bump_plan(deposit::BALANCE)? {
        Ok(p) if b.total.saturating_sub(p.fee) < b.committed => Err("committed"),
        Ok(p) => Ok(p),
        Err(why) => Err(why),
    })
}

/// Why the bitcoin that is not in a block yet waits, for the page: what it pays, what
/// blocks take now, within how many blocks that is enough, and what speeding it up costs.
/// `null` when nothing waits.
fn waiting_note(e: &Engine<'_, Multi>, b: &Balance) -> Value {
    if b.pending_ids.is_empty() {
        return Value::Null;
    }
    let t = krypton_core::now();
    if let Some((at, ids, v)) = &*WAIT_NOTE.lock().unwrap_or_else(|e| e.into_inner())
        && *ids == b.pending_ids
        && t.saturating_sub(*at) < WAIT_NOTE_SECS
    {
        return v.clone();
    }
    let w = e.waiting(deposit::BALANCE).ok().flatten();
    let speedup = match bump_for(e, b) {
        Ok(Ok(p)) => json!({
            "ok": true, "fee": p.fee, "fee_text": btc_text(p.fee),
            "rate": p.rate, "together": p.together,
        }),
        Ok(Err(code)) => json!({"ok": false, "code": code}),
        Err(_) => json!({"ok": false, "code": "server"}),
    };
    let v = json!({
        "rate": w.as_ref().and_then(|w| w.rate),
        "together": w.as_ref().is_some_and(|w| w.together),
        "next": w.as_ref().and_then(|w| w.next),
        "blocks": w.as_ref().and_then(|w| w.blocks),
        "since": w.as_ref().and_then(|w| w.since),
        "speedup": speedup,
    });
    *WAIT_NOTE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((t, b.pending_ids.clone(), v.clone()));
    v
}

/// What a Quick Swap part will cost in network fees, roughly: the payment into the
/// contract (buying) or the claim of the bitcoin (selling), at today's rate.
pub(super) fn btc_fee(e: &Engine<'_, Multi>) -> u64 {
    e.btc
        .fee_rate()
        .ok()
        .and_then(|r| r.fee_vb(deposit::PAY_VSIZE))
        .map(|a| a.to_sat())
        .unwrap_or(deposit::MIN_FEE_RESERVE)
        .max(500)
}

/// Starts the parts of `plan` for the Quick Swap `q`. Returns how many started; a part
/// that cannot start is left out (and its offer not tried again).
fn start_parts(
    e: &mut Engine<'_, Multi>,
    base: &str,
    book: &[Listed],
    q: &mut QuickOrder,
    plan: &[board::Part],
) -> (usize, Vec<String>) {
    let bal = e.deposit_address(deposit::BALANCE).to_string();
    let (mut started, mut errors) = (0, Vec::new());
    for p in plan {
        q.tried.push(p.id.clone());
        let Some(l) = book.iter().find(|l| l.offer.id == p.id) else {
            continue;
        };
        match take_listed(
            e,
            base,
            &l.raw,
            &bal,
            Some((p.gnr, p.sats)),
            Some(q.id.clone()),
        ) {
            Ok(_) => {
                // `take_listed` wrote the take; its number is the newest take's.
                if let Some(x) = load(e.wallet)
                    .takes
                    .iter()
                    .rev()
                    .find(|x| x.offer.id == p.id)
                {
                    q.takes.push(x.n);
                }
                started += 1;
            }
            Err(x) => errors.push(x.to_string()),
        }
    }
    (started, errors)
}

/// How a part of a Quick Swap stands.
#[derive(PartialEq, Eq, Clone, Copy)]
enum PartState {
    /// Waiting for the maker's wallet to answer.
    Asking,
    /// Its swap runs.
    Running,
    Done,
    /// It never started, or ended before anything was locked: it is replaced.
    Failed,
    /// It ended after something was locked (refunded): not replaced, nothing lost.
    Refunded,
}

fn part_state(x: &MyTake, swaps: &[engine::Swap]) -> PartState {
    match &x.swap_id {
        None if x.gone => PartState::Failed,
        None => PartState::Asking,
        Some(id) => match swaps.iter().find(|s| s.id == *id) {
            None => PartState::Failed,
            Some(s) if s.stage == Stage::Done => PartState::Done,
            Some(s) if s.ended_unlocked() => PartState::Failed,
            Some(s) if s.stage.finished() => PartState::Refunded,
            Some(_) => PartState::Running,
        },
    }
}

/// What part of a Quick Swap's `want` a take stands for.
fn counts(want: board::Want, x: &MyTake) -> u64 {
    let (g, s) = x.amounts();
    match want {
        board::Want::Gnr(_) => g,
        board::Want::Sats(_) => s,
    }
}

fn want_of(w: board::Want) -> u64 {
    match w {
        board::Want::Gnr(g) | board::Want::Sats(g) => g,
    }
}

/// A picked offer's Quick Swap wants exactly the part confirmed, in the unit typed.
fn picked_want(typed: board::Want, p: &board::Part) -> board::Want {
    match typed {
        board::Want::Gnr(_) => board::Want::Gnr(p.gnr),
        board::Want::Sats(_) => board::Want::Sats(p.sats),
    }
}

const PICKED_FAILED: &str = "The offer you picked did not go through, and no other offer was taken instead. Nothing more was paid.";

/// How a Quick Swap stands, from its parts.
struct Step {
    covered: u64,
    active: usize,
    done: usize,
    all: usize,
    left: u64,
    /// It still looks for offers for what is left.
    filling: bool,
    /// Replacement parts are to be looked for now (at most every quarter minute).
    refill: bool,
}

/// A picked offer is exactly its one part: it never looks for others, whatever happens to it.
fn quick_step(q: &QuickOrder, takes: &[MyTake], swaps: &[engine::Swap], t: u64) -> Step {
    let parts: Vec<(&MyTake, PartState)> = takes
        .iter()
        .filter(|x| q.takes.contains(&x.n))
        .map(|x| (x, part_state(x, swaps)))
        .collect();
    let covered = parts
        .iter()
        .filter(|(_, s)| matches!(s, PartState::Asking | PartState::Running | PartState::Done))
        .map(|(x, _)| counts(q.want, x))
        .sum::<u64>();
    let active = parts
        .iter()
        .filter(|(_, s)| matches!(s, PartState::Asking | PartState::Running))
        .count();
    let left = want_of(q.want).saturating_sub(covered);
    let filling = !q.picked && t < q.created + QUICK_FILL_SECS && q.tried.len() < 12;
    Step {
        covered,
        active,
        done: parts.iter().filter(|(_, s)| *s == PartState::Done).count(),
        all: parts.len(),
        left,
        filling,
        refill: left > 0 && filling && active < board::MAX_PARTS && q.last_plan + 15 <= t,
    }
}

/// Carries Quick Swaps on: lets go of parts whose maker did not answer, replaces parts
/// that did not start, and says how each one stands.
pub(super) fn advance_quick(e: &mut Engine<'_, Multi>, base: &str, st: &mut State) {
    let t = now();
    if st.quick.iter().all(|q| q.done) {
        return;
    }
    // Parts whose maker did not answer in time: let go of (and the maker told so). A
    // purchase has its swap from the start, waiting for the seller's accept: it ends
    // (nothing was locked or paid) and so the part is replaced.
    let silent: Vec<String> = engine::load(e.wallet)
        .iter()
        .filter(|s| s.stage == Stage::Requested && s.cancellable())
        .map(|s| s.id.clone())
        .collect();
    let picked: Vec<String> = st
        .quick
        .iter()
        .filter(|q| q.picked)
        .map(|q| q.id.clone())
        .collect();
    for x in st.takes.iter_mut().filter(|x| {
        x.quick.is_some()
            && !x.gone
            && x.at + QUICK_ANSWER_SECS < t
            && x.swap_id.as_ref().is_none_or(|id| silent.contains(id))
    }) {
        let one = x.quick.as_ref().is_some_and(|q| picked.contains(q));
        x.gone = true;
        x.ended = t;
        x.why = if one {
            "The other wallet did not answer within two minutes. Nothing was locked or paid."
        } else {
            "The other wallet did not answer within two minutes; another offer is tried. Nothing was locked or paid."
        }
        .into();
        if let Some(id) = &x.swap_id {
            let why = if one {
                "The seller's wallet did not answer within two minutes. Nothing was locked or paid."
            } else {
                "The seller's wallet did not answer within two minutes; another offer is tried. Nothing was locked or paid."
            };
            let _ = e.cancel(id, why);
        }
        let key = key_of(e.wallet, x.n);
        let _ = send_note(
            base,
            &x.offer.key,
            &key,
            &Note::Gone {
                offer: x.offer.id.clone(),
            },
        );
    }
    let swaps = engine::load(e.wallet);
    let mut listing: Option<Vec<Listed>> = None;
    for qi in 0..st.quick.len() {
        if st.quick[qi].done {
            continue;
        }
        let q = st.quick[qi].clone();
        let Step {
            covered,
            active,
            done,
            all,
            left,
            filling,
            refill,
        } = quick_step(&q, &st.takes, &swaps, t);
        let mut status = String::new();
        if refill {
            st.quick[qi].last_plan = t;
            if listing.is_none() {
                listing = book(e, base, st).ok();
            }
            if let Some(b) = listing.as_ref() {
                let want = match q.want {
                    board::Want::Gnr(_) => board::Want::Gnr(left),
                    board::Want::Sats(_) => board::Want::Sats(left),
                };
                let mut plan = plan_in(b, q.buying, want, &q.tried, board::MAX_PARTS - active);
                plan.retain(|p| within(q.buying, p, q.limit));
                // Buying: only what the balance still covers, confirmed.
                if q.buying && !plan.is_empty() {
                    match balance(e, st) {
                        Ok(bal) => {
                            let fee = btc_fee(e);
                            let mut room = bal.confirmed.saturating_sub(bal.committed);
                            plan.retain(|p| {
                                let ok = room >= p.sats + fee;
                                if ok {
                                    room -= p.sats + fee;
                                }
                                ok
                            });
                            if plan.is_empty() {
                                status = "Your Bitcoin balance does not cover more right now (bitcoin that just arrived, or change of a payment, needs one confirmation).".into();
                            }
                        }
                        Err(_) => plan.clear(),
                    }
                }
                if !plan.is_empty() {
                    let mut q2 = st.quick[qi].clone();
                    save(e.wallet, st).ok();
                    let (n, _) = start_parts(e, base, b, &mut q2, &plan);
                    // `take_listed` wrote takes to the wallet: read them back.
                    let fresh = load(e.wallet);
                    st.takes = fresh.takes;
                    st.links = fresh.links;
                    st.deposits = fresh.deposits;
                    st.lane = fresh.lane;
                    st.quick[qi] = q2;
                    if n > 0 {
                        continue;
                    }
                }
            }
        }
        // Over once nothing runs and nothing more is to start.
        if active == 0 && (left == 0 || !filling) {
            st.quick[qi].done = true;
        }
        st.quick[qi].status = if !status.is_empty() {
            status
        } else if active > 0 {
            format!(
                "{active} of {all} part{} running, {done} done.",
                if all == 1 { "" } else { "s" },
            )
        } else if left == 0 {
            "Done.".into()
        } else if filling {
            "Looking for another offer at your price.".into()
        } else if q.picked {
            PICKED_FAILED.into()
        } else if covered == 0 {
            "No Quick Swap offer could be swapped with at your price. Nothing was locked or paid."
                .into()
        } else {
            "Done as far as the board allowed at your price.".into()
        };
    }
    let n = st.quick.len();
    if n > 50 {
        st.quick.drain(..n - 50);
    }
}

/// Lists again what is left of Quick Swap offers after a part of them was swapped: a sell
/// offer's rest once the lock's change is sent (it is published after the next block, as
/// any sell offer), a buy offer's rest once the payment left it at the offer's new
/// deposit address (published after its confirmation). What is too small for an offer
/// is let go of: GNR is free at once, bitcoin goes back to its owner's address.
pub(super) fn list_rests(e: &mut Engine<'_, Multi>, st: &mut State, swaps: &[engine::Swap]) {
    struct Rest {
        from: usize,
        gnr: u64,
        sats: u64,
        reserve: Option<Reserve>,
        hold: Option<krypton_core::Hash32>,
        fund: Option<Fund>,
        viable: bool,
    }
    let t = now();
    let mut rests = Vec::new();
    for i in 0..st.offers.len() {
        let m = &st.offers[i];
        let (Some(_), Some((g, _))) = (m.auto.as_ref(), m.part) else {
            continue;
        };
        if m.rest_done {
            continue;
        }
        let Some(l) = st.links.iter().find(|l| l.offer == m.offer.id) else {
            continue;
        };
        let Some(s) = swaps.iter().find(|s| s.id == l.swap_id) else {
            continue;
        };
        let (lot_g, lot_s) = (m.offer.gnr as u128, m.offer.sats as u128);
        match m.offer.side {
            Side::SellGnr => {
                if s.lock_cm.is_none() {
                    // Ended before its lock: the whole offer goes back (`poll`).
                    if s.stage.finished() {
                        st.offers[i].rest_done = true;
                    }
                    continue;
                }
                let memo = format!("swap {}: GNR locked", s.index);
                let Some(h) = e.wallet.history().iter().find(|h| h.memo == memo) else {
                    continue;
                };
                let (Some(cm), txid) = (h.change_cm.as_deref().and_then(h32), h.txid.clone())
                else {
                    continue;
                };
                let value = m
                    .reserve
                    .as_ref()
                    .and_then(Reserve::note)
                    .and_then(|n| e.wallet.note(&n).map(|x| x.value))
                    .unwrap_or(m.offer.gnr + board::RESERVE_FEE);
                let change = value.saturating_sub(g + krypton_wallet_core::DEFAULT_FEE);
                let gnr = change.saturating_sub(board::RESERVE_FEE);
                let sats = (gnr as u128 * lot_s).div_ceil(lot_g.max(1)) as u64;
                let listed = m.reserve.as_ref().map(|r| r.listed).unwrap_or(0);
                rests.push(Rest {
                    from: i,
                    gnr,
                    sats,
                    reserve: Some(Reserve {
                        cm: Some(hex::encode(cm)),
                        txid: Some(txid),
                        status: "Swapping a part of this offer; the rest is published again after the next block.".into(),
                        listed,
                        ..Default::default()
                    }),
                    hold: Some(cm),
                    fund: None,
                    viable: true,
                });
            }
            Side::BuyGnr => {
                let Some(d) = m.rest_deposit else {
                    st.offers[i].rest_done = true;
                    continue;
                };
                if s.paid_tx.is_none() {
                    if s.stage.finished() {
                        st.offers[i].rest_done = true;
                    }
                    continue;
                }
                let Ok(coins) = e.deposit_coins(d) else {
                    continue;
                };
                let have: u64 = coins.iter().map(|c| c.value.to_sat()).sum();
                if have == 0 {
                    // The payment's change is not visible yet.
                    continue;
                }
                let reserve = e
                    .btc
                    .fee_rate()
                    .map(deposit::fee_reserve)
                    .unwrap_or(deposit::MIN_FEE_RESERVE);
                let sats = have.saturating_sub(reserve);
                let gnr = (sats as u128 * lot_g).div_ceil(lot_s.max(1)) as u64;
                rests.push(Rest {
                    from: i,
                    gnr,
                    sats,
                    reserve: None,
                    hold: None,
                    fund: Some(Fund {
                        d,
                        address: e.deposit_address(d).to_string(),
                        need: have,
                        since: t,
                        status: "Swapping a part of this offer; the rest is published again once its bitcoin is confirmed.".into(),
                        ..Default::default()
                    }),
                    viable: true,
                });
            }
        }
    }
    for mut r in rests {
        let m = st.offers[r.from].clone();
        st.offers[r.from].rest_done = true;
        r.viable = r.sats >= board::MIN_PART_SATS
            && r.gnr > 2 * krypton_wallet_core::DEFAULT_FEE
            && m.offer.expires > t + 900;
        let n = fresh_n(st);
        let key = key_of(e.wallet, n);
        let secret: [u8; 32] = rand::random();
        let offer = Offer {
            id: hex::encode(rand::random::<[u8; 16]>()),
            gnr: r.gnr,
            sats: r.sats,
            key: hex::encode(key.public().to_bytes()),
            cancel: board::cancel_hash(&secret),
            nonce: 0,
            ..m.offer.clone()
        };
        let auto = m.auto.clone().map(|a| AutoCfg {
            min: a.min.min(r.gnr),
            group: a.group,
        });
        let mut rest = MyOffer {
            n,
            offer,
            cancel_secret: hex::encode(secret),
            btc_address: m.btc_address.clone(),
            taken: false,
            cancelled: !r.viable,
            republished: false,
            pending_sent: false,
            pending_cleared: false,
            pending_at: 0,
            reserve: None,
            funded_sent: false,
            fund: None,
            prepaid_only: m.prepaid_only,
            follow: m.follow.clone(),
            was: Vec::new(),
            auto,
            part: None,
            rest_deposit: None,
            rest_done: false,
            promise: None,
            stopped: None,
        };
        if r.viable {
            if let (Some(cm), Some(res)) = (r.hold, r.reserve.take()) {
                // The change is held for the rest of the offer from now on.
                let _ = e.wallet.hold(cm, &rest.offer.id);
                rest.reserve = Some(res);
            }
            rest.fund = r.fund.take();
        } else if let Some(mut f) = r.fund.take() {
            // Too little bitcoin for an offer of its own: it goes back to its owner.
            f.closed = Some(t);
            f.last_check = 0;
            f.status = "What was left of this offer was too little to publish again; it is sent back to you.".into();
            rest.fund = Some(f);
        }
        if r.viable || rest.fund.is_some() {
            st.offers.push(rest);
        }
    }
}

/// Takes promises back from the board once their swap is paid or over.
pub(super) fn end_promises(base: &str, st: &mut State, swaps: &[engine::Swap]) {
    let over = |id: &str| {
        swaps
            .iter()
            .find(|s| s.id == id)
            .is_none_or(|s| s.deposit.is_some() || s.paid_tx.is_some() || s.stage.finished())
    };
    for m in st.offers.iter_mut().filter(|m| m.promise.is_some()) {
        let Some(l) = st.links.iter().find(|l| l.offer == m.offer.id) else {
            continue;
        };
        if over(&l.swap_id) {
            release_promise(base, m.promise.as_ref());
            m.promise = None;
        }
    }
    for x in st.takes.iter_mut().filter(|x| x.promise.is_some()) {
        if x.swap_id.as_deref().is_none_or(over) {
            release_promise(base, x.promise.as_ref());
            x.promise = None;
        }
    }
}

/// A Quick Swap buy offer whose seller has not answered its request in time: the swap
/// ends (nothing was locked or paid) and the offer goes back on the board.
pub(super) fn part_answers(e: &mut Engine<'_, Multi>, st: &State, swaps: &[engine::Swap], t: u64) {
    for m in st
        .offers
        .iter()
        .filter(|m| m.taken && m.auto.is_some() && m.offer.side == Side::BuyGnr)
    {
        for l in st.links.iter().filter(|l| l.offer == m.offer.id) {
            if let Some(s) = swaps.iter().find(|s| s.id == l.swap_id)
                && s.stage == Stage::Requested
                && s.created + PART_ANSWER_SECS < t
            {
                let _ = e.cancel(
                    &s.id,
                    "The seller did not answer within three minutes; the offer is published again. Nothing was locked or paid.",
                );
            }
        }
    }
}

// HTTP API.

#[derive(Deserialize)]
pub struct QuoteReq {
    /// `buy` or `sell` (GNR).
    side: String,
    amount: String,
    /// `gnr`, `btc` or `usd`.
    #[serde(default)]
    unit: String,
    /// The publication ticket needs one complete and price-guarded quote.
    #[serde(default)]
    whole: bool,
}

fn want_from(r: &QuoteReq) -> Result<(bool, board::Want)> {
    let buying = match r.side.as_str() {
        "buy" => true,
        "sell" => false,
        _ => bail!("buy or sell"),
    };
    let a = r.amount.trim();
    let want = match r.unit.as_str() {
        "btc" => board::Want::Sats(
            Amount::from_str_in(a, Denomination::Bitcoin)
                .map_err(|e| anyhow!("invalid BTC amount: {e}"))?
                .to_sat(),
        ),
        "usd" => {
            let usd: f64 = a
                .replace(',', "")
                .parse()
                .map_err(|_| anyhow!("invalid dollar amount"))?;
            let rate = cached_market()["btc_usd"]
                .as_f64()
                .filter(|r| *r > 0.0)
                .context(
                    "the bitcoin price is not known right now; give the amount in GNR or BTC",
                )?;
            ensure!(usd.is_finite() && usd > 0.0, "invalid dollar amount");
            board::Want::Sats((usd / rate * 1e8).round() as u64)
        }
        _ => board::Want::Gnr(parse_amount(a).context("invalid GNR amount")?),
    };
    ensure!(want_of(want) > 0, "say how much");
    Ok((buying, want))
}

/// Everything about a plan the Quick Swap card shows.
fn quote_json(
    e: &Engine<'_, Multi>,
    st: &State,
    book: &[Listed],
    buying: bool,
    want: board::Want,
    whole: bool,
) -> Value {
    let plan = plan_in(book, buying, want, &[], board::MAX_PARTS);
    let (gnr, sats) = plan.iter().fold((0u64, 0u64), |(g, s), p| {
        (g.saturating_add(p.gnr), s.saturating_add(p.sats))
    });
    let worst = plan
        .iter()
        .map(|p| price_of(p.gnr, p.sats))
        .fold(None::<f64>, |a, x| {
            Some(match a {
                None => x,
                Some(a) if buying => a.max(x),
                Some(a) => a.min(x),
            })
        });
    let side = || {
        book.iter()
            .filter(|l| (l.offer.side == Side::SellGnr) == buying)
    };
    let (av_gnr, av_sats, av_n) = side()
        .filter(|l| !l.far)
        .fold((0u64, 0u64, 0usize), |(g, s, n), l| {
            (g + l.offer.gnr, s + l.offer.sats, n + 1)
        });
    let (far_gnr, far_n) = side()
        .filter(|l| l.far)
        .fold((0u64, 0usize), |(g, n), l| (g + l.offer.gnr, n + 1));
    let kind = if buying { Side::SellGnr } else { Side::BuyGnr };
    let prices: Vec<f64> = side().map(|l| l.offer.price()).collect();
    let fee = btc_fee(e);
    let fees = fee * plan.len() as u64;
    let m = cached_market()["market"].clone();
    let market = market_price(&m);
    let band = guard_band(&m);
    let guard = guard_limit(kind, market, &prices, band);
    let price = price_of(gnr, sats);
    let timing = &e.timing;
    let biggest = plan.iter().map(|p| p.sats).max().unwrap_or(0);
    let minutes = timing.gnr_confs_for(biggest) + 10 * timing.btc_confs_for(biggest) as u64 + 3;
    let (mut can, mut why) = (!plan.is_empty(), String::new());
    if paused(&m) {
        can = false;
        why = "Swaps are trading far from the market price right now, and the price is catching up. Quick Swap waits until it has; the offer board works as usual.".into();
    } else if plan.is_empty() {
        why = if av_n == 0 && far_n > 0 && buying {
            "Every Quick Swap offer online asks more above the market price than Quick Swap accepts, so none is bought in one click. Take an offer on the board if you accept its price.".into()
        } else if av_n == 0 && far_n > 0 {
            "Every Quick Swap offer online pays more below the market price than Quick Swap accepts, so none is sold in one click. Take an offer on the board if you accept its price.".into()
        } else if av_n == 0 {
            "No Quick Swap offer is online on this side right now.".into()
        } else {
            "The amount is smaller than the smallest part the offers take (at least 10,000 sat)."
                .into()
        };
    }
    let mut bal = json!(null);
    if buying {
        if let Ok(b) = balance(e, st) {
            let room = b.confirmed.saturating_sub(b.committed);
            if can && room < sats + fees {
                can = false;
                why = if b.total.saturating_sub(b.committed) >= sats + fees {
                    "Your Bitcoin balance covers this once it has one confirmation (about ten minutes).".into()
                } else {
                    format!(
                        "Your Bitcoin balance has {} BTC free; this needs {} BTC with its network fee. Add bitcoin to your balance first.",
                        btc_text(room),
                        btc_text(sats + fees)
                    )
                };
            }
            bal = json!({"confirmed": b.confirmed, "total": b.total, "committed": b.committed, "free": room, "free_text": btc_text(room)});
        }
    } else {
        let have = available(e.wallet).saturating_sub(selling_now(st));
        let need = gnr + plan.len() as u64 * krypton_wallet_core::DEFAULT_FEE;
        if can && have < need {
            can = false;
            why = format!(
                "This wallet has {} GNR free; this needs {} GNR with its fees.",
                format_amount(have),
                format_amount(need)
            );
        }
        bal = json!({"gnr_free": have, "gnr_free_text": format_amount(have)});
    }
    let less = |gnr: u64, sats: u64| match want {
        board::Want::Gnr(g) => gnr < g,
        board::Want::Sats(s) => sats + 10_000 < s,
    };
    let short = gnr > 0 && less(gnr, sats);
    let options: Vec<Value> = options_in(book, buying, want)
        .into_iter()
        .filter(|(p,far)|!whole || (!*far && matches!(want,board::Want::Gnr(g) if p.gnr==g)))
        .take(MAX_OPTIONS)
        .map(|(p, far)| {
            let px = price_of(p.gnr, p.sats);
            json!({
                "id": p.id, "gnr": p.gnr, "sats": p.sats,
                "gnr_text": format_amount(p.gnr), "btc_text": btc_text(p.sats),
                "price": px,
                "vs_market": market.filter(|m| *m > 0.0 && px > 0.0).map(|m| (px / m - 1.0) * 100.0),
                "far": far, "fee": fee, "short": less(p.gnr, p.sats),
            })
        })
        .collect();
    json!({
        "buying": buying,
        "options": options,
        "parts": plan.iter().map(|p| json!({
            "id": p.id, "gnr": p.gnr, "sats": p.sats,
            "gnr_text": format_amount(p.gnr), "btc_text": btc_text(p.sats),
            "price": price_of(p.gnr, p.sats),
        })).collect::<Vec<_>>(),
        "gnr": gnr, "sats": sats,
        "gnr_text": format_amount(gnr), "btc_text": btc_text(sats),
        "price": price, "worst": worst,
        "limit": worst.map(|w| if buying { w * (1.0 + QUICK_SLIP) } else { w * (1.0 - QUICK_SLIP) }),
        "market": market,
        "vs_market": market.filter(|m| *m > 0.0 && price > 0.0).map(|m| (price / m - 1.0) * 100.0),
        "short": short,
        "available": {"offers": av_n, "gnr": av_gnr, "sats": av_sats, "gnr_text": format_amount(av_gnr), "btc_text": btc_text(av_sats)},
        "far": {"offers": far_n, "gnr": far_gnr, "gnr_text": format_amount(far_gnr)},
        "guard": {"pct": (band * 100.0).round(), "limit": guard},
        "paused": paused(&m),
        // More than half of what is there near the market price: the last parts cost more.
        "big": gnr > 0 && gnr * 2 > av_gnr,
        "fee": fees, "fee_text": btc_text(fees),
        "minutes": minutes,
        "can": can, "why": why,
        "balance": bal,
        "btc_usd": cached_market()["btc_usd"],
    })
}

pub async fn quote(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<QuoteReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let (buying, want) = want_from(&r)?;
        // The board is read before the wallet is: the wallet stays free meanwhile.
        let base = board_url(&a);
        let raw = get(&base, "/v1/swap/offers")?;
        with_engine(&a, false, |e, base| {
            let st = load(e.wallet);
            let b = book_from(e, &raw, &st);
            let _ = base;
            Ok(quote_json(e, &st, &b, buying, want, r.whole))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// [`book`] from a listing already fetched.
fn book_from(e: &Engine<'_, Multi>, v: &Value, st: &State) -> Vec<Listed> {
    let mine: HashSet<&str> = st.offers.iter().map(|m| m.offer.id.as_str()).collect();
    let taken: HashSet<&str> = st
        .takes
        .iter()
        .filter(|x| !x.gone)
        .map(|x| x.offer.id.as_str())
        .collect();
    let t = now();
    let net = e.wallet.network().as_str().to_string();
    let btc = e.btc_network.to_core_arg().to_string();
    let mut book: Vec<Listed> = v["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|raw| {
            let auto: board::Auto = serde_json::from_value(raw["auto"].clone()).ok()?;
            let offer: Offer = serde_json::from_value(raw.clone()).ok()?;
            let ready = match offer.side {
                Side::SellGnr => raw["backed"].as_bool().unwrap_or(false),
                Side::BuyGnr => raw["deposited"].as_bool().unwrap_or(false),
            };
            let ok = ready
                && raw["online"].as_bool().unwrap_or(false)
                && offer.btc_network == btc
                && offer.expires > t + 900
                && !mine.contains(offer.id.as_str())
                && !taken.contains(offer.id.as_str())
                && board::auto_ok(&offer, &auto).is_ok()
                && offer.validate(&net, t).is_ok();
            ok.then(|| Listed {
                raw: raw.clone(),
                offer,
                auto,
                far: false,
            })
        })
        .collect();
    let twins = twins(v);
    book.retain(|l| !twins.contains(l.offer.id.as_str()));
    let m = &cached_market()["market"];
    mark_far(&mut book, market_price(m), guard_band(m));
    book
}

/// The ids the board lists more than once. Such an id is not one offer: every entry with it
/// is left out, so what is picked and what is taken cannot be two different listings.
fn twins(v: &Value) -> HashSet<&str> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for id in v["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o["id"].as_str())
    {
        *seen.entry(id).or_default() += 1;
    }
    seen.into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(id, _)| id)
        .collect()
}

#[derive(Deserialize)]
pub struct StartReq {
    #[serde(flatten)]
    q: QuoteReq,
    /// The worst price (sat per GNR) the user accepts for any part of the best prices
    /// across up to three offers.
    #[serde(default)]
    limit: f64,
    /// Or one offer the user picked from the quote's options, with the part of it they
    /// confirmed (GNR, sat).
    #[serde(default)]
    offer: Option<String>,
    #[serde(default)]
    gnr: Option<u64>,
    #[serde(default)]
    sats: Option<u64>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    matched: Option<Matched>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Matched {
    wallet: String,
    estimated_fee: u64,
    quoted: u64,
    limit_sats: u64,
    tolerance_bps: u16,
}
impl Matched {
    fn allows(&self, buy: bool, sats: u64, fee: u64, t: u64) -> bool {
        if self.limit_sats == 0
            || self.limit_sats > MAX_OFFER_SATS
            || !matches!(self.tolerance_bps, 0 | 25 | 50 | 100)
            || t < self.quoted
            || t - self.quoted > 90
            || fee == 0
            || fee > self.estimated_fee
            || sats <= fee
            || sats > MAX_OFFER_SATS
        {
            return false;
        }
        let want = u128::from(self.limit_sats);
        let bps = u128::from(self.tolerance_bps);
        let actual = u128::from(sats) * 10000;
        if buy {
            actual <= want * (10000 + bps)
        } else {
            actual >= want * (10000 - bps)
        }
    }
}

pub async fn start(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<StartReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let password = zeroize::Zeroizing::new(r.password);
        let path = a.vault.path(&a.dir, &a.vault.active_id()).context("Wallet changed")?;
        crate::confirm_password_for_path(&path, &password)?;
        drop(password);
        let (buying, want) = want_from(&r.q)?;
        if let Some(m) = &r.matched {
            ensure!(r.offer.is_some() && r.q.unit == "gnr"
                && a.vault.path(&a.dir, &m.wallet).as_ref() == Some(&path),
                "Wallet or order changed");
        }
        if r.offer.is_none() {
            ensure!(r.limit.is_finite() && r.limit > 0.0, "no price to swap at");
            ensure!(
                !paused(&cached_market()["market"]),
                "Swaps are trading far from the market price right now, and the price is catching up. Quick Swap waits until it has; the offer board works as usual."
            );
        }
        with_engine(&a, true, |e, base| {
            let st = load(e.wallet);
            ensure!(e.wallet.path()==path, "Wallet changed");
            let b = book(e, base, &st)?;
            let (plan, limit, want) = match r.offer.as_deref() {
                Some(id) => {
                    let p = pick(&b, buying, want, id, r.gnr.unwrap_or(0), r.sats.unwrap_or(0))?;
                    let limit = price_of(p.gnr, p.sats);
                    let want = picked_want(want, &p);
                    (vec![p], limit, want)
                }
                None => {
                    let mut plan = plan_in(&b, buying, want, &[], board::MAX_PARTS);
                    ensure!(!plan.is_empty(), "no Quick Swap offer can be swapped with right now; look again in a moment");
                    let n = plan.len();
                    plan.retain(|p| within(buying, p, r.limit));
                    ensure!(
                        plan.len() == n,
                        "prices moved since you looked: look at the new quote and swap again"
                    );
                    (plan, r.limit, want)
                }
            };
            let (gnr, sats) = plan.iter().fold((0u64, 0u64), |(g, s), p| {
            (g.saturating_add(p.gnr), s.saturating_add(p.sats))
        });
            let fees = if r.matched.is_some() {
                e.btc.fee_rate()?.fee_vb(deposit::PAY_VSIZE).context("Fee unavailable")?.to_sat().max(500)
            } else {
                btc_fee(e) * plan.len() as u64
            };
            if buying {
                let bal = balance(e, &st)?;
                ensure!(
                    bal.confirmed.saturating_sub(bal.committed) >= sats + fees,
                    "your Bitcoin balance does not cover {} BTC and its network fee yet (bitcoin needs one confirmation first)",
                    btc_text(sats)
                );
            } else {
                let have = available(e.wallet).saturating_sub(selling_now(&st));
                ensure!(
                    have >= gnr + plan.len() as u64 * krypton_wallet_core::DEFAULT_FEE,
                    "this wallet has {} GNR free",
                    format_amount(have)
                );
            }
            if let Some(m) = &r.matched {
                ensure!(m.allows(buying,sats,fees,now()) &&
                    matches!(want_from(&r.q)?.1,board::Want::Gnr(g) if g==gnr)
                    && plan.len()==1 && b.iter().any(|l|!l.far && l.offer.id == plan[0].id)
                    && !paused(&cached_market()["market"]) && !crate::vault::expired(&a,&m.wallet),
                    "Quote changed. Review the order again.");
            }
            let mut q = QuickOrder {
                id: hex::encode(rand::random::<[u8; 8]>()),
                buying,
                want,
                limit,
                created: now(),
                takes: vec![],
                tried: vec![],
                status: "Asking the makers' wallets.".into(),
                done: false,
                last_plan: now(),
                picked: r.offer.is_some(),
            };
            let (started, errors) = start_parts(e, base, &b, &mut q, &plan);
            let mut st = load(e.wallet);
            ensure!(
                started > 0,
                "the swap could not start: {}",
                errors.first().cloned().unwrap_or_default()
            );
            let id = q.id.clone();
            st.quick.push(q);
            save(e.wallet, &st)?;
            Ok(json!({"id": id, "parts": started, "gnr_text": format_amount(gnr), "btc_text": btc_text(sats)}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

/// The Quick Swaps for the Swap tab: each with its parts and how they stand.
pub(super) fn quick_view(w: &Wallet, st: &State) -> Vec<Value> {
    let swaps = engine::load(w);
    let t = now();
    st.quick
        .iter()
        .rev()
        .filter(|q| !q.done || q.created + 24 * 3600 > t)
        .take(10)
        .map(|q| {
            let parts: Vec<Value> = st
                .takes
                .iter()
                .filter(|x| q.takes.contains(&x.n))
                .map(|x| {
                    let (g, s) = x.amounts();
                    let sw = x.swap_id.as_ref().and_then(|id| swaps.iter().find(|s| s.id == *id));
                    let state = match part_state(x, &swaps) {
                        PartState::Asking => "asking",
                        PartState::Running => "running",
                        PartState::Done => "done",
                        PartState::Failed => "failed",
                        PartState::Refunded => "refunded",
                    };
                    json!({
                        "gnr_text": format_amount(g), "btc_text": btc_text(s),
                        "price": price_of(g, s), "state": state,
                        "stage": sw.map(|s| s.stage), "status": sw.map(|s| s.status.clone()).unwrap_or_else(|| x.why.clone()),
                        "swap": x.swap_id, "since": x.at,
                    })
                })
                .collect();
            let (g, s) = st
                .takes
                .iter()
                .filter(|x| q.takes.contains(&x.n))
                .filter(|x| part_state(x, &swaps) == PartState::Done)
                .map(MyTake::amounts)
                .fold((0u64, 0u64), |(a, b), (g, s)| (a + g, b + s));
            json!({
                "id": q.id, "buying": q.buying, "created": q.created, "done": q.done,
                "want": q.want, "status": q.status, "parts": parts,
                "done_gnr_text": format_amount(g), "done_btc_text": btc_text(s),
            })
        })
        .collect()
}

/// Whether a Quick Swap is under way (the background round then runs often).
pub(super) fn busy(st: &State) -> bool {
    st.quick.iter().any(|q| !q.done)
}

// The Bitcoin balance.

pub async fn btc_info(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        with_engine(&a, false, |e, _| {
            let st = load(e.wallet);
            let b = balance(e, &st)?;
            let address = e.deposit_address(deposit::BALANCE).to_string();
            let waiting = waiting_note(e, &b);
            // The Bitcoin server's first sight of it where it tells, else this program's.
            let since = waiting["since"].as_u64().or(b.pending_since);
            // The deposits of buy offers that are open or still hold bitcoin: each at an
            // address of this wallet's own, made for that offer.
            let deposits: Vec<Value> = st
                .offers
                .iter()
                .filter_map(|m| m.fund.as_ref().map(|f| (m, f)))
                .filter(|(_, f)| !f.handed && (f.closed.is_none() || f.seen > 0))
                .map(|(m, f)| {
                    json!({
                        "address": f.address, "offer": m.offer.id, "sats": f.seen,
                        "confirmed": f.confirmed, "need": f.need, "open": f.closed.is_none(),
                        "gnr_text": krypton_core::emission::format_amount(m.offer.gnr),
                    })
                })
                .collect();
            // What a payment from the balance costs now, and what a buy offer sets aside
            // for its own payment: the page takes them off when it fills in "Max".
            let rate = e.btc.fee_rate().ok();
            let pay_fee = rate
                .and_then(|r| r.fee_vb(deposit::PAY_VSIZE))
                .map(|a| a.to_sat())
                .unwrap_or(deposit::MIN_FEE_RESERVE)
                .max(500);
            let offer_reserve = rate
                .map(deposit::fee_reserve)
                .unwrap_or(deposit::MIN_FEE_RESERVE);
            Ok(json!({
                "address": address,
                // Local UI guard against a wallet switch during balance lookup.
                "owner": hex::encode(krypton_crypto::field::digest_to_bytes(&e.wallet.address().owner)),
                "deposits": deposits,
                "pay_fee": pay_fee, "offer_reserve": offer_reserve,
                "confirmed": b.confirmed, "total": b.total, "committed": b.committed,
                "pending": b.total.saturating_sub(b.confirmed),
                // Of `pending`: change of the wallet's own payments, on its way back.
                "change": b.change, "change_text": btc_text(b.change),
                "pending_coins": b.pending_coins, "pending_since": since,
                "waiting": waiting,
                "now": krypton_core::now(),
                "free": b.total.saturating_sub(b.committed),
                "confirmed_text": btc_text(b.confirmed), "total_text": btc_text(b.total),
                "pending_text": btc_text(b.total.saturating_sub(b.confirmed)),
                "committed_text": btc_text(b.committed),
                "free_text": btc_text(b.total.saturating_sub(b.committed)),
                "btc_usd": cached_market()["btc_usd"],
                "network": e.btc_network.to_core_arg(),
            }))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct SpeedReq {
    #[serde(default)]
    password: String,
    /// Only say what it would cost (nothing is sent).
    #[serde(default)]
    preview: bool,
    /// The fee the person was shown (sat): never more than this is paid.
    #[serde(default)]
    fee: u64,
}

/// Speeds up bitcoin that waits in the balance for its first block: the wallet sends it
/// on to the balance's own address with a fee that pays for the waiting payment too. The
/// bitcoin stays in the balance; only the fee leaves, and never more than was shown.
pub async fn btc_speedup(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<SpeedReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        if !r.preview {
            crate::confirm_password(&a, &r.password)?;
        }
        with_engine(&a, false, |e, _| {
            let st = load(e.wallet);
            let b = balance(e, &st)?;
            let plan = match bump_for(e, &b)? {
                Ok(p) => p,
                Err("none") => bail!("nothing in the balance is waiting for a block"),
                Err("enough") => bail!("it already pays enough for the next blocks"),
                Err("parents") => {
                    bail!("the payment before it is not in a block either; a higher fee here would not be enough")
                }
                Err("costly") => bail!("it would cost more than a twentieth of the deposit"),
                Err("committed") => bail!("running swaps still have to pay from this bitcoin"),
                Err(_) => bail!("the Bitcoin server does not say what this payment pays"),
            };
            let out = json!({
                "fee": plan.fee, "fee_text": btc_text(plan.fee),
                "rate": plan.rate, "together": plan.together,
                "value": plan.value, "value_text": btc_text(plan.value),
                "left": plan.value - plan.fee, "left_text": btc_text(plan.value - plan.fee),
                "address": e.deposit_address(deposit::BALANCE).to_string(),
                "network": e.btc_network.to_core_arg(),
            });
            if r.preview {
                return Ok(out);
            }
            ensure!(
                plan.fee <= r.fee,
                "the fee changed to {} BTC; look at it again",
                btc_text(plan.fee)
            );
            let id = e.bump_deposit(deposit::BALANCE, &plan)?;
            *WAIT_NOTE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let mut out = out;
            out["txid"] = json!(id.to_string());
            Ok(out)
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct SendReq {
    address: String,
    /// BTC, or `max`.
    amount: String,
    #[serde(default)]
    password: String,
    /// Only check it and say what it would send, pay and leave (nothing is sent).
    #[serde(default)]
    preview: bool,
}

/// Sends bitcoin from the balance to an address of the user's choice. What running Quick
/// Swap purchases will still pay stays.
pub async fn btc_send(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<SendReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        if !r.preview {
            crate::confirm_password(&a, &r.password)?;
        }
        with_engine(&a, false, |e, _| {
            let dest = engine::btc_address(&r.address, e.btc_network)?;
            ensure!(
                dest != e.deposit_address(deposit::BALANCE),
                "that is this balance's own address"
            );
            let st = load(e.wallet);
            let b = balance(e, &st)?;
            let free = b.total.saturating_sub(b.committed);
            ensure!(free > 0, "there is no bitcoin free in the balance");
            if r.preview {
                // What the payment would be, with the fee as estimated now (the coins it
                // spends set the exact fee; it is never more than a tenth of the payment).
                let fee = btc_fee(e);
                let max = r.amount.trim().eq_ignore_ascii_case("max");
                let amount = if max {
                    let keep = if b.committed == 0 {
                        fee
                    } else {
                        b.committed + fee * 2
                    };
                    b.total.saturating_sub(keep)
                } else {
                    Amount::from_str_in(r.amount.trim(), Denomination::Bitcoin)
                        .map_err(|e| anyhow!("invalid BTC amount: {e}"))?
                        .to_sat()
                };
                ensure!(amount >= 1_000, "send at least 0.00001 BTC");
                ensure!(
                    amount + fee <= free,
                    "the balance has {} BTC free (running swaps still have to pay {} BTC)",
                    btc_text(free),
                    btc_text(b.committed)
                );
                return Ok(json!({
                    "address": dest.to_string(),
                    "amount": amount,
                    "fee": fee,
                    "total": amount + fee,
                    "free": free,
                    "left": free.saturating_sub(amount + fee),
                    "max": max,
                    "network": e.btc_network.to_core_arg(),
                }));
            }
            let id = if r.amount.trim().eq_ignore_ascii_case("max") {
                if b.committed == 0 {
                    e.sweep_deposit(deposit::BALANCE, &dest.to_string())?
                        .context("there is no bitcoin in the balance")?
                } else {
                    let keep = b.committed + btc_fee(e) * 2;
                    let amount = b.total.saturating_sub(keep);
                    ensure!(amount >= 1_000, "too little is free to send");
                    e.pay_from(deposit::BALANCE, &[(dest, amount)], deposit::BALANCE)?
                }
            } else {
                let amount = Amount::from_str_in(r.amount.trim(), Denomination::Bitcoin)
                    .map_err(|e| anyhow!("invalid BTC amount: {e}"))?
                    .to_sat();
                ensure!(amount >= 1_000, "send at least 0.00001 BTC");
                ensure!(
                    amount + btc_fee(e) <= free,
                    "the balance has {} BTC free (running swaps still have to pay {} BTC)",
                    btc_text(free),
                    btc_text(b.committed)
                );
                e.pay_from(deposit::BALANCE, &[(dest, amount)], deposit::BALANCE)?
            };
            Ok(json!({"txid": id.to_string()}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    fn swap(id: &str, sats: u64, fund: Option<u32>, stage: &str, paid: bool) -> engine::Swap {
        let z = "00".repeat(32);
        serde_json::from_value(json!({
            "id": id, "index": 1, "role": "btc_seller",
            "gnr_network": Network::Devnet, "btc_network": "regtest",
            "gnr": 100_000_000u64, "sats": sats, "hash": z,
            "claim_fee": 1000, "claim_outputs": [z, z],
            "btc_refund_pub": "", "btc_claim_pub": null, "gnr_refund_height": null,
            "refund_outputs": null, "refund_fee": null, "btc_refund_height": null,
            "deposit": null, "btc_address": "", "stage": stage, "code": null,
            "lock_cm": null, "btc_spend": null, "status": "", "log": [], "created": 0,
            "fund": fund, "paid_tx": paid.then_some("tx"),
        }))
        .expect("a swap record")
    }

    fn take(id: &str, sats: u64, swap: Option<&str>, gone: bool) -> MyTake {
        MyTake {
            n: 1,
            offer: Offer {
                id: id.into(),
                network: "devnet".into(),
                btc_network: "regtest".into(),
                side: Side::SellGnr,
                gnr: 100_000_000,
                sats,
                key: String::new(),
                expires: 0,
                cancel: String::new(),
                nonce: 0,
            },
            btc_address: String::new(),
            swap_id: swap.map(String::from),
            gone,
            fund: Some(Fund {
                d: deposit::BALANCE,
                need: sats,
                ..Default::default()
            }),
            at: 0,
            ended: 0,
            why: String::new(),
            part: None,
            quick: None,
            promise: None,
        }
    }

    /// The balance is never promised twice: what purchases on the board and swaps by
    /// codes still have to pay from it is kept aside, each counted once, until it is
    /// paid or the swap is over.
    #[test]
    fn what_the_balance_still_owes_is_kept_aside() {
        let mut st = State::default();
        assert_eq!(committed_in(&[], &st), 0);
        // A purchase taken on the board: counted from the moment it is taken.
        st.takes.push(take("o1", 30_000, Some("s1"), false));
        let s1 = swap("s1", 30_000, Some(deposit::BALANCE), "requested", false);
        assert_eq!(
            committed_in(std::slice::from_ref(&s1), &st),
            30_000,
            "once, not twice"
        );
        // A swap by codes that pays from the balance, with no purchase on the board.
        let d1 = swap("d1", 45_000, Some(deposit::BALANCE), "accepted", false);
        assert_eq!(committed_in(&[s1.clone(), d1.clone()], &st), 75_000);
        // What pays from a deposit of its own, or by hand (an old swap), is not the balance's.
        let other = swap("x1", 99_000, Some(7), "accepted", false);
        let by_hand = swap("x2", 88_000, None, "accepted", false);
        assert_eq!(
            committed_in(&[s1.clone(), d1.clone(), other, by_hand], &st),
            75_000
        );
        // Paid: the bitcoin has left the balance, nothing more is owed.
        let d_paid = swap("d1", 45_000, Some(deposit::BALANCE), "deposited", true);
        assert_eq!(committed_in(&[s1.clone(), d_paid], &st), 30_000);
        // Over before it paid: free again.
        let d_failed = swap("d1", 45_000, Some(deposit::BALANCE), "failed", false);
        let s_done = swap("s1", 30_000, Some(deposit::BALANCE), "done", true);
        assert_eq!(committed_in(&[s_done, d_failed], &st), 0);
        // A purchase that was called off owes nothing; one not yet answered does.
        st.takes.clear();
        st.takes.push(take("o2", 20_000, None, false));
        st.takes.push(take("o3", 25_000, None, true));
        assert_eq!(committed_in(&[], &st), 20_000);
        // A swap we sell GNR in never pays bitcoin.
        let mut selling = swap("g1", 70_000, Some(deposit::BALANCE), "accepted", false);
        selling.role = engine::Role::GnrSeller;
        assert_eq!(committed_in(&[selling], &st), 20_000);
    }

    #[test]
    fn the_guard_is_a_band_around_the_market_worse_for_the_taker() {
        assert_eq!(
            guard_limit(Side::SellGnr, Some(100.0), &[500.0], 0.2),
            Some(120.0)
        );
        assert_eq!(
            guard_limit(Side::BuyGnr, Some(100.0), &[10.0], 0.2),
            Some(80.0)
        );
        // Without a market price: the best offer of the side.
        assert_eq!(
            guard_limit(Side::SellGnr, None, &[150.0, 140.0, 9e9], 0.1),
            Some(154.0)
        );
        assert_eq!(
            guard_limit(Side::BuyGnr, None, &[90.0, 100.0, 1.0], 0.1),
            Some(90.0)
        );
        assert_eq!(guard_limit(Side::SellGnr, None, &[], 0.2), None);
        assert_eq!(guard_limit(Side::SellGnr, Some(f64::NAN), &[], 0.2), None);
        assert!(
            near(Side::SellGnr, 120.0, Some(120.0)) && !near(Side::SellGnr, 120.1, Some(120.0))
        );
        assert!(near(Side::BuyGnr, 80.0, Some(80.0)) && !near(Side::BuyGnr, 79.9, Some(80.0)));
        assert!(!near(Side::SellGnr, 120.0_f64.next_up(), Some(120.0)));
        assert!(!near(Side::BuyGnr, 80.0_f64.next_down(), Some(80.0)));
        assert!(near(Side::SellGnr, 1e12, None));
        // 20 % once the price rests on enough verified swaps; 10 % while it forms or is thin.
        assert_eq!(
            guard_band(&json!({"status": "verified", "depth": "deep"})),
            0.2
        );
        assert_eq!(
            guard_band(&json!({"status": "verified", "depth": "moderate"})),
            0.2
        );
        assert_eq!(
            guard_band(&json!({"status": "verified", "depth": "thin"})),
            0.1
        );
        assert_eq!(
            guard_band(&json!({"status": "forming", "depth": "deep"})),
            0.1
        );
        assert_eq!(guard_band(&json!({})), 0.1, "a board before 1.0.48");
        assert!(paused(&json!({"volatile": true})) && !paused(&json!({})));
    }

    fn offer(side: &str, gnr: f64, btc: f64, quick: bool, online: bool) -> Value {
        json!({
            "side": side, "gnr": (gnr * 1e8).round() as u64, "sats": (btc * 1e8).round() as u64,
            "auto": if quick { json!({"min": 100_000}) } else { Value::Null },
            "online": online, "backed": side == "sell_gnr", "deposited": side == "buy_gnr",
        })
    }

    /// The board of 21 November 2026: 201 GNR of Quick Swap sell offers, of which 100 GNR
    /// at the market price and the rest at 400 and 68,000 times it.
    #[test]
    fn far_offers_are_not_counted_as_ready() {
        let mut offers = vec![
            offer("sell_gnr", 100.0, 0.00014681, true, true),
            offer("sell_gnr", 100.0, 0.000137, false, true),
            offer("sell_gnr", 50.0, 0.0095, true, false),
        ];
        for _ in 0..3 {
            offers.push(offer("sell_gnr", 33.333_333_33, 0.02, true, true));
            offers.push(offer("sell_gnr", 0.333_333_33, 0.033_333_34, true, true));
        }
        let mut q = json!({"sell": {"offers": 7, "gnr": 20_100_000_000u64}, "buy": {"offers": 0}});
        guard_summary(&mut q, &offers, Some(146.81), 0.1, &[]);
        assert_eq!(q["sell"]["offers"], 1);
        assert_eq!(q["sell"]["gnr"], 10_000_000_000u64);
        assert_eq!(q["sell"]["far_offers"], 6);
        assert_eq!(q["sell"]["best"].as_f64().map(|p| p.round()), Some(147.0));
        assert_eq!(q["buy"]["offers"], 0);
        assert_eq!(q["guard_pct"], 10.0);
        // This wallet's own offer is not counted (it cannot swap with itself), only said.
        let mut with_mine = offers.clone();
        let mut own = offer("buy_gnr", 100.0, 0.000127, true, true);
        own["id"] = json!("ab12");
        with_mine.push(own);
        let id = "ab12".to_string();
        let mut m = json!({"sell": {}, "buy": {}});
        guard_summary(&mut m, &with_mine, Some(127.0), 0.1, &[&id]);
        assert_eq!(
            (m["buy"]["offers"].clone(), m["buy"]["mine"].clone()),
            (json!(0), json!(1))
        );
        guard_summary(&mut m, &with_mine, Some(127.0), 0.1, &[]);
        assert_eq!(
            (m["buy"]["offers"].clone(), m["buy"]["mine"].clone()),
            (json!(1), json!(0))
        );
        // Without a market price the best Quick Swap offer is the measure: the same result.
        guard_summary(&mut q, &offers, None, 0.2, &[]);
        assert_eq!(
            (q["sell"]["offers"].clone(), q["sell"]["far_offers"].clone()),
            (json!(1), json!(6))
        );
    }

    /// A Quick Swap sell offer (`gnr` GNR for `sats` sat) as the board lists it.
    fn listed(id: &str, gnr: u64, sats: u64) -> Listed {
        let offer = Offer {
            id: id.into(),
            network: "devnet".into(),
            btc_network: "regtest".into(),
            side: Side::SellGnr,
            gnr,
            sats,
            key: String::new(),
            expires: u64::MAX,
            cancel: String::new(),
            nonce: 0,
        };
        Listed {
            raw: serde_json::to_value(&offer).unwrap(),
            offer,
            auto: board::Auto {
                min: board::MIN_PART_GNR,
            },
            far: false,
        }
    }

    const G: u64 = 100_000_000;

    #[test]
    fn price_limit_includes_equality_but_no_extra_slippage() {
        let mut p = board::Part {
            id: "exact".into(),
            gnr: 100 * G,
            sats: 14_681,
        };
        let limit = 146.81_f64;
        for buying in [true, false] {
            assert!(within(buying, &p, limit));
            assert_eq!(within(buying, &p, limit.next_down()), !buying);
            assert_eq!(within(buying, &p, limit.next_up()), buying);
        }
        // One GNR atom changes the price by less than the previous epsilon.
        p.gnr -= 1;
        assert!(!within(true, &p, limit));
        assert!(within(false, &p, limit));
        p.gnr += 2;
        assert!(within(true, &p, limit));
        assert!(!within(false, &p, limit));

        // The displayed float can equal the limit even when the true ratio
        // is a fraction below a sell floor or above a buy cap.
        p.gnr = 3 * G;
        p.sats = 10_000;
        assert!(!within(false, &p, price_of(p.gnr, p.sats)));
        p.sats = 10_001;
        assert!(!within(true, &p, price_of(p.gnr, p.sats)));
    }

    #[test]
    fn price_limit_checks_the_rounded_partial_fill_on_both_sides() {
        // The full offer is acceptable. Rounding a third of it in the maker's
        // favour would cross the taker's limit by half a satoshi.
        for (side, total, settled, limit) in [
            (Side::SellGnr, 3_000_000_001, 1_000_000_001, 100_000.000_05),
            (Side::BuyGnr, 2_999_999_999, 999_999_999, 99_999.999_95),
        ] {
            let buying = side == Side::SellGnr;
            let mut l = listed("maker", 30_000 * G, total);
            l.offer.side = side;
            let book = [l];
            let plan = |g| plan_in(&book, buying, board::Want::Gnr(g), &[], 1);
            assert!(within(buying, &plan(30_000 * G)[0], limit));
            let part = &plan(10_000 * G)[0];
            assert_eq!((part.gnr, part.sats), (10_000 * G, settled));
            assert!(!within(buying, part, limit));
        }
    }

    #[test]
    fn price_limit_rejects_invalid_amounts_and_limits() {
        let mut p = board::Part {
            id: "invalid".into(),
            gnr: G,
            sats: 10_000,
        };
        for buying in [true, false] {
            for limit in [0.0, -1.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
                assert!(!within(buying, &p, limit));
            }
        }
        p.gnr = 0;
        assert!(!within(false, &p, 100.0));
        p.gnr = G;
        p.sats = 0;
        assert!(!within(true, &p, 100.0));
    }

    #[test]
    fn every_offer_is_an_option_whatever_its_distance_from_the_market() {
        // 10 GNR at the market price (100,000 sat per GNR), 10 GNR at five times it.
        let mut book = vec![
            listed("far", 10 * G, 5_000_000),
            listed("near", 10 * G, 1_000_000),
        ];
        mark_far(&mut book, Some(100_000.0), QUICK_GUARD);
        assert!(book[0].far && !book[1].far);
        // The best prices across offers leave the far one out; the options list both,
        // best price first, each for the whole amount.
        let best = plan_in(&book, true, board::Want::Gnr(2 * G), &[], board::MAX_PARTS);
        assert_eq!(best.len(), 1);
        assert_eq!(best[0].id, "near");
        let o = options_in(&book, true, board::Want::Gnr(2 * G));
        assert_eq!(o.len(), 2);
        assert_eq!((o[0].0.id.as_str(), o[0].1), ("near", false));
        assert_eq!((o[1].0.id.as_str(), o[1].1), ("far", true));
        assert_eq!((o[1].0.gnr, o[1].0.sats), (2 * G, 1_000_000));
        let o = options_in(&book, true, board::Want::Gnr(15 * G));
        assert!(
            o.iter().all(|(p, _)| p.gnr == 10 * G),
            "each fills what it has"
        );
        assert!(options_in(&book, false, board::Want::Gnr(2 * G)).is_empty());
    }

    #[test]
    fn a_picked_offer_is_taken_only_on_the_terms_confirmed() {
        let mut book = vec![
            listed("near", 10 * G, 1_000_000),
            listed("far", 10 * G, 5_000_000),
        ];
        mark_far(&mut book, Some(100_000.0), QUICK_GUARD);
        let want = board::Want::Gnr(2 * G);
        // The far offer, at its own price, with one confirmation: nothing more is asked.
        let p = pick(&book, true, want, "far", 2 * G, 1_000_000).unwrap();
        assert_eq!((p.id.as_str(), p.gnr, p.sats), ("far", 2 * G, 1_000_000));
        // Other terms than those confirmed, or an offer that has gone: refused.
        let e = pick(&book, true, want, "far", 2 * G, 999_999).unwrap_err();
        assert!(e.to_string().contains("prices moved"), "{e}");
        let e = pick(&book, true, want, "gone", 2 * G, 1_000_000).unwrap_err();
        assert!(e.to_string().contains("no longer on the board"), "{e}");
        let moved = vec![listed("far2", 10 * G, 6_000_000)];
        assert!(pick(&moved, true, want, "far", 2 * G, 1_000_000).is_err());
    }

    #[test]
    fn matched_price_and_quote_lifetime_have_exact_integer_bounds() {
        let mut m = Matched {
            wallet: "wallet".into(),
            quoted: 100,
            estimated_fee: 2000,
            limit_sats: 1_000_001,
            tolerance_bps: 0,
        };
        for buy in [true, false] {
            assert!(m.allows(buy, 1_000_001, 2000, 190));
            assert!(!m.allows(buy, 1_000_001, 2001, 190));
            assert!(!m.allows(buy, 1_000_001, 2000, 191));
            assert!(!m.allows(buy, 1_000_001, 2000, 99));
        }
        assert!(!m.allows(false, 1_000_000, 100, 100));
        assert!(!m.allows(true, 1_000_002, 100, 100));
        m.tolerance_bps = 25;
        assert!(m.allows(true, 1_002_501, 2000, 101));
        assert!(!m.allows(true, 1_002_502, 2000, 101));
        assert!(m.allows(false, 997_501, 2000, 101));
        assert!(!m.allows(false, 997_500, 2000, 101));
        m.tolerance_bps = 101;
        assert!(!m.allows(true, 1_000_001, 2000, 101));
    }

    fn order(want: board::Want, picked: bool) -> QuickOrder {
        QuickOrder {
            id: "q1".into(),
            buying: true,
            want,
            limit: 100_000.0,
            created: 1_000,
            takes: vec![1],
            tried: vec!["a".into()],
            status: String::new(),
            done: false,
            last_plan: 0,
            picked,
        }
    }

    fn part_take(gnr: u64, sats: u64, gone: bool) -> MyTake {
        let mut x = take("a", sats, None, gone);
        x.part = Some((gnr, sats));
        x.quick = Some("q1".into());
        x
    }

    /// A picked offer that holds less than typed (10 of 15 GNR) is exactly that part: a
    /// second offer on the board never tops it up, in GNR or in sat.
    #[test]
    fn a_short_pick_is_never_topped_up() {
        let book = vec![
            listed("a", 10 * G, 1_000_000),
            listed("b", 10 * G, 1_000_000),
        ];
        let typed = board::Want::Gnr(15 * G);
        let p = pick(&book, true, typed, "a", 10 * G, 1_000_000).unwrap();
        let q = order(picked_want(typed, &p), true);
        assert_eq!(want_of(q.want), 10 * G);
        let running = vec![part_take(10 * G, 1_000_000, false)];
        for t in [1_020, 1_100, 1_000 + QUICK_FILL_SECS - 1] {
            let s = quick_step(&q, &running, &[], t);
            assert_eq!(
                (s.left, s.active, s.filling, s.refill),
                (0, 1, false, false)
            );
        }
        // In sat: a remainder of 5,000 sat is not a part to add (nor its fee).
        let typed = board::Want::Sats(1_005_000);
        let q = order(picked_want(typed, &p), true);
        let s = quick_step(&q, &running, &[], 1_020);
        assert_eq!((s.left, s.refill), (0, false));
        // The best prices across offers: what is left is still looked for, as before.
        let q = order(typed, false);
        let s = quick_step(&q, &running, &[], 1_020);
        assert!(s.left > 0 && s.filling && s.refill);
    }

    /// A picked offer whose maker does not answer, or whose part fails, is not replaced:
    /// the Quick Swap ends there and nothing more is paid. The best prices across offers
    /// replace such a part, as before.
    #[test]
    fn a_failed_pick_ends_without_a_replacement() {
        let q = order(board::Want::Gnr(10 * G), true);
        let silent = vec![part_take(10 * G, 1_000_000, true)];
        let s = quick_step(&q, &silent, &[], 1_200);
        assert_eq!(
            (s.covered, s.active, s.filling, s.refill),
            (0, 0, false, false)
        );
        assert!(
            s.active == 0 && (s.left == 0 || !s.filling),
            "the order is over"
        );
        let mut failed = part_take(10 * G, 1_000_000, false);
        failed.swap_id = Some("s1".into());
        let gone = vec![failed];
        let s = quick_step(&q, &gone, &[], 1_200);
        assert_eq!((s.covered, s.active, s.refill), (0, 0, false));
        let q = order(board::Want::Gnr(10 * G), false);
        let s = quick_step(&q, &silent, &[], 1_200);
        assert!(s.left == 10 * G && s.filling && s.refill);
    }

    /// An id the board lists twice is left out, both entries.
    #[test]
    fn offers_listed_twice_are_left_out() {
        let v = json!({"offers": [{"id": "a"}, {"id": "b"}, {"id": "a"}, {"id": "c"}]});
        let t = twins(&v);
        assert_eq!(t.len(), 1);
        assert!(t.contains("a") && !t.contains("b") && !t.contains("c"));
        assert!(twins(&json!({})).is_empty());
    }
}
