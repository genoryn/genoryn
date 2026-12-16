//! macOS source selection. One wallet, one verifier and one encrypted payment
//! journal. An RPC endpoint is chosen before an operation and never retried
//! against another endpoint in the middle of a write.
use super::{App, NodeClient, Wallet, node, proxied};
use anyhow::{Result, ensure};
use krypton_core::{Hash32, Network};
use krypton_light::client::{NodeInfo, PublicReads};
use parking_lot::Mutex;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
static GENERATION: AtomicU64 = AtomicU64::new(0);
use std::time::Duration;

pub type Anchor = (u64, Hash32);
static PUBLIC: Mutex<Option<Arc<PublicReads>>> = Mutex::new(None);

pub fn clear() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    PUBLIC.lock().take();
    node::forget();
}

pub fn public(c: NodeClient) -> NodeClient {
    let generation = GENERATION.load(Ordering::Acquire);
    c.share_public(PUBLIC.lock().get_or_insert_with(Arc::default).clone())
        .guard_route(move || generation == GENERATION.load(Ordering::Acquire))
}

/// Avoid waiting behind an active scan. Only a completed wallet view can
/// supply its last verified anchor while the verifier is busy.
pub fn anchor(app: &App) -> Option<Anchor> {
    if let Some(w) = app.wallet.try_lock() {
        return w.as_ref()?.verified_anchor();
    }
    let reg = app.vault.reg.try_lock()?;
    let fp = &reg.get(&reg.active)?.fp;
    let views = crate::views().try_lock()?;
    let view = views.get(fp)?;
    Some((
        view["synced_height"].as_u64()?,
        hex::decode(view["verified_hash"].as_str()?)
            .ok()?
            .try_into()
            .ok()?,
    ))
}

pub fn valid_network(network: Network, info: &NodeInfo) -> bool {
    info.network == network.as_str()
        && info.genesis
            == hex::encode(krypton_core::consensus::genesis_block(&network.params()).hash())
}

pub fn ready(network: Network, info: &NodeInfo, verified: Option<Anchor>) -> bool {
    valid_network(network, info)
        && verified.is_some_and(|(h, hash)| h == info.height && hex::encode(hash) == info.tip)
}

/// Check the actual verified hash, not merely the reported height. For an
/// advanced node, require an inclusion proof against that node's tip too.
/// The wallet still independently verifies every subsequent header and proof.
pub fn matches(
    network: Network,
    c: &NodeClient,
    info: &NodeInfo,
    verified: Anchor,
    target: u64,
) -> bool {
    let (height, hash) = verified;
    if !valid_network(network, info) || info.height < height.max(target) {
        return false;
    }
    if height == info.height {
        return hex::encode(hash) == info.tip;
    }
    let Ok(block) = c.header(height) else {
        return false;
    };
    if block.height != height || block.hash() != hash {
        return false;
    }
    let Ok(tip) = c.header(info.height) else {
        return false;
    };
    tip.height == info.height
        && hex::encode(tip.hash()) == info.tip
        && c.header_in(&block, &tip).unwrap_or(false)
}

pub fn agrees(network: Network, c: &NodeClient, info: &NodeInfo, a: Anchor, o: &node::Own) -> bool {
    // A public height cannot authorize a switch. If the two nodes disagree
    // beyond the wallet's anchor, wait for the reference branch to agree.
    let Some(reference) = o.reference else {
        return false;
    };
    let target = o.network.unwrap_or(0);
    matches(network, c, info, a, target)
        && (a == reference || matches(network, c, info, reference, target))
}

pub fn eligible(app: &App, o: &node::Own) -> bool {
    o.synced
        && o.answers
        && o.running
        && o.anchor.is_some()
        && o.checked
            .is_some_and(|t| t.elapsed() < Duration::from_secs(25))
        && o.anchor == anchor(app)
        && !proxied(&app.settings.lock())
        && node::WANTED.load(std::sync::atomic::Ordering::Acquire)
}

/// A health check is cheap on loopback. It is never served from a public cache.
pub fn local(app: &App) -> Option<NodeClient> {
    let generation = GENERATION.load(Ordering::Acquire);
    let o = node::own();
    if !eligible(app, &o) {
        return None;
    }
    let a = o.anchor?;
    let c = NodeClient::quick(&app.local_node()).ok()?;
    if !node::running(app)
        || !c
            .info()
            .is_ok_and(|info| agrees(app.network, &c, &info, a, &o))
    {
        node::forget();
        return None;
    }
    if !eligible(app, &o) {
        return None;
    }
    Some(
        NodeClient::new(&app.local_node())
            .ok()?
            .guard_route(move || {
                generation == GENERATION.load(Ordering::Acquire)
                    && !crate::proxy::active()
                    && node::WANTED.load(Ordering::Acquire)
                    && node::synced()
            }),
    )
}

/// Claim a confirmation before creating a proof. A transport failure might
/// mean the first submission succeeded. A repeated request must never rebuild it.
pub fn claim(w: &mut Wallet, address: &str, intent: &str) -> Result<()> {
    ensure!(
        address == w.address().encode(),
        "wallet changed, review the payment again"
    );
    ensure!(
        intent.len() == 32
            && intent
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "invalid payment confirmation"
    );
    let key = "macos.confirmed-payments.v1";
    let mut claims = match w.app_data(key) {
        Some(v) => v
            .as_array()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("invalid payment journal"))?,
        None => vec![],
    };
    ensure!(
        !claims.iter().any(|v| v.as_str() == Some(intent)),
        "payment already requested, check History"
    );
    claims.push(json!(intent));
    w.set_app_data(key, json!(claims))
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_crypto::kdf::Argon2Params;
    #[test]
    fn devnet_confirmation_survives_a_lost_reply_and_reopen() {
        let phrase = crate::keys::new_mnemonic();
        let (mut w, file) = Wallet::create_in_memory(
            "devnet example password",
            &phrase,
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        let addr = w.address().encode();
        let intent = "1b1c1d1e1f202122232425262728292a";
        assert!(claim(&mut w, "different wallet", intent).is_err());
        claim(&mut w, &addr, intent).unwrap();
        assert!(claim(&mut w, &addr, intent).is_err());
        let (mut reopened, _) =
            Wallet::open_bytes(&file.bytes(), "devnet example password").unwrap();
        assert!(claim(&mut reopened, &addr, intent).is_err());
    }
    #[test]
    fn devnet_same_height_wrong_fork_and_lag_do_not_qualify() {
        let net = Network::Devnet;
        let hash = krypton_core::consensus::genesis_block(&net.params()).hash();
        let mut info: NodeInfo = serde_json::from_value(json!({
           "network":"devnet","chain_id":"","version":"test","height":0,
           "tip":hex::encode(hash),"genesis":hex::encode(hash),"difficulty":"1",
           "supply":0,"peers":0,"mempool":0
        }))
        .unwrap();
        let c = NodeClient::quick("http://127.0.0.1:1").unwrap();
        assert!(matches(net, &c, &info, (0, hash), 0));
        let mut o = node::Own {
            reference: Some((0, [0; 32])),
            ..Default::default()
        };
        assert!(!agrees(net, &c, &info, (0, hash), &o));
        o.reference = Some((0, hash));
        assert!(agrees(net, &c, &info, (0, hash), &o));
        assert!(!matches(net, &c, &info, (0, hash), 1));
        assert!(!matches(net, &c, &info, (1, hash), 0));
        assert!(!ready(net, &info, None));
        info.tip = hex::encode([0; 32]);
        assert!(!matches(net, &c, &info, (0, hash), 0));
        assert!(!ready(net, &info, Some((0, hash))));
        assert!(!valid_network(Network::Mainnet, &info));
    }
}

/// Public display data only. Trade execution always requests fresh quotes.
#[derive(Default)]
struct Quote {
    generation: u64,
    until: Option<std::time::Instant>,
    value: Option<serde_json::Value>,
    failures: u32,
}
pub fn display(
    path: &str,
    fetch: impl FnOnce() -> Result<serde_json::Value>,
) -> Result<serde_json::Value> {
    use std::sync::OnceLock;
    use std::time::Instant;
    static BOOK: OnceLock<Mutex<Quote>> = OnceLock::new();
    static MARKET: OnceLock<Mutex<Quote>> = OnceLock::new();
    static USD: OnceLock<Mutex<Quote>> = OnceLock::new();
    let (slot, ttl) = match path {
        "/v1/swap/offers" => (&BOOK, 2),
        "/v1/swap/market" => (&MARKET, 2),
        "/v1/btc-price" => (&USD, 60),
        _ => anyhow::bail!("not a public quote"),
    };
    let epoch = GENERATION.load(Ordering::Acquire);
    let mut q = slot.get_or_init(Default::default).lock();
    if q.generation != epoch {
        *q = Quote {
            generation: epoch,
            ..Default::default()
        };
    }
    if q.until.is_some_and(|until| Instant::now() < until) {
        return q
            .value
            .clone()
            .ok_or_else(|| anyhow::anyhow!("waiting to retry the market"));
    }
    let response = fetch();
    ensure!(
        GENERATION.load(Ordering::Acquire) == epoch,
        "privacy route changed"
    );
    q.value = None;
    match response {
        Ok(value) => {
            q.failures = 0;
            q.until = Some(Instant::now() + Duration::from_secs(ttl));
            q.value = Some(value.clone());
            Ok(value)
        }
        Err(e) => {
            q.failures = (q.failures + 1).min(6);
            q.until = Some(Instant::now() + Duration::from_secs((1 << q.failures).min(60)));
            Err(e)
        }
    }
}
