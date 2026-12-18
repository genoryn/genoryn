//! One local stop-limit sell, never a recurring order. Only a successful sync of
//! the active wallet can evaluate it. The board is a price source, not an
//! authorization source. The approved gross satoshi floor survives a bad quote.
use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroizing;

const TTL: u64 = 3600;
const FEE: u64 = krypton_wallet_core::DEFAULT_FEE;
const COIN: u128 = 100_000_000;
#[derive(Clone)]
struct Order {
    nonce: u64,
    armed_height: u64,
    wallet: String,
    fp: String,
    base: String,
    created: u64,
    started: Instant,
    gnr: u64,
    trigger: u64,
    floor: u64,
    first: Option<(u64, Instant)>,
}
impl Order {
    fn live(&self, t: u64) -> bool {
        self.started.elapsed().as_secs() < TTL && t >= self.created && t - self.created < TTL
    }
    fn acceptable(&self, p: &board::Part, fee: u64) -> bool {
        // Whole order at once. No substitution, fractional fill or fee-driven dust.
        p.gnr == self.gnr
            && u128::from(p.sats) * COIN >= u128::from(p.gnr) * u128::from(self.floor)
            && p.sats <= MAX_OFFER_SATS
            && p.sats >= 10_000
            && fee <= p.sats / 20
    }
    fn observe(&mut self, v: &Value, t: u64, local: Instant) -> bool {
        let Some(at) = signal(v, t, self.trigger, false, self.created) else {
            self.first = None;
            return false;
        };
        if let Some((f, start)) = self.first
            && at >= f
            && at - f <= 180
            && local.saturating_duration_since(start).as_secs() <= 180
        {
            return at - f >= 25 && local.saturating_duration_since(start).as_secs() >= 25;
        }
        self.first = Some((at, local));
        false
    }
}
static ORDER: Mutex<Option<Order>> = Mutex::new(None);
// Invalidates password checks still in progress when the user switches or locks.
static GENERATION: AtomicU64 = AtomicU64::new(0);
pub fn clear() {
    let mut lock = ORDER.lock();
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *lock = None;
}

// While funding and the trigger proof were checked, a lock, cancel or
// replacement could have taken effect. Consume the exact reviewed order once.
fn consume(pending: &mut Option<Order>, order: &Order, t: u64) -> bool {
    if !pending
        .as_ref()
        .is_some_and(|p| p.nonce == order.nonce && p.live(t))
    {
        return false;
    }
    *pending = None;
    true
}
pub fn view() -> Value {
    let mut lock = ORDER.lock();
    if let Some(o) = lock.as_ref() {
        if o.live(now()) {
            return json!({"order":o.nonce.to_string(),"wallet":o.wallet,"gnr":format_amount(o.gnr),"trigger":o.trigger,"floor":o.floor,"until":o.created+TTL,"checking":o.first.is_some()});
        }
        *lock = None;
    }
    Value::Null
}

// Both the reference and the completed-trade anchors must agree. A falling
// order book alone cannot trigger a sale. Require a new paid, claimed trade
// after activation, and check the public preimage before using its price.
fn signal(v: &Value, t: u64, trigger: u64, above: bool, after: u64) -> Option<u64> {
    let at = v["price_at"].as_u64()?;
    let m = &v["market"];
    let price = m["reference_price"].as_f64()?;
    let scaled = v["price_scaled"].as_str()?.parse::<u64>().ok()?;
    let zone = |p: f64| {
        p.is_finite()
            && p > 0.0
            && (if above {
                p > trigger as f64
            } else {
                p <= trigger as f64
            })
    };
    if at > t
        || t - at > 120
        || at <= after
        || m["status"] != "verified"
        || m["algorithm"] != krypton_swap::price::ALGORITHM_V31
        || !matches!(m["market_status"].as_str()?, "moderate" | "reliable")
        || m["volatile"] != false
        || m["quiet"] != false
        || m["verified"].as_u64()? < 3
        || m["freshness_secs"].as_u64()? > 600
        || m["priced"].as_u64()? < 3
        || m["price"].as_f64()? != price
        || price != scaled as f64 / 1e6
        || !zone(price)
        || !zone(m["anchor_price"].as_f64()?)
        || !zone(m["recent_price"].as_f64()?)
    {
        return None;
    }
    let x = v["recent"]
        .as_array()?
        .iter()
        .find(|x| x["verified"] == true)?;
    let trade = x["at"].as_u64()?;
    let g = x["gnr"].as_u64()?;
    let s = x["sats"].as_u64()?;
    let secret = hex::decode(x["claim"]["secret"].as_str()?).ok()?;
    if trade <= after
        || trade > at
        || t - trade > 600
        || g == 0
        || s == 0
        || s > MAX_OFFER_SATS
        || g > 2_100_000_000_000_000
        || x["paid_sats"].as_u64()?.min(s) < krypton_swap::price::RECENT_MIN_SATS
        || x["confirmations"].as_u64()? == 0
        || secret.len() != 32
        || hex::encode(Sha256::digest(secret)) != x["hash"].as_str()?
        || (u128::from(s) * COIN > u128::from(g) * u128::from(trigger)) != above
    {
        return None;
    }
    Some(at)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    Cancel {
        order: String,
    },
    Arm {
        wallet: String,
        gnr: String,
        trigger: u64,
        floor: u64,
        password: String,
    },
}
fn valid(g: u64, trigger: u64, floor: u64) -> bool {
    g > 2 * FEE
        && trigger > 0
        && trigger <= MAX_OFFER_SATS
        && floor <= trigger
        && floor * 100 >= trigger * 95
        && u128::from(g) * u128::from(floor) >= 10_000 * COIN
        && u128::from(g) * u128::from(trigger) <= u128::from(MAX_OFFER_SATS) * COIN
}
// Keep unattended sales isolated until end-to-end settlement has been
// rehearsed with funded test wallets. Normal user-confirmed swaps are separate.
fn allowed(network: Network) -> bool {
    network == Network::Devnet
}

fn command(app: &App, c: Change) -> Result<Value> {
    let (wallet, gnr, trigger, floor, password) = match c {
        Change::Arm {
            wallet,
            gnr,
            trigger,
            floor,
            password,
        } => (wallet, gnr, trigger, floor, password),
        Change::Cancel { order } => {
            let mut pending = ORDER.lock();
            ensure!(
                pending
                    .as_ref()
                    .is_some_and(|p| order == p.nonce.to_string()),
                "No pending stop. Check Your swaps."
            );
            GENERATION.fetch_add(1, Ordering::SeqCst);
            *pending = None;
            return Ok(Value::Null);
        }
    };
    let generation = GENERATION.load(Ordering::SeqCst);
    let pw = Zeroizing::new(password);
    ensure!(
        allowed(app.network),
        "Stop-limit sell is available only on Devnet"
    );
    let g = parse_amount(&gnr).context("Invalid GNR amount")?;
    ensure!(
        valid(g, trigger, floor),
        "Enter a floor within 5% below the stop and at least 10,000 sat in total."
    );
    ensure!(app.vault.active_id() == wallet, "Wallet changed");
    let path = app
        .vault
        .path(&app.dir, &wallet)
        .context("Wallet changed")?;
    crate::confirm_password_for_path(&path, &pw)?;
    drop(pw);
    let base = board_url(app);
    let snapshot = get(&base, "/v1/swap/market")?;
    let lock = app.wallet.lock();
    let w = lock.as_ref().context("Wallet locked")?;
    ensure!(
        path == w.path()
            && app.vault.locks_in(&wallet).is_some_and(|v| v > 0)
            && crate::swaps::inactive(app, Some(w)).is_none(),
        "Wallet changed or inactive"
    );
    ensure!(
        available(w).saturating_sub(selling_now(&load(w))) >= g.saturating_add(FEE),
        "Insufficient free GNR"
    );
    let created = now();
    ensure!(
        signal(&snapshot, created, trigger, true, 0).is_some(),
        "A fresh, verified market and recent trades above the stop are required."
    );
    let mut current = ORDER.lock();
    ensure!(
        current.as_ref().is_none_or(|o| !o.live(created))
            && GENERATION.load(Ordering::SeqCst) == generation,
        "Cancel your active stop first"
    );
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *current = Some(Order {
        nonce: rand::random(),
        armed_height: w.synced_height().context("Wallet changed or inactive")?,
        wallet,
        fp: crate::vault::fingerprint(w),
        base,
        gnr: g,
        trigger,
        floor,
        created,
        started: Instant::now(),
        first: None,
    });
    drop(current);
    Ok(view())
}
pub async fn change(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<Change>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    match blocking(move || command(&app, r)).await {
        Ok(v) => Json(json!({"stop":v})).into_response(),
        Err(e) => err(e),
    }
}

// The sync loop owns the active wallet lock. Never acquire the registry here.
// Cancellation can still win while the wallet fetches funding or price data.
pub fn tick(a: &App, w: &mut Wallet, src: &Multi) {
    if !allowed(a.network) || !allowed(w.network()) {
        return;
    }
    let (order, second) = {
        let mut lock = ORDER.lock();
        let Some(o) = lock.as_mut() else { return };
        if !o.live(now())
            || o.fp != crate::vault::fingerprint(w)
            || !a.vault.locks_in(&o.wallet).is_some_and(|v| v > 0)
            || o.base != board_url(a)
            || crate::swaps::inactive(a, Some(w)).is_some()
        {
            *lock = None;
            return;
        }
        let v = cached_market();
        if !o.observe(&v, now(), Instant::now()) {
            return;
        }
        (o.clone(), v["price_at"].as_u64().unwrap_or(0))
    };
    if let Err(x) = attempt(a, w, src, &order, second) {
        let mut lock = ORDER.lock();
        if lock.as_ref().is_some_and(|o| o.nonce == order.nonce) {
            *lock = None;
        }
        *a.last_error.lock() = format!("Stop ended. Check Your swaps. {x}");
    }
}
// Anchor the triggering fill to the active wallet's own verified chain, not a
// board-supplied tip, claim time or hash string. Amounts are private on GNR,
// so the independent gross limit is still required on the actual swap.
fn verify_claim(w: &Wallet, src: &Multi, v: &Value, armed_height: u64) -> Result<()> {
    let trade = v["recent"]
        .as_array()
        .and_then(|rows| rows.iter().find(|x| x["verified"] == true))
        .context("Signal changed")?;
    let c = &trade["claim"];
    let height = c["height"].as_u64().context("Signal changed")?;
    let (tip, hash) = w.verified_anchor().context("Signal changed")?;
    ensure!(
        height > armed_height && height <= tip && tip - height <= 100,
        "Signal changed"
    );
    let node = src.first()?;
    let header = node.header(tip)?;
    ensure!(
        header.height == tip && header.hash() == hash,
        "Signal changed"
    );
    let block = node.raw_block(height)?;
    ensure!(
        block.header.height == height
            && node.header_in(&block.header, &header)?
            && block.header.tx_root == krypton_core::types::tx_root(&block.txs),
        "Signal changed"
    );
    let found = block.txs.iter().any(|tx| {
        let Some(lock) = &tx.lock else { return false };
        let krypton_core::lock::LockMode::Claim { secret } = &lock.mode else {
            return false;
        };
        c["secret"] == hex::encode(secret)
            && trade["hash"] == hex::encode(lock.terms.hash)
            && c["txid"] == hex::encode(tx.txid())
    });
    ensure!(found, "Signal changed");
    Ok(())
}

fn attempt(a: &App, w: &mut Wallet, src: &Multi, o: &Order, second: u64) -> Result<()> {
    let backend = krypton_swap::btc::connect(&crate::swaps::backend_spec(a))?;
    let blocks = |h: u64| -> Result<Vec<krypton_core::types::Transaction>> {
        Ok(src.first()?.raw_block(h)?.txs)
    };
    let mut en = engine_for(a, w, src, backend.as_ref(), &blocks);
    let e = &mut en;
    let st = load(e.wallet);
    ensure!(
        available(e.wallet).saturating_sub(selling_now(&st)) >= o.gnr.saturating_add(FEE),
        "Insufficient GNR"
    );
    let listings = book(e, &o.base, &st)?;
    let want = board::Want::Gnr(o.gnr);
    let fee = e
        .btc
        .fee_rate()?
        .fee_vb(deposit::PAY_VSIZE)
        .context("Fee unavailable")?
        .to_sat()
        .max(500);
    let p = options_in(&listings, false, want)
        .into_iter()
        .filter(|(p, far)| !*far && o.acceptable(p, fee))
        .map(|x| x.0)
        .max_by_key(|p| p.sats)
        .context("No full bid within limits")?;
    let snapshot = get(&o.base, "/v1/swap/market")?;
    ensure!(
        signal(&snapshot, now(), o.trigger, false, o.created).is_some(),
        "Signal changed"
    );
    verify_claim(e.wallet, src, &snapshot, o.armed_height)?;
    let t = now();
    ensure!(
        signal(&snapshot, t, o.trigger, false, o.created).is_some_and(|v| v >= second
            && o.first.is_some_and(|(f, local)| v >= f.saturating_add(25)
                && v - f <= 180
                && (25..=180).contains(&local.elapsed().as_secs())))
            && o.live(t)
            && a.vault.locks_in(&o.wallet).is_some_and(|v| v > 0)
            && o.base == board_url(a),
        "Signal changed"
    );
    let mut q = QuickOrder {
        id: hex::encode(rand::random::<[u8; 8]>()),
        buying: false,
        want,
        limit: price_of(p.gnr, p.sats),
        created: t,
        takes: vec![],
        tried: vec![],
        status: "Stop-limit sell".into(),
        done: false,
        last_plan: t,
        picked: true,
    };
    // Consume before any action. picked=true prevents replacements, even on restart.
    {
        let mut lock = ORDER.lock();
        ensure!(consume(&mut lock, o, now()), "Stop cancelled");
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
    let (started, _) = start_parts(e, &o.base, &listings, &mut q, &[p]);
    ensure!(started == 1, "Bid no longer available");
    let mut st = load(e.wallet);
    st.quick.push(q);
    save(e.wallet, &st)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unattended_sales_are_devnet_only() {
        assert!(allowed(Network::Devnet));
        assert!(!allowed(Network::Mainnet));
        assert!(!allowed(Network::Testnet));
    }

    fn signal_at(t: u64) -> Value {
        json!({"price_at":t,"price_scaled":"280000000","market":{"algorithm":"gnr-price-3.1","status":"verified","market_status":"moderate",
 "volatile":false,"quiet":false,"verified":10,"freshness_secs":5,"priced":10,"price":280.0,
 "reference_price":280.0,"recent_price":280.0,"anchor_price":280.0},
 "recent":[{"at":t-5,"verified":true,"confirmations":2,"paid_sats":27900,"sats":28000,"gnr":10000000000u64,
 "claim":{"secret":hex::encode([1u8;32])},"hash":hex::encode(Sha256::digest([1u8;32]))}]})
    }
    fn sample() -> Order {
        Order {
            nonce: 1,
            armed_height: 100,
            wallet: "a".into(),
            base: "".into(),
            fp: "".into(),
            created: 900,
            started: Instant::now(),
            gnr: 10000000000,
            trigger: 280,
            floor: 270,
            first: None,
        }
    }
    #[test]
    fn cancellation_replacement_and_expiry_invalidate_inflight_work() {
        let o = sample();
        let mut pending = None;
        assert!(!consume(&mut pending, &o, 1000));
        pending = Some(o.clone());
        assert!(!consume(&mut pending, &o, 4500));
        let mut replacement = o.clone();
        replacement.nonce += 1;
        pending = Some(replacement.clone());
        assert!(!consume(&mut pending, &o, 1000));
        assert!(consume(&mut pending, &replacement, 1000));
        assert!(!consume(&mut pending, &replacement, 1000));
        assert!(pending.is_none());
    }

    #[test]
    fn market_evidence() {
        let v = signal_at(1000);
        assert!(signal(&v, 1000, 280, false, 900).is_some());
        assert!(signal(&v, 1000, 279, true, 0).is_some());
        assert!(signal(&v, 1000, 280, true, 0).is_none());
        assert!(signal(&v, 1000, 280, false, 996).is_none());
        assert!(signal(&v, 1121, 280, false, 900).is_none());
        assert!(signal(&v, 999, 280, false, 900).is_none());
        for (path, bad) in [
            ("/market/market_status", json!("low_confidence")),
            ("/market/volatile", json!(true)),
            ("/market/quiet", json!(true)),
            ("/market/status", json!("forming")),
            ("/market/anchor_price", json!(281)),
            ("/market/price", json!(281)),
            ("/market/recent_price", json!(281)),
            ("/price_scaled", json!("280000001")),
            ("/market/freshness_secs", json!(700)),
            ("/recent/0/paid_sats", json!(0)),
            ("/recent/0/paid_sats", json!(19_999)),
            ("/recent/0/gnr", json!(2_100_000_000_000_001u64)),
            ("/market/algorithm", json!("unknown")),
            ("/recent/0/verified", json!(false)),
            ("/recent/0/sats", json!(28100)),
            ("/recent/0/claim/secret", json!("01")),
            ("/recent/0/hash", json!("bad")),
        ] {
            let mut snapshot = v.clone();
            *snapshot.pointer_mut(path).unwrap() = bad;
            assert!(signal(&snapshot, 1000, 280, false, 900).is_none(), "{path}");
        }
    }
    #[test]
    fn exact_limits() {
        let o = sample();
        assert!(valid(o.gnr, o.trigger, o.floor));
        assert!(!valid(o.gnr, o.trigger, 265));
        assert!(!valid(u64::MAX, u64::MAX, u64::MAX));
        let mut p = board::Part {
            id: "x".into(),
            gnr: o.gnr,
            sats: 27000,
        };
        assert!(o.acceptable(&p, 1350));
        assert!(!o.acceptable(&p, 1351));
        p.sats -= 1;
        assert!(!o.acceptable(&p, 500));
        p.gnr -= 1;
        p.sats += 100;
        assert!(!o.acceptable(&p, 500));
    }
    #[test]
    fn two_fresh_observations() {
        let mut o = sample();
        let t = Instant::now();
        let at = |n| t + Duration::from_secs(n);
        assert!(!o.observe(&signal_at(1000), 1000, t));
        assert!(!o.observe(&signal_at(1000), 1040, at(40)));
        assert!(!o.observe(&Value::Null, 1040, at(40)));
        assert!(!o.observe(&signal_at(1050), 1050, at(50)));
        assert!(!o.observe(&signal_at(1080), 1080, at(51)));
        assert!(o.observe(&signal_at(1080), 1080, at(80)));
        assert!(!o.observe(&signal_at(1090), 1090, at(231)));
        assert!(!o.live(899));
        assert!(!o.live(4500));
    }
}
