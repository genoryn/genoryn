//! Atomic swaps: the requests of the Swap tab and the background round that advances
//! every swap of the active wallet. The desktop's `swaps.rs`.

use super::{Cx, ExchangeWallet, Settings, backend_spec, board, btc_network, publish_targets};
use anyhow::{Context, Result, anyhow, bail};
use krypton_core::emission::{format_amount, parse_amount};
use krypton_core::types::Transaction;
use krypton_swap::Timing;
use krypton_swap::bitcoin::{Amount, Denomination};
use krypton_swap::btc::{is_local_http, is_local_rpc, is_remote_https};
use krypton_swap::engine::{self, Stage, Swap};
use krypton_wallet_core::Wallet;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;

fn view(s: &Swap, via_board: bool) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if via_board {
        v["code"] = Value::Null;
        v["via_board"] = json!(true);
        let st = match (s.stage, s.gnr_first()) {
            (Stage::Requested, _) => {
                Some("Request sent through the board; waiting for the seller's answer.")
            }
            (Stage::Accepted, false) => {
                Some("Accepted through the board; waiting for the buyer's bitcoin deposit.")
            }
            (Stage::Deposited, false) if s.role == engine::Role::BtcSeller => {
                Some("Deposit seen; the seller is told through the board and locks the GNR next.")
            }
            _ => None,
        };
        if let Some(t) = st {
            v["status"] = json!(t);
        }
    }
    v["gnr_text"] = json!(format_amount(s.gnr));
    v["btc_text"] = json!(Amount::from_sat(s.sats).to_string_in(Denomination::Bitcoin));
    v["receive_text"] = json!(match s.role {
        engine::Role::BtcSeller =>
            format!("{} GNR", format_amount(s.gnr.saturating_sub(s.claim_fee))),
        engine::Role::GnrSeller => format!(
            "{} BTC",
            Amount::from_sat(s.sats).to_string_in(Denomination::Bitcoin)
        ),
    });
    let pay_now = !s.gnr_first()
        || s.role != engine::Role::BtcSeller
        || !matches!(s.stage, Stage::Requested | Stage::Accepted);
    v["htlc_address"] = json!(
        s.htlc_address()
            .ok()
            .filter(|_| pay_now)
            .map(|a| a.to_string())
    );
    v["gnr_first"] = json!(s.gnr_first());
    v["auto_pay"] = json!(s.fund.is_some());
    v["pay_in"] = json!(
        s.pay_by
            .map(|p| p.saturating_sub(krypton_light::clock::now()))
    );
    v["finished"] = json!(s.stage.finished());
    v["cancellable"] = json!(s.cancellable());
    if s.cancellable() {
        let grace = if s.role == engine::Role::GnrSeller {
            3600
        } else {
            0
        };
        let end = s.created + engine::DEPOSIT_TIMEOUT_SECS + grace;
        v["expires_in"] = json!(end.saturating_sub(krypton_light::clock::now()));
    }
    v
}

pub async fn list<X: ExchangeWallet>(x: &X) -> Result<Value> {
    let s = super::settings(x).await;
    let net = x.network();
    let snapshot = x.with_wallet(|w| {
        let swaps = engine::load(w);
        Ok((
            swaps.clone(),
            board::linked_ids(w),
            board::gone_ids(w),
            board::mirrored(w),
            w.synced_height().unwrap_or(0),
            engine::elsewhere(w, &swaps),
        ))
    });
    let (swaps, linked, gone, (mirrored, mirrored_sells), tip, stray) =
        snapshot.unwrap_or_default();
    let at = net.params().lock_height;
    let why = (tip.saturating_add(1) < at).then(|| {
        if at == u64::MAX {
            format!(
                "Atomic swaps need a GNR network upgrade that has not been scheduled on {} yet. They already run on devnet for testing.",
                net.as_str()
            )
        } else {
            format!("Atomic swaps activate at block {at}.")
        }
    });
    let elsewhere: Vec<Value> = stray
        .into_iter()
        .filter(|l| !mirrored_sells.contains(&l.swap))
        .map(|l| {
            json!({
                "gnr_text": format_amount(l.value),
                "height": l.height,
                "refund_height": l.refund_height,
                "blocks_left": l.refund_height.saturating_sub(tip + 1),
                "backstop_height": l.refund_height.saturating_add(engine::ELSEWHERE_REFUND_DELAY),
                "refunding": l.refunding,
            })
        })
        .collect();
    let mut list: Vec<Value> = swaps
        .iter()
        .map(|s| {
            let mut v = view(s, linked.contains(&s.id));
            let late = s.created + engine::DEPOSIT_TIMEOUT_SECS + 3600 < krypton_light::clock::now();
            if (gone.contains(&s.id) || late)
                && s.role == engine::Role::GnrSeller
                && s.stage == Stage::Locked
                && s.deposit.is_none()
                && let Some(h) = s.gnr_refund_height
            {
                v["peer_gone"] = json!(true);
                v["status"] = json!(format!(
                    "The buyer cancelled or did not pay in time. Nothing was paid. Your GNR is safe: it comes back to you by itself at block {h}, in about {} blocks (roughly {} hours). Nothing needs doing; keep the wallet running then.",
                    h.saturating_sub(tip + 1),
                    h.saturating_sub(tip + 1) / 60 + 1
                ));
            }
            v
        })
        .collect();
    list.reverse();
    let bn = btc_network(net, &s);
    Ok(json!({
        "elsewhere": elsewhere,
        "mirrored": mirrored,
        "active": why.is_none(),
        "reason": why,
        "btc_network": bn.to_core_arg(),
        "btc_backend": super::masked(&backend_spec(net, &s)),
        "timing": format!("{:?}", Timing::for_network(bn)),
        "swaps": list,
    }))
}

#[derive(Deserialize)]
pub struct RequestReq {
    gnr: String,
    btc: String,
    #[serde(default)]
    password: String,
}

pub async fn request<X: ExchangeWallet>(cx: &Cx<'_, X>, r: RequestReq) -> Result<Value> {
    board::confirm(cx, &r.password).await?;
    let gnr = parse_amount(&r.gnr).context("invalid GNR amount")?;
    let sats = Amount::from_str_in(r.btc.trim(), Denomination::Bitcoin)
        .map_err(|e| anyhow!("invalid BTC amount: {e}"))?
        .to_sat();
    cx.require_active()?;
    let s = board::request_from_balance(cx, gnr, sats).await?;
    Ok(view(&s, false))
}

#[derive(Deserialize)]
pub struct CodeReq {
    code: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    password: String,
}

#[derive(Deserialize)]
pub struct IdReq {
    id: String,
}

pub async fn cancel<X: ExchangeWallet>(cx: &Cx<'_, X>, r: IdReq) -> Result<Value> {
    cx.w(|_| Ok(()))?;
    cx.require_active()?;
    let s = cx
        .run(|e| e.cancel(&r.id, "Cancelled by you. Nothing was locked."))
        .await?;
    Ok(view(&s, false))
}

pub fn decode(r: CodeReq) -> Result<Value> {
    let m = engine::Msg::decode(&r.code)?;
    let mut v = serde_json::to_value(&m).unwrap_or_default();
    if let engine::Msg::Request2 {
        gnr,
        sats,
        claim_fee,
        ..
    }
    | engine::Msg::Request {
        gnr,
        sats,
        claim_fee,
        ..
    } = &m
    {
        v["gnr_text"] = json!(format_amount(*gnr));
        v["btc_text"] = json!(Amount::from_sat(*sats).to_string_in(Denomination::Bitcoin));
        v["fee_text"] = json!(format_amount(*claim_fee));
    }
    Ok(v)
}

pub async fn accept<X: ExchangeWallet>(cx: &Cx<'_, X>, r: CodeReq) -> Result<Value> {
    board::confirm(cx, &r.password).await?;
    let addr = r.address.clone().unwrap_or_default();
    cx.require_active()?;
    let s = board::accept_shown(cx, &r.code, &addr).await?;
    Ok(view(&s, false))
}

pub async fn receive<X: ExchangeWallet>(cx: &Cx<'_, X>, r: CodeReq) -> Result<Value> {
    cx.w(|_| Ok(()))?;
    cx.require_active()?;
    let s = cx.run(|e| e.receive(&r.code)).await?;
    let _ = cx.run(|e| e.step(&[])).await;
    Ok(view(&s, false))
}

#[derive(Deserialize)]
pub struct SettingsReq {
    backend: String,
    #[serde(default)]
    network: Option<String>,
    #[serde(default)]
    password: String,
}

impl Drop for SettingsReq {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// The Bitcoin connection: an Esplora API over https (or on this computer), or a Bitcoin
/// Core node on this computer. Empty = the default for the network.
pub async fn settings<X: ExchangeWallet>(cx: &Cx<'_, X>, r: SettingsReq) -> Result<Value> {
    let b = r.backend.trim().to_string();
    let ok = b.is_empty()
        || b.strip_prefix("esplora:")
            .is_some_and(|u| is_remote_https(u) || is_local_http(u))
        || b.strip_prefix("rpc:").is_some_and(is_local_rpc);
    if !ok || b.len() > 300 || b.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!(
            "use esplora:https://… or a node on this computer (rpc:http://user:pass@127.0.0.1:8332)"
        );
    }
    let net = r
        .network
        .as_deref()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if let Some(n) = &net
        && krypton_swap::bitcoin::Network::from_core_arg(n).is_err()
    {
        bail!("Bitcoin network: main, signet, testnet4 or regtest");
    }
    if net
        .as_deref()
        .and_then(|n| krypton_swap::bitcoin::Network::from_core_arg(n).ok())
        == Some(krypton_swap::bitcoin::Network::Bitcoin)
        && cx.x.network() != krypton_core::Network::Mainnet
    {
        bail!("real bitcoin trades against mainnet GNR only");
    }
    let old = super::settings(cx.x).await;
    // The connection as it was shown (its password masked) keeps the password it has.
    let b = if b.contains(&format!(":{}@", super::MASK)) {
        let cur = old.btc_backend.clone().unwrap_or_default();
        anyhow::ensure!(
            super::masked(&cur) == b && !cur.contains(&format!(":{}@", super::MASK)),
            "enter the node's password again"
        );
        cur
    } else {
        b
    };
    let backend = (!b.is_empty()).then_some(b);
    let changed = old.btc_backend != backend || (r.network.is_some() && old.btc_network != net);
    if changed {
        // Where the wallet reads the network from is changed only with its password.
        if cx.x.has_wallets() {
            anyhow::ensure!(
                cx.x.wallet_id().is_some(),
                "unlock the wallet to change where it reads the network from"
            );
            board::confirm(cx, &r.password).await?;
        }
    }
    let mut s: Settings = old;
    s.btc_backend = backend;
    if r.network.is_some() {
        s.btc_network = net;
    }
    super::save_settings(cx.x, &s).await?;
    let gnr = cx.x.network();
    Ok(
        json!({"ok": true, "btc_backend": super::masked(&backend_spec(gnr, &s)), "btc_network": btc_network(gnr, &s).to_core_arg()}),
    )
}

pub fn busy(w: &Wallet) -> bool {
    engine::load(w).iter().any(|s| !s.stage.finished()) || board::open_offers(w) > 0
}

pub fn at_stake(w: &Wallet) -> bool {
    engine::load(w)
        .iter()
        .any(|s| (!s.stage.finished() && !s.cancellable()) || engine::lingering(w, s))
}

pub fn has_work(w: &Wallet) -> bool {
    !engine::load(w).iter().all(|s| s.stage.finished())
        || engine::lingering_any(w)
        || board::has_work(w)
}

const WATCH_RETRY_SECS: u64 = 600;

thread_local! {
    static TRIED: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
}

/// Hands every swap that may need finishing to the nodes this wallet uses: they finish it
/// for either side while the browser is closed. What a node took is not sent again; a swap
/// no node took is tried again every few minutes.
async fn hand_to_watchers<X: ExchangeWallet>(cx: &Cx<'_, X>) {
    let t = krypton_light::clock::now();
    let Ok(all) = cx.run(|e| Ok(e.watches())).await else {
        return;
    };
    let list: Vec<_> = TRIED.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|_, at| *at + WATCH_RETRY_SECS > t);
        all.into_iter()
            .filter(|(id, level, _)| !m.contains_key(&format!("{id}:{level}")))
            .collect()
    });
    if list.is_empty() {
        return;
    }
    let mut taken = vec![0u8; list.len()];
    for u in publish_targets(cx.x) {
        for (n, part) in list.chunks(8).enumerate() {
            let body: Vec<_> = part.iter().map(|(_, _, w)| w).collect();
            if let Ok(v) = super::http::post(cx.x, &u, "/v1/swap/watch", &body).await {
                let whole = v["without_bitcoin"].as_u64().unwrap_or(0) == 0;
                for (i, x) in taken[n * 8..n * 8 + part.len()].iter_mut().enumerate() {
                    let level = part[i].1;
                    *x = (*x).max(if whole { level } else { level.min(1) });
                }
            }
        }
    }
    TRIED.with(|m| {
        let mut m = m.borrow_mut();
        for ((id, level, _), _) in list.iter().zip(&taken) {
            m.insert(format!("{id}:{level}"), t);
        }
    });
    for ((id, _, _), got) in list.iter().zip(taken) {
        if got > 0 {
            let _ = cx.run(|e| e.mark_watched(id, got)).await;
        }
    }
}

/// The full round (every 15 s on the desktop), the wallet already synced.
pub async fn tick<X: ExchangeWallet>(cx: &Cx<'_, X>, mempool: &[Transaction]) -> Result<()> {
    board::refresh_market(cx).await;
    cx.w(|w| {
        board::reconcile_holds(w);
        Ok(())
    })?;
    board::mirror_read(cx).await;
    let (work, stray) = cx.w(|w| {
        Ok((
            has_work(w),
            !engine::elsewhere(w, &engine::load(w)).is_empty(),
        ))
    })?;
    if (!work && !stray) || cx.inactive().is_some() {
        return cx.save().await;
    }
    if let Err(x) = cx.run(|e| e.step(mempool)).await {
        board::note_error(format!("swaps: {x}"));
    }
    if stray {
        let _ = cx.run(|e| Ok(e.refund_elsewhere())).await;
    }
    hand_to_watchers(cx).await;
    board::tick(cx).await;
    Ok(())
}

/// Between full rounds: only the board mailboxes, so a take is answered within seconds.
pub async fn quick<X: ExchangeWallet>(cx: &Cx<'_, X>) -> Result<()> {
    if !cx.w(|w| Ok(board::quick_work(w)))? || cx.inactive().is_some() {
        return Ok(());
    }
    board::tick(cx).await;
    let lock_now = cx.w(|w| {
        Ok(engine::load(w).iter().any(|s| {
            s.gnr_first()
                && s.role == engine::Role::GnrSeller
                && s.stage == Stage::Accepted
                && s.lock_cm.is_none()
        }))
    })?;
    if lock_now && let Err(x) = cx.run(|e| e.step(&[])).await {
        board::note_error(format!("swaps: {x}"));
    }
    Ok(())
}

pub fn active_count(w: &Wallet) -> usize {
    engine::load(w)
        .iter()
        .filter(|s| !s.stage.finished() && s.stage != Stage::Failed)
        .count()
}
