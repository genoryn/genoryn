//! The GNR market price, version 2 (1.0.53): `docs/spec/market-price.md`.
//!
//! Only completed swaps whose bitcoin the board found on the Bitcoin chain count, each
//! weighed by that bitcoin. Every quantity is an integer, so anyone with the same swaps
//! computes the same price on any computer:
//!
//! * a price is sat per GNR × [`SCALE`]; a weight is satoshi (times a decay factor);
//! * the window is the last 24 hours when they hold enough swaps spread over the day
//!   ([`FAST_SWAPS`] in [`FAST_BLOCKS`] six-hour blocks), otherwise 72 hours, widened to 7
//!   and then 30 days while it holds fewer than [`MIN_SWAPS`] (the price then shows as
//!   stale, never as fresh);
//! * a swap weighs the bitcoin it moved, less for older swaps (half at the window's end),
//!   never more than its GNR is worth at the median, never more than a fifth of all, and
//!   the swaps of one six-hour block never more than a quarter of all: a burst of swaps,
//!   large or small, cannot outweigh the rest of the window, a lasting move can;
//! * swaps more than 4× from the median, or further from it than five median absolute
//!   deviations (and more than half), are left out;
//! * the price is the weighted median of what remains, rebuilt hour by hour over the last
//!   seven days and moving at most 10 % an hour toward it.
//!
//! The confidence (0 to 100) multiplies four factors: the bitcoin behind the price, the
//! effective number of swaps, how far apart their prices are, and how fresh the newest
//! is. The status names the weakest of them.
//!
//! Version 3 (1.0.67, [`assess3`]) keeps this price as its anchor and holds it inside the
//! funded order book; boards before 1.0.67 publish version 2, which wallets still check.

/// Prices are sat per GNR times this.
pub const SCALE: u128 = 1_000_000;
pub const ALGORITHM: &str = "gnr-price-2";
/// The least bitcoin a swap must have moved to count (1.0.48): many tiny swaps between
/// one's own wallets cannot carry the price.
pub const MIN_SATS: u64 = 100_000;
/// Swaps needed in a window for a price.
pub const MIN_SWAPS: usize = 3;
/// The windows, narrowest first (the first only for a busy market, see [`FAST_SWAPS`]).
pub const WINDOWS: [u64; 4] = [24 * 3600, 72 * 3600, 7 * 24 * 3600, 30 * 24 * 3600];
/// The 24-hour window needs this many swaps, in at least this many six-hour blocks.
pub const FAST_SWAPS: usize = 8;
pub const FAST_BLOCKS: usize = 3;
/// Swaps are grouped in blocks of this many seconds; one block weighs at most
/// 1/[`MAX_BLOCK_SHARE_DIV`] of all.
pub const BLOCK_SECS: u64 = 6 * 3600;
pub const MAX_BLOCK_SHARE_DIV: u128 = 4;
/// How far back the price is rebuilt, hour by hour.
pub const REBUILD_HOURS: u64 = 7 * 24;
/// The price moves at most this much an hour (per mille).
pub const MOVE_PER_HOUR_PERMILLE: u128 = 100;
/// No swap weighs more than this share of all (one fifth).
pub const MAX_SHARE_DIV: u128 = 5;
/// Swaps further than this factor from the median are left out.
pub const OUTLIER_FACTOR: u128 = 4;
/// ... and so are swaps further from it than this many median absolute deviations, if
/// also more than [`MAD_FLOOR_PPM`] away.
pub const MAD_K: u128 = 5;
pub const MAD_FLOOR_PPM: u128 = 500_000;
/// The bitcoin behind the price at which its liquidity factor is one half (0.01 BTC).
pub const LIQUIDITY_HALF_SATS: u128 = 1_000_000;
/// The effective number of swaps at which their factor is one half.
pub const ESS_HALF: u128 = 3;
/// The price spread (median absolute deviation) at which its factor is one half: 15 %.
pub const SPREAD_HALF_PPM: u128 = 150_000;
/// The newest swap is fresh this long; then the factor falls to a fifth at 72 hours.
pub const FRESH_SECS: u64 = 6 * 3600;
pub const STALE_SECS: u64 = 72 * 3600;

const PPM: u128 = 1_000_000;

/// A completed swap: when the board recorded it, its GNR (krypton), its bitcoin (sat) and
/// the bitcoin the board found taken out of its contract (0: not found).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swap {
    pub at: u64,
    pub gnr: u64,
    pub sats: u64,
    pub paid: u64,
}

impl Swap {
    /// Sat per GNR × [`SCALE`].
    pub fn price(&self) -> u128 {
        if self.gnr == 0 {
            return 0;
        }
        u128::from(self.sats) * 100_000_000 * SCALE / u128::from(self.gnr)
    }
    /// The bitcoin it counts for: what was found on the Bitcoin chain, never more than
    /// was reported.
    fn moved(&self) -> u64 {
        self.paid.min(self.sats)
    }
}

/// What a window of swaps says the price is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub price: u128,
    pub window_secs: u64,
    /// Swaps behind it, their bitcoin, the effective number of them (× 100), their median
    /// absolute deviation from the price (ppm) and when the newest was recorded.
    pub swaps: usize,
    pub sats: u64,
    pub ess_x100: u128,
    pub mad_ppm: u128,
    pub newest: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Reliable,
    Moderate,
    LowLiquidity,
    LowConfidence,
    Stale,
    Insufficient,
    Unavailable,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Reliable => "reliable",
            Status::Moderate => "moderate",
            Status::LowLiquidity => "low_liquidity",
            Status::LowConfidence => "low_confidence",
            Status::Stale => "stale",
            Status::Insufficient => "insufficient",
            Status::Unavailable => "unavailable",
        }
    }
}

/// The market price now, and what is behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    /// The published price (sat per GNR × [`SCALE`]).
    pub price: Option<u128>,
    /// What the swaps say right now (the price moves toward it).
    pub target: Option<Target>,
    pub confidence: u8,
    pub status: Status,
    /// The published price 24 hours ago, for the change.
    pub price_24h_ago: Option<u128>,
    /// Bitcoin of the verified swaps of the last 24 hours (any size).
    pub verified_sats_24h: u64,
    /// Seconds since the newest swap that counts.
    pub freshness_secs: Option<u64>,
}

/// The weighted median of (price, weight), sorted by price: the first price where half
/// the weight is reached; exactly half: the midpoint with the next.
pub fn weighted_median(v: &mut [(u128, u128)]) -> Option<u128> {
    v.sort_by_key(|x| x.0);
    let total: u128 = v.iter().map(|x| x.1).sum();
    if total == 0 {
        return None;
    }
    let mut acc = 0u128;
    for i in 0..v.len() {
        acc += v[i].1;
        if acc * 2 == total
            && let Some(next) = v.get(i + 1)
        {
            return Some((v[i].0 + next.0) / 2);
        }
        if acc * 2 >= total {
            return Some(v[i].0);
        }
    }
    v.last().map(|x| x.0)
}

/// Caps every weight at one fifth of the total (with five swaps or fewer: all the least).
fn cap_shares(w: &mut [u128]) {
    if w.is_empty() {
        return;
    }
    let least = *w.iter().min().unwrap_or(&0);
    if (w.len() as u128) <= MAX_SHARE_DIV {
        w.iter_mut().for_each(|x| *x = least);
        return;
    }
    let mut c = *w.iter().max().unwrap_or(&0);
    for _ in 0..64 {
        let next = w.iter().map(|x| (*x).min(c)).sum::<u128>() / MAX_SHARE_DIV;
        if next >= c {
            break;
        }
        c = next.max(least);
    }
    w.iter_mut().for_each(|x| *x = (*x).min(c));
}

/// Caps the total weight of each group (members sharing a key) at 1/`div` of all, by
/// scaling its members down (with `div` groups or fewer: every group to the least one).
fn cap_groups(w: &mut [u128], key: &[u64], div: u128) {
    let mut totals: std::collections::BTreeMap<u64, u128> = Default::default();
    for (w, k) in w.iter().zip(key) {
        *totals.entry(*k).or_default() += *w;
    }
    let g: Vec<u128> = totals.values().copied().collect();
    if g.len() < 2 {
        return;
    }
    let least = *g.iter().min().unwrap_or(&0);
    let cap = if (g.len() as u128) <= div {
        least
    } else {
        let mut c = *g.iter().max().unwrap_or(&0);
        for _ in 0..64 {
            let next = g.iter().map(|x| (*x).min(c)).sum::<u128>() / div;
            if next >= c {
                break;
            }
            c = next.max(least);
        }
        c
    };
    for (w, k) in w.iter_mut().zip(key) {
        let t = totals[k];
        if t > cap && t > 0 {
            *w = *w * cap / t;
        }
    }
}

fn abs_diff(a: u128, b: u128) -> u128 {
    a.max(b) - a.min(b)
}

/// The target of the swaps eligible at `tau` within `window` seconds before it.
fn target_in(swaps: &[Swap], tau: u64, window: u64) -> Option<Target> {
    let v: Vec<&Swap> = swaps
        .iter()
        .filter(|s| {
            s.at <= tau && s.at.saturating_add(window) > tau && s.moved() >= MIN_SATS && s.gnr > 0
        })
        .collect();
    if v.len() < MIN_SWAPS {
        return None;
    }
    // Bitcoin moved, less for older swaps: half at the window's end.
    let base: Vec<u128> = v
        .iter()
        .map(|s| {
            u128::from(s.moved()) * u128::from(2 * window - (tau - s.at)) / u128::from(2 * window)
        })
        .collect();
    let mut keep: Vec<(&Swap, u128)> = v.iter().copied().zip(base).collect();
    let median_of = |k: &[(&Swap, u128)]| {
        let mut w: Vec<u128> = k.iter().map(|x| x.1).collect();
        cap_shares(&mut w);
        let mut pw: Vec<(u128, u128)> = k.iter().zip(w).map(|(x, w)| (x.0.price(), w)).collect();
        weighted_median(&mut pw)
    };
    // Odd prices out: 4× from the median, then far beyond the usual spread.
    let m = median_of(&keep)?;
    keep.retain(|(s, _)| {
        let p = s.price();
        p * OUTLIER_FACTOR >= m && p <= m * OUTLIER_FACTOR
    });
    if keep.len() >= MIN_SWAPS {
        let m = median_of(&keep)?;
        let mut dev: Vec<(u128, u128)> = keep
            .iter()
            .map(|(s, w)| (abs_diff(s.price(), m) * PPM / m.max(1), *w))
            .collect();
        let mad = weighted_median(&mut dev).unwrap_or(0);
        let limit = (mad * MAD_K).max(MAD_FLOOR_PPM);
        let kept: Vec<(&Swap, u128)> = keep
            .iter()
            .copied()
            .filter(|(s, _)| abs_diff(s.price(), m) * PPM / m.max(1) <= limit)
            .collect();
        if kept.len() >= MIN_SWAPS {
            keep = kept;
        }
    }
    if keep.len() < MIN_SWAPS {
        return None;
    }
    // A swap weighs no more than its GNR is worth at the median.
    let m = median_of(&keep)?;
    for (s, w) in keep.iter_mut() {
        let worth = u128::from(s.gnr) * m / (100_000_000 * SCALE);
        *w = (*w).min(worth.max(1));
    }
    let mut w: Vec<u128> = keep.iter().map(|x| x.1).collect();
    cap_shares(&mut w);
    let blocks: Vec<u64> = keep.iter().map(|(s, _)| s.at / BLOCK_SECS).collect();
    cap_groups(&mut w, &blocks, MAX_BLOCK_SHARE_DIV);
    let mut pw: Vec<(u128, u128)> = keep
        .iter()
        .zip(w.iter())
        .map(|(x, w)| (x.0.price(), *w))
        .collect();
    let price = weighted_median(&mut pw)?;
    let sum: u128 = w.iter().sum();
    let sq: u128 = w.iter().map(|x| x * x).sum();
    let ess_x100 = (sum * sum * 100).checked_div(sq).unwrap_or(0);
    let mut dev: Vec<(u128, u128)> = keep
        .iter()
        .zip(w.iter())
        .map(|((s, _), w)| (abs_diff(s.price(), price) * PPM / price.max(1), *w))
        .collect();
    Some(Target {
        price,
        window_secs: window,
        swaps: keep.len(),
        sats: keep
            .iter()
            .map(|(s, _)| s.moved())
            .fold(0u64, u64::saturating_add),
        ess_x100,
        mad_ppm: weighted_median(&mut dev).unwrap_or(0),
        newest: keep.iter().map(|(s, _)| s.at).max().unwrap_or(0),
    })
}

/// The target at `tau`: the narrowest window with enough swaps (the 24-hour one only with
/// [`FAST_SWAPS`] spread over [`FAST_BLOCKS`] blocks).
pub fn target_at(swaps: &[Swap], tau: u64) -> Option<Target> {
    let day: Vec<&Swap> = swaps
        .iter()
        .filter(|s| {
            s.at <= tau
                && s.at.saturating_add(WINDOWS[0]) > tau
                && s.moved() >= MIN_SATS
                && s.gnr > 0
        })
        .collect();
    let blocks: std::collections::BTreeSet<u64> = day.iter().map(|s| s.at / BLOCK_SECS).collect();
    let busy = day.len() >= FAST_SWAPS && blocks.len() >= FAST_BLOCKS;
    WINDOWS
        .iter()
        .skip(usize::from(!busy))
        .find_map(|w| target_in(swaps, tau, *w))
}

/// The published price at `now`: rebuilt hour by hour over [`REBUILD_HOURS`], each hour
/// moving toward that hour's target by at most [`MOVE_PER_HOUR_PERMILLE`] (in the last,
/// partial hour by its share of that). `None` until some hour has a target.
pub fn published(swaps: &[Swap], now: u64) -> Option<u128> {
    let start = (now / 3600).saturating_sub(REBUILD_HOURS) * 3600;
    let mut price: Option<u128> = None;
    let mut last = start;
    let mut tau = start;
    loop {
        if let Some(t) = target_at(swaps, tau) {
            price = Some(match price {
                None => t.price,
                Some(p) => {
                    let step = u128::from(tau - last);
                    let room = p * MOVE_PER_HOUR_PERMILLE * step / (1000 * 3600);
                    t.price.clamp(p.saturating_sub(room), p + room)
                }
            });
        }
        last = tau;
        if tau == now {
            break;
        }
        // Saturating: a time near the end of u64 (from a hostile board) must not wrap
        // around into a loop of quadrillions of hours.
        tau = tau.saturating_add(3600).min(now);
    }
    price
}

/// Confidence 0 to 100: liquidity × effective swaps × spread × freshness.
pub fn confidence(t: &Target, now: u64) -> u8 {
    let sats = u128::from(t.sats);
    let liquidity = sats * PPM / (sats + LIQUIDITY_HALF_SATS);
    let ess = t.ess_x100;
    let sample = ess * PPM / (ess + ESS_HALF * 100);
    let spread = SPREAD_HALF_PPM * SPREAD_HALF_PPM * PPM
        / (SPREAD_HALF_PPM * SPREAD_HALF_PPM + t.mad_ppm * t.mad_ppm);
    let fresh = freshness(now.saturating_sub(t.newest));
    let score = liquidity * sample / PPM * spread / PPM * fresh / PPM;
    (score * 100 / PPM).min(100) as u8
}

/// 1 (ppm) while the newest swap is fresh, then down to a fifth at [`STALE_SECS`].
fn freshness(age: u64) -> u128 {
    if age <= FRESH_SECS {
        return PPM;
    }
    let past = u128::from(age.min(STALE_SECS) - FRESH_SECS);
    let span = u128::from(STALE_SECS - FRESH_SECS);
    PPM - past * (PPM - PPM / 5) / span
}

/// The market price now, with its confidence and status.
pub fn assess(swaps: &[Swap], now: u64) -> Assessment {
    let price = published(swaps, now);
    let target = target_at(swaps, now);
    let verified_sats_24h = swaps
        .iter()
        .filter(|s| s.at <= now && s.at.saturating_add(86_400) > now && s.paid > 0)
        .map(|s| s.moved())
        .fold(0u64, u64::saturating_add);
    let newest = swaps
        .iter()
        .filter(|s| s.at <= now && s.moved() >= MIN_SATS)
        .map(|s| s.at)
        .max();
    let any_verified = swaps.iter().any(|s| s.paid > 0);
    let conf = target.as_ref().map_or(0, |t| confidence(t, now));
    let status = match (&target, newest) {
        _ if !any_verified => Status::Unavailable,
        (None, _) => Status::Insufficient,
        (Some(_), Some(n)) if now.saturating_sub(n) > STALE_SECS => Status::Stale,
        (Some(t), _) if t.sats < 500_000 || t.ess_x100 < 300 => Status::LowLiquidity,
        _ if conf < 40 => Status::LowConfidence,
        _ if conf < 70 => Status::Moderate,
        _ => Status::Reliable,
    };
    Assessment {
        price,
        price_24h_ago: if now >= 86_400 {
            published(swaps, now - 86_400)
        } else {
            None
        },
        confidence: conf,
        status,
        target,
        verified_sats_24h,
        freshness_secs: newest.map(|n| now.saturating_sub(n)),
    }
}

/// A price as sat per GNR (display only).
pub fn to_f64(p: u128) -> f64 {
    p as f64 / SCALE as f64
}

// The market price, version 3 (1.0.67): the swaps' price held inside the funded order
// book (`docs/spec/market-price.md`, "gnr-price-3").
//
// * The anchor is version 2's published price, rebuilt alongside: each hour the price
//   heads for it. Without it (fewer than [`MIN_SWAPS`] swaps that count) nothing moves.
// * But it may not stay outside the funded book: each hour the board records the offers
//   that count ([`counted`]): open (or taken, their swap not yet paid), their coins
//   proven, their maker online, standing for at least [`STAND_SECS`], at least
//   [`BOOK_MIN_SATS`], the best [`BOOK_MAX_OFFERS`] of each side. Each side's bound is the
//   price at which a [`BOOK_DEPTH_DIV`]th of that side's weight is reached, best first; an
//   offer weighs its smaller leg at the current price, so an offer k times away from the
//   price weighs a k-th of the coins behind it. The heading is kept between the two
//   bounds (in a crossed book, between the ask and the bid) and within
//   [`BOOK_MAX_FACTOR`] of the anchor; where those do not meet, the price stays.
// * When the swaps behind version 2's target are older than [`QUIET_SECS`], the price
//   heads for the middle of the book (between each side's weighted median), and stays
//   where it is while there is no book.
// * Toward the anchor it moves up to [`MOVE_PER_HOUR_PERMILLE`] an hour; any move the book
//   makes, at most [`BOOK_MOVE_PER_HOUR_PERMILLE`]. An hour the board did not record reads
//   the last recorded one.

pub const ALGORITHM_V3: &str = "gnr-price-3";
/// An offer counts for the book once it has stood this long (a moved offer is a new one).
pub const STAND_SECS: u64 = 3600;
/// The least bitcoin an offer must be for to count, as for a swap.
pub const BOOK_MIN_SATS: u64 = MIN_SATS;
/// Of each side, the best this many offers count.
pub const BOOK_MAX_OFFERS: usize = 50;
/// A side's bound: where 1/[`BOOK_DEPTH_DIV`] of its weight is reached, best first.
pub const BOOK_DEPTH_DIV: u128 = 4;
/// No counted swap for this long: the market is quiet.
pub const QUIET_SECS: u64 = 2 * 24 * 3600;
/// What the book moves the price, at most, an hour (per mille).
pub const BOOK_MOVE_PER_HOUR_PERMILLE: u128 = 30;
/// The book moves the heading at most this factor from the swaps' own: further only
/// swaps can take the price.
pub const BOOK_MAX_FACTOR: u128 = 2;

use crate::board::Side;

/// An offer as the price reads it: its side, GNR (krypton), bitcoin (sat) and since when
/// it has stood on the board unchanged.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BookOffer {
    pub side: Side,
    pub gnr: u64,
    pub sats: u64,
    pub since: u64,
    /// Taken, its swap not yet paid (1.0.68): nobody else can take it, and a take is the
    /// maker's own word, so 3.1 reads it no better than its side's open offers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
}

impl BookOffer {
    /// Sat per GNR × [`SCALE`].
    pub fn price(&self) -> u128 {
        if self.gnr == 0 {
            return 0;
        }
        u128::from(self.sats) * 100_000_000 * SCALE / u128::from(self.gnr)
    }
    /// Its smaller leg at `reference` (sat): its bitcoin, or its GNR's worth at that price.
    fn weight(&self, reference: Option<u128>) -> u128 {
        let sats = u128::from(self.sats);
        reference.map_or(sats, |p| {
            sats.min(u128::from(self.gnr).saturating_mul(p) / (100_000_000 * SCALE))
                .max(1)
        })
    }
}

/// The offers the board saw: those that counted in each hour (by hour number,
/// `time / 3600`), and those at the moment the price is for.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Book {
    pub samples: std::collections::BTreeMap<u64, Vec<BookOffer>>,
    pub live: Vec<BookOffer>,
}

/// Hours of the book a price reads: the week it is rebuilt over, and the day before for
/// the price of 24 hours ago.
pub const BOOK_HOURS: u64 = REBUILD_HOURS + 26;
/// The most offers one recorded hour, or the live book, holds: what [`counted`] keeps of
/// both sides.
pub const BOOK_MAX_LIVE: usize = 2 * BOOK_MAX_OFFERS;

/// What [`trim_book`] left out: recorded hours, and offers beyond [`BOOK_MAX_LIVE`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trimmed {
    pub hours: usize,
    pub offers: usize,
}

/// Keeps of `book` only what a price at `at` reads, and no more than a board publishes:
/// the hours from [`BOOK_HOURS`] before the hour of `at` to that hour, and in each, and in
/// the live book, the first [`BOOK_MAX_LIVE`] offers as given. A board's own book is left
/// as it is; a book from elsewhere cannot make the price cost more than that.
pub fn trim_book(book: &mut Book, at: u64) -> Trimmed {
    let last = at / 3600;
    let first = last.saturating_sub(BOOK_HOURS);
    let before = book.samples.len();
    book.samples.retain(|h, _| (first..=last).contains(h));
    let mut t = Trimmed {
        hours: before - book.samples.len(),
        offers: 0,
    };
    for v in book
        .samples
        .values_mut()
        .chain(std::iter::once(&mut book.live))
    {
        if v.len() > BOOK_MAX_LIVE {
            t.offers += v.len() - BOOK_MAX_LIVE;
            v.truncate(BOOK_MAX_LIVE);
        }
    }
    t
}

fn best_first(v: &mut [BookOffer], side: Side) {
    v.sort_by(|a, b| {
        let by = match side {
            Side::SellGnr => a.price().cmp(&b.price()),
            Side::BuyGnr => b.price().cmp(&a.price()),
        };
        by.then(b.sats.cmp(&a.sats))
            .then(a.gnr.cmp(&b.gnr))
            .then(a.since.cmp(&b.since))
    });
}

/// The offers that count at `tau`: standing for [`STAND_SECS`], of [`BOOK_MIN_SATS`] or
/// more, the best [`BOOK_MAX_OFFERS`] of each side; asks first, each side best first.
pub fn counted(offers: &[BookOffer], tau: u64) -> Vec<BookOffer> {
    counted_from(offers, tau, BOOK_MIN_SATS)
}

/// [`counted`] with offers of `min` sat or more.
fn counted_from(offers: &[BookOffer], tau: u64, min: u64) -> Vec<BookOffer> {
    let mut out = Vec::new();
    for side in [Side::SellGnr, Side::BuyGnr] {
        let mut v: Vec<BookOffer> = offers
            .iter()
            .filter(|o| {
                o.side == side
                    && o.since.saturating_add(STAND_SECS) <= tau
                    && (min..=crate::board::MAX_OFFER_SATS).contains(&o.sats)
                    && o.gnr > 0
            })
            .cloned()
            .collect();
        best_first(&mut v, side);
        v.truncate(BOOK_MAX_OFFERS);
        out.extend(v);
    }
    out
}

/// What the funded book says (sat per GNR × [`SCALE`]): each side's bound, the interval
/// between them (`low` ≤ `high`, the other way round in a crossed book) and its middle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub ask: u128,
    pub bid: u128,
    pub low: u128,
    pub high: u128,
    pub mid: u128,
    pub asks: usize,
    pub bids: usize,
}

impl Bounds {
    pub fn crossed(&self) -> bool {
        self.ask < self.bid
    }
}

/// The book at `tau`, its offers weighed at `reference`. `None` unless both sides have
/// offers that count.
pub fn bounds(offers: &[BookOffer], tau: u64, reference: Option<u128>) -> Option<Bounds> {
    let c = counted(offers, tau);
    let side = |s: Side| -> Vec<(u128, u128)> {
        c.iter()
            .filter(|o| o.side == s)
            .map(|o| (o.price(), o.weight(reference)))
            .collect()
    };
    let (asks, bids) = (side(Side::SellGnr), side(Side::BuyGnr));
    if asks.is_empty() || bids.is_empty() {
        return None;
    }
    // The price at which 1/`div` of a side's weight is reached, best first.
    let depth = |v: &[(u128, u128)], div: u128| -> u128 {
        let total: u128 = v.iter().map(|x| x.1).sum();
        let mut acc = 0u128;
        for (p, w) in v {
            acc += w;
            if acc * div >= total {
                return *p;
            }
        }
        v[v.len() - 1].0
    };
    let (ask, bid) = (depth(&asks, BOOK_DEPTH_DIV), depth(&bids, BOOK_DEPTH_DIV));
    let (low, high) = (ask.min(bid), ask.max(bid));
    // The middle is between each side's own weighted median: it takes half of a side's
    // weight to move it, never the innermost quotes alone.
    let mid = ((depth(&asks, 2) + depth(&bids, 2)) / 2).clamp(low, high);
    Some(Bounds {
        ask,
        bid,
        low,
        high,
        mid,
        asks: asks.len(),
        bids: bids.len(),
    })
}

/// One hour of the rebuild: where the price heads at `tau`, the anchor (version 2's
/// price), the book, and whether the market is quiet.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    target: Option<u128>,
    anchor: Option<u128>,
    book: Option<Bounds>,
    quiet: bool,
    /// What the book may move the price an hour (per mille), and (3.1) what the newest
    /// counted swaps say.
    rate: u128,
    recent: Option<u128>,
}

/// Which rules the rebuild follows: `gnr-price-3`, or `gnr-price-3.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rules {
    V3,
    V31,
}

/// Where the price heads at `tau`, given version 2's price there (`anchor`) and target
/// (`swaps`), the price so far and the book.
fn step(
    anchor: Option<u128>,
    swaps: Option<&Target>,
    offers: &[BookOffer],
    tau: u64,
    price: Option<u128>,
) -> Step {
    // Quiet: the swaps behind version 2's target are all older than [`QUIET_SECS`], or
    // there is no such target. A swap that version 2 leaves out does not count.
    let quiet = swaps.is_none_or(|t| tau.saturating_sub(t.newest) > QUIET_SECS);
    let book = bounds(offers, tau, price.or(anchor));
    // Without version 2's price there is no anchor, and nothing moves.
    let target = anchor.map(|a| {
        let base = if quiet {
            book.as_ref().map(|b| b.mid).or(price).unwrap_or(a)
        } else {
            a
        };
        // Within the book and within [`BOOK_MAX_FACTOR`] of the anchor. Where the two do
        // not meet (a book wholly beyond the factor), the book is not read: the swaps lead
        // as without a book, and a quiet market's price stays where it is. Either way within
        // the factor: the band always wins.
        let band = (a / BOOK_MAX_FACTOR, a.saturating_mul(BOOK_MAX_FACTOR));
        let (mut lo, mut hi) = band;
        if let Some(b) = &book {
            (lo, hi) = (lo.max(b.low), hi.min(b.high));
        }
        if lo > hi {
            let held = if quiet { price.unwrap_or(a) } else { a };
            held.clamp(band.0, band.1)
        } else {
            base.clamp(lo, hi)
        }
    });
    Step {
        target,
        anchor,
        book,
        quiet,
        rate: BOOK_MOVE_PER_HOUR_PERMILLE,
        recent: None,
    }
}

/// The published price at `at` (and the last hour's step): rebuilt hour by hour over
/// [`REBUILD_HOURS`] like version 2, version 2's own price alongside as the anchor. Each
/// hour reads the book recorded for it; an hour the board did not record (it was down)
/// reads the last one before it; at `at` itself, when `live`, the live book.
fn rebuild(swaps: &[Swap], book: &Book, at: u64, live: bool) -> (Option<u128>, Step) {
    rebuild_by(swaps, book, at, live, Rules::V3)
}

fn rebuild_by(
    swaps: &[Swap],
    book: &Book,
    at: u64,
    live: bool,
    rules: Rules,
) -> (Option<u128>, Step) {
    let start = (at / 3600).saturating_sub(REBUILD_HOURS) * 3600;
    let none = Vec::new();
    let (mut price, mut anchor, mut last, mut tau) = (None::<u128>, None::<u128>, start, start);
    loop {
        let step_secs = u128::from(tau - last);
        let room = |p: u128, rate: u128| p * rate * step_secs / (1000 * 3600);
        // Version 2, exactly as [`published`] rebuilds it. (By the rules of 3.1 it moves only
        // on a target that rests on enough swaps: a few swaps of 0.001 BTC with oneself do not
        // move the band.)
        let t2 = target_at(swaps, tau);
        // Its first value, by 3.1, is what the month's swaps say: a few swaps just before
        // the week begins are diluted there among the others (and left out when far from
        // them), where they alone could fill a short window.
        let next = match (rules, anchor) {
            (Rules::V3, _) => t2.as_ref().map(|t| t.price),
            (Rules::V31, None) => target_in(swaps, tau, WINDOWS[3]).map(|t| t.price),
            (Rules::V31, Some(_)) => t2
                .as_ref()
                .filter(|t| confidence(t, tau) >= SWAPS_LEAD_CONFIDENCE)
                .map(|t| t.price),
        };
        if let Some(t) = next {
            anchor = Some(match anchor {
                None => t,
                Some(q) => {
                    let r = room(q, MOVE_PER_HOUR_PERMILLE);
                    t.clamp(q.saturating_sub(r), q + r)
                }
            });
        }
        let offers = if live && tau == at {
            &book.live
        } else {
            book.samples
                .range(..=tau / 3600)
                .next_back()
                .map_or(&none, |x| x.1)
        };
        let st = match rules {
            Rules::V3 => step(anchor, t2.as_ref(), offers, tau, price),
            Rules::V31 => step31(anchor, t2.as_ref(), swaps, offers, tau, price),
        };
        if let Some(t) = st.target {
            price = Some(match price {
                None => t,
                Some(p) => {
                    let toward = st
                        .anchor
                        .is_some_and(|a| (p <= t && t <= a) || (a <= t && t <= p));
                    let r = room(
                        p,
                        if toward {
                            MOVE_PER_HOUR_PERMILLE
                        } else {
                            st.rate
                        },
                    );
                    t.clamp(p.saturating_sub(r), p + r)
                }
            });
        }
        last = tau;
        if tau == at {
            return (price, st);
        }
        tau = tau.saturating_add(3600).min(at);
    }
}

/// The published price of version 3 at `now`.
pub fn published3(swaps: &[Swap], book: &Book, now: u64) -> Option<u128> {
    rebuild(swaps, book, now, true).0
}

/// The market price of version 3 now, and what is behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment3 {
    pub price: Option<u128>,
    /// Where it heads now: what the swaps say, held inside the book.
    pub target: Option<u128>,
    /// The funded book now (`None`: not both sides have offers that count).
    pub book: Option<Bounds>,
    /// No swap that counts for [`QUIET_SECS`].
    pub quiet: bool,
    pub price_24h_ago: Option<u128>,
    /// Version 2 on the same swaps: the anchor, its confidence and status.
    pub swaps: Assessment,
    /// 3.1: what the newest counted swaps say ([`recent_price`]).
    pub recent: Option<u128>,
    /// The centre of the band the price is held in: version 2's price as the rebuild
    /// carries it (by 3.1, moved only on swaps that rest on enough).
    pub band_anchor: Option<u128>,
    /// The rules it was computed by ([`ALGORITHM_V3`] or [`ALGORITHM_V31`]).
    pub algorithm: &'static str,
}

pub fn assess3(swaps: &[Swap], book: &Book, now: u64) -> Assessment3 {
    assess_by(swaps, book, now, Rules::V3)
}

fn assess_by(swaps: &[Swap], book: &Book, now: u64, rules: Rules) -> Assessment3 {
    let (price, st) = rebuild_by(swaps, book, now, true, rules);
    Assessment3 {
        price,
        target: st.target,
        book: st.book,
        quiet: st.quiet,
        price_24h_ago: if now >= 86_400 {
            rebuild_by(swaps, book, now - 86_400, false, rules).0
        } else {
            None
        },
        swaps: assess(swaps, now),
        recent: st.recent,
        band_anchor: st.anchor,
        algorithm: match rules {
            Rules::V3 => ALGORITHM_V3,
            Rules::V31 => ALGORITHM_V31,
        },
    }
}

// The market price, version 3.1 (1.0.68): `docs/spec/market-price.md`, "gnr-price-3.1".
// Version 3 as above, with three changes, each for what the live board of 10 December
// 2026 showed:
//
// * The book is read at its touch: on each side, the price of the best
//   [`TOUCH_SATS`] of its coins (no single offer more than a quarter of that when there are
//   others), counting only offers within [`TOUCH_FACTOR`] of the other side's touch. A
//   tail of offers far from the other side is not the market. The middle is the geometric
//   mean of the two touches (of a crossed book, the midpoint of the crossed range).
// * The swaps lead, and version 2's price moves the band, only when version 2's target
//   rests on enough swaps ([`SWAPS_LEAD_CONFIDENCE`]); otherwise the book's middle leads.
// * Offers of [`BOOK31_MIN_SATS`] or more count, weighed by their coins, so the bids
//   people really place count, and a small offer moves little.
// * The newest counted swaps count too ([`recent_price`]). When they and the book's middle
//   both lie more than [`RECENT_GAP_PERMILLE`] beyond version 2's price on the same side,
//   the band on that side reaches as far as the further of them, up to
//   [`RECENT_MAX_FACTOR`] from version 2's price (the price still never leaves the book);
//   and when they agree with each other within that, the book moves the price
//   [`AGREE_MOVE_PER_HOUR_PERMILLE`] an hour.

pub const ALGORITHM_V31: &str = "gnr-price-3.1";
/// Offers of this many sat or more count (3.1).
pub const BOOK31_MIN_SATS: u64 = 20_000;
/// The coins (sat of weight) a side's touch is the price of.
pub const TOUCH_SATS: u128 = 300_000;
/// Offers further than this factor from the other side's touch are not the market.
pub const TOUCH_FACTOR: u128 = 3;
/// The newest counted swaps: at most this many, of the last this long.
pub const RECENT_SWAPS: usize = 3;
pub const RECENT_SECS: u64 = 7 * 24 * 3600;
/// ... each with at least this much bitcoin found on the Bitcoin chain: the minimum of an
/// offer. Swaps of 0.001 BTC are rare on a young market, and alone the newest swaps move
/// nothing (the book must agree).
pub const RECENT_MIN_SATS: u64 = BOOK31_MIN_SATS;
/// How far (per mille) from version 2's price the newest swaps and the book's middle must
/// both lie, on the same side, to widen the band; and how close to each other they must be
/// for the faster move.
pub const RECENT_GAP_PERMILLE: u128 = 200;
/// The band widens at most to this factor from version 2's price.
pub const RECENT_MAX_FACTOR: u128 = 4;
/// What the book moves the price an hour when the newest swaps and the book agree.
pub const AGREE_MOVE_PER_HOUR_PERMILLE: u128 = 60;
/// The swaps lead the price, and version 2's price moves the band, only from this
/// confidence of version 2's target on ([`confidence`]: `moderate`); and they take the price
/// out of the book only from this one (`reliable`).
pub const SWAPS_LEAD_CONFIDENCE: u8 = 40;
pub const SWAPS_OVER_BOOK_CONFIDENCE: u8 = 70;

/// The price of the best `d` of weight of a side `v` (price, weight, best first): the
/// weighted average over them, each offer counting at most a quarter of `d` when there
/// are others.
fn touch(v: &[(u128, u128)], d: u128) -> Option<u128> {
    if v.is_empty() {
        return None;
    }
    let d = d.max(1);
    let cap = if v.len() > 1 { (d / 4).max(1) } else { d };
    let (mut acc, mut sum) = (0u128, 0u128);
    for (p, w) in v {
        let take = (*w).min(cap).min(d - acc);
        acc += take;
        sum = sum.saturating_add(p.saturating_mul(take));
        if acc >= d {
            break;
        }
    }
    (acc > 0).then(|| sum / acc)
}

/// The geometric mean of two prices, in integers.
fn geometric_mean(a: u128, b: u128) -> u128 {
    match a.checked_mul(b) {
        Some(x) => x.isqrt(),
        None => a.isqrt() * b.isqrt(),
    }
}

/// The book at `tau` as 3.1 reads it ([`TOUCH_SATS`], [`TOUCH_FACTOR`]), each offer
/// weighed by its coins (its bitcoin), whatever the price is: `ask` and `bid` are the
/// touches, `mid` their geometric mean. `None` unless both sides have enough that counts
/// within the factor of each other.
pub fn bounds31(offers: &[BookOffer], tau: u64) -> Option<Bounds> {
    let c = counted31(offers, tau);
    let side = |s: Side, taken: bool| -> Vec<(u128, u128)> {
        c.iter()
            .filter(|o| o.side == s && o.taken == taken)
            .map(|o| (o.price(), u128::from(o.sats)))
            .collect()
    };
    // No offer weighs more than all the others on its side together.
    let fair = |mut v: Vec<(u128, u128)>| -> Vec<(u128, u128)> {
        let total: u128 = v.iter().map(|x| x.1).sum();
        if v.len() > 1 {
            for x in v.iter_mut() {
                x.1 = x.1.min(total - x.1);
            }
        }
        v
    };
    let weight = |v: &[(u128, u128)]| -> u128 { v.iter().map(|x| x.1).sum() };
    let first = |v: &[(u128, u128)]| touch(v, TOUCH_SATS.min(weight(v) / 2));
    // First the touch of each side's nearest open coins, at most [`TOUCH_SATS`]: a tail
    // beyond them never sets it, nor do offers nobody else can take.
    let (oa, ob) = (
        fair(side(Side::SellGnr, false)),
        fair(side(Side::BuyGnr, false)),
    );
    let (a1, b1) = (first(&oa)?, first(&ob)?);
    // A taken offer, whose take may be its maker's own, counts at no better a price than
    // its side's open touch: it adds weight there, never a price of its own.
    let with_taken = |open: Vec<(u128, u128)>, s: Side, edge: u128| {
        let mut v: Vec<(u128, u128)> = open
            .into_iter()
            .chain(side(s, true).into_iter().map(|(p, w)| {
                (
                    match s {
                        Side::SellGnr => p.max(edge),
                        Side::BuyGnr => p.min(edge),
                    },
                    w,
                )
            }))
            .collect();
        match s {
            Side::SellGnr => v.sort_by_key(|x| x.0),
            Side::BuyGnr => v.sort_by_key(|x| std::cmp::Reverse(x.0)),
        }
        fair(v)
    };
    let (asks, bids) = (
        with_taken(side(Side::SellGnr, false), Side::SellGnr, a1),
        with_taken(side(Side::BuyGnr, false), Side::BuyGnr, b1),
    );
    let (da, db) = (
        TOUCH_SATS.min(weight(&asks) / 2),
        TOUCH_SATS.min(weight(&bids) / 2),
    );
    // Offers further than [`TOUCH_FACTOR`] from the other side's open touch are not the
    // market.
    let near = |v: &[(u128, u128)], other: u128| -> Vec<(u128, u128)> {
        v.iter()
            .filter(|(p, _)| {
                *p <= other.saturating_mul(TOUCH_FACTOR) && p.saturating_mul(TOUCH_FACTOR) >= other
            })
            .copied()
            .collect()
    };
    let (asks, bids) = (near(&asks, b1), near(&bids, a1));
    let (ka, kb) = (weight(&asks), weight(&bids));
    // A book whose sides lie further apart than that keeps too little to read: a few
    // offers of one maker placed near the other side must not become a side by themselves.
    if ka.saturating_mul(2) < da || kb.saturating_mul(2) < db {
        return None;
    }
    // Then each side's touch is the price of the better half of what is kept: moving it
    // takes as much as half of the side's coins near the market.
    let (ask, bid) = (touch(&asks, ka / 2)?, touch(&bids, kb / 2)?);
    let (low, high) = (ask.min(bid), ask.max(bid));
    let mid = if ask < bid {
        (ask + bid) / 2
    } else {
        geometric_mean(bid, ask)
    };
    Some(Bounds {
        ask,
        bid,
        low,
        high,
        mid: mid.clamp(low, high),
        asks: asks.len(),
        bids: bids.len(),
    })
}

/// What the newest swaps say at `tau`: of the swaps of the last [`RECENT_SECS`] whose
/// bitcoin was found on the Bitcoin chain, [`RECENT_MIN_SATS`] or more of it, the newest
/// [`RECENT_SWAPS`], their weighted median by that bitcoin. `None` with fewer than that.
pub fn recent_price(swaps: &[Swap], tau: u64) -> Option<u128> {
    let mut v: Vec<&Swap> = swaps
        .iter()
        .filter(|s| {
            s.at <= tau
                && s.at.saturating_add(RECENT_SECS) > tau
                && s.moved() >= RECENT_MIN_SATS
                && s.gnr > 0
        })
        .collect();
    if v.len() < RECENT_SWAPS {
        return None;
    }
    v.sort_by_key(|s| (std::cmp::Reverse(s.at), s.price(), s.moved()));
    v.truncate(RECENT_SWAPS);
    let mut pw: Vec<(u128, u128)> = v
        .iter()
        .map(|s| (s.price(), u128::from(s.moved())))
        .collect();
    weighted_median(&mut pw)
}

/// [`step`] by the rules of 3.1.
fn step31(
    anchor: Option<u128>,
    target: Option<&Target>,
    swaps: &[Swap],
    offers: &[BookOffer],
    tau: u64,
    price: Option<u128>,
) -> Step {
    let quiet = target.is_none_or(|t| tau.saturating_sub(t.newest) > QUIET_SECS);
    let conf = target.map_or(0, |t| confidence(t, tau));
    let trusted = conf >= SWAPS_LEAD_CONFIDENCE;
    let book = bounds31(offers, tau);
    let recent = recent_price(swaps, tau);
    let mut rate = BOOK_MOVE_PER_HOUR_PERMILLE;
    // The swaps lead only when version 2's price rests on enough of them; otherwise, as in a
    // quiet market, the book's middle does: a few swaps of 0.001 BTC, cheap to make with
    // oneself, never steer the price.
    let lead = !quiet && trusted;
    let target = anchor.map(|a| {
        let base = if lead {
            a
        } else {
            book.as_ref().map(|b| b.mid).or(price).unwrap_or(a)
        };
        let mut band = (a / BOOK_MAX_FACTOR, a.saturating_mul(BOOK_MAX_FACTOR));
        let (mut down, mut up) = (false, false);
        if let (Some(r), Some(b)) = (recent, &book) {
            let m = b.mid;
            let below =
                |x: u128| x.saturating_mul(1000) < a.saturating_mul(1000 - RECENT_GAP_PERMILLE);
            let above =
                |x: u128| x.saturating_mul(1000) > a.saturating_mul(1000 + RECENT_GAP_PERMILLE);
            // Both the newest swaps and the book say the price has left version 2's: the
            // band follows them on that side, as far as the further of the two, never past
            // the wider factor.
            if below(r) && below(m) {
                band.0 = band.0.min(r.min(m).max(a / RECENT_MAX_FACTOR));
                down = true;
            }
            if above(r) && above(m) {
                band.1 = band
                    .1
                    .max(r.max(m).min(a.saturating_mul(RECENT_MAX_FACTOR)));
                up = true;
            }
            let (lo, hi) = (r.min(m), r.max(m));
            if hi.saturating_mul(1000) <= lo.saturating_mul(1000 + RECENT_GAP_PERMILLE) {
                rate = AGREE_MOVE_PER_HOUR_PERMILLE;
            }
        }
        let (mut lo, mut hi) = band;
        if let Some(b) = &book {
            (lo, hi) = (lo.max(b.low), hi.min(b.high));
        }
        match &book {
            _ if lo <= hi => base.clamp(lo, hi),
            // A book wholly beyond the widened band, where the newest swaps point too: as
            // far toward it as the band goes.
            Some(b) if down && b.high < band.0 => band.0,
            Some(b) if up && b.low > band.1 => band.1,
            // Otherwise book and band disagree. The swaps win only when they rest on a
            // great deal ([`SWAPS_OVER_BOOK_CONFIDENCE`]); else the price stays where it is:
            // neither some swaps take it out of the book, nor the book alone out of the band.
            _ if lead && conf >= SWAPS_OVER_BOOK_CONFIDENCE => a.clamp(band.0, band.1),
            // With no price yet, the book's middle: a band that misses the book never
            // sets the price outside it.
            _ => price.or(book.as_ref().map(|b| b.mid)).unwrap_or(a),
        }
    });
    Step {
        target,
        anchor,
        book,
        quiet,
        rate,
        recent,
    }
}

/// The published price of version 3.1 at `now`.
pub fn published31(swaps: &[Swap], book: &Book, now: u64) -> Option<u128> {
    rebuild_by(swaps, book, now, true, Rules::V31).0
}

/// The market price of version 3.1 now, and what is behind it.
pub fn assess31(swaps: &[Swap], book: &Book, now: u64) -> Assessment3 {
    assess_by(swaps, book, now, Rules::V31)
}

/// The offers that count at `tau` by the rules of 3.1 (what a 1.0.68 board records): of
/// [`BOOK31_MIN_SATS`] or more, standing for [`STAND_SECS`]; of each side the best half of
/// [`BOOK_MAX_OFFERS`] by price, then the offers with the most coins within
/// [`TOUCH_FACTOR`] of the last of those. Many small offers at a better price cannot push
/// a deep side out of the book. Asks first, each side best first.
pub fn counted31(offers: &[BookOffer], tau: u64) -> Vec<BookOffer> {
    let mut out = Vec::new();
    for side in [Side::SellGnr, Side::BuyGnr] {
        let mut v: Vec<BookOffer> = offers
            .iter()
            .filter(|o| {
                o.side == side
                    && o.since.saturating_add(STAND_SECS) <= tau
                    && (BOOK31_MIN_SATS..=crate::board::MAX_OFFER_SATS).contains(&o.sats)
                    && o.gnr > 0
            })
            .cloned()
            .collect();
        best_first(&mut v, side);
        let half = BOOK_MAX_OFFERS / 2;
        if v.len() > BOOK_MAX_OFFERS {
            let rest = v.split_off(half);
            let edge = v[half - 1].price();
            let mut near: Vec<BookOffer> = rest
                .into_iter()
                .filter(|o| match side {
                    Side::SellGnr => o.price() <= edge.saturating_mul(TOUCH_FACTOR),
                    Side::BuyGnr => o.price().saturating_mul(TOUCH_FACTOR) >= edge,
                })
                .collect();
            // Most coins first; among equal coins, best first (the sort is stable).
            near.sort_by_key(|o| std::cmp::Reverse(o.sats));
            near.truncate(BOOK_MAX_OFFERS - half);
            v.extend(near);
            best_first(&mut v, side);
        }
        out.extend(v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(at: u64, price_sat: u64, sats: u64) -> Swap {
        Swap {
            at,
            gnr: sats * 100_000_000 / price_sat,
            sats,
            paid: sats,
        }
    }

    #[test]
    fn nothing_one_or_two_swaps_give_no_price() {
        let now = 1_000_000;
        assert_eq!(assess(&[], now).status, Status::Unavailable);
        let one = [s(now - 60, 5_000, 200_000)];
        let a = assess(&one, now);
        assert_eq!((a.price, a.status), (None, Status::Insufficient));
        let unverified = [Swap { paid: 0, ..one[0] }; 3];
        assert_eq!(assess(&unverified, now).status, Status::Unavailable);
    }

    #[test]
    fn the_same_swaps_give_the_same_price_bit_for_bit() {
        let now = 2_000 * 3600;
        let v: Vec<Swap> = (0..40)
            .map(|i| s(now - i * 3_000, 4_000 + (i * 37 % 500), 150_000 + i * 1_000))
            .collect();
        let a = assess(&v, now);
        let mut shuffled = v.clone();
        shuffled.reverse();
        assert_eq!(assess(&shuffled, now), a, "order does not matter");
        assert!(a.price.is_some() && a.confidence > 0);
    }

    #[test]
    fn a_quiet_market_shows_its_last_price_as_stale() {
        let now = 3_000 * 3600;
        let v: Vec<Swap> = (0..6)
            .map(|i| s(now - 5 * 86_400 - i * 3_600, 5_000, 300_000))
            .collect();
        let a = assess(&v, now);
        assert_eq!(a.status, Status::Stale);
        assert_eq!(a.price.map(to_f64), Some(5_000.0));
        assert_eq!(a.target.unwrap().window_secs, WINDOWS[2]);
    }

    #[test]
    fn micro_swaps_odd_prices_and_one_whale_do_not_set_the_price() {
        let now = 4_000 * 3600;
        let mut v: Vec<Swap> = (0..24)
            .map(|i| s(now - i * 10_800, 5_000, 400_000))
            .collect();
        // A thousand tiny swaps at ten times the price: below the minimum, they weigh nothing.
        v.extend((0..1_000).map(|i| s(now - i * 60, 50_000, 50_000)));
        // Prices far off.
        v.extend((0..3).map(|i| s(now - i * 600, 100_000, 200_000)));
        // One swap with more bitcoin than all the others together, at twice the price.
        v.push(s(now - 30, 10_000, 50_000_000));
        let p = to_f64(assess(&v, now).price.unwrap());
        assert!((p - 5_000.0).abs() < 1.0, "{p}");
    }

    #[test]
    fn a_real_move_shows_within_hours_and_never_jumps() {
        let now = 5_000 * 3600;
        let mut v: Vec<Swap> = (0..36)
            .map(|i| s(now - 30 * 3_600 - i * 3_600, 5_000, 300_000))
            .collect();
        v.extend((0..30).map(|i| s(now - i * 3_600, 8_000, 300_000)));
        let p = to_f64(published(&v, now).unwrap());
        assert!(
            p > 7_900.0 && p <= 8_000.0,
            "the move shows within a day: {p}"
        );
        let earlier = to_f64(published(&v, now - 28 * 3_600).unwrap());
        let next = to_f64(published(&v, now - 27 * 3_600).unwrap());
        assert!(next <= earlier * 1.1 + 1.0, "{earlier} -> {next}");
    }

    #[test]
    fn integer_arithmetic_does_not_overflow_at_the_limits() {
        let now = u64::from(u32::MAX);
        let big = 100_000_000_000u64; // 1,000 BTC, the most an offer may hold
        let v: Vec<Swap> = (0..2_000)
            .map(|i| Swap {
                at: now - i * 100,
                gnr: 1 + i,
                sats: big,
                paid: big,
            })
            .collect();
        let a = assess(&v, now);
        assert!(a.price.is_some());
        let tiny: Vec<Swap> = (0..5)
            .map(|i| Swap {
                at: now - i,
                gnr: u64::MAX,
                sats: MIN_SATS,
                paid: MIN_SATS,
            })
            .collect();
        assert!(assess(&tiny, now).price.is_some());
    }

    #[test]
    fn confidence_grows_with_bitcoin_swaps_and_agreement() {
        let now = 6_000 * 3600;
        let few: Vec<Swap> = (0..3).map(|i| s(now - i * 600, 5_000, 150_000)).collect();
        let many: Vec<Swap> = (0..40)
            .map(|i| s(now - i * 1_800, 5_000, 2_000_000))
            .collect();
        let noisy: Vec<Swap> = (0..40)
            .map(|i| s(now - i * 1_800, 3_000 + (i % 5) * 1_000, 2_000_000))
            .collect();
        let (cf, cm, cn) = (
            assess(&few, now).confidence,
            assess(&many, now).confidence,
            assess(&noisy, now).confidence,
        );
        assert!(cf < cn && cn < cm, "{cf} {cn} {cm}");
        assert_eq!(assess(&many, now).status, Status::Reliable);
        assert_eq!(assess(&few, now).status, Status::LowLiquidity);
    }

    /// The board's real swaps (a `/v1/swap/market` answer saved to the file `GK_MARKET`):
    /// what v1 and v2 say (cargo test -p krypton-swap real_market -- --ignored --nocapture).
    #[test]
    #[ignore = "reads a saved market answer from GK_MARKET"]
    fn real_market() {
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(std::env::var("GK_MARKET").unwrap()).unwrap())
                .unwrap();
        let now = v["now"].as_u64().unwrap();
        let recent = v["recent"].as_array().unwrap();
        let swaps: Vec<Swap> = recent
            .iter()
            .map(|x| {
                let sats = x["sats"].as_u64().unwrap();
                Swap {
                    at: x["at"].as_u64().unwrap(),
                    gnr: x["gnr"].as_u64().unwrap(),
                    sats,
                    paid: if x["verified"] == true { sats } else { 0 },
                }
            })
            .collect();
        let trades: Vec<(crate::board::Trade, u64)> = swaps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (
                    crate::board::Trade {
                        network: "mainnet".into(),
                        hash: format!("{i:064x}"),
                        gnr: s.gnr,
                        sats: s.sats,
                        nonce: 0,
                    },
                    s.at,
                )
            })
            .collect();
        let seen = swaps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.paid > 0)
            .map(|(i, s)| (format!("{i:064x}"), s.paid))
            .collect();
        let m = crate::board::market(&trades, &seen, &[], &[], now);
        println!(
            "board now (1.0.52): price {:?} status {} confidence {} depth {}",
            v["market"]["price"],
            v["market"]["status"],
            v["market"]["confidence"],
            v["market"]["depth"]
        );
        println!(
            "1.0.53 on the same swaps: price {:?} reference {:?} status {} market_status {} confidence {} ({}) depth {} priced {} window {:?} ess {:?}",
            m.price,
            m.reference_price,
            m.status,
            m.market_status,
            m.confidence,
            m.confidence_score,
            m.depth,
            m.priced,
            m.window_secs,
            m.ess
        );
    }

    /// Simulations comparing candidate methods (run with --nocapture to see the table):
    /// a known true price, honest swaps around it, and attacks. See docs/spec/market-price.md.
    #[test]
    fn simulations() {
        sim::run(false);
    }
}

/// The simulator behind `docs/spec/market-price.md`: deterministic random markets with a
/// known true price, honest swaps around it, and attacks; each method's error and how much
/// bitcoin an attacker must move.
#[cfg(test)]
pub mod sim {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        /// About normal (sum of uniforms), mean 0, deviation 1.
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
        }
    }

    /// The candidate methods, each a price (sat per GNR) from the swaps at `now`.
    /// A pricing method: its name and the price it gives for swaps at a time.
    pub type Method = (&'static str, fn(&[Swap], u64) -> Option<f64>);

    pub fn methods() -> Vec<Method> {
        fn eligible(v: &[Swap], now: u64) -> Vec<Swap> {
            v.iter()
                .filter(|s| s.at <= now && s.at + WINDOWS[1] > now && s.moved() >= MIN_SATS)
                .copied()
                .collect()
        }
        fn vwap(v: &[Swap], now: u64) -> Option<f64> {
            let e = eligible(v, now);
            let (s, g) = e.iter().fold((0f64, 0f64), |a, x| {
                (a.0 + x.moved() as f64, a.1 + x.gnr as f64 / 1e8)
            });
            (g > 0.0).then(|| s / g)
        }
        fn twap(v: &[Swap], now: u64) -> Option<f64> {
            let e = eligible(v, now);
            (!e.is_empty())
                .then(|| e.iter().map(|x| to_f64(x.price())).sum::<f64>() / e.len() as f64)
        }
        fn median(v: &[Swap], now: u64) -> Option<f64> {
            let mut p: Vec<f64> = eligible(v, now).iter().map(|x| to_f64(x.price())).collect();
            p.sort_by(f64::total_cmp);
            (!p.is_empty()).then(|| p[p.len() / 2])
        }
        fn vw_median(v: &[Swap], now: u64) -> Option<f64> {
            let mut pw: Vec<(u128, u128)> = eligible(v, now)
                .iter()
                .map(|x| (x.price(), u128::from(x.moved())))
                .collect();
            weighted_median(&mut pw).map(to_f64)
        }
        fn v1(v: &[Swap], now: u64) -> Option<f64> {
            let trades: Vec<(crate::board::Trade, u64)> = v
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        crate::board::Trade {
                            network: "mainnet".into(),
                            hash: format!("{i:064x}"),
                            gnr: s.gnr,
                            sats: s.sats,
                            nonce: 0,
                        },
                        s.at,
                    )
                })
                .collect();
            let seen = v
                .iter()
                .enumerate()
                .filter(|(_, s)| s.paid > 0)
                .map(|(i, s)| (format!("{i:064x}"), s.paid))
                .collect();
            crate::board::reference(&trades, &seen, now).map(|r| r.price)
        }
        fn v2(v: &[Swap], now: u64) -> Option<f64> {
            published(v, now).map(to_f64)
        }
        vec![
            ("VWAP 72h", vwap),
            ("TWAP 72h", twap),
            ("median 72h", median),
            ("vw median 72h", vw_median),
            ("v1 (1.0.48)", v1),
            ("v2 (1.0.53)", v2),
        ]
    }

    /// Honest swaps over `hours` ending at `now`, `per_hour` on average, around a true
    /// price that `truth(hour)` gives, with `noise` relative spread.
    fn honest(
        r: &mut Rng,
        now: u64,
        hours: u64,
        per_hour: f64,
        truth: &dyn Fn(u64) -> f64,
        noise: f64,
    ) -> Vec<Swap> {
        let mut v = Vec::new();
        for h in 0..hours {
            let n = (per_hour + r.normal() * per_hour.sqrt() * 0.5)
                .round()
                .max(0.0) as u64;
            for _ in 0..n {
                let at = now - (hours - h) * 3600 + (r.unit() * 3600.0) as u64;
                let p = truth(h) * (1.0 + noise * r.normal());
                let sats = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
                v.push(Swap {
                    at,
                    gnr: (sats as f64 * 1e8 / p) as u64,
                    sats,
                    paid: sats,
                });
            }
        }
        v
    }

    /// Swaps of an attacker trading with himself at `factor` × the true price.
    fn attack(r: &mut Rng, now: u64, n: u64, sats: u64, price: f64) -> Vec<Swap> {
        (0..n)
            .map(|_| {
                let at = now - (r.unit() * 6.0 * 3600.0) as u64;
                Swap {
                    at,
                    gnr: (sats as f64 * 1e8 / price) as u64,
                    sats,
                    paid: sats,
                }
            })
            .collect()
    }

    pub fn run(print: bool) {
        let now = 10_000 * 3600;
        let ms = methods();
        let mut out = String::new();
        let mut row = |name: &str, cells: Vec<String>| {
            out += &format!("| {name} | {} |\n", cells.join(" | "));
        };
        // 1. Honest market, 1 swap an hour, 3 % noise: error against the truth.
        let flat = |_h: u64| 5_000.0;
        let mut err = vec![0f64; ms.len()];
        for seed in 1..=20u64 {
            let mut r = Rng(seed * 7919);
            let v = honest(&mut r, now, 96, 1.0, &flat, 0.03);
            for (k, (_, f)) in ms.iter().enumerate() {
                err[k] += f(&v, now).map_or(1.0, |p| (p / 5_000.0 - 1.0).abs()) / 20.0;
            }
        }
        row(
            "Honest market: mean error",
            err.iter().map(|e| format!("{:.2} %", e * 100.0)).collect(),
        );
        // 2. A real move from 5,000 to 8,000 thirty hours ago: where each method is now.
        let step = |h: u64| if h >= 66 { 8_000.0 } else { 5_000.0 };
        let mut r = Rng(42);
        let v = honest(&mut r, now, 96, 1.0, &step, 0.02);
        let moved_v2 = published(&v, now).map_or(0.0, to_f64);
        row(
            "Real move 5,000 → 8,000, 30 h later",
            ms.iter()
                .map(|(_, f)| f(&v, now).map_or("—".into(), |p| format!("{p:.0}")))
                .collect(),
        );
        let mut attacked_v2 = Vec::new();
        // 3. Attacks on a market of 0.36 BTC over 72 h: the price after the attack.
        for (label, n, sats, factor) in [
            (
                "Wash trading: 300 × 0.001 BTC at 2×",
                300u64,
                100_000u64,
                2.0,
            ),
            (
                "Micro-trades: 3,000 × 0.0009 BTC at 10×",
                3_000,
                90_000,
                10.0,
            ),
            ("One whale: 1 × 0.5 BTC at 2×", 1, 50_000_000, 2.0),
            ("Ten swaps: 10 × 0.05 BTC at 1.5×", 10, 5_000_000, 1.5),
            ("Outliers: 5 × 0.002 BTC at 100×", 5, 200_000, 100.0),
        ] {
            let mut r = Rng(99);
            let mut v = honest(&mut r, now, 72, 1.0, &flat, 0.02);
            v.extend(attack(&mut r, now, n, sats, 5_000.0 * factor));
            attacked_v2.push(published(&v, now).map_or(1.0, |p| to_f64(p) / 5_000.0 - 1.0));
            row(
                label,
                ms.iter()
                    .map(|(_, f)| {
                        f(&v, now).map_or("—".into(), |p| {
                            format!("{:+.1} %", (p / 5_000.0 - 1.0) * 100.0)
                        })
                    })
                    .collect(),
            );
        }
        // 4. Calibration of the confidence: error by confidence band over random markets.
        let mut bands = [(0f64, 0u32); 5];
        for seed in 1..=400u64 {
            let mut r = Rng(seed * 104_729);
            let per_hour = [0.05, 0.1, 0.3, 1.0, 3.0][(seed % 5) as usize];
            let noise = [0.01, 0.05, 0.15, 0.3][(seed % 4) as usize];
            let mut v = honest(&mut r, now, 72, per_hour, &flat, noise);
            v.retain(|s| s.at < now - (seed % 3) * 30 * 3600);
            let a = assess(&v, now);
            if let (Some(t), true) = (a.target.as_ref(), a.confidence > 0) {
                let e = (to_f64(t.price) / 5_000.0 - 1.0).abs();
                let b = (a.confidence as usize / 20).min(4);
                bands[b].0 += e;
                bands[b].1 += 1;
            }
        }
        let cal: Vec<String> = bands
            .iter()
            .map(|(e, n)| {
                if *n > 0 {
                    format!("{:.1} % ({n})", e / *n as f64 * 100.0)
                } else {
                    "—".into()
                }
            })
            .collect();
        if print {
            println!(
                "| Scenario | {} |",
                ms.iter().map(|m| m.0).collect::<Vec<_>>().join(" | ")
            );
            println!("|---|{}", "---|".repeat(ms.len()));
            print!("{out}");
            println!(
                "\nConfidence calibration, mean error of the target by confidence band 0–19, 20–39, 40–59, 60–79, 80–100 (markets):\n{}",
                cal.join(" · ")
            );
        }
        // What the method must achieve: v2 is at least as accurate as v1 on an honest
        // market, never moved by the attacks beyond one hour's step, and its confidence
        // means something (more confidence, less error).
        assert!(
            err[5] <= err[4] + 0.005,
            "honest error v2 {} v1 {}",
            err[5],
            err[4]
        );
        assert!(
            attacked_v2.iter().all(|x| x.abs() < 0.10),
            "attacks moved v2: {attacked_v2:?}"
        );
        assert!(
            moved_v2 > 7_900.0,
            "a real move shows within a day: {moved_v2}"
        );
        let means: Vec<f64> = bands
            .iter()
            .filter(|(_, n)| *n >= 5)
            .map(|(e, n)| e / *n as f64)
            .collect();
        assert!(
            means.windows(2).all(|w| w[1] <= w[0] * 1.15 + 0.002),
            "calibration {cal:?}"
        );
    }

    #[test]
    #[ignore = "prints the simulation table: cargo test -p krypton-swap sim_table -- --ignored --nocapture"]
    fn sim_table() {
        run(true);
    }
}

/// The simulator of version 3 (`docs/spec/market-price.md`): markets with a known true
/// price, honest swaps and an honest funded book, and attacks on the book.
#[cfg(test)]
pub mod sim3 {
    use super::*;
    use std::collections::BTreeMap;

    const TRUTH: f64 = 5_000.0;
    const H: u64 = 3600;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
        }
    }

    pub fn offer(side: Side, price: f64, sats: u64, since: u64) -> BookOffer {
        BookOffer {
            side,
            gnr: (sats as f64 * 1e8 / price) as u64,
            sats,
            since,
            taken: false,
        }
    }

    /// Honest swaps of 0.002 to 0.01 BTC about once an hour in `[from, to)`, with 2 %
    /// noise around `truth(t)`.
    fn swaps(r: &mut Rng, from: u64, to: u64, truth: &dyn Fn(u64) -> f64) -> Vec<Swap> {
        let mut v = Vec::new();
        let mut t = from;
        loop {
            t += 1_800 + (r.unit() * 3_600.0) as u64;
            if t >= to {
                return v;
            }
            let p = truth(t) * (1.0 + 0.02 * r.normal());
            let sats = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
            v.push(Swap {
                at: t,
                gnr: (sats as f64 * 1e8 / p) as u64,
                sats,
                paid: sats,
            });
        }
    }

    /// Ten asks 1 to 6 % above `truth` and ten bids 1 to 6 % below, 0.002 to 0.01 BTC each,
    /// standing since `since`.
    fn honest_book(r: &mut Rng, truth: f64, since: u64) -> Vec<BookOffer> {
        let mut v = Vec::new();
        for _ in 0..10 {
            let s = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
            v.push(offer(
                Side::SellGnr,
                truth * (1.01 + 0.05 * r.unit()),
                s,
                since,
            ));
            let s = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
            v.push(offer(
                Side::BuyGnr,
                truth * (0.99 - 0.05 * r.unit()),
                s,
                since,
            ));
        }
        v
    }

    /// The book the board would have recorded: `at(τ)` is what stood on it at `τ`.
    pub fn book(now: u64, hours: u64, at: &dyn Fn(u64) -> Vec<BookOffer>) -> Book {
        Book {
            samples: ((now / H).saturating_sub(hours)..=now / H)
                .map(|h| (h, at(h * H)))
                .collect::<BTreeMap<_, _>>(),
            live: at(now),
        }
    }

    fn pct(p: Option<f64>, truth: f64) -> String {
        p.map_or("—".into(), |p| {
            format!("{:+.1} %", (p / truth - 1.0) * 100.0)
        })
    }

    /// One attacker offer that is listed anew every `every` seconds and stands `life`.
    fn flicker(side: Side, price: f64, sats: u64, every: u64, life: u64, t: u64) -> Vec<BookOffer> {
        let since = t - t % every;
        if t - since < life {
            vec![offer(side, price, sats, since)]
        } else {
            Vec::new()
        }
    }

    /// Bids near half the price and asks near one and a half times it, 0.002 to 0.01 BTC
    /// each, standing since `since`: a wide book whose middle is the price.
    fn wide_book(r: &mut Rng, truth: f64, since: u64) -> Vec<BookOffer> {
        let mut v = Vec::new();
        for _ in 0..10 {
            let s = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
            v.push(offer(
                Side::SellGnr,
                truth * (1.5 + 0.02 * r.unit()),
                s,
                since,
            ));
            let s = (200_000.0 * (1.0 + 4.0 * r.unit())) as u64;
            v.push(offer(
                Side::BuyGnr,
                truth * (0.5 - 0.02 * r.unit()),
                s,
                since,
            ));
        }
        v
    }

    /// gnr-price-3 as it was before the review of 1.0.67 (the middle between the innermost
    /// quotes, the newest swap as anchor, the anchor's factor over the book, an hour the
    /// board did not record read as an empty book), kept to show what the review's attacks
    /// did to it.
    mod before {
        use super::super::*;

        fn mid_of(offers: &[BookOffer], tau: u64, reference: Option<u128>) -> Option<Bounds> {
            let mut b = bounds(offers, tau, reference)?;
            let c = counted(offers, tau);
            let w = |s: Side| -> Vec<(u128, u128)> {
                c.iter()
                    .filter(|o| o.side == s)
                    .map(|o| (o.price(), o.weight(reference)))
                    .collect()
            };
            let (asks, bids) = (w(Side::SellGnr), w(Side::BuyGnr));
            let wa: u128 = asks.iter().map(|x| x.1).sum();
            let wb: u128 = bids.iter().map(|x| x.1).sum();
            let mut all: Vec<(u128, u128)> = asks
                .iter()
                .map(|(p, w)| (*p, w * wb))
                .chain(bids.iter().map(|(p, w)| (*p, w * wa)))
                .collect();
            b.mid = weighted_median(&mut all)?.clamp(b.low, b.high);
            Some(b)
        }

        pub fn published3(swaps: &[Swap], book: &Book, at: u64) -> Option<u128> {
            let start = (at / 3600).saturating_sub(REBUILD_HOURS) * 3600;
            let none = Vec::new();
            let (mut price, mut last, mut tau) = (None::<u128>, start, start);
            loop {
                let offers = if tau == at {
                    &book.live
                } else {
                    book.samples.get(&(tau / 3600)).unwrap_or(&none)
                };
                let s = target_at(swaps, tau).map(|t| t.price);
                let newest = swaps
                    .iter()
                    .filter(|x| x.at <= tau && x.moved() >= MIN_SATS && x.gnr > 0)
                    .map(|x| (x.at, x.price()))
                    .max();
                let quiet = newest.is_none_or(|(n, _)| tau - n > QUIET_SECS);
                let b = mid_of(offers, tau, price.or(s));
                let base = if quiet {
                    b.as_ref()
                        .filter(|_| newest.is_some())
                        .map(|b| b.mid)
                        .or(price)
                        .or(s)
                } else {
                    s.or(price)
                };
                let anchor = s.or(newest.map(|(_, p)| p));
                let target = base.map(|mut t| {
                    if let Some(b) = &b {
                        t = t.clamp(b.low, b.high);
                    }
                    if let Some(a) = anchor {
                        t = t.clamp(a / BOOK_MAX_FACTOR, a.saturating_mul(BOOK_MAX_FACTOR));
                    }
                    t
                });
                if let Some(t) = target {
                    price = Some(match price {
                        None => t,
                        Some(p) => {
                            let toward =
                                s.is_some_and(|s| (p <= t && t <= s) || (s <= t && t <= p));
                            let rate = if toward {
                                MOVE_PER_HOUR_PERMILLE
                            } else {
                                BOOK_MOVE_PER_HOUR_PERMILLE
                            };
                            let room = p * rate * u128::from(tau - last) / (1000 * 3600);
                            t.clamp(p.saturating_sub(room), p + room)
                        }
                    });
                }
                last = tau;
                if tau == at {
                    return price;
                }
                tau = tau.saturating_add(3600).min(at);
            }
        }
    }

    /// gnr-price-3 after the second review and before the third: where the book lay wholly
    /// beyond twice the anchor, the price stayed where it was, even more than twice from it.
    mod second {
        use super::super::*;

        pub fn published3(swaps: &[Swap], book: &Book, at: u64) -> Option<u128> {
            let start = (at / 3600).saturating_sub(REBUILD_HOURS) * 3600;
            let none = Vec::new();
            let (mut price, mut anchor, mut last, mut tau) =
                (None::<u128>, None::<u128>, start, start);
            loop {
                let step_secs = u128::from(tau - last);
                let room = |p: u128, rate: u128| p * rate * step_secs / (1000 * 3600);
                let t2 = target_at(swaps, tau);
                if let Some(t) = &t2 {
                    anchor = Some(match anchor {
                        None => t.price,
                        Some(q) => {
                            let r = room(q, MOVE_PER_HOUR_PERMILLE);
                            t.price.clamp(q.saturating_sub(r), q + r)
                        }
                    });
                }
                let offers = if tau == at {
                    &book.live
                } else {
                    book.samples
                        .range(..=tau / 3600)
                        .next_back()
                        .map_or(&none, |x| x.1)
                };
                let quiet = t2
                    .as_ref()
                    .is_none_or(|t| tau.saturating_sub(t.newest) > QUIET_SECS);
                let b = bounds(offers, tau, price.or(anchor));
                let target = anchor.map(|a| {
                    let base = if quiet {
                        b.as_ref().map(|b| b.mid).or(price).unwrap_or(a)
                    } else {
                        a
                    };
                    let (mut lo, mut hi) = (a / BOOK_MAX_FACTOR, a.saturating_mul(BOOK_MAX_FACTOR));
                    if let Some(b) = &b {
                        (lo, hi) = (lo.max(b.low), hi.min(b.high));
                    }
                    if lo > hi {
                        price.unwrap_or(a)
                    } else {
                        base.clamp(lo, hi)
                    }
                });
                if let Some(t) = target {
                    price = Some(match price {
                        None => t,
                        Some(p) => {
                            let toward =
                                anchor.is_some_and(|a| (p <= t && t <= a) || (a <= t && t <= p));
                            let r = room(
                                p,
                                if toward {
                                    MOVE_PER_HOUR_PERMILLE
                                } else {
                                    BOOK_MOVE_PER_HOUR_PERMILLE
                                },
                            );
                            t.clamp(p.saturating_sub(r), p + r)
                        }
                    });
                }
                last = tau;
                if tau == at {
                    return price;
                }
                tau = tau.saturating_add(3600).min(at);
            }
        }
    }

    pub fn run(print: bool) {
        let now = 20_000 * H;
        let flat = |_: u64| TRUTH;
        let mut out = String::new();
        let mut row = |name: &str, cells: [String; 5]| {
            out += &format!("| {name} | {} |\n", cells.join(" | "));
        };
        // Version 2, version 3 before the first review, after the second, 3 as released
        // (1.0.67), and 3.1 (1.0.68).
        let all3 = |sw: &[Swap], b_before: &Book, b_now: &Book| -> [Option<f64>; 5] {
            [
                published(sw, now).map(to_f64),
                before::published3(sw, b_before, now).map(to_f64),
                second::published3(sw, b_now, now).map(to_f64),
                published3(sw, b_now, now).map(to_f64),
                published31(sw, b_now, now).map(to_f64),
            ]
        };
        let pcts = |v: [Option<f64>; 5]| v.map(|p| pct(p, TRUTH));
        let prices = |v: [Option<f64>; 5]| v.map(|p| p.map_or("—".into(), |p| format!("{p:.0}")));
        let err = |p: Option<f64>| p.map_or(1.0, |p| (p / TRUTH - 1.0).abs());
        let mut results: Vec<(String, [Option<f64>; 5])> = Vec::new();
        // 1. An honest market with an honest book: the mean error over 20 markets.
        let mut e = [0.0f64; 5];
        for seed in 1..=20u64 {
            let mut r = Rng(seed * 7_919);
            let sw = swaps(&mut r, now - 96 * H, now, &flat);
            let hb = honest_book(&mut r, TRUTH, now - 300 * H);
            let b = book(now, 200, &|_| hb.clone());
            for (k, p) in all3(&sw, &b, &b).into_iter().enumerate() {
                e[k] += err(p) / 20.0;
            }
        }
        row(
            "Honest market and book: mean error",
            e.map(|x| format!("{:.2} %", x * 100.0)),
        );
        // The attacks: on an active market (swaps up to now), and on a quiet one (the last
        // swap three days ago), each with the honest book.
        let mut r = Rng(99);
        let active = swaps(&mut r, now - 96 * H, now, &flat);
        let quiet = swaps(&mut r, now - 168 * H, now - 72 * H, &flat);
        let hb = honest_book(&mut r, TRUTH, now - 300 * H);
        type Attack = Box<dyn Fn(u64) -> Vec<BookOffer>>;
        let attacks: Vec<(&str, Attack)> = vec![
            (
                "Fake funded bid at 100× (0.5 BTC) for 2 days",
                Box::new(move |_| {
                    vec![offer(Side::BuyGnr, 100.0 * TRUTH, 50_000_000, now - 48 * H)]
                }),
            ),
            (
                "Fake funded bid at 100× (5 BTC) for 2 days",
                Box::new(move |_| {
                    vec![offer(
                        Side::BuyGnr,
                        100.0 * TRUTH,
                        500_000_000,
                        now - 48 * H,
                    )]
                }),
            ),
            (
                "Self-crossed book: bid 1.5× and ask 1.4×, 0.05 BTC each",
                Box::new(move |_| {
                    vec![
                        offer(Side::BuyGnr, 1.5 * TRUTH, 5_000_000, now - 48 * H),
                        offer(Side::SellGnr, 1.4 * TRUTH, 5_000_000, now - 48 * H),
                    ]
                }),
            ),
            (
                "Asks at 0.5× (0.1 BTC), listed anew every 50 min",
                Box::new(|t| flicker(Side::SellGnr, 0.5 * TRUTH, 10_000_000, 3_000, 3_000, t)),
            ),
            (
                "Asks at 0.5× (0.1 BTC), each standing 70 min",
                Box::new(|t| flicker(Side::SellGnr, 0.5 * TRUTH, 10_000_000, 4_200, 4_200, t)),
            ),
        ];
        for (name, attack) in &attacks {
            for (when, sw) in [("active", &active), ("quiet", &quiet)] {
                let b = book(now, 200, &|t| {
                    let mut v = hb.clone();
                    v.extend(attack(t));
                    v
                });
                let v = all3(sw, &b, &b);
                let name = format!("{name}, {when} market");
                row(&name, pcts(v));
                results.push((name, v));
            }
        }
        // A book with nobody else in it: a fake pair at 10× on a market quiet for weeks.
        let old = swaps(&mut r, now - 30 * 24 * H, now - 21 * 24 * H, &flat);
        let pair = |sats: u64| {
            move |_: u64| {
                vec![
                    offer(Side::BuyGnr, 10.0 * TRUTH, sats, now - 72 * H),
                    offer(Side::SellGnr, 10.5 * TRUTH, sats, now - 72 * H),
                ]
            }
        };
        let b = book(now, 200, &pair(10_000_000));
        let alone = all3(&old, &b, &b);
        row(
            "Only a fake pair at 10× (0.1 BTC each) on the book, no swap for 3 weeks",
            pcts(alone),
        );
        let mut r2 = Rng(7);
        let with = honest_book(&mut r2, TRUTH, now - 300 * H);
        let next_to = |sats: u64| {
            let b = book(now, 200, &|t| {
                let mut v = with.clone();
                v.extend(pair(sats)(t));
                v
            });
            all3(&old, &b, &b)
        };
        let defused = next_to(10_000_000);
        row(
            "The same next to the honest book (0.06 BTC a side)",
            pcts(defused),
        );
        let rich = next_to(100_000_000);
        row(
            "The same with 1 BTC each next to the honest book",
            pcts(rich),
        );
        // No swaps for three weeks; the book moved to half the price three days ago.
        let moved = honest_book(&mut r, 0.5 * TRUTH, now - 72 * H);
        let b = book(now, 200, &|_| moved.clone());
        let weeks = all3(&old, &b, &b);
        row(
            "No swap for 3 weeks, the book moved to 0.5× 3 days ago (price per GNR)",
            prices(weeks),
        );
        // A real move: swaps and book from 5,000 to 8,000 thirty hours ago.
        let step = |t: u64| if t + 30 * H >= now { 8_000.0 } else { 5_000.0 };
        let sw = swaps(&mut r, now - 96 * H, now, &step);
        let early = honest_book(&mut r, 5_000.0, now - 300 * H);
        let after = honest_book(&mut r, 8_000.0, now - 30 * H);
        let b = book(now, 200, &|t| {
            if t + 30 * H >= now {
                after.clone()
            } else {
                early.clone()
            }
        });
        let real = all3(&sw, &b, &b);
        row(
            "Real move 5,000 → 8,000 30 h ago, swaps and book (price per GNR)",
            prices(real),
        );
        // The review of 1.0.67. 1: a wide book, quiet market, and one bid of 0.001 BTC just
        // below the asks.
        let wide = wide_book(&mut r, TRUTH, now - 300 * H);
        let b = book(now, 200, &|_| wide.clone());
        let calm = all3(&quiet, &b, &b);
        row("Wide book (bids 0.5×, asks 1.5×), quiet market", pcts(calm));
        let b = book(now, 200, &|_| {
            let mut v = wide.clone();
            v.push(offer(Side::BuyGnr, 1.45 * TRUTH, MIN_SATS, now - 100 * H));
            v
        });
        let inner = all3(&quiet, &b, &b);
        row("The same and one bid of 0.001 BTC at 1.45×", pcts(inner));
        // 2: two swaps of 0.001 BTC reporting almost no GNR, in a market without three swaps
        // in 30 days.
        let mut lone = swaps(&mut r, now - 34 * 24 * H, now - 33 * 24 * H, &flat);
        lone.truncate(3);
        for k in 0..2 {
            lone.push(Swap {
                at: now - 5 * 24 * H + k * H,
                gnr: 10,
                sats: MIN_SATS,
                paid: MIN_SATS,
            });
        }
        let b = book(now, 200, &|_| hb.clone());
        let selfswap = all3(&lone, &b, &b);
        row(
            "Two self-swaps of 0.001 BTC at a made-up price, no 3 swaps in 30 days",
            pcts(selfswap),
        );
        // 3: fake takes keep the honest bids off the book (before, a taken offer left it at
        // once; now it counts until its swap is paid), and one bid of 0.001 BTC at 1.9×.
        let fake = offer(Side::BuyGnr, 1.9 * TRUTH, MIN_SATS, now - 100 * H);
        let asks_only: Vec<BookOffer> = hb
            .iter()
            .filter(|o| o.side == Side::SellGnr)
            .cloned()
            .chain(std::iter::once(fake.clone()))
            .collect();
        let kept: Vec<BookOffer> = hb.iter().cloned().chain(std::iter::once(fake)).collect();
        let taken = all3(
            &quiet,
            &book(now, 200, &|_| asks_only.clone()),
            &book(now, 200, &|_| kept.clone()),
        );
        row(
            "Fake takes on every honest bid, and one bid of 0.001 BTC at 1.9×, quiet",
            pcts(taken),
        );
        // 6: the board is down for the 4 hours before now; the book stands 20 % below the
        // swaps (price per GNR).
        let low = honest_book(&mut r, 0.8 * TRUTH, now - 300 * H);
        let mut b = book(now, 200, &|_| low.clone());
        let held = published3(&active, &b, now).map(to_f64);
        for h in now / H - 4..now / H {
            b.samples.remove(&h);
        }
        let down = all3(&active, &b, &b);
        row(
            "Board down 4 h before now, book 20 % below the swaps (price per GNR)",
            prices(down),
        );
        // Third review, 2: in a quiet market a book around twice the price takes it to the
        // top of the band; then a day of real swaps at 0.6× (price per GNR; twice the anchor
        // is the most it may be).
        let up = honest_book(&mut r, 2.0 * TRUTH, now - 300 * H);
        let b = book(now, 200, &|_| up.clone());
        let mut fell = swaps(&mut r, now - 20 * 24 * H, now - 19 * 24 * H, &flat);
        fell.extend(swaps(&mut r, now - 24 * H, now, &|_| 0.6 * TRUTH));
        let band = published(&fell, now).map_or(0.0, |a| 2.0 * to_f64(a));
        let stuck = all3(&fell, &b, &b);
        row(
            "Book at 2× in a quiet market, then a day of swaps at 0.6× (price per GNR)",
            prices(stuck),
        );
        // A real crash: swaps and book fall to 0.3× a day ago.
        let crash_book = honest_book(&mut r, 0.3 * TRUTH, now - 25 * H);
        let b = book(now, 200, &|t| {
            if t + 24 * H >= now {
                crash_book.clone()
            } else {
                hb.clone()
            }
        });
        let mut crashed = swaps(&mut r, now - 96 * H, now - 24 * H, &flat);
        crashed.extend(swaps(&mut r, now - 24 * H, now, &|_| 0.3 * TRUTH));
        let crash = all3(&crashed, &b, &b);
        row(
            "Real crash: swaps and book at 0.3× for a day (price per GNR)",
            prices(crash),
        );
        // 1.0.68 (gnr-price-3.1): the live board's troubles, and attacks on the touch.
        let with = |extra: Vec<BookOffer>| {
            let mut v = hb.clone();
            v.extend(extra);
            book(now, 200, &move |_| v.clone())
        };
        let tail: Vec<BookOffer> = (0..10)
            .map(|k| {
                offer(
                    Side::SellGnr,
                    (10 + 10 * k) as f64 * TRUTH,
                    100_000_000,
                    now - 100 * H,
                )
            })
            .collect();
        let b = with(tail);
        let fake_tail = all3(&quiet, &b, &b);
        row(
            "Fake tail: 10 asks at 10× to 100×, 1 BTC each, quiet market",
            pcts(fake_tail),
        );
        // A live-like book: bids around 0.6×, asks from 1.0× to 1.6×, a quiet market.
        let mut wide = Vec::new();
        for k in 0..8 {
            let s = (40_000.0 * (1.0 + 2.0 * r.unit())) as u64;
            wide.push(offer(
                Side::BuyGnr,
                TRUTH * (0.62 - 0.02 * k as f64),
                s,
                now - 100 * H,
            ));
            let s = (40_000.0 * (1.0 + 2.0 * r.unit())) as u64;
            wide.push(offer(
                Side::SellGnr,
                TRUTH * (1.0 + 0.08 * k as f64),
                s,
                now - 100 * H,
            ));
        }
        let b = book(now, 200, &|_| wide.clone());
        let wide_calm = all3(&quiet, &b, &b);
        row(
            "Thin, wide book (bids 0.5–0.6×, asks 1.0–1.6×, offers of 0.0004–0.0012 BTC), quiet",
            pcts(wide_calm),
        );
        let fake_touch = |n: u64, sats: u64| {
            let mut v = wide.clone();
            v.extend((0..n).map(|_| offer(Side::BuyGnr, 0.98 * TRUTH, sats, now - 100 * H)));
            let b = book(now, 200, &move |_| v.clone());
            all3(&quiet, &b, &b)
        };
        let touch_small = fake_touch(4, 20_000);
        row(
            "The same and a fake touch: 4 funded bids of 0.0002 BTC at 0.98×",
            pcts(touch_small),
        );
        let touch_big = fake_touch(10, 50_000);
        row(
            "The same and a fake touch: 10 funded bids of 0.0005 BTC at 0.98×",
            pcts(touch_big),
        );
        let tiny = fake_touch(1_000, BOOK31_MIN_SATS - 1);
        row(
            "The same and 1,000 bids of 0.00019999 BTC at 0.98× (below the minimum)",
            pcts(tiny),
        );
        // Self-swaps to move the newest swaps' price: three swaps of 0.001 BTC at 0.3× this
        // week, against an honest book; then also a fake touch of asks at 0.35×.
        let mut selfish = quiet.clone();
        for k in 0..3 {
            selfish.push(Swap {
                at: now - 30 * H + k * H,
                gnr: (MIN_SATS as f64 * 1e8 / (0.3 * TRUTH)) as u64,
                sats: MIN_SATS,
                paid: MIN_SATS,
            });
        }
        let b = book(now, 200, &|_| hb.clone());
        let recent_only = all3(&selfish, &b, &b);
        row(
            "Three self-swaps of 0.001 BTC at 0.3× this week, honest book, quiet",
            pcts(recent_only),
        );
        let b = with(
            (0..4)
                .map(|_| offer(Side::SellGnr, 0.35 * TRUTH, 150_000, now - 100 * H))
                .collect(),
        );
        let recent_touch = all3(&selfish, &b, &b);
        row(
            "The same and a fake touch: 4 funded asks of 0.0015 BTC at 0.35×",
            pcts(recent_touch),
        );
        // A stale anchor: counted swaps at 2× three weeks ago, the newest at 1.5× four days
        // ago, and a book around 1× (the live board's case; price per GNR).
        let mut stale = swaps(&mut r, now - 25 * 24 * H, now - 18 * 24 * H, &|_| {
            2.0 * TRUTH
        });
        stale.retain(|s| s.moved() >= MIN_SATS);
        stale.extend((0..3).map(|k| Swap {
            at: now - 96 * H + k * H,
            gnr: (50_000.0 * 1e8 / (1.5 * TRUTH)) as u64,
            sats: 50_000,
            paid: 50_000,
        }));
        let b = book(now, 200, &|_| wide.clone());
        let stale_v = all3(&stale, &b, &b);
        row(
            "Stale anchor: swaps at 2× 3 weeks ago, the newest three (0.0005 BTC each) at 1.5× 4 days ago, the thin wide book (price per GNR)",
            prices(stale_v),
        );
        if print {
            println!(
                "| Scenario | v2 (1.0.53) | v3 before the 1st review | v3 after the 2nd | v3 (1.0.67) | v3.1 (1.0.68) |\n|---|---|---|---|---|---|"
            );
            print!("{out}");
            println!("\n{}", owner_case(true));
        }
        // What version 3 must achieve: as accurate as v2 on an honest market; no attack
        // with an honest book next to it moves it by more than 5 %; a book that really moved
        // is followed even without swaps; a real move shows within a day.
        assert!(e[3] <= e[0] + 0.005, "honest error {e:?}");
        for (name, v) in &results {
            assert!(err(v[3]) < 0.05, "{name}: {v:?}");
        }
        assert!(err(defused[3]) < 0.05, "{defused:?}");
        for p in [alone, rich] {
            assert!(p[3].is_some_and(|p| p <= 2.0 * TRUTH * 1.01), "{p:?}");
        }
        assert!(
            err(alone[3]) < 0.05,
            "a book wholly past the factor: {alone:?}"
        );
        assert!(
            weeks[3].is_some_and(|p| (p / 2_500.0 - 1.0).abs() < 0.06),
            "{weeks:?}"
        );
        assert!(real[3].is_some_and(|p| p > 7_800.0), "{real:?}");
        // The first and second reviews' attacks: they moved the price before, not now.
        assert!(err(calm[3]) < 0.05, "{calm:?}");
        assert!(inner[1].unwrap() > calm[1].unwrap() * 1.2, "{inner:?}");
        assert!(
            (inner[3].unwrap() / calm[3].unwrap() - 1.0).abs() < 0.01,
            "{inner:?}"
        );
        assert!(
            err(selfswap[1]) > 1.0 && err(selfswap[3]) < 0.05,
            "{selfswap:?}"
        );
        assert!(err(taken[1]) > 0.2 && err(taken[3]) < 0.05, "{taken:?}");
        let held = held.unwrap();
        assert!(down[1].unwrap() > held * 1.05, "{down:?} {held}");
        assert!(
            (down[3].unwrap() / held - 1.0).abs() < 0.001,
            "{down:?} {held}"
        );
        // The third review's: stuck above twice the anchor before, within it now; a real
        // crash is followed.
        assert!(stuck[2].unwrap() > band * 1.2, "{stuck:?} {band}");
        assert!(stuck[3].unwrap() <= band * 1.001, "{stuck:?} {band}");
        assert!(crash[3].is_some_and(|p| p < 0.45 * TRUTH), "{crash:?}");
        // Version 3.1 (1.0.68): as accurate on an honest market; no attack on an honest book
        // more than 8 %; a fake tail, offers below the minimum and self-swaps alone change
        // (almost) nothing; a fake touch moves the price only as far as its coins weigh in
        // the touch; a stale anchor gives way when the newest swap and the book agree.
        let v = |x: &[Option<f64>; 5]| x[4].unwrap_or(0.0);
        assert!(e[4] <= e[0] + 0.005, "honest error {e:?}");
        for (name, x) in &results {
            assert!(err(x[4]) < 0.08, "{name}: {x:?}");
        }
        for x in [&defused, &alone, &rich, &calm, &inner, &selfswap, &taken] {
            assert!(err(x[4]) < 0.05, "{x:?}");
        }
        assert!((v(&weeks) / 2_500.0 - 1.0).abs() < 0.06, "{weeks:?}");
        assert!(
            v(&real) > 7_800.0 && v(&stuck) <= band * 1.001,
            "{real:?} {stuck:?}"
        );
        assert!(v(&crash) < 0.45 * TRUTH, "{crash:?}");
        assert!(err(fake_tail[4]) < 0.01, "{fake_tail:?}");
        assert_eq!(tiny[4], wide_calm[4]);
        assert!(v(&touch_small) / v(&wide_calm) < 1.10, "{touch_small:?}");
        assert!(err(recent_only[4]) < 0.05, "{recent_only:?}");
        assert!(err(recent_touch[4]) < 0.10, "{recent_touch:?}");
        assert!(v(&stale_v) < 0.85 * v(&[stale_v[3]; 5]), "{stale_v:?}");
        owner_case(false);
    }

    /// The board as the owner sees it: about 0.11 dollars per GNR (122 sat) from old swaps,
    /// funded asks at about 0.03 (33 sat) and bids at about 0.07 (78 sat). Version 3 starts
    /// recording the book when the board is updated (hour 0); the offers then on it count
    /// from hour 1. What the price is hour by hour, with swaps two days old (the swaps
    /// still lead, the book caps them) and with none for a week (quiet).
    pub fn owner_case(print: bool) -> String {
        let now = 30_000 * H;
        let usd = |sat: f64| sat * 90_000.0 / 1e8;
        let sw = |end: u64| -> Vec<Swap> {
            (0..6)
                .map(|i| Swap {
                    at: end - i * 6 * H,
                    gnr: 300_000 * 100_000_000 / 122,
                    sats: 300_000,
                    paid: 300_000,
                })
                .collect()
        };
        let upgrade = now - 48 * H;
        let mut b = Book::default();
        let mut offers = Vec::new();
        for i in 0..6u64 {
            offers.push(offer(Side::SellGnr, 33.0 + i as f64, 300_000, upgrade));
            offers.push(offer(Side::BuyGnr, 78.0 - i as f64, 300_000, upgrade));
        }
        let mut text = String::from(
            "| Hours after the update | 0 | 6 | 12 | 18 | 24 | 36 | 48 |\n|---|---|---|---|---|---|---|---|\n",
        );
        let mut seen = Vec::new();
        for (label, end) in [
            ("Last swap 1 day before (active)", upgrade - 24 * H),
            ("Last swap 7 days before (quiet)", upgrade - 7 * 24 * H),
        ] {
            let swaps = sw(end);
            let cells: Vec<String> = [0u64, 6, 12, 18, 24, 36, 48]
                .iter()
                .map(|h| {
                    let t = upgrade + h * H;
                    b.samples = (upgrade / H..=t / H).map(|x| (x, offers.clone())).collect();
                    b.live = offers.clone();
                    let p = published3(&swaps, &b, t).map_or(0.0, to_f64);
                    seen.push((label, *h, p));
                    format!("{:.0} sat ({:.3} $)", p, usd(p))
                })
                .collect();
            text += &format!("| {label} | {} |\n", cells.join(" | "));
        }
        if !print {
            // Never below the book's low end, never above the swaps; inside the book within a
            // day; in a quiet market toward its middle, (33 + 78) / 2.
            for (label, h, p) in &seen {
                assert!(*p >= 32.0 && *p <= 122.5, "{label} {h}: {p}");
            }
            let at = |l: &str, h: u64| {
                seen.iter()
                    .find(|x| x.0.starts_with(l) && x.1 == h)
                    .map_or(0.0, |x| x.2)
            };
            // The middle is 55.5 sat; the book moves the price at most to half the swaps'.
            assert!(at("Last swap 1", 24) <= 78.5, "{seen:?}");
            assert!((at("Last swap 1", 48) - 61.0).abs() < 1.0, "{seen:?}");
            assert!((at("Last swap 7", 48) - 61.0).abs() < 1.0, "{seen:?}");
        }
        text
    }

    #[test]
    fn simulations() {
        run(false);
    }

    #[test]
    #[ignore = "prints the simulation table: cargo test -p krypton-swap sim3_table -- --ignored --nocapture"]
    fn sim3_table() {
        run(true);
    }
}

/// The live board of 10 December 2026 (`testdata/live-2026-12-10.json`: its swaps, the
/// hours of book it recorded, its counted offers then, and all its offers), and what each
/// version makes of the 48 hours after an update at that moment.
#[cfg(test)]
pub mod live {
    use super::*;
    use serde_json::Value;
    use std::collections::BTreeMap;

    pub const H: u64 = 3600;

    pub struct Live {
        pub at: u64,
        pub price3: u128,
        pub swaps: Vec<Swap>,
        pub samples: BTreeMap<u64, Vec<BookOffer>>,
        /// What version 3 counted at `at`, and every funded offer of an online maker.
        pub counted: Vec<BookOffer>,
        pub offers: Vec<BookOffer>,
        pub best_bid: f64,
        pub best_ask: f64,
    }

    fn offer(x: &Value) -> BookOffer {
        serde_json::from_value(serde_json::json!({
            "side": x["side"], "gnr": x["gnr"], "sats": x["sats"], "since": x["since"],
        }))
        .unwrap()
    }

    pub fn load() -> Live {
        let v: Value = serde_json::from_str(include_str!("testdata/live-2026-12-10.json")).unwrap();
        let list = |k: &str| v[k].as_array().unwrap().clone();
        Live {
            at: v["at"].as_u64().unwrap(),
            price3: v["price3_scaled"].as_str().unwrap().parse().unwrap(),
            swaps: list("swaps")
                .iter()
                .map(|s| Swap {
                    at: s["at"].as_u64().unwrap(),
                    gnr: s["gnr"].as_u64().unwrap(),
                    sats: s["sats"].as_u64().unwrap(),
                    paid: s["paid"].as_u64().unwrap(),
                })
                .collect(),
            samples: list("samples")
                .iter()
                .map(|s| {
                    let o = s["offers"]
                        .as_array()
                        .map_or(Vec::new(), |a| a.iter().map(offer).collect());
                    (s["hour"].as_u64().unwrap(), o)
                })
                .collect(),
            counted: list("live").iter().map(offer).collect(),
            offers: list("offers")
                .iter()
                .filter(|o| o["online"] == true && o["funded"] == true)
                .map(offer)
                .collect(),
            best_bid: v["best_bid"].as_f64().unwrap(),
            best_ask: v["best_ask"].as_f64().unwrap(),
        }
    }

    /// The book a board has `h` hours after an update at `at`: the hours it recorded before,
    /// then every hour the funded offers of online makers, as they stand now.
    pub fn after(l: &Live, h: u64) -> Book {
        let mut samples = l.samples.clone();
        for x in l.at / H + 1..=(l.at + h * H) / H {
            samples.insert(x, l.offers.clone());
        }
        Book {
            samples,
            live: l.offers.clone(),
        }
    }

    /// Hour by hour for `hours`: (hour, version 3, version 3.1), sat per GNR.
    pub fn trajectory(l: &Live, hours: u64) -> Vec<(u64, f64, f64)> {
        (0..=hours)
            .map(|h| {
                let b = after(l, h);
                let t = l.at + h * H;
                (
                    h,
                    published3(&l.swaps, &b, t).map_or(0.0, to_f64),
                    published31(&l.swaps, &b, t).map_or(0.0, to_f64),
                )
            })
            .collect()
    }

    #[test]
    fn the_fixture_gives_the_live_boards_price_bit_for_bit() {
        let l = load();
        let b = Book {
            samples: l.samples.clone(),
            live: l.counted.clone(),
        };
        assert_eq!(published3(&l.swaps, &b, l.at), Some(l.price3));
    }

    /// 1.0.68: after an update of the live board, version 3.1 heads into the real market
    /// (bids up to 60 sat, asks from 98 sat) and stays there; version 3 went the other way,
    /// to twice its anchor.
    #[test]
    fn the_live_board_heads_into_its_real_market() {
        let l = load();
        let t = trajectory(&l, 48);
        assert!(
            t.iter().all(|x| x.2 >= l.best_bid),
            "never below the best bid: {t:?}"
        );
        assert!(
            t.windows(2).all(|w| w[1].2 <= w[0].2 + 1e-6),
            "only down: {t:?}"
        );
        let at = |h: usize| t[h].2;
        assert!(at(36) <= 140.0, "{}", at(36));
        assert!((l.best_bid..=l.best_ask).contains(&at(48)), "{}", at(48));
        assert!(t[48].1 > 400.0, "version 3: {}", t[48].1);
    }

    /// The live board 48 hours after the update with `extra` offers (standing from the
    /// update) and `swaps` added: version 3.1's price.
    pub fn attacked(l: &Live, extra: &[BookOffer], swaps: &[Swap]) -> f64 {
        attacked_by(l, extra, swaps, published31)
    }

    pub fn attacked_by(
        l: &Live,
        extra: &[BookOffer],
        swaps: &[Swap],
        rules: fn(&[Swap], &Book, u64) -> Option<u128>,
    ) -> f64 {
        let mut v = l.offers.clone();
        v.extend_from_slice(extra);
        let mut b = after(l, 48);
        for o in b.samples.range_mut(l.at / H + 1..) {
            *o.1 = v.clone();
        }
        b.live = v;
        let mut s = l.swaps.clone();
        s.extend_from_slice(swaps);
        rules(&s, &b, l.at + 48 * H).map_or(0.0, to_f64)
    }

    /// Attacks on the live board, each with what it costs: version 3.1's price.
    pub fn live_attacks(l: &Live) -> Vec<(&'static str, f64)> {
        live_attacks_by(l, published31)
    }

    pub fn live_attacks_by(
        l: &Live,
        rules: fn(&[Swap], &Book, u64) -> Option<u128>,
    ) -> Vec<(&'static str, f64)> {
        let at = |extra: &[BookOffer], swaps: &[Swap]| attacked_by(l, extra, swaps, rules);
        let o = |side, price: f64, sats: u64, n: usize| -> Vec<BookOffer> {
            (0..n)
                .map(|_| super::sim3::offer(side, price, sats, l.at))
                .collect()
        };
        let swap = |price: f64, k: u64| Swap {
            at: l.at + k * H,
            gnr: (MIN_SATS as f64 * 1e8 / price) as u64,
            sats: MIN_SATS,
            paid: MIN_SATS,
        };
        vec![
            ("nothing", at(&[], &[])),
            (
                "fake bids at 140 sat: 8 × 0.0002 BTC",
                at(&o(Side::BuyGnr, 140.0, 20_000, 8), &[]),
            ),
            (
                "fake bids at 140 sat: 4 × 0.001 BTC",
                at(&o(Side::BuyGnr, 140.0, 100_000, 4), &[]),
            ),
            (
                "fake asks at 50 sat: 8 × 0.0002 BTC",
                at(&o(Side::SellGnr, 50.0, 20_000, 8), &[]),
            ),
            (
                "fake tail: asks at 300 to 3,000 sat, 10 × 0.1 BTC",
                at(
                    &(1..=10)
                        .flat_map(|k| o(Side::SellGnr, 300.0 * k as f64, 10_000_000, 1))
                        .collect::<Vec<_>>(),
                    &[],
                ),
            ),
            (
                "1,000 bids of 19,999 sat at 140 sat (below the minimum)",
                at(&o(Side::BuyGnr, 140.0, BOOK31_MIN_SATS - 1, 1_000), &[]),
            ),
            (
                "three self-swaps of 0.001 BTC at 20 sat",
                at(&[], &[swap(20.0, 1), swap(20.0, 2), swap(20.0, 3)]),
            ),
            (
                "three self-swaps at 20 sat and fake asks at 50 sat: 8 × 0.0002 BTC",
                at(
                    &o(Side::SellGnr, 50.0, 20_000, 8),
                    &[swap(20.0, 1), swap(20.0, 2), swap(20.0, 3)],
                ),
            ),
            (
                "three self-swaps at 600 sat and fake bids at 140 sat: 4 × 0.001 BTC",
                at(
                    &o(Side::BuyGnr, 140.0, 100_000, 4),
                    &[swap(600.0, 1), swap(600.0, 2), swap(600.0, 3)],
                ),
            ),
            (
                "16 bids of 0.0002 BTC at 340 sat, taken by their own maker (no fill risk)",
                at(&self_taken(l), &[]),
            ),
            (
                "50 bids of 0.0002 BTC at 95 sat (pushing the others out of the 50 counted)",
                at(&o(Side::BuyGnr, 95.0, BOOK31_MIN_SATS, 50), &[]),
            ),
        ]
    }

    /// Review of 3.1, 2: 16 bids of 20,000 sat at 340 sat, marked taken by their maker with
    /// his own cancel secret: nobody else can take them.
    pub fn self_taken(l: &Live) -> Vec<BookOffer> {
        (0..16)
            .map(|_| BookOffer {
                taken: true,
                ..super::sim3::offer(Side::BuyGnr, 340.0, BOOK31_MIN_SATS, l.at)
            })
            .collect()
    }

    /// Review of 3.1, 1: three self-swaps of 0.001 BTC at 600 sat just after the update, in
    /// the quiet market. A week and some hours later they alone fill the short windows of
    /// the first hour the price is rebuilt from. They neither set the band (before: version
    /// 2's target of that hour, 600, with the band from 300 to 1,200) nor hold the price
    /// outside the book.
    #[test]
    fn self_swaps_before_the_week_do_not_set_the_band() {
        let l = load();
        let mut s = l.swaps.clone();
        s.extend((0..3).map(|k| Swap {
            at: l.at + k * 60,
            gnr: (MIN_SATS as f64 * 1e8 / 600.0) as u64,
            sats: MIN_SATS,
            paid: MIN_SATS,
        }));
        for h in [REBUILD_HOURS + 1, REBUILD_HOURS + 3, REBUILD_HOURS + 24] {
            let (b, t) = (after(&l, h), l.at + h * H);
            let calm = published31(&l.swaps, &b, t).map_or(0.0, to_f64);
            let a = assess31(&s, &b, t);
            let p = a.price.map_or(0.0, to_f64);
            let book = a.book.as_ref().unwrap();
            assert!(
                (to_f64(book.low)..=to_f64(book.high)).contains(&p),
                "{h}: {p} {book:?}"
            );
            assert!((p / calm - 1.0).abs() < 0.02, "{h}: {p} against {calm}");
            assert!(a.band_anchor.map_or(0.0, to_f64) < 300.0, "{h}: {a:?}");
        }
    }

    /// No attack on the live board takes the price out of its honest offers (bids from 40,
    /// asks up to 252 near the market), nor out of half to twice version 2's price but where
    /// the newest swaps and the book both point. Funded offers near the touch do move it,
    /// as far as their coins weigh against the honest ones (see the spec).
    #[test]
    fn attacks_on_the_live_board_stay_within_its_honest_offers() {
        let l = load();
        let v = live_attacks(&l);
        let calm = v[0].1;
        for (name, p) in &v {
            assert!((40.0..=180.0).contains(p), "{name}: {p}");
        }
        assert!((v[4].1 / calm - 1.0).abs() < 0.01, "a fake tail: {v:?}");
        assert_eq!(v[5].1, calm, "below the minimum");
        assert!(
            (v[6].1 / calm - 1.0).abs() < 0.01,
            "self-swaps alone: {v:?}"
        );
        // Self-taken bids add weight at the open bids' touch, never a price of their own.
        assert!(v[9].1 <= calm * 1.02, "self-taken: {v:?}");
        // Many small bids at a better price are real bids, but cannot push the rest out.
        assert!(v[10].1 <= 150.0, "many small: {v:?}");
    }

    #[test]
    #[ignore = "prints the 48 hours: cargo test -p krypton-swap live_table -- --ignored --nocapture"]
    fn live_table() {
        let l = load();
        let a = assess31(&l.swaps, &after(&l, 0), l.at);
        println!(
            "at the update: v3.1 book {:?} recent {:?} anchor {:?} quiet {}",
            a.book
                .as_ref()
                .map(|b| (to_f64(b.bid), to_f64(b.ask), to_f64(b.mid), b.bids, b.asks)),
            a.recent.map(to_f64),
            a.swaps.price.map(to_f64),
            a.quiet
        );
        println!("| Hour | v3 (1.0.67) | v3.1 (1.0.68) |\n|---|---|---|");
        for (h, p3, p31) in trajectory(&l, 48) {
            println!("| {h} | {p3:.1} | {p31:.1} |");
        }
        println!(
            "\n| Attack on the live board | v3 after 48 h | v3.1 after 48 h (sat per GNR) |\n|---|---|---|"
        );
        for ((name, p), (_, p3)) in live_attacks(&l)
            .into_iter()
            .zip(live_attacks_by(&l, published3))
        {
            println!("| {name} | {p3:.1} | {p:.1} |");
        }
        let open: Vec<BookOffer> = self_taken(&l)
            .into_iter()
            .map(|o| BookOffer { taken: false, ..o })
            .collect();
        println!(
            "| the same 16 bids at 340 read as open offers (as 3.1 read taken offers before its review) | {:.1} |",
            attacked(&l, &open, &[])
        );
        let mut s = l.swaps.clone();
        s.extend((0..3).map(|k| Swap {
            at: l.at + k * 60,
            gnr: (MIN_SATS as f64 * 1e8 / 600.0) as u64,
            sats: MIN_SATS,
            paid: MIN_SATS,
        }));
        for h in [REBUILD_HOURS + 3, REBUILD_HOURS + 24] {
            let (b, t) = (after(&l, h), l.at + h * H);
            let a = assess31(&s, &b, t);
            println!(
                "| {h} h after three self-swaps of 0.001 BTC at 600 sat at the update | {:.1} (without them {:.1}; band anchor {:.1}) |",
                a.price.map_or(0.0, to_f64),
                published31(&l.swaps, &b, t).map_or(0.0, to_f64),
                a.band_anchor.map_or(0.0, to_f64)
            );
        }
    }
}

#[cfg(test)]
mod tests_v31 {
    use super::sim3::{book, offer};
    use super::*;

    const H: u64 = 3600;

    fn sat(p: Option<u128>) -> f64 {
        p.map_or(0.0, to_f64)
    }

    fn many(side: Side, from: f64, step: f64, n: usize, sats: u64) -> Vec<BookOffer> {
        (0..n)
            .map(|k| offer(side, from + step * k as f64, sats, 0))
            .collect()
    }

    fn honest() -> Vec<BookOffer> {
        let mut v = many(Side::BuyGnr, 60.0, -2.0, 6, 50_000);
        v.extend(many(Side::SellGnr, 100.0, 10.0, 6, 50_000));
        v
    }

    #[test]
    fn the_touch_is_the_near_book_not_its_tail() {
        let now = 1_000 * H;
        let b = bounds31(&honest(), now).unwrap();
        assert!((to_f64(b.bid) - 57.0).abs() < 1.0, "{b:?}");
        assert!((to_f64(b.ask) - 115.0).abs() < 1.0, "{b:?}");
        assert!((to_f64(b.mid) - (to_f64(b.bid) * to_f64(b.ask)).sqrt()).abs() < 0.01);
        // A tail of asks at 5× to 50×, 10 BTC of it, changes nothing.
        let mut v = honest();
        v.extend(many(Side::SellGnr, 500.0, 500.0, 10, 100_000_000));
        assert_eq!(bounds31(&v, now), Some(b.clone()));
        // Nor do bids far below the asks, however large.
        v.extend(many(Side::BuyGnr, 5.0, -0.1, 10, 100_000_000));
        assert_eq!(bounds31(&v, now), Some(b));
    }

    #[test]
    fn offers_of_twenty_thousand_sat_count_and_smaller_ones_do_not() {
        let now = 1_000 * H;
        let mut v = honest();
        let base = bounds31(&v, now).unwrap();
        v.push(offer(Side::BuyGnr, 90.0, BOOK31_MIN_SATS - 1, 0));
        assert_eq!(bounds31(&v, now).unwrap(), base);
        v.push(offer(Side::BuyGnr, 90.0, BOOK31_MIN_SATS, 0));
        let b = bounds31(&v, now).unwrap();
        assert!(b.bid > base.bid && b.bids == base.bids + 1, "{b:?}");
        // Version 3 counts neither.
        assert_eq!(counted(&v, now).len(), 0);
        // Weighed by its coins: one such offer moves the touch a little only.
        assert!(to_f64(b.bid) < to_f64(base.bid) * 1.15, "{b:?}");
    }

    #[test]
    fn one_offer_is_at_most_a_quarter_of_the_touch() {
        let now = 1_000 * H;
        let mut v = honest();
        v.push(offer(Side::BuyGnr, 95.0, 100_000_000, 0));
        let b = bounds31(&v, now).unwrap();
        // A whole BTC at 95 against 0.003 BTC at 50 to 60: a quarter of the window.
        assert!(to_f64(b.bid) < 75.0, "{b:?}");
        // On its own on its side, it is the side.
        let alone = vec![
            offer(Side::BuyGnr, 95.0, 100_000, 0),
            offer(Side::SellGnr, 100.0, 100_000, 0),
        ];
        assert_eq!(to_f64(bounds31(&alone, now).unwrap().bid).round(), 95.0);
    }

    #[test]
    fn a_book_too_wide_to_read_is_no_book() {
        let now = 1_000 * H;
        // Bids at 10, asks from 100: further apart than three times.
        let mut v = many(Side::BuyGnr, 10.0, -0.5, 6, 50_000);
        v.extend(many(Side::SellGnr, 100.0, 10.0, 6, 50_000));
        assert_eq!(bounds31(&v, now), None);
        // A few small bids of one maker next to the asks do not become the bid side.
        v.extend(many(Side::BuyGnr, 90.0, 0.0, 3, BOOK31_MIN_SATS));
        assert_eq!(bounds31(&v, now), None);
    }

    #[test]
    fn a_crossed_book_has_its_middle_halfway() {
        let now = 1_000 * H;
        let v = vec![
            offer(Side::BuyGnr, 120.0, 100_000, 0),
            offer(Side::SellGnr, 100.0, 100_000, 0),
        ];
        let b = bounds31(&v, now).unwrap();
        assert!(b.crossed());
        assert_eq!(
            (
                to_f64(b.low).round(),
                to_f64(b.high).round(),
                to_f64(b.mid).round()
            ),
            (100.0, 120.0, 110.0)
        );
    }

    /// Review of 3.1, 2: a maker marks his own bids taken with his cancel secret; nobody
    /// else can take them then. Before, 16 such bids of 20,000 sat at 340 made the book 135
    /// to 340 and its middle 237.5, above every honest ask.
    #[test]
    fn a_taken_offer_counts_no_better_than_the_open_book() {
        let now = 1_000 * H;
        let base = bounds31(&honest(), now).unwrap();
        let taken = |o: BookOffer| BookOffer { taken: true, ..o };
        let mut v = honest();
        v.extend((0..16).map(|_| taken(offer(Side::BuyGnr, 340.0, BOOK31_MIN_SATS, 0))));
        // They add weight at the open bids' touch (58), never above the best open bid (60).
        let b = bounds31(&v, now).unwrap();
        assert!(!b.crossed() && to_f64(b.bid) <= 60.0, "{b:?}");
        assert!(to_f64(b.mid) <= to_f64(base.mid) * 1.01, "{b:?} {base:?}");
        // Asks taken at 20 count no lower than the open asks' first touch (110): their
        // weight there draws the ask from 115 toward it, no further.
        let mut w = honest();
        w.extend((0..16).map(|_| taken(offer(Side::SellGnr, 20.0, BOOK31_MIN_SATS, 0))));
        let b = bounds31(&w, now).unwrap();
        assert!(to_f64(b.ask) >= 110.0, "{b:?}");
        assert!(to_f64(b.mid) >= to_f64(base.mid) * 0.98, "{b:?} {base:?}");
        // Honest offers taken by someone (perhaps never to pay) keep their price within
        // the open ones; a side with no open offer is no side.
        let mut x = honest();
        for o in x.iter_mut().filter(|o| o.side == Side::BuyGnr).skip(2) {
            o.taken = true;
        }
        assert!(bounds31(&x, now).is_some());
        for o in x.iter_mut().filter(|o| o.side == Side::BuyGnr) {
            o.taken = true;
        }
        assert_eq!(bounds31(&x, now), None);
    }

    /// Review of 3.1, 3: of each side 50 offers count. Before, they were the best 50 by
    /// price, so 50 offers of 20,000 sat (0.01 BTC) at a better price pushed a deep side out
    /// of the book. Now half are the best by price and half the largest near them.
    #[test]
    fn many_small_offers_do_not_push_a_deep_side_out() {
        let now = 1_000 * H;
        let mut v = many(Side::SellGnr, 100.0, 10.0, 6, 50_000);
        v.extend(many(Side::BuyGnr, 60.0, -0.2, 40, 1_000_000));
        let base = bounds31(&v, now).unwrap();
        v.extend(many(Side::BuyGnr, 95.0, 0.0, 50, BOOK31_MIN_SATS));
        let c = counted31(&v, now);
        assert_eq!(c.iter().filter(|o| o.side == Side::BuyGnr).count(), 50);
        assert_eq!(c.iter().filter(|o| o.sats == 1_000_000).count(), 25);
        let b = bounds31(&v, now).unwrap();
        assert!(to_f64(b.bid) < to_f64(base.bid) + 5.0, "{b:?} {base:?}");
        // A tail of large offers far from the best is not what fills the rest.
        let mut w = many(Side::BuyGnr, 60.0, -2.0, 6, 50_000);
        w.extend(many(Side::SellGnr, 100.0, 1.0, 50, 50_000));
        w.extend(many(Side::SellGnr, 1_000.0, 100.0, 30, 100_000_000));
        assert!(
            counted31(&w, now)
                .iter()
                .all(|o| o.side == Side::BuyGnr || o.price() < 400 * SCALE)
        );
    }

    /// Review of 3.1, 5: the newest swaps say something only when there are three, each
    /// with its bitcoin found.
    #[test]
    fn the_newest_swaps_need_three_found_on_chain() {
        let now = 1_000 * H;
        let mut v = vec![
            swap(now - 2 * H, 100.0, 50_000),
            swap(now - H, 100.0, 50_000),
        ];
        assert_eq!(recent_price(&v, now), None);
        v.push(Swap {
            paid: 0,
            ..swap(now - 30 * 60, 100.0, 50_000)
        });
        assert_eq!(recent_price(&v, now), None);
        v.push(swap(now - 20 * 60, 100.0, RECENT_MIN_SATS - 1));
        assert_eq!(recent_price(&v, now), None);
        v.push(swap(now - 10 * 60, 130.0, 50_000));
        assert_eq!(recent_price(&v, now), Some(100 * SCALE));
    }

    fn swap(at: u64, price: f64, sats: u64) -> Swap {
        Swap {
            at,
            gnr: (sats as f64 * 1e8 / price) as u64,
            sats,
            paid: sats,
        }
    }

    /// Old counted swaps at 220 (version 2's price), a quiet market, and a book around 90;
    /// and the newest swaps: three of 0.0005 BTC four days ago, too small for version 2.
    fn stale(now: u64, newest: Option<f64>) -> Vec<Swap> {
        let mut v: Vec<Swap> = (0..12)
            .map(|k| swap(now - 20 * 24 * H + k * H, 220.0, 200_000))
            .collect();
        if let Some(p) = newest {
            v.extend((0..3).map(|k| swap(now - 4 * 24 * H + k * H, p, 50_000)));
        }
        v
    }

    #[test]
    fn the_band_follows_where_the_newest_swaps_and_the_book_both_point() {
        let now = 2_000 * H;
        let b = book(now, 200, &|_| honest());
        // The newest swap at 150 and the book around 82 both below 0.8 × 220: the band
        // reaches down to the book.
        let both = assess31(&stale(now, Some(150.0)), &b, now);
        assert!(both.quiet && both.recent == Some(150 * SCALE));
        assert_eq!(both.swaps.price.map(to_f64).map(f64::round), Some(220.0));
        let mid = to_f64(both.book.as_ref().unwrap().mid);
        assert!((sat(both.price) - mid).abs() < 0.5, "{:?}", both.price);
        // Without the newest swap, or with one that agrees with version 2, the band stays
        // at half of version 2's price.
        for p in [None, Some(200.0)] {
            let a = assess31(&stale(now, p), &b, now);
            assert!((sat(a.price) - 110.0).abs() < 0.5, "{p:?}: {:?}", a.price);
        }
        // Never further than a quarter of version 2's price.
        let low = book(now, 200, &|_| {
            let mut v = many(Side::BuyGnr, 20.0, -0.5, 6, 50_000);
            v.extend(many(Side::SellGnr, 30.0, 1.0, 6, 50_000));
            v
        });
        let a = assess31(&stale(now, Some(30.0)), &low, now);
        assert!((sat(a.price) - 55.0).abs() < 0.5, "{:?}", a.price);
    }

    #[test]
    fn the_book_moves_faster_when_the_newest_swaps_agree_with_it() {
        let now = 3_000 * H;
        let at = |p: f64| {
            let b = book(now, 200, &|t| {
                if t + 5 * H >= now {
                    honest()
                } else {
                    Vec::new()
                }
            });
            let v = stale(now, Some(p));
            sat(published31(&v, &b, now))
        };
        // From 220 toward 81: 3 % an hour, or 6 % when the newest swap (at 85) agrees with
        // the book.
        let slow = at(150.0);
        let fast = at(85.0);
        // (Six steps: the hours from five ago to now each have the book.)
        assert!(
            (slow / (220.0 * 0.97f64.powi(6)) - 1.0).abs() < 0.001,
            "{slow}"
        );
        assert!(
            (fast / (220.0 * 0.94f64.powi(6)) - 1.0).abs() < 0.001,
            "{fast}"
        );
    }

    #[test]
    fn the_same_inputs_give_the_same_price_bit_for_bit() {
        let now = 4_000 * H;
        let v = stale(now, Some(150.0));
        let b = book(now, 200, &|t| {
            let mut x = honest();
            x.push(offer(Side::BuyGnr, 70.0 + (t / H % 5) as f64, 30_000, 0));
            x
        });
        let a = assess31(&v, &b, now);
        let mut r = b.clone();
        for o in r.samples.values_mut() {
            o.reverse();
        }
        r.live.reverse();
        let mut w = v.clone();
        w.reverse();
        assert_eq!(assess31(&w, &r, now), a);
        let back: Book = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(assess31(&v, &back, now), a);
    }

    #[test]
    fn integer_arithmetic_does_not_overflow_at_the_limits() {
        let big = crate::board::MAX_OFFER_SATS;
        let extreme = vec![
            BookOffer {
                side: Side::SellGnr,
                gnr: 1,
                sats: big,
                since: 0,
                taken: false,
            },
            BookOffer {
                side: Side::BuyGnr,
                gnr: 1,
                sats: big,
                since: 0,
                taken: false,
            },
            BookOffer {
                side: Side::BuyGnr,
                gnr: 21_000_000 * 100_000_000,
                sats: BOOK31_MIN_SATS,
                since: 0,
                taken: false,
            },
        ];
        assert!(bounds31(&extreme, u64::MAX).is_some());
        assert_eq!(
            geometric_mean(u128::MAX, u128::MAX),
            u128::MAX.isqrt() * u128::MAX.isqrt()
        );
        let v = vec![swap(u64::MAX - 10, 1.0, big)];
        let b = book(u64::MAX, 3, &|_| extreme.clone());
        let _ = assess31(&v, &b, u64::MAX);
    }
}

#[cfg(test)]
mod tests_v3 {
    use super::sim3::{book, offer};
    use super::*;

    const H: u64 = 3600;

    fn swaps_at(price: f64, from: u64, to: u64, every: u64) -> Vec<Swap> {
        (0..)
            .map(|i| from + i * every)
            .take_while(|t| *t < to)
            .map(|at| Swap {
                at,
                gnr: (300_000.0 * 1e8 / price) as u64,
                sats: 300_000,
                paid: 300_000,
            })
            .collect()
    }

    fn sat(p: Option<u128>) -> f64 {
        p.map_or(0.0, to_f64)
    }

    fn pair(ask: f64, bid: f64, sats: u64, since: u64) -> Vec<BookOffer> {
        vec![
            offer(Side::SellGnr, ask, sats, since),
            offer(Side::BuyGnr, bid, sats, since),
        ]
    }

    #[test]
    fn an_offer_counts_once_it_has_stood_an_hour_and_is_large_enough() {
        let now = 1_000 * H;
        let young = offer(Side::SellGnr, 5_000.0, 200_000, now - H + 1);
        let old = offer(Side::SellGnr, 5_000.0, 200_000, now - H);
        let small = offer(Side::SellGnr, 5_000.0, BOOK_MIN_SATS - 1, 0);
        assert!(counted(&[young.clone(), small], now).is_empty());
        assert_eq!(counted(&[young, old.clone()], now), vec![old.clone()]);
        // The best of each side, asks first: cheapest asks, dearest bids.
        let many: Vec<BookOffer> = (0..80)
            .map(|i| offer(Side::SellGnr, 5_000.0 + i as f64, 200_000, 0))
            .chain((0..3).map(|i| offer(Side::BuyGnr, 4_000.0 + i as f64, 200_000, 0)))
            .collect();
        let c = counted(&many, now);
        assert_eq!(c.len(), BOOK_MAX_OFFERS + 3);
        assert!(
            c[..BOOK_MAX_OFFERS]
                .windows(2)
                .all(|w| w[0].price() <= w[1].price())
        );
        assert!(
            c[BOOK_MAX_OFFERS..]
                .windows(2)
                .all(|w| w[0].price() >= w[1].price())
        );
        assert_eq!(to_f64(c[0].price()).round(), 5_000.0);
        // One side alone is no book.
        assert_eq!(bounds(&[old], now, None), None);
    }

    #[test]
    fn one_small_or_far_offer_does_not_set_a_bound() {
        let now = 1_000 * H;
        let mut v: Vec<BookOffer> = (0..10)
            .flat_map(|_| pair(5_100.0, 4_900.0, 200_000, 0))
            .collect();
        let b = bounds(&v, now, Some(5_000 * SCALE)).unwrap();
        assert_eq!(
            (to_f64(b.ask).round(), to_f64(b.bid).round()),
            (5_100.0, 4_900.0)
        );
        assert!(!b.crossed() && b.low < b.high);
        // A bid at 100× the price for a third of all the bid side's bitcoin: at the price
        // it weighs a hundredth of that, so the bound stays where the others are.
        v.push(offer(Side::BuyGnr, 500_000.0, 700_000, 0));
        let b = bounds(&v, now, Some(5_000 * SCALE)).unwrap();
        assert_eq!(to_f64(b.bid).round(), 4_900.0);
        // Weighed by its bitcoin alone it would set it: a quarter of the side.
        assert_eq!(
            to_f64(bounds(&v, now, None).unwrap().bid).round(),
            500_000.0
        );
        // With it a hundred times larger it does, but the middle stays with the others.
        v.push(offer(Side::BuyGnr, 500_000.0, 100_000_000, 0));
        let b = bounds(&v, now, Some(5_000 * SCALE)).unwrap();
        assert_eq!(to_f64(b.bid).round(), 500_000.0);
        assert!(
            b.crossed() && (to_f64(b.mid) - 5_100.0).abs() < 1.0,
            "{b:?}"
        );
    }

    #[test]
    fn a_crossed_book_bounds_the_price_the_other_way_round() {
        let now = 1_000 * H;
        let mut v = pair(3_300.0, 7_800.0, 300_000, 0);
        v.push(offer(Side::SellGnr, 3_500.0, 900_000, 0));
        let b = bounds(&v, now, Some(12_200 * SCALE)).unwrap();
        assert!(b.crossed());
        assert_eq!(
            (to_f64(b.low).round(), to_f64(b.high).round()),
            (3_300.0, 7_800.0)
        );
        // Both sides weigh the same in the middle, however much each holds.
        assert!(to_f64(b.mid) >= 3_300.0 && to_f64(b.mid) <= 7_800.0);
        let even = bounds(&pair(3_300.0, 7_800.0, 300_000, 0), now, None).unwrap();
        assert_eq!(to_f64(even.mid).round(), 5_550.0);
    }

    #[test]
    fn without_a_book_the_price_is_the_one_of_version_2() {
        let now = 2_000 * H;
        let mut v = swaps_at(5_000.0, now - 96 * H, now, 2 * H);
        v.extend(swaps_at(6_000.0, now - 20 * H, now, H));
        let empty = Book::default();
        for t in [now - 30 * H, now - 10 * H, now] {
            assert_eq!(published3(&v, &empty, t), published(&v, t), "{t}");
        }
        // Nor does a book that agrees with the swaps change it.
        let b = book(now, 200, &|_| pair(6_300.0, 4_700.0, 300_000, 0));
        assert_eq!(published3(&v, &b, now), published(&v, now));
    }

    #[test]
    fn the_book_caps_the_swaps_and_moves_the_price_slowly() {
        let now = 3_000 * H;
        let v = swaps_at(5_000.0, now - 96 * H, now, H);
        // For the last day the funded book has been well below the swaps.
        let b = book(now, 200, &|t| {
            if t + 24 * H >= now {
                pair(4_000.0, 3_800.0, 300_000, now - 25 * H)
            } else {
                pair(5_200.0, 4_800.0, 300_000, 0)
            }
        });
        let mut prev = sat(published3(&v, &b, now - 25 * H));
        assert!((prev - 5_000.0).abs() < 1.0, "{prev}");
        for h in (0..25).rev() {
            let p = sat(published3(&v, &b, now - h * H));
            assert!(
                p <= prev + 0.01 && p >= prev * 0.97 - 0.01,
                "{h}: {prev} -> {p}"
            );
            prev = p;
        }
        // Never below the cap; there within the day (3 % an hour from 5,000 to 4,000).
        assert!((prev - 4_000.0).abs() < 1.0, "{prev}");
        let a = assess3(&v, &b, now);
        assert!(!a.quiet && a.book.is_some());
        assert_eq!(a.target.map(to_f64).map(f64::round), Some(4_000.0));
        assert_eq!(
            a.swaps.target.map(|t| to_f64(t.price).round()),
            Some(5_000.0)
        );
        // When the book goes, the swaps lead again, as fast as in version 2.
        let gone = book(now + 6 * H, 200, &|t| {
            if t >= now {
                Vec::new()
            } else if t + 24 * H >= now {
                pair(4_000.0, 3_800.0, 300_000, now - 25 * H)
            } else {
                pair(5_200.0, 4_800.0, 300_000, 0)
            }
        });
        let mut later = v.clone();
        later.extend(swaps_at(5_000.0, now, now + 6 * H, H));
        let back = sat(published3(&later, &gone, now + H));
        assert!((back - 4_000.0 * 1.1 * 1.1).abs() < 2.0, "{back}");
    }

    #[test]
    fn the_book_moves_the_price_at_most_twice_or_half_the_swaps() {
        let now = 4_000 * H;
        let v = swaps_at(5_000.0, now - 10 * 24 * H, now - 3 * 24 * H, 2 * H);
        let low = book(now, 200, &|_| pair(3_000.0, 2_000.0, 300_000, 0));
        let a = assess3(&v, &low, now);
        assert!(a.quiet);
        assert_eq!(sat(a.price).round(), 2_500.0);
        let high = book(now, 200, &|_| pair(30_000.0, 8_000.0, 300_000, 0));
        assert_eq!(sat(published3(&v, &high, now)).round(), 10_000.0);
        // A book wholly beyond the factor: the price neither leaves it on the anchor's
        // account nor follows it past the factor; it stays.
        for far in [
            pair(1_000.0, 900.0, 300_000, 0),
            pair(90_000.0, 80_000.0, 300_000, 0),
        ] {
            let b = book(now, 200, &|_| far.clone());
            assert_eq!(sat(published3(&v, &b, now)).round(), 5_000.0);
        }
        // Without enough swaps for version 2 there is no anchor, and no price.
        let one = &v[v.len() - 1..];
        assert_eq!(published(one, now), None);
        assert_eq!(published3(one, &low, now), None);
    }

    /// Review 1.0.67, 1: in a quiet market with a wide book (bids near half the price,
    /// asks near one and a half times it), one small bid just below the asks must not
    /// become the middle. Before, the middle was between the innermost bid and ask.
    #[test]
    fn one_small_inner_quote_does_not_move_the_middle() {
        let now = 7_500 * H;
        let v = swaps_at(5_000.0, now - 25 * 24 * H, now - 21 * 24 * H, 4 * H);
        let honest = |_: u64| -> Vec<BookOffer> {
            (0..10)
                .flat_map(|k| pair(7_400.0 + k as f64, 2_600.0 - k as f64, 300_000, 0))
                .collect()
        };
        let calm = sat(published3(&v, &book(now, 200, &honest), now));
        assert!((calm - 5_000.0).abs() < 50.0, "{calm}");
        let attacked = book(now, 200, &|t| {
            let mut x = honest(t);
            x.push(offer(Side::BuyGnr, 7_300.0, BOOK_MIN_SATS, now - 100 * H));
            x
        });
        let p = sat(published3(&v, &attacked, now));
        assert!((p / calm - 1.0).abs() < 0.01, "{calm} -> {p}");
        // Half of a side's weight does move it: the middle follows real depth.
        let deep = book(now, 200, &|t| {
            let mut x = honest(t);
            x.push(offer(Side::BuyGnr, 7_300.0, 6_000_000, now - 100 * H));
            x
        });
        assert!(sat(published3(&v, &deep, now)) > calm * 1.1);
    }

    /// Review 1.0.67, 2: one self-reported swap of 0.001 BTC at a made-up price, in a
    /// market without three swaps in 30 days, must not become the anchor. Before, it was,
    /// and the price climbed 3 % an hour toward half of it.
    #[test]
    fn a_single_self_reported_swap_is_never_an_anchor() {
        let now = 8_500 * H;
        let mut v = swaps_at(5_000.0, now - 33 * 24 * H, now - 33 * 24 * H + 3 * H, H);
        let b = book(now, 200, &|_| pair(5_100.0, 4_900.0, 300_000, 0));
        let before = sat(published3(&v, &b, now));
        assert!((before - 5_000.0).abs() < 60.0, "{before}");
        for k in 0..2 {
            v.push(Swap {
                at: now - 5 * 24 * H + k * H,
                gnr: 10,
                sats: MIN_SATS,
                paid: MIN_SATS,
            });
            let p = sat(published3(&v, &b, now));
            assert!((p / before - 1.0).abs() < 0.03, "{k}: {before} -> {p}");
        }
        // Nor does a book far beyond twice the anchor drag the price past it: it stays.
        let far = book(now, 200, &|_| pair(51_000.0, 49_000.0, 300_000, 0));
        let p = sat(published3(&v, &far, now));
        assert!(p <= 10_000.5, "{p}");
    }

    /// Third review of 1.0.67, 2: a price the book took to twice the anchor, with the book
    /// then wholly beyond the band, must follow the anchor when real swaps move it, never
    /// stay more than twice away from it.
    #[test]
    fn a_price_beyond_the_band_follows_the_anchor() {
        let now = 11_500 * H;
        // Old swaps at 5,000 (quiet), a book around 10,000 for days: the price goes to the
        // top of the band, 10,000.
        let mut v = swaps_at(5_000.0, now - 20 * 24 * H, now - 19 * 24 * H, H);
        let b = book(now, 200, &|_| pair(10_100.0, 9_900.0, 300_000, 0));
        let top = sat(published3(&v, &b, now - 30 * H));
        assert!((top - 10_000.0).abs() < 1.0, "{top}");
        // Then real swaps at 3,000 for the last day: the anchor falls, and so must the price,
        // to twice the anchor at most (the book, now wholly above the band, stays).
        v.extend(swaps_at(3_000.0, now - 24 * H, now, H));
        let a = assess3(&v, &b, now);
        let anchor = sat(a.swaps.price);
        assert!(anchor < 3_100.0, "{anchor}");
        let p = sat(a.price);
        assert!(p <= 2.0 * anchor + 1.0, "{p} against the anchor {anchor}");
        // Every hour of it within the band.
        for h in 0..24 {
            let t = now - h * H;
            let a = assess3(&v, &b, t);
            let (p, an) = (sat(a.price), sat(a.swaps.price));
            assert!(p <= 2.0 * an + 1.0 && p >= an / 2.0 - 1.0, "{h}: {p} {an}");
        }
    }

    /// Review 1.0.67, 4: the price reads no swap older than 30 days before the start of its
    /// week, so a wallet that has only those computes the same price.
    #[test]
    fn swaps_older_than_the_rebuild_reads_do_not_change_the_price() {
        let now = 9_500 * H;
        let since = (now / H - REBUILD_HOURS) * H - 30 * 24 * H;
        let b = book(now, 200, &|_| pair(5_100.0, 4_900.0, 300_000, 0));
        let old = swaps_at(9_000.0, now - 60 * 24 * H, now - 40 * 24 * H, 24 * H);
        for recent in [
            Vec::new(),
            swaps_at(5_000.0, now - 3 * 24 * H, now, 6 * H),
            swaps_at(5_000.0, since + H, since + 6 * H, H),
        ] {
            let mut all = old.clone();
            all.extend(recent.iter().copied());
            let read: Vec<Swap> = all.iter().copied().filter(|s| s.at >= since).collect();
            assert_eq!(assess3(&all, &b, now).price, assess3(&read, &b, now).price);
        }
    }

    /// Review 1.0.67, 6: hours the board did not record (it was down) read the last hour it
    /// did. Before, they read as an empty book and the price went back toward the swaps.
    #[test]
    fn hours_the_board_did_not_record_read_the_last_recorded_one() {
        let now = 10_500 * H;
        let v = swaps_at(5_000.0, now - 96 * H, now, H);
        let mut b = book(now, 200, &|t| {
            if t + 24 * H >= now {
                pair(4_000.0, 3_800.0, 300_000, now - 25 * H)
            } else {
                pair(5_200.0, 4_800.0, 300_000, 0)
            }
        });
        let whole = sat(published3(&v, &b, now));
        for h in now / H - 6..now / H {
            b.samples.remove(&h);
        }
        let p = sat(published3(&v, &b, now));
        assert!(
            (whole - 4_000.0).abs() < 1.0 && (p - whole).abs() < 1.0,
            "{whole} {p}"
        );
    }

    #[test]
    fn a_quiet_market_heads_for_the_middle_of_the_book_and_stays_without_one() {
        let now = 5_000 * H;
        let v = swaps_at(5_000.0, now - 25 * 24 * H, now - 21 * 24 * H, 4 * H);
        let at = |t: u64| {
            if t + 72 * H >= now && t + 5 * H < now {
                pair(2_600.0, 2_400.0, 300_000, now - 73 * H)
            } else {
                Vec::new()
            }
        };
        let b = book(now, 200, &at);
        let p = sat(published3(&v, &b, now - 6 * H));
        assert!((p - 2_500.0).abs() < 1.0, "{p}");
        // The book went five hours ago: the old swaps do not pull it back.
        let a = assess3(&v, &b, now);
        assert!(a.quiet && a.book.is_none());
        assert_eq!(sat(a.price), p);
        // Version 2 still shows the old swaps' price.
        assert_eq!(sat(a.swaps.price).round(), 5_000.0);
    }

    #[test]
    fn the_book_alone_gives_no_price_without_a_swap() {
        let now = 6_000 * H;
        let b = book(now, 200, &|_| pair(5_100.0, 4_900.0, 300_000, 0));
        assert_eq!(published3(&[], &b, now), None);
        // One swap that counts, too few for version 2: still no anchor, so no price.
        let one = swaps_at(9_000.0, now - 5 * 24 * H, now - 5 * 24 * H + 1, H);
        assert_eq!(published(&one, now), None);
        assert_eq!(published3(&one, &b, now), None);
    }

    #[test]
    fn offers_that_come_and_go_within_the_hour_never_count() {
        let now = 7_000 * H;
        let v = swaps_at(5_000.0, now - 96 * H, now, H);
        // A new ask at half the price every 50 minutes, against an honest book.
        let b = book(now, 200, &|t| {
            let mut x = pair(5_100.0, 4_900.0, 300_000, 0);
            x.push(offer(Side::SellGnr, 2_500.0, 50_000_000, t - t % 3_000));
            x
        });
        assert_eq!(published3(&v, &b, now), published(&v, now));
    }

    #[test]
    fn the_same_inputs_give_the_same_price_bit_for_bit() {
        let now = 8_000 * H;
        let v = swaps_at(5_000.0, now - 96 * H, now - 60 * H, H);
        let b = book(now, 200, &|t| {
            let k = (t / H) % 7;
            let mut x = pair(
                4_100.0 + k as f64,
                3_900.0 - k as f64,
                300_000 + k * 1_000,
                0,
            );
            x.extend(pair(4_300.0, 3_700.0, 900_000, t.saturating_sub(2 * H)));
            x
        });
        let a = assess3(&v, &b, now);
        let mut r = b.clone();
        for o in r.samples.values_mut() {
            o.reverse();
        }
        r.live.reverse();
        let mut w = v.clone();
        w.reverse();
        assert_eq!(assess3(&w, &r, now), a, "order does not matter");
        let back: Book = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(assess3(&v, &back, now), a, "published and read back");
        assert!(a.price.is_some() && a.quiet);
    }

    /// A hostile board's time at the end of u64, and swaps and offers there: the hourly
    /// rebuild of both versions still takes its week of steps, and nothing overflows.
    #[test]
    fn a_time_at_the_end_of_u64_ends_the_rebuild() {
        let started = std::time::Instant::now();
        for now in [
            u64::MAX,
            u64::MAX - 1,
            u64::MAX - 1_800,
            u64::MAX - 7 * 24 * H,
        ] {
            let v: Vec<Swap> = (0..10)
                .map(|i| Swap {
                    at: now - i * 600,
                    gnr: 6_000_000_000,
                    sats: 300_000,
                    paid: 300_000,
                })
                .chain(std::iter::once(Swap {
                    at: u64::MAX,
                    gnr: 1,
                    sats: 300_000,
                    paid: 300_000,
                }))
                .collect();
            let b = book(now, 3, &|_| {
                pair(5_100.0, 4_900.0, 300_000, u64::MAX - 10 * H)
            });
            let a = assess(&v, now);
            let a3 = assess3(&v, &b, now);
            assert!(a.price.is_some() && a3.price.is_some(), "{now}");
            assert!(published(&v, now).is_some() && published3(&v, &b, now).is_some());
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    /// A book from a hostile board, far larger than any board publishes, is cut to what a
    /// price reads, the same way every time; a board's own book is left as it is.
    #[test]
    fn a_book_is_cut_to_what_a_price_reads() {
        let now = 9_000 * H;
        let v = swaps_at(5_000.0, now - 96 * H, now, H);
        let honest = book(now, BOOK_HOURS, &|_| pair(5_100.0, 4_900.0, 300_000, 0));
        let mut same = honest.clone();
        assert_eq!(trim_book(&mut same, now), Trimmed::default());
        assert_eq!(same, honest);
        let started = std::time::Instant::now();
        let mut hostile = honest.clone();
        let flood: Vec<BookOffer> = (0..20_000)
            .map(|i| offer(Side::BuyGnr, 4_000.0 + i as f64, 200_000, 0))
            .collect();
        for h in [0, 1, now / H + 1, now / H + 500, u64::MAX] {
            hostile.samples.insert(h, flood.clone());
        }
        hostile.samples.insert(now / H, flood.clone());
        hostile.live = flood.clone();
        let mut cut = hostile.clone();
        let t = trim_book(&mut cut, now);
        assert_eq!(t.hours, 5);
        assert_eq!(t.offers, 2 * (flood.len() - BOOK_MAX_LIVE));
        assert_eq!(cut.samples.len(), honest.samples.len());
        assert!(cut.samples.values().all(|x| x.len() <= BOOK_MAX_LIVE));
        assert_eq!(cut.live.len(), BOOK_MAX_LIVE);
        let mut again = hostile.clone();
        trim_book(&mut again, now);
        assert_eq!(again, cut, "deterministic");
        assert!(assess3(&v, &cut, now).price.is_some());
        let mut far = hostile;
        trim_book(&mut far, u64::MAX);
        assert!(far.samples.len() <= BOOK_HOURS as usize + 1);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn integer_arithmetic_does_not_overflow_at_the_limits() {
        let now = u64::from(u32::MAX);
        let big = crate::board::MAX_OFFER_SATS;
        let v: Vec<Swap> = (0..20)
            .map(|i| Swap {
                at: now - i * 100,
                gnr: 1 + i,
                sats: big,
                paid: big,
            })
            .collect();
        let extreme = vec![
            BookOffer {
                side: Side::SellGnr,
                gnr: 1,
                sats: big,
                since: 0,
                taken: false,
            },
            BookOffer {
                side: Side::BuyGnr,
                gnr: 21_000_000 * 100_000_000,
                sats: BOOK_MIN_SATS,
                since: 0,
                taken: false,
            },
        ];
        let b = book(now, 200, &|_| extreme.clone());
        assert!(assess3(&v, &b, now).price.is_some());
        assert!(bounds(&extreme, now, Some(u128::MAX / 2)).is_some());
    }
}
