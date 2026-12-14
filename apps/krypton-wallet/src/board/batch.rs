//! A wallet-only review of a whole side of the book. Each leg remains an
//! ordinary, independent full-offer swap. No price substitution or auto-refill.
use super::*;
use std::collections::HashSet;
use std::path::PathBuf;
use zeroize::Zeroizing;

const VALID: Duration = Duration::from_secs(120);
const FEE: u64 = krypton_wallet_core::DEFAULT_FEE;
static REVIEW: Mutex<Option<Review>> = Mutex::new(None);
static RUNNING: Mutex<()> = Mutex::new(());

struct Review {
    token: String,
    created: Instant,
    wallet: String,
    path: PathBuf,
    address: String,
    base: String,
    side: Side,
    orders: Vec<Offer>,
    fee: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    side: Side,
    wallet: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    token: String,
    password: String,
}

#[derive(Debug, PartialEq)]
struct Totals {
    gnr: u64,
    sats: u64,
    btc_fee: u64,
    gnr_fee: u64,
    btc_net: u64,
    gnr_net: u64,
}

fn totals(side: Side, orders: &[Offer], fee: u64) -> Option<Totals> {
    let (gnr, sats) = orders.iter().try_fold((0u64, 0u64), |(g, s), o| {
        if o.side != side || o.gnr <= 2 * FEE || o.sats <= fee {
            return None;
        }
        Some((g.checked_add(o.gnr)?, s.checked_add(o.sats)?))
    })?;
    let btc_fee = fee.checked_mul(orders.len() as u64)?;
    let gnr_fee = FEE.checked_mul(orders.len() as u64)?;
    let (btc_net, gnr_net) = match side {
        Side::SellGnr => (sats.checked_add(btc_fee)?, gnr.checked_sub(gnr_fee)?),
        Side::BuyGnr => (sats.checked_sub(btc_fee)?, gnr.checked_add(gnr_fee)?),
    };
    Some(Totals {
        gnr,
        sats,
        btc_fee,
        gnr_fee,
        btc_net,
        gnr_net,
    })
}

// Exclude every copy of a duplicated ID, including a duplicate on the other side.
fn eligible(raw: &Value, side: Side, st: &State, net: &str, btc: &str, t: u64) -> Vec<Offer> {
    let mut seen = HashSet::new();
    let mut blocked: HashSet<&str> = st
        .offers
        .iter()
        .map(|x| x.offer.id.as_str())
        .chain(
            st.takes
                .iter()
                .filter(|x| !x.gone)
                .map(|x| x.offer.id.as_str()),
        )
        .collect();
    let rows = raw["offers"].as_array().into_iter().flatten();
    for id in rows.clone().filter_map(|o| o["id"].as_str()) {
        if !seen.insert(id) {
            blocked.insert(id);
        }
    }
    let funding = match side {
        Side::SellGnr => "backed",
        Side::BuyGnr => "deposited",
    };
    rows.filter(|o| o["online"] == true && o[funding] == true)
        .filter_map(|o| serde_json::from_value::<Offer>(o.clone()).ok())
        .filter(|o| {
            o.side == side
                && o.btc_network == btc
                && !blocked.contains(o.id.as_str())
                && o.expires > t.saturating_add(900)
                && o.validate(net, t).is_ok()
        })
        .collect()
}

fn guarded(mut orders: Vec<Offer>, side: Side, m: &Value) -> Vec<Offer> {
    let prices: Vec<_> = orders.iter().map(Offer::price).collect();
    let limit = quick::guard_limit(side, market_price(m), &prices, quick::guard_band(m));
    orders.retain(|o| quick::near(side, o.price(), limit));
    orders.sort_by(|a, b| {
        let by_price =
            (u128::from(a.sats) * u128::from(b.gnr)).cmp(&(u128::from(b.sats) * u128::from(a.gnr)));
        (if side == Side::SellGnr {
            by_price
        } else {
            by_price.reverse()
        })
        .then(a.id.cmp(&b.id))
    });
    orders
}

fn funds(e: &Engine<'_, Multi>, st: &State, side: Side, total: &Totals) -> Result<bool> {
    if side == Side::SellGnr {
        let b = quick::balance(e, st)?;
        Ok(b.confirmed.saturating_sub(b.committed) >= total.btc_net)
    } else {
        Ok(available(e.wallet).saturating_sub(selling_now(st)) >= total.gnr_net)
    }
}

fn book(base: &str) -> Result<(Value, Value)> {
    let raw = get(base, "/v1/swap/offers")?;
    let m = get(base, "/v1/swap/market")?["market"].take();
    ensure!(
        m.is_object() && !quick::paused(&m),
        "Market unavailable or volatile"
    );
    Ok((raw, m))
}

fn plan(e: &Engine<'_, Multi>, st: &State, raw: &Value, m: &Value, side: Side) -> Vec<Offer> {
    guarded(
        eligible(
            raw,
            side,
            st,
            e.wallet.network().as_str(),
            e.btc_network.to_core_arg(),
            now(),
        ),
        side,
        m,
    )
}

fn make_review(app: &App, r: Preview) -> Result<Value> {
    let base = board_url(app);
    let (raw, m) = book(&base)?;
    with_engine(app, true, |e, url| {
        ensure!(
            url == base
                && r.wallet == app.vault.active_id()
                && e.wallet.path() == app.wallet_path(),
            "Wallet changed"
        );
        let st = load(e.wallet);
        let mut orders = plan(e, &st, &raw, &m, r.side);
        if orders.is_empty() {
            return Ok(json!({"count":0}));
        }
        let fee = quick::btc_fee(e);
        orders.retain(|o| o.sats > fee && o.gnr > 2 * FEE);
        if orders.is_empty() {
            return Ok(json!({"count":0}));
        }
        let total = totals(r.side, &orders, fee).context("Invalid offer total")?;
        let can = funds(e, &st, r.side, &total)?;
        let token = hex::encode(rand::random::<[u8; 24]>());
        let count = orders.len();
        let listed = raw["offers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["side"] == json!(r.side))
            .count();
        let rows: Vec<_> = orders.iter().map(|o|json!({
            "id": o.id, "gnr": format_amount(o.gnr), "btc": btc_text(o.sats), "price":o.price()
        })).collect();
        let result = json!({"count": count, "excluded":listed.saturating_sub(count), "can":can, "rows":rows,
            "gnr":format_amount(total.gnr), "btc":btc_text(total.sats),
            "btc_fee":btc_text(total.btc_fee), "gnr_fee":format_amount(total.gnr_fee),
            "btc_net":btc_text(total.btc_net), "gnr_net":format_amount(total.gnr_net),
            "token":if can {Some(&token)} else {None}});
        if can {
            *REVIEW.lock() = Some(Review {
                token,
                created: Instant::now(),
                wallet: r.wallet,
                path: e.wallet.path().to_owned(),
                address: e.wallet.address().encode(),
                base,
                side: r.side,
                orders,
                fee,
            });
        }
        Ok(result)
    })
}

pub async fn preview(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<Preview>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    match blocking(move || make_review(&app, r)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

fn consume(slot: &mut Option<Review>, token: &str) -> Result<Review> {
    ensure!(
        slot.as_ref()
            .is_some_and(|v| v.token == token && v.created.elapsed() < VALID),
        "Review expired"
    );
    slot.take().context("Review expired")
}

fn check_leg(q: &Review, app: &App, e: &Engine<'_, Multi>, base: &str) -> Result<()> {
    ensure!(
        q.created.elapsed() < VALID
            && q.base == base
            && q.wallet == app.vault.active_id()
            && q.path == e.wallet.path()
            && q.address == e.wallet.address().encode(),
        "Review expired"
    );
    Ok(())
}

fn start_in_order(orders: &[Offer], mut submit: impl FnMut(&Offer) -> Result<()>) -> usize {
    let mut started = 0;
    for order in orders {
        // Delivery may be uncertain after a transport error. Never retry automatically.
        if submit(order).is_err() {
            break;
        }
        started += 1;
    }
    started
}

fn execute(app: &App, r: Confirm) -> Result<Value> {
    let password = Zeroizing::new(r.password);
    let _guard = RUNNING.try_lock().context("Order already running")?;
    let q = consume(&mut REVIEW.lock(), &r.token)?;
    ensure!(
        q.wallet == app.vault.active_id() && q.path == app.wallet_path(),
        "Wallet changed"
    );
    crate::confirm_password_for_path(&q.path, &password)?;
    drop(password);
    // Revalidate the entire review before starting anything. Later checks
    // may drop a leg but must never add a new one or change a confirmed price.
    let (raw, m) = book(&q.base)?;
    with_engine(app, true, |e, base| {
        check_leg(&q, app, e, base)?;
        let st = load(e.wallet);
        let live = plan(e, &st, &raw, &m, q.side);
        ensure!(q.orders.iter().all(|o| live.contains(o)), "Offers changed");
        let t = totals(q.side, &q.orders, q.fee).context("Invalid offer total")?;
        ensure!(
            quick::btc_fee(e) <= q.fee && funds(e, &st, q.side, &t)?,
            "Fees or available balance changed"
        );
        Ok(())
    })?;
    let started = start_in_order(&q.orders, |order| {
        ensure!(!crate::vault::expired(app, &q.wallet), "Wallet locked");
        let (raw, m) = book(&q.base)?;
        with_engine(app, true, |e, base| {
            check_leg(&q, app, e, base)?;
            let live = plan(e, &load(e.wallet), &raw, &m, q.side);
            ensure!(
                live.contains(order) && quick::btc_fee(e) <= q.fee,
                "Offers changed"
            );
            let row = raw["offers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["id"] == order.id)
                .context("Offer unavailable")?;
            let address = e.deposit_address(deposit::BALANCE).to_string();
            check_leg(&q, app, e, base)?;
            take_listed(e, base, row, &address, None, None)?;
            Ok(())
        })
    });
    Ok(json!({"started":started,"count":q.orders.len()}))
}

pub async fn start(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<Confirm>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    match blocking(move || execute(&app, r)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Side::{BuyGnr, SellGnr};

    fn offer(side: Side, sats: u64) -> Offer {
        Offer {
            id: "ab".repeat(16),
            network: "devnet".into(),
            btc_network: "regtest".into(),
            side,
            gnr: 100_000_000,
            sats,
            key: hex::encode(offer_key(&[1; 64], 1).public().to_bytes()),
            expires: 2_000,
            cancel: board::cancel_hash(&[2; 32]),
            nonce: 0,
        }
    }

    #[test]
    fn buyer_pays_bitcoin_and_seller_receives_it_after_fees() {
        for side in [SellGnr, BuyGnr] {
            let rows = [offer(side, 20_000), offer(side, 30_000)];
            let t = totals(side, &rows, 300).expect("valid total");
            assert_eq!(
                (t.sats, t.gnr, t.btc_fee, t.gnr_fee),
                (50_000, 200_000_000, 600, 2 * FEE)
            );
            assert_eq!(
                (t.btc_net, t.gnr_net),
                if side == SellGnr {
                    (50_600, t.gnr - 2 * FEE)
                } else {
                    (49_400, t.gnr + 2 * FEE)
                }
            );
        }
    }

    #[test]
    fn reject_overflow_dust_and_mixed_sides() {
        let o = offer(SellGnr, u64::MAX);
        assert!(totals(SellGnr, std::slice::from_ref(&o), 1).is_none());
        assert!(totals(SellGnr, &[o.clone(), o], 0).is_none());
        assert!(totals(SellGnr, &[offer(BuyGnr, 20_000)], 300).is_none());
        assert!(totals(SellGnr, &[offer(SellGnr, 20_000)], 20_000).is_none());
    }

    #[test]
    fn funded_online_unique_and_unchanged_only() {
        let mut o = offer(BuyGnr, 20_000);
        o.seal_pow();
        let mut row = json!(o);
        row["online"] = json!(true);
        row["deposited"] = json!(true);
        let pick = |rows: Value, t| {
            eligible(
                &json!({"offers":rows}),
                BuyGnr,
                &State::default(),
                "devnet",
                "regtest",
                t,
            )
        };
        let live = pick(json!([row]), 1000);
        assert_eq!(live, std::slice::from_ref(&o));
        o.sats += 1;
        assert!(!live.contains(&o));
        assert!(pick(json!([row, row]), 1000).is_empty());
        assert!(pick(json!([row]), 1100).is_empty());
        for field in ["online", "deposited", "btc_network", "network"] {
            let mut invalid = row.clone();
            invalid[field] = json!(false);
            assert!(pick(json!([invalid]), 1000).is_empty());
        }
    }

    #[test]
    fn best_price_first_and_extreme_prices_excluded() {
        for side in [SellGnr, BuyGnr] {
            let far = if side == SellGnr { 90_000 } else { 10_000 };
            let rows = [20_001, far, 20_000].map(|s| offer(side, s));
            let plan = guarded(rows.to_vec(), side, &json!({}));
            assert_eq!(plan.len(), 2);
            assert_eq!(plan[0].sats, if side == SellGnr { 20_000 } else { 20_001 });
        }
    }

    #[test]
    fn cannot_replay_or_submit_a_stale_review() {
        let mk = |created| {
            Some(Review {
                token: "ok".into(),
                created,
                wallet: "demo".into(),
                path: PathBuf::new(),
                address: String::new(),
                base: String::new(),
                side: BuyGnr,
                orders: vec![],
                fee: 300,
            })
        };
        let mut slot = mk(Instant::now());
        assert!(consume(&mut slot, "different").is_err());
        assert!(consume(&mut slot, "ok").is_ok());
        assert!(consume(&mut slot, "ok").is_err());
        assert!(consume(&mut mk(Instant::now() - VALID), "ok").is_err());
    }

    #[test]
    fn stops_on_first_error_without_retries() {
        let rows = [20_000, 20_001, 20_002].map(|s| offer(SellGnr, s));
        let mut seen = vec![];
        let n = start_in_order(&rows, |o| {
            seen.push(o.sats);
            ensure!(o.sats != 20_001, "changed");
            Ok(())
        });
        assert_eq!(n, 1);
        assert_eq!(seen, [20_000, 20_001]);
        assert_eq!(start_in_order(&rows, |_| Ok(())), 3);
    }
}
