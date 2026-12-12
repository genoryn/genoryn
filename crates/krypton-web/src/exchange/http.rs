//! The offer board and the other JSON services of a node, through the host.

use super::ExchangeWallet;
use crate::host::{Host, HttpRequest};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;

/// The board's answers are given up after this long.
const TIMEOUT_MS: u32 = 15_000;
/// The most a board's answer may be (the whole offer book with its proofs fits many
/// times over); below ig_alloc::LARGE, so the key derivation's buffer is never taken.
pub(crate) const MAX_BOARD_ANSWER: u32 = 8 << 20;
const _: () = assert!(
    (MAX_BOARD_ANSWER as usize) < crate::big_alloc::LARGE
        && (krypton_swap::btc::MAX_REPLY_BYTES as usize) < crate::big_alloc::LARGE
);

fn url(base: &str, path: &str) -> String {
    format!("{}{path}", base.trim_end_matches('/'))
}

async fn send<X: ExchangeWallet>(
    x: &X,
    method: &str,
    url: String,
    body: Option<Vec<u8>>,
    timeout_ms: u32,
) -> Result<Value> {
    let r = x
        .host()
        .http(HttpRequest {
            method: method.into(),
            url,
            headers: if body.is_some() {
                vec![("content-type".into(), "application/json".into())]
            } else {
                vec![]
            },
            body,
            timeout_ms,
            max_bytes: MAX_BOARD_ANSWER,
        })
        .await?;
    let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
    ensure!(
        (200..300).contains(&r.status),
        "board: {}",
        v["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| r.status.to_string())
    );
    Ok(v)
}

pub async fn get<X: ExchangeWallet>(x: &X, base: &str, path: &str) -> Result<Value> {
    send(x, "GET", url(base, path), None, TIMEOUT_MS).await
}

pub async fn post<X: ExchangeWallet>(
    x: &X,
    base: &str,
    path: &str,
    body: &impl Serialize,
) -> Result<Value> {
    send(
        x,
        "POST",
        url(base, path),
        Some(serde_json::to_vec(body)?),
        TIMEOUT_MS,
    )
    .await
}

/// A GET of a full URL (the BTC price), `None` when it fails.
pub async fn get_url<X: ExchangeWallet>(x: &X, u: &str) -> Option<Value> {
    let r = x
        .host()
        .http(HttpRequest {
            method: "GET".into(),
            url: u.into(),
            headers: vec![],
            body: None,
            timeout_ms: TIMEOUT_MS,
            max_bytes: 1 << 20,
        })
        .await
        .ok()?;
    if !(200..300).contains(&r.status) {
        return None;
    }
    serde_json::from_slice(&r.body).ok()
}
