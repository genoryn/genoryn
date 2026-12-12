//! What the pages show: state, history, QR codes, payment proofs, settings and network
//! summaries, in the desktop wallet's JSON.

use crate::Engine;
use crate::host::Host;
use crate::node::Node;
use crate::util::{s, scrub, secret};
use anyhow::{Context, Result, anyhow, bail, ensure};
use krypton_wallet_core::{HistoryEntry, Incoming, Wallet};
use serde_json::{Value, json};
use std::collections::HashMap;

/// A QR code (SVG) for a payment request, drawn here so nothing leaves the browser.
pub fn qr(d: &str) -> Result<Value> {
    ensure!(d.len() <= 2_900, "too long for a QR code");
    let level = if d.len() > 512 {
        qrcode::EcLevel::L
    } else {
        qrcode::EcLevel::M
    };
    let c = qrcode::QrCode::with_error_correction_level(d.as_bytes(), level)
        .map_err(|e| anyhow!("{e}"))?;
    let svg = c
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Ok(Value::String(svg))
}

fn hist_mining(e: &HistoryEntry) -> bool {
    e.txid.starts_with("payout:")
}

fn hist_internal(e: &HistoryEntry) -> bool {
    e.txid.starts_with("self:")
}

fn hist_newest_first(v: &mut [&HistoryEntry]) {
    v.sort_by_key(|e| std::cmp::Reverse((e.height.unwrap_or(u64::MAX), e.time)));
}

/// The entries as the page shows them; merges before a payment are one row per block.
fn hist_rows(list: Vec<&HistoryEntry>) -> Vec<Value> {
    let merge = |e: &HistoryEntry| e.memo == "consolidate" && e.amount <= 0 && e.to.is_some();
    let mut out: Vec<Value> = Vec::new();
    let mut groups: HashMap<Option<u64>, usize> = HashMap::new();
    for e in list {
        if merge(e) {
            if let Some(&i) = groups.get(&e.height) {
                let r = &mut out[i];
                let n = r["count"].as_u64().unwrap_or(1) + 1;
                r["count"] = json!(n);
                r["amount"] = json!(r["amount"].as_i64().unwrap_or(0) + e.amount as i64);
                r["fee"] = json!(r["fee"].as_u64().unwrap_or(0) + e.fee);
                r["time"] = json!(r["time"].as_u64().unwrap_or(0).max(e.time));
                r["memo"] = json!(format!("Notes merged before a payment ({n} transactions)"));
            } else {
                groups.insert(e.height, out.len());
                out.push(json!({
                    "txid": e.txid, "height": e.height, "amount": e.amount as i64, "fee": e.fee,
                    "memo": "Notes merged before a payment (1 transaction)", "to": null,
                    "time": e.time, "provable": false, "kind": "merge", "count": 1,
                }));
            }
            continue;
        }
        out.push(json!({
            "txid": e.txid, "height": e.height, "amount": e.amount, "fee": e.fee,
            "memo": e.memo, "to": e.to, "to_full": e.to_full, "time": e.time, "provable": e.disclosure.is_some(),
            "kind": if hist_mining(e) { "mining" } else if e.amount < 0 { "out" } else { "in" },
        }));
    }
    out
}

fn hist_incoming(i: &Incoming) -> Value {
    json!({
        "txid": i.txid, "height": null, "amount": i.value, "fee": 0, "memo": i.memo,
        "to": null, "time": i.seen, "provable": false, "kind": "in", "incoming": true,
    })
}

fn hist_returned(w: &Wallet) -> Vec<Value> {
    let now = krypton_light::clock::now();
    w.returned_sends()
        .into_iter()
        .filter(|r| r.returned + 7 * 86_400 > now)
        .map(|r| {
            json!({
                "txid": r.txid, "height": null, "amount": r.amount, "fee": r.fee, "memo": r.memo,
                "to": r.to, "to_full": r.to_full, "time": r.returned, "sent_at": r.time, "provable": false, "kind": "returned",
            })
        })
        .collect()
}

fn hist_latest(w: &Wallet, n: usize) -> Vec<Value> {
    let mut own: Vec<_> = w
        .history()
        .iter()
        .filter(|e| e.coin.is_none() && !hist_internal(e))
        .collect();
    hist_newest_first(&mut own);
    let waiting = own.iter().take_while(|e| e.height.is_none()).count();
    let confirmed: Vec<_> = own.split_off(waiting).into_iter().take(n).collect();
    w.incoming()
        .iter()
        .filter(|i| i.coin.is_none())
        .map(hist_incoming)
        .chain(hist_rows(own))
        .chain(hist_returned(w))
        .chain(hist_rows(confirmed))
        .take(n)
        .collect()
}

/// The wallet-specific part of `/api/state`.
pub(crate) fn wallet_view(w: &Wallet) -> Value {
    let history: Vec<Value> = w
        .history()
        .iter()
        .rev()
        .filter(|h| h.coin.is_none())
        .take(100)
        .map(|h| {
            json!({
                "txid": h.txid, "height": h.height, "amount": h.amount, "fee": h.fee,
                "memo": h.memo, "to": h.to, "time": h.time, "provable": h.disclosure.is_some(),
            })
        })
        .collect();
    let (held, cooling) = crate::xc::held(w);
    json!({
        "address": w.address().encode(),
        "short": w.address().short(),
        "owner": hex::encode(krypton_crypto::field::digest_to_bytes(&w.address().owner)),
        "incoming": w.incoming(),
        "balance": w.balance(),
        "swaps_open": crate::xc::active_count(w),
        "swap_locked": w.locked_balance(),
        "reserved": crate::xc::reserved(w).saturating_add(held),
        "cooling": cooling.into_iter().map(|(value, until)| json!({"value": value, "until": until})).collect::<Vec<_>>(),
        "synced_height": w.synced_height(),
        "history": history,
        "recent": hist_latest(w, 5),
    })
}

/// What the desktop wallet's miner reports, for a page that expects it: nothing runs.
fn no_miner() -> Value {
    json!({
        "running": false, "backend": "", "hashrate": 0.0, "blocks": 0, "shares": 0, "rejected": 0,
        "uptime_secs": 0, "last_share_at": 0, "device": "", "last": "", "network_fraction": 0.0,
        "expected_per_day": 0.0, "wallet": "", "error": "", "devices": [], "power_w": null,
        "max_temp": 0, "temp_unreadable": false,
    })
}

impl<H: Host> Engine<H> {
    pub(crate) async fn state(&self) -> Result<Value> {
        let stale = self
            .st
            .borrow()
            .info
            .as_ref()
            .is_none_or(|(t, _)| self.now_ms().saturating_sub(*t) > 15_000);
        if stale {
            self.st.borrow_mut().node = None;
            let _ = self.pick().await;
        }
        let active = self.active_id();
        let expired = self.expired(&active);
        let wv = if expired {
            Value::Null
        } else {
            let st = self.st.borrow();
            st.open
                .get(&active)
                .map(|s| wallet_view(&s.wallet))
                .unwrap_or(Value::Null)
        };
        let st = self.st.borrow();
        let reg = &st.reg;
        let address = wv["address"].as_str().map(str::to_string);
        let params = self.network.params();
        Ok(json!({
            "network": self.network.as_str(),
            "exists": !reg.wallets.is_empty(),
            "unlocked": address.is_some(),
            "active": {
                "id": reg.active,
                "name": reg.get(&reg.active).map(|e| e.name.clone()),
                "locks_in": self.locks_in(&reg.active),
                "held": self.held(&reg.active),
            },
            "lock_minutes": st.lock_minutes,
            "wallet_count": reg.wallets.len(),
            "wallet_names": reg.wallets.iter().map(|e| json!({"id": e.id, "name": e.name, "unlocked": self.locks_in(&e.id).is_some(), "work": e.work})).collect::<Vec<_>>(),
            "address": address,
            "short": wv["short"],
            "owner": wv["owner"],
            "incoming": wv["incoming"],
            "balance": wv["balance"],
            "swaps_open": wv["swaps_open"],
            "swap_locked": wv["swap_locked"],
            "reserved": wv["reserved"],
            "cooling": wv["cooling"],
            "market": null,
            "synced_height": wv["synced_height"],
            "history": wv["history"],
            "recent": wv["recent"],
            "settings": st.settings,
            "proxy_active": false,
            "tip": st.info.as_ref().map(|(_, v)| v.clone()),
            "node_running": false,
            "miner": no_miner(),
            "miner_resume": null,
            "rewards": null,
            "payout_interval": params.payout_interval,
            "busy": st.busy,
            "progress": st.progress,
            "error": st.last_error,
            "maturity": params.coinbase_maturity,
            "min_fee": krypton_wallet_core::MIN_FEE,
            "version": env!("CARGO_PKG_VERSION"),
            "update": null,
            "update_status": "",
            "genesis": hex::encode(krypton_core::consensus::genesis_block(&params).hash()),
            "extension": true,
        }))
    }

    /// One page of the active wallet's history, newest first, with filters and totals.
    pub(crate) fn history_page(&self, q: &HashMap<String, String>) -> Result<Value> {
        self.check_open()?;
        let kind = q
            .get("kind")
            .map(String::as_str)
            .unwrap_or("all")
            .to_string();
        let needle = q
            .get("q")
            .map(String::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let offset = crate::util::query_u64(q, "offset").unwrap_or(0) as usize;
        let limit = crate::util::query_u64(q, "limit")
            .unwrap_or(15)
            .clamp(1, 100) as usize;
        self.with_active(|w| {
            let (mut received, mut sent, mut mined, mut fees) = (0i128, 0i128, 0i128, 0u64);
            for e in w.history() {
                if e.coin.is_some() {
                    fees += e.fee;
                    continue;
                }
                if hist_mining(e) {
                    mined += e.amount;
                } else if e.amount < 0 {
                    sent += e.amount;
                    fees += e.fee;
                } else {
                    received += e.amount;
                }
            }
            let mut everything: Vec<_> = w
                .history()
                .iter()
                .filter(|e| e.coin.is_none() && !hist_internal(e))
                .collect();
            hist_newest_first(&mut everything);
            let all = hist_rows(everything).len();
            let mut items: Vec<_> = w
                .history()
                .iter()
                .filter(|e| e.coin.is_none() && !hist_internal(e))
                .filter(|e| match kind.as_str() {
                    "in" => e.amount >= 0 && !hist_mining(e),
                    "out" => e.amount < 0,
                    "mining" => hist_mining(e),
                    "pending" => e.height.is_none(),
                    _ => true,
                })
                .filter(|e| {
                    needle.is_empty()
                        || e.memo.to_lowercase().contains(&needle)
                        || e.txid.to_lowercase().contains(&needle)
                        || e.to
                            .as_deref()
                            .is_some_and(|t| t.to_lowercase().contains(&needle))
                        || e.height.is_some_and(|h| h.to_string() == needle)
                })
                .collect();
            hist_newest_first(&mut items);
            let items = hist_rows(items);
            let incoming: Vec<Value> = w
                .incoming()
                .iter()
                .filter(|_| matches!(kind.as_str(), "all" | "in" | "pending"))
                .filter(|i| i.coin.is_none())
                .filter(|i| {
                    needle.is_empty()
                        || i.memo.to_lowercase().contains(&needle)
                        || i.txid.contains(&needle)
                })
                .map(hist_incoming)
                .collect();
            let returned: Vec<Value> = hist_returned(w)
                .into_iter()
                .filter(|_| matches!(kind.as_str(), "all" | "out"))
                .filter(|r| {
                    let has = |k: &str| {
                        r[k].as_str()
                            .is_some_and(|t| t.to_lowercase().contains(&needle))
                    };
                    needle.is_empty() || has("memo") || has("txid") || has("to")
                })
                .collect();
            let waiting = items.iter().take_while(|x| x["height"].is_null()).count();
            let mut items = items;
            let confirmed = items.split_off(waiting);
            let total = incoming.len() + items.len() + returned.len() + confirmed.len();
            let page: Vec<Value> = incoming
                .into_iter()
                .chain(items)
                .chain(returned)
                .chain(confirmed)
                .skip(offset)
                .take(limit)
                .collect();
            Ok(json!({
                "total": total,
                "items": page,
                "all": all,
                "sums": {"received": received, "sent": sent, "mining": mined, "fees": fees},
            }))
        })
    }

    pub(crate) fn payment_proof(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let txid = s(b, "txid");
        self.with_active(|w| Ok(json!({ "proof": w.payment_proof(&txid)? })))
    }

    /// Checks a payment proof against the chain proven by proof of work.
    pub(crate) async fn verify_proof(&self, b: &Value) -> Result<Value> {
        let text = s(b, "proof").trim().to_string();
        ensure!(text.len() <= 4_000, "this is not a payment proof");
        let id = self.active_id();
        ensure!(
            self.st.borrow().open.contains_key(&id),
            "unlock the wallet first"
        );
        self.prove_tip(true).await?;
        let (r, _) = self
            .run_with(&id, |w, src| w.verify_payment(src, &text))
            .await;
        Ok(serde_json::to_value(r?)?)
    }

    pub(crate) async fn save_settings_api(&self, b: &Value) -> Result<Value> {
        let mode = s(b, "mode");
        ensure!(
            mode.is_empty() || mode == "light",
            "the extension reads the network from nodes (light mode); a node of your own runs with the desktop wallet"
        );
        let nodes: Vec<String> = b
            .get("nodes")
            .and_then(Value::as_array)
            .context("configure between 1 and 8 nodes")?
            .iter()
            .map(|v| {
                v.as_str()
                    .unwrap_or("")
                    .trim()
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect();
        ensure!(
            !nodes.is_empty() && nodes.len() <= 8,
            "configure between 1 and 8 nodes"
        );
        if let Some(u) = nodes.iter().find(|u| !crate::url_ok(u)) {
            bail!("use https:// for remote nodes: {u}");
        }
        let proxy = s(b, "proxy");
        ensure!(
            proxy.trim().is_empty(),
            "the extension cannot use a proxy itself; set one in the browser"
        );
        let btc = match b.get("btc_backend") {
            Some(Value::String(x)) if !x.trim().is_empty() => {
                let u = x.trim();
                let url = u.strip_prefix("esplora:").unwrap_or(u);
                ensure!(
                    !u.starts_with("rpc:") && crate::url_ok(url),
                    "use the https:// address of an Esplora server"
                );
                Some(Some(format!("esplora:{}", url.trim_end_matches('/'))))
            }
            Some(Value::String(_)) | Some(Value::Null) => Some(None),
            _ => None,
        };
        let currency = match b.get("currency") {
            Some(Value::String(c)) if !c.is_empty() => {
                ensure!(
                    c.len() == 3 && c.chars().all(|x| x.is_ascii_uppercase()),
                    "unknown currency"
                );
                Some(Some(c.clone()))
            }
            Some(Value::String(_)) | Some(Value::Null) => Some(None),
            _ => None,
        };
        let (changed, btc_changed) = {
            let st = self.st.borrow();
            (
                st.settings.nodes != nodes,
                btc.as_ref().is_some_and(|x| *x != st.settings.btc_backend),
            )
        };
        if changed || btc_changed {
            self.confirm_source_change(&secret(b, "password")).await?;
        }
        {
            let mut st = self.st.borrow_mut();
            st.settings.nodes = nodes;
            st.settings.mode = "light".into();
            if let Some(x) = btc {
                st.settings.btc_backend = x;
            }
            if let Some(c) = currency {
                st.settings.currency = c;
            }
            if changed {
                st.node = None;
                st.tip_at = 0;
                st.info = None;
            }
        }
        if changed {
            *self.chain.borrow_mut() = crate::Source::default();
        }
        // An Esplora server now: a Bitcoin Core node's password kept before is forgotten.
        #[cfg(feature = "exchange")]
        if btc_changed {
            let b = self.st.borrow().settings.btc_backend.clone();
            self.keep_rpc_password(b.as_deref(), None)?;
        }
        self.save_settings().await?;
        Ok(json!({"ok": true, "restart": false}))
    }

    async fn first_node(&self) -> Result<Node<'_, H>> {
        let u = self.pick().await?;
        Node::new(&self.host, &u)
    }

    pub(crate) async fn chain_info(&self, q: &HashMap<String, String>) -> Result<Value> {
        let path = match q.get("what").map(String::as_str) {
            Some("peers") => "/v1/peers",
            Some("mempool") => "/v1/mempool",
            Some("supply") => "/v1/supply",
            _ => bail!("unknown request"),
        };
        Ok(scrub(self.first_node().await?.view(path, 4 << 20).await?))
    }

    pub(crate) async fn net_stats(&self, q: &HashMap<String, String>) -> Result<Value> {
        let range = q.get("range").cloned().unwrap_or_else(|| "24h".into());
        ensure!(
            ["1h", "6h", "24h", "7d", "30d", "all"].contains(&range.as_str()),
            "unknown range"
        );
        Ok(scrub(
            self.first_node()
                .await?
                .view(&format!("/v1/stats?range={range}"), 4 << 20)
                .await?,
        ))
    }

    pub(crate) async fn recent_blocks(&self, q: &HashMap<String, String>) -> Result<Value> {
        let count = crate::util::query_u64(q, "count")
            .unwrap_or(14)
            .clamp(1, 100);
        Ok(scrub(
            self.first_node()
                .await?
                .view(&format!("/v1/blocks?count={count}"), 4 << 20)
                .await?,
        ))
    }

    /// Where the active wallet's short address resolves (kept for ten minutes).
    pub(crate) async fn published(&self) -> Result<Value> {
        self.check_open()?;
        let short = self.with_active(|w| Ok(w.address().short()))?;
        if let Some((s, t, v)) = self.st.borrow().published.as_ref()
            && *s == short
            && self.now_ms().saturating_sub(*t) < 600_000
        {
            return Ok(v.clone());
        }
        let mut nodes = Vec::new();
        for u in self.publish_targets() {
            let label = self.node_label(&u);
            let r = match Node::new(&self.host, &u) {
                Ok(n) => n.resolves(&short).await,
                Err(e) => Err(e),
            };
            nodes.push(match r {
                Ok(ok) => json!({"node": label, "ok": ok}),
                Err(e) => json!({"node": label, "ok": false, "error": format!("{e:#}")}),
            });
        }
        let v = json!({"short": short, "nodes": nodes});
        self.st.borrow_mut().published = Some((short, self.now_ms(), v.clone()));
        Ok(v)
    }

    /// Publishes the active wallet's full address under its short form on every node
    /// (the owner's choice: nothing is published by itself).
    pub(crate) async fn publish(&self) -> Result<Value> {
        self.check_open()?;
        let addr = self.with_active(|w| Ok(w.address().encode()))?;
        let mut results = Vec::new();
        for u in self.publish_targets() {
            let label = self.node_label(&u);
            let r = match Node::new(&self.host, &u) {
                Ok(n) => n.publish_address(&addr).await.map(|_| true),
                Err(e) => Err(e),
            };
            results.push(match r {
                Ok(ok) => json!({"node": label, "ok": ok}),
                Err(e) => json!({"node": label, "ok": false, "error": format!("{e:#}")}),
            });
        }
        let ok = results.iter().filter(|r| r["ok"] == true).count();
        if ok == 0 {
            let why = results
                .iter()
                .map(|r| {
                    format!(
                        "{}: {}",
                        r["node"].as_str().unwrap_or("?"),
                        r["error"].as_str().unwrap_or("?")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            bail!("could not publish on any node ({why})");
        }
        self.st.borrow_mut().published = None;
        Ok(json!({"published": ok, "nodes": results}))
    }
}
