//! The trade history (1.0.53): every completed swap the board has recorded, with its
//! figures day by day, and this wallet's own completed swaps (exportable as CSV). The
//! desktop's `trades.rs`; the export hands the CSV to the page, which saves it.

use super::{ExchangeWallet, board, board_url, http, query};
use anyhow::{Result, bail};
use krypton_swap::board::MAX_OFFER_SATS;
use krypton_swap::engine::{self, Role, Stage};
use krypton_wallet_core::Wallet;
use serde_json::{Value, json};

const PAGE_MAX: usize = 200;
const MAX_DAYS: usize = 20_000;

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn swap_view(t: &Value) -> Option<Value> {
    let hash = t["hash"].as_str().filter(|h| hex64(h))?;
    let gnr = t["gnr"].as_u64().filter(|g| *g > 0)?;
    let sats = t["sats"]
        .as_u64()
        .filter(|s| *s > 0 && *s <= MAX_OFFER_SATS)?;
    let at = t["at"].as_u64()?;
    let claim = t["claim"].as_object().and_then(|c| {
        Some(json!({
            "txid": c.get("txid")?.as_str().filter(|x| hex64(x))?.to_ascii_lowercase(),
            "height": c.get("height")?.as_u64()?,
            "time": c.get("time")?.as_u64()?,
            "secret": c.get("secret").and_then(|s| s.as_str()).filter(|x| hex64(x)).map(str::to_ascii_lowercase),
        }))
    });
    let btc = t["btc"].as_object().and_then(|b| {
        let (txid, vout) = b.get("funding")?.as_str()?.split_once(':')?;
        let vout: u32 = vout.parse().ok()?;
        Some(json!({
            "funding": format!("{}:{vout}", Some(txid).filter(|x| hex64(x))?.to_ascii_lowercase()),
            "funded_height": u32::try_from(b.get("funded_height")?.as_u64()?).ok()?,
            "claim": b.get("claim")?.as_str().filter(|x| hex64(x))?.to_ascii_lowercase(),
        }))
    });
    Some(json!({
        "at": at,
        "gnr": gnr,
        "sats": sats,
        "price": sats as f64 / (gnr as f64 / 1e8),
        "hash": hash.to_ascii_lowercase(),
        "verified": t["verified"].as_bool().unwrap_or(false),
        "claim": claim,
        "btc": btc,
        "confirmations": t["confirmations"].as_u64(),
    }))
}

/// A page of every completed swap, newest first (`offset`, `limit`, `since`, `verified`
/// in the query).
pub async fn page<X: ExchangeWallet>(x: &X, q: &str) -> Result<Value> {
    let base = board_url(x);
    let offset: usize = query(q, "offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let limit = query(q, "limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, PAGE_MAX);
    let since: Option<u64> = query(q, "since").and_then(|v| v.parse().ok());
    let verified = query(q, "verified").is_some_and(|v| v == "true" || v == "1");
    let mut path = format!("/v1/swap/history?offset={offset}&limit={limit}");
    if let Some(t) = since {
        path += &format!("&since={t}");
    }
    if verified {
        path += "&verified=true";
    }
    if let Ok(v) = http::get(x, &base, &path).await
        && let Some(list) = v["swaps"].as_array()
    {
        let swaps: Vec<Value> = list.iter().filter_map(swap_view).collect();
        return Ok(json!({
            "swaps": swaps,
            "total": v["total"].as_u64().unwrap_or(0),
            "more": v["more"].as_bool().unwrap_or(false),
            "offset": offset,
        }));
    }
    let m = match http::get(x, &base, "/v1/swap/market").await {
        Ok(m) => m,
        Err(_) => board::cached_market(),
    };
    let since = since.unwrap_or(0);
    let all: Vec<Value> = m["recent"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(swap_view)
        .filter(|s| s["at"].as_u64().unwrap_or(0) >= since)
        .filter(|s| !verified || s["verified"] == true)
        .collect();
    let total = all.len();
    let swaps: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
    let more = offset + swaps.len() < total;
    Ok(json!({"swaps": swaps, "total": total, "more": more, "offset": offset, "fallback": true}))
}

fn figures(v: &Value) -> Value {
    let f = |v: &Value, k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x >= 0.0);
    let n = |v: &Value, k: &str| v[k].as_u64();
    let vf = &v["verified_figures"];
    let checked = vf.is_object().then(|| {
        json!({
            "gnr": n(vf, "gnr").unwrap_or(0),
            "sats": n(vf, "sats").unwrap_or(0),
            "low": f(vf, "low"),
            "high": f(vf, "high"),
            "median": f(vf, "median"),
            "vwap": f(vf, "vwap"),
        })
    });
    json!({
        "swaps": n(v, "swaps").unwrap_or(0),
        "verified": n(v, "verified").unwrap_or(0),
        "gnr": n(v, "gnr").unwrap_or(0),
        "sats": n(v, "sats").unwrap_or(0),
        "low": f(v, "low"),
        "high": f(v, "high"),
        "median": f(v, "median"),
        "vwap": f(v, "vwap"),
        "day": n(v, "day"),
        "first": n(v, "first"),
        "last": n(v, "last"),
        "verified_figures": checked,
    })
}

pub async fn summary<X: ExchangeWallet>(x: &X) -> Result<Value> {
    let base = board_url(x);
    Ok(
        match http::get(x, &base, "/v1/swap/history/summary").await {
            Ok(v) if v["all"].is_object() => json!({
                "all": figures(&v["all"]),
                "day": figures(&v["day"]),
                "days": v["days"].as_array().into_iter().flatten().take(MAX_DAYS).map(figures).collect::<Vec<_>>(),
                "now": v["now"].as_u64(),
            }),
            _ => json!({"fallback": true}),
        },
    )
}

fn mine_list(w: &Wallet) -> Vec<Value> {
    let mut v: Vec<(u64, Value)> = engine::load(w)
        .iter()
        .filter(|s| s.stage == Stage::Done && s.gnr > 0)
        .map(|s| {
            let at = s.log.last().map(|l| l.0).unwrap_or(s.created);
            let side = if s.role == Role::BtcSeller {
                "buy"
            } else {
                "sell"
            };
            (
                at,
                json!({
                    "side": side,
                    "gnr": s.gnr,
                    "sats": s.sats,
                    "price": s.sats as f64 / (s.gnr as f64 / 1e8),
                    "at": at,
                    "hash": hex::encode(s.hash),
                }),
            )
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|x| x.1).collect()
}

pub fn mine<X: ExchangeWallet>(x: &X) -> Result<Value> {
    let list = x.with_wallet(|w| Ok(mine_list(w))).unwrap_or_default();
    Ok(json!({"trades": list}))
}

fn utc(t: u64) -> String {
    let days = (t / 86_400) as i64;
    let secs = t % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn units(v: u64) -> String {
    format!("{}.{:08}", v / 100_000_000, v % 100_000_000)
}

fn csv(list: &[Value]) -> String {
    let mut s =
        String::from("date_utc,side,gnr,btc,price_btc_per_gnr,price_sat_per_gnr,swap_hash\n");
    for t in list {
        let (gnr, sats) = (
            t["gnr"].as_u64().unwrap_or(0),
            t["sats"].as_u64().unwrap_or(0),
        );
        let price = t["price"].as_f64().unwrap_or(0.0);
        s += &format!(
            "{},{},{},{},{:.8},{:.2},{}\n",
            utc(t["at"].as_u64().unwrap_or(0)),
            t["side"].as_str().unwrap_or(""),
            units(gnr),
            units(sats),
            price / 1e8,
            price,
            t["hash"].as_str().unwrap_or(""),
        );
    }
    s
}

/// This wallet's completed swaps as a CSV file: its name and its text (the extension's
/// page saves it; the desktop writes it into Downloads and answers with the path).
pub fn export<X: ExchangeWallet>(x: &X) -> Result<Value> {
    let list = x.with_wallet(|w| Ok(mine_list(w))).unwrap_or_default();
    if list.is_empty() {
        bail!("no completed swaps to export yet");
    }
    let name = format!(
        "genoryn-trades-{}.csv",
        utc(krypton_light::clock::now()).replace([' ', ':'], "-")
    );
    Ok(json!({"name": name, "csv": csv(&list)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(utc(1_793_738_591), "2026-11-03 20:43:11");
    }

    #[test]
    fn board_swaps_are_rebuilt_from_typed_fields() {
        let ok = json!({"at": 5, "gnr": 200_000_000u64, "sats": 2_000, "hash": "ab".repeat(32),
            "verified": true, "claim": {"txid": "CD".repeat(32), "height": 9, "time": 7, "extra": "<b>"},
            "note": "<script>"});
        let v = swap_view(&ok).unwrap();
        assert_eq!(v["price"], 1000.0);
        assert_eq!(v["claim"]["txid"], "cd".repeat(32));
        assert!(v.get("note").is_none() && v["claim"].get("extra").is_none());
        let csv = csv(&[
            json!({"at": 0, "side": "buy", "gnr": 150_000_000u64, "sats": 1_500, "price": 1000.0, "hash": "ab"}),
        ]);
        assert!(
            csv.ends_with("1970-01-01 00:00:00,buy,1.50000000,0.00001500,0.00001000,1000.00,ab\n"),
            "{csv}"
        );
    }
}
