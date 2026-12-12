//! Bitcoin for the Exchange in the browser: the Esplora and Bitcoin Core backends of
//! `krypton_swap::btc`, asked through the host's `http` instead of a blocking client. Same
//! requests, same answers, same limits: stand-in servers for the public ones, a tip that is
//! blocks behind another server's is not believed, answers are read up to
//! [`MAX_REPLY_BYTES`], fee rates are capped at [`MAX_FEE_RATE`].

use super::ExchangeWallet;
use crate::host::{Host, HttpRequest};
use anyhow::{Context, Result, anyhow, bail, ensure};
use krypton_swap::bitcoin::consensus::encode::{deserialize_hex, serialize_hex};
use krypton_swap::bitcoin::{Address, Amount, BlockHash, FeeRate, OutPoint, Transaction, Txid};
use krypton_swap::btc::{
    AWAY_PAUSE, Away, Located, MAX_FEE_RATE, MAX_PARENT_LOOKUPS, MAX_REPLY_BYTES, RETURN,
    ROUND_PAUSE, SCAN_BUSY, SCAN_TRIES, SCAN_WAIT, TIP_MEMORY, TIP_SLACK, Unconfirmed, Utxo,
    already_known, away, clean_estimates, is_local_http, is_remote_https, loopback, stand_ins,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::str::FromStr;

/// Requests to a Bitcoin server are given up after this long (the desktop's client: 8 s
/// to connect, 20 s in all).
const TIMEOUT_MS: u32 = 20_000;

/// `esplora:<url>` or `rpc:<url with user:password>`; a bare URL means Esplora.
pub enum Chain {
    Esplora(Esplora),
    Rpc(CoreRpc),
}

impl Chain {
    pub fn connect(spec: &str) -> Result<Self> {
        let spec = spec.trim();
        if let Some(u) = spec.strip_prefix("rpc:") {
            Ok(Chain::Rpc(CoreRpc::new(u)?))
        } else {
            Ok(Chain::Esplora(Esplora::new(
                spec.strip_prefix("esplora:").unwrap_or(spec),
            )?))
        }
    }

    /// The servers by name, as an error tells them.
    pub fn names(&self) -> String {
        match self {
            Chain::Esplora(e) => e.names(),
            Chain::Rpc(r) => url::Url::parse(&r.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_default(),
        }
    }

    /// Whether [`Chain::unspent`] shows payments that are not in a block yet.
    pub fn lists_unconfirmed(&self) -> bool {
        matches!(self, Chain::Esplora(_))
    }

    /// Whether [`Chain::spender`] is one request, not a read of every block since.
    pub fn spender_direct(&self) -> bool {
        matches!(self, Chain::Esplora(_))
    }

    pub async fn tip<X: ExchangeWallet>(&self, x: &X) -> Result<u32> {
        match self {
            Chain::Esplora(e) => e.tip(x).await,
            Chain::Rpc(r) => r.tip(x).await,
        }
    }

    pub async fn outputs<X: ExchangeWallet>(&self, x: &X, a: &Address) -> Result<Vec<Utxo>> {
        match self {
            Chain::Esplora(e) => e.outputs(x, a).await,
            Chain::Rpc(r) => r.outputs(x, a).await,
        }
    }

    pub async fn is_spent<X: ExchangeWallet>(&self, x: &X, op: &OutPoint) -> Result<bool> {
        match self {
            Chain::Esplora(e) => e.is_spent(x, op).await,
            Chain::Rpc(r) => r.is_spent(x, op).await,
        }
    }

    pub async fn spender<X: ExchangeWallet>(
        &self,
        x: &X,
        op: &OutPoint,
        from: u32,
    ) -> Result<Option<Transaction>> {
        match self {
            Chain::Esplora(e) => e.spender(x, op).await,
            Chain::Rpc(r) => r.spender(x, op, from).await,
        }
    }

    pub async fn broadcast<X: ExchangeWallet>(&self, x: &X, tx: &Transaction) -> Result<Txid> {
        match self {
            Chain::Esplora(e) => e.broadcast(x, tx).await,
            Chain::Rpc(r) => r.broadcast(x, tx).await,
        }
    }

    pub async fn fee_rate<X: ExchangeWallet>(&self, x: &X) -> Result<FeeRate> {
        match self {
            Chain::Esplora(e) => e.fee_rate(x).await,
            Chain::Rpc(r) => r.fee_rate(x).await,
        }
    }

    pub async fn tx<X: ExchangeWallet>(&self, x: &X, id: &Txid) -> Result<Option<Transaction>> {
        match self {
            Chain::Esplora(e) => e.tx(x, id).await,
            Chain::Rpc(r) => r.tx(x, id).await,
        }
    }

    /// The outputs paying `address` that nothing has spent, confirmed or not.
    pub async fn unspent<X: ExchangeWallet>(&self, x: &X, a: &Address) -> Result<Vec<Utxo>> {
        match self {
            // The server's own list; when it refuses one, the outputs one by one.
            Chain::Esplora(e) => match e.utxo(x, a).await {
                Ok(v) => Ok(v),
                Err(_) => self.unspent_of(x, a).await,
            },
            Chain::Rpc(_) => self.unspent_of(x, a).await,
        }
    }

    async fn unspent_of<X: ExchangeWallet>(&self, x: &X, a: &Address) -> Result<Vec<Utxo>> {
        let mut coins: Vec<Utxo> = Vec::new();
        for u in self.outputs(x, a).await? {
            if !coins.iter().any(|c| c.outpoint == u.outpoint)
                && !self.is_spent(x, &u.outpoint).await?
            {
                coins.push(u);
            }
        }
        Ok(coins)
    }

    /// [`Chain::unspent`] for an address a stranger chose: at most `*budget` requests.
    pub async fn unspent_within<X: ExchangeWallet>(
        &self,
        x: &X,
        a: &Address,
        budget: &mut usize,
    ) -> Result<Option<Vec<Utxo>>> {
        ensure!(*budget > 0, "no Bitcoin lookups left for now");
        *budget -= 1;
        match self {
            Chain::Esplora(e) => match e.utxo(x, a).await {
                Ok(v) => Ok(Some(v)),
                Err(err) if away(&err).is_some() => Err(err),
                Err(_) => Ok(None),
            },
            Chain::Rpc(r) => {
                let outs = r.outputs(x, a).await?;
                if outs.len() > *budget {
                    return Ok(None);
                }
                let mut coins: Vec<Utxo> = Vec::new();
                for u in outs {
                    if coins.iter().any(|c| c.outpoint == u.outpoint) {
                        continue;
                    }
                    *budget -= 1;
                    if !r.is_spent(x, &u.outpoint).await? {
                        coins.push(u);
                    }
                }
                Ok(Some(coins))
            }
        }
    }

    pub async fn in_block<X: ExchangeWallet>(
        &self,
        x: &X,
        id: &Txid,
        height: u32,
    ) -> Result<Option<bool>> {
        match self {
            Chain::Esplora(e) => e.in_block(x, id, height).await,
            Chain::Rpc(r) => r.in_block(x, id, height).await,
        }
    }

    pub async fn unconfirmed<X: ExchangeWallet>(
        &self,
        x: &X,
        id: &Txid,
    ) -> Result<Option<Unconfirmed>> {
        match self {
            Chain::Esplora(e) => e.unconfirmed(x, id).await,
            Chain::Rpc(r) => r.unconfirmed(x, id).await,
        }
    }

    pub async fn fee_estimates<X: ExchangeWallet>(&self, x: &X) -> Result<Vec<(u32, f64)>> {
        match self {
            Chain::Esplora(e) => e.fee_estimates(x).await,
            Chain::Rpc(r) => r.fee_estimates(x).await,
        }
    }

    pub async fn find_tx<X: ExchangeWallet>(
        &self,
        x: &X,
        id: &Txid,
        hint: Option<u32>,
    ) -> Result<Option<Located>> {
        match self {
            Chain::Esplora(e) => e.find_tx(x, id).await,
            Chain::Rpc(r) => r.find_tx(x, id, hint).await,
        }
    }

    pub async fn block_time<X: ExchangeWallet>(&self, x: &X, height: u32) -> Result<Option<u64>> {
        match self {
            Chain::Esplora(e) => e.block_time(x, height).await,
            Chain::Rpc(r) => r.block_time(x, height).await,
        }
    }
}

/// An answer: the status and the body, read in full within the size limit.
struct Reply {
    status: u16,
    body: String,
}

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Which server of a group answered last, and whether the whole group was just found away
/// (times in milliseconds of the host's clock).
#[derive(Clone, Copy)]
struct Seen {
    first: usize,
    since: u64,
    away_until: Option<u64>,
    tip: Option<(u32, u64)>,
}

thread_local! {
    static SEEN: RefCell<HashMap<String, Seen>> = RefCell::new(HashMap::new());
}

fn ms(d: std::time::Duration) -> u64 {
    d.as_millis() as u64
}

pub struct Esplora {
    /// The server of the setting, then its stand-ins.
    bases: Vec<String>,
}

impl Esplora {
    pub fn new(base: &str) -> Result<Self> {
        let base = base.trim().trim_end_matches('/').to_string();
        ensure!(
            is_remote_https(&base) || is_local_http(&base),
            "the Bitcoin API must use https (or run on this computer)"
        );
        let mut bases = vec![base];
        bases.extend(stand_ins(&bases[0]).iter().map(|s| s.to_string()));
        Ok(Self { bases })
    }

    /// A server with the stand-ins named here (tests: servers on this computer).
    pub fn with_stand_ins(base: &str, others: &[&str]) -> Result<Self> {
        let mut e = Self::new(base)?;
        e.bases.truncate(1);
        for o in others {
            let o = o.trim().trim_end_matches('/').to_string();
            ensure!(
                is_remote_https(&o) || is_local_http(&o),
                "the Bitcoin API must use https (or run on this computer)"
            );
            e.bases.push(o);
        }
        Ok(e)
    }

    fn names(&self) -> String {
        self.bases
            .iter()
            .map(|b| {
                url::Url::parse(b)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| b.clone())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    async fn send<X: ExchangeWallet>(
        x: &X,
        method: &str,
        url: String,
        body: Option<Vec<u8>>,
    ) -> Result<Reply> {
        let r = x
            .host()
            .http(HttpRequest {
                method: method.into(),
                url,
                headers: if body.is_some() {
                    vec![("content-type".into(), "text/plain".into())]
                } else {
                    vec![]
                },
                body,
                timeout_ms: TIMEOUT_MS,
                max_bytes: MAX_REPLY_BYTES as u32,
            })
            .await?;
        Ok(Reply {
            status: r.status,
            body: String::from_utf8(r.body).context("the Bitcoin server's answer is not text")?,
        })
    }

    /// One request, to the server that answered last and, when it does not answer, to the
    /// others, twice round. An answer is any reply but an error of the server itself (5xx)
    /// or its refusal of too many requests (429): "not found" is an answer.
    async fn ask<X: ExchangeWallet>(
        &self,
        x: &X,
        method: &str,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Reply> {
        let now = x.host().now_ms();
        let key = self.bases[0].clone();
        let first = SEEN.with(|m| {
            let mut m = m.borrow_mut();
            let s = m.entry(key.clone()).or_insert(Seen {
                first: 0,
                since: now,
                away_until: None,
                tip: None,
            });
            if s.away_until.is_some_and(|t| now < t) {
                return None;
            }
            if s.first != 0 && now.saturating_sub(s.since) >= ms(RETURN) {
                s.first = 0;
                s.since = now;
            }
            Some(s.first.min(self.bases.len() - 1))
        });
        let Some(first) = first else {
            return Err(Away(self.names()).into());
        };
        let n = self.bases.len();
        let mut reached = false;
        for round in 0..2 {
            for k in 0..n {
                let i = (first + k) % n;
                let got =
                    match Self::send(x, method, format!("{}{path}", self.bases[i]), body.clone())
                        .await
                    {
                        Ok(r) => {
                            reached = true;
                            (r.status < 500 && r.status != 429).then_some(r)
                        }
                        Err(_) => None,
                    };
                if let Some(answer) = got {
                    let t = x.host().now_ms();
                    SEEN.with(|m| {
                        if let Some(s) = m.borrow_mut().get_mut(&key) {
                            if s.first != i {
                                s.first = i;
                                s.since = t;
                            }
                            s.away_until = None;
                        }
                    });
                    return Ok(answer);
                }
            }
            if round == 0 {
                x.sleep(ms(ROUND_PAUSE) as u32).await;
            }
        }
        if !reached {
            let t = x.host().now_ms();
            SEEN.with(|m| {
                if let Some(s) = m.borrow_mut().get_mut(&key) {
                    s.away_until = Some(t + ms(AWAY_PAUSE));
                }
            });
        }
        Err(Away(self.names()).into())
    }

    async fn tip_of<X: ExchangeWallet>(&self, x: &X, i: usize) -> Option<u32> {
        let r = Self::send(
            x,
            "GET",
            format!("{}/blocks/tip/height", self.bases[i]),
            None,
        )
        .await
        .ok()?;
        if !ok(r.status) {
            return None;
        }
        r.body.trim().parse().ok()
    }

    async fn get<X: ExchangeWallet>(&self, x: &X, path: &str) -> Result<String> {
        let r = self.ask(x, "GET", path, None).await?;
        if !ok(r.status) {
            bail!(
                "Bitcoin API {path}: {} {}",
                status_text(r.status),
                r.body.chars().take(200).collect::<String>()
            );
        }
        Ok(r.body)
    }

    async fn utxo<X: ExchangeWallet>(&self, x: &X, address: &Address) -> Result<Vec<Utxo>> {
        let v: Value =
            serde_json::from_str(&self.get(x, &format!("/address/{address}/utxo")).await?)?;
        v.as_array()
            .context("unexpected Bitcoin API reply")?
            .iter()
            .map(|u| {
                Ok(Utxo {
                    outpoint: OutPoint::new(
                        Txid::from_str(u["txid"].as_str().context("txid")?)?,
                        u["vout"].as_u64().context("vout")? as u32,
                    ),
                    value: Amount::from_sat(u["value"].as_u64().context("value")?),
                    height: u["status"]["block_height"].as_u64().map(|h| h as u32),
                })
            })
            .collect()
    }

    async fn tip<X: ExchangeWallet>(&self, x: &X) -> Result<u32> {
        let mut h: u32 = self.get(x, "/blocks/tip/height").await?.trim().parse()?;
        if self.bases.len() == 1 {
            return Ok(h);
        }
        let key = self.bases[0].clone();
        let now = x.host().now_ms();
        let known = SEEN.with(|m| {
            m.borrow()
                .get(&key)
                .and_then(|s| s.tip)
                .filter(|(_, at)| now.saturating_sub(*at) < ms(TIP_MEMORY))
                .map(|(t, _)| t)
        });
        if let Some(top) = known.filter(|top| h.saturating_add(TIP_SLACK) < *top) {
            let mut best: Option<(u32, usize)> = None;
            for i in 0..self.bases.len() {
                if let Some(t) = self
                    .tip_of(x, i)
                    .await
                    .filter(|t| best.is_none_or(|(b, _)| *t > b))
                {
                    best = Some((t, i));
                }
            }
            match best.filter(|(t, _)| t.saturating_add(TIP_SLACK) >= top) {
                Some((t, i)) => {
                    h = t;
                    let at = x.host().now_ms();
                    SEEN.with(|m| {
                        if let Some(s) = m.borrow_mut().get_mut(&key) {
                            s.first = i;
                            s.since = at;
                        }
                    });
                }
                None => return Err(Away(self.names()).into()),
            }
        }
        let at = x.host().now_ms();
        SEEN.with(|m| {
            if let Some(s) = m.borrow_mut().get_mut(&key) {
                let top = known.map_or(h, |k| k.max(h));
                s.tip = Some((top, at));
            }
        });
        Ok(h)
    }

    async fn outputs<X: ExchangeWallet>(&self, x: &X, address: &Address) -> Result<Vec<Utxo>> {
        let txs: Value =
            serde_json::from_str(&self.get(x, &format!("/address/{address}/txs")).await?)?;
        let spk = address.script_pubkey().to_hex_string();
        let mut out = Vec::new();
        for tx in txs.as_array().context("unexpected Bitcoin API reply")? {
            let txid = Txid::from_str(tx["txid"].as_str().context("txid")?)?;
            let height = tx["status"]["block_height"].as_u64().map(|h| h as u32);
            for (i, o) in tx["vout"].as_array().into_iter().flatten().enumerate() {
                if o["scriptpubkey"].as_str() == Some(spk.as_str()) {
                    out.push(Utxo {
                        outpoint: OutPoint::new(txid, i as u32),
                        value: Amount::from_sat(o["value"].as_u64().context("value")?),
                        height,
                    });
                }
            }
        }
        Ok(out)
    }

    async fn is_spent<X: ExchangeWallet>(&self, x: &X, op: &OutPoint) -> Result<bool> {
        let v: Value = serde_json::from_str(
            &self
                .get(x, &format!("/tx/{}/outspend/{}", op.txid, op.vout))
                .await?,
        )?;
        Ok(v["spent"].as_bool().unwrap_or(false))
    }

    async fn in_block<X: ExchangeWallet>(
        &self,
        x: &X,
        txid: &Txid,
        height: u32,
    ) -> Result<Option<bool>> {
        let s: Value = serde_json::from_str(&self.get(x, &format!("/tx/{txid}/status")).await?)?;
        Ok(Some(
            s["confirmed"].as_bool() == Some(true)
                && s["block_height"].as_u64() == Some(u64::from(height)),
        ))
    }

    async fn spender<X: ExchangeWallet>(
        &self,
        x: &X,
        op: &OutPoint,
    ) -> Result<Option<Transaction>> {
        let v: Value = serde_json::from_str(
            &self
                .get(x, &format!("/tx/{}/outspend/{}", op.txid, op.vout))
                .await?,
        )?;
        let Some(id) = v["txid"]
            .as_str()
            .filter(|_| v["spent"].as_bool() == Some(true))
        else {
            return Ok(None);
        };
        let id = Txid::from_str(id)?;
        let raw = self.get(x, &format!("/tx/{id}/hex")).await?;
        let tx: Transaction = deserialize_hex(raw.trim())?;
        ensure!(
            tx.compute_txid() == id,
            "the Bitcoin API returned another transaction"
        );
        Ok(Some(tx))
    }

    async fn broadcast<X: ExchangeWallet>(&self, x: &X, tx: &Transaction) -> Result<Txid> {
        let hex = serialize_hex(tx);
        let r = self.ask(x, "POST", "/tx", Some(hex.into_bytes())).await?;
        if !ok(r.status) {
            if already_known(&r.body) {
                return Ok(tx.compute_txid());
            }
            bail!(
                "Bitcoin broadcast refused: {}",
                r.body.chars().take(300).collect::<String>()
            );
        }
        Ok(Txid::from_str(r.body.trim())?)
    }

    async fn fee_rate<X: ExchangeWallet>(&self, x: &X) -> Result<FeeRate> {
        let v: Value = serde_json::from_str(&self.get(x, "/fee-estimates").await?)?;
        let r = v["3"].as_f64().or_else(|| v["6"].as_f64()).unwrap_or(2.0);
        FeeRate::from_sat_per_vb(r.ceil().clamp(1.0, MAX_FEE_RATE) as u64).context("fee rate")
    }

    async fn unconfirmed<X: ExchangeWallet>(
        &self,
        x: &X,
        txid: &Txid,
    ) -> Result<Option<Unconfirmed>> {
        let v: Value = serde_json::from_str(&self.get(x, &format!("/tx/{txid}")).await?)?;
        if v["status"]["confirmed"].as_bool() != Some(false) {
            return Ok(None);
        }
        let (Some(fee), Some(weight)) = (v["fee"].as_u64(), v["weight"].as_u64()) else {
            return Ok(None);
        };
        if weight == 0 {
            return Ok(None);
        }
        let parents: Vec<&str> = v["vin"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i["txid"].as_str())
            .collect();
        let mut parents_confirmed = !parents.is_empty() && parents.len() <= MAX_PARENT_LOOKUPS;
        if parents_confirmed {
            let mut seen = std::collections::HashSet::new();
            for p in parents.into_iter().filter(|p| seen.insert(*p)) {
                let id = Txid::from_str(p)?;
                let st: Value =
                    serde_json::from_str(&self.get(x, &format!("/tx/{id}/status")).await?)?;
                if st["confirmed"].as_bool() != Some(true) {
                    parents_confirmed = false;
                    break;
                }
            }
        }
        let seen = self
            .get(x, &format!("/v1/transaction-times?txId[]={txid}"))
            .await
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v[0].as_u64())
            .filter(|t| *t > 0);
        Ok(Some(Unconfirmed {
            fee,
            vsize: weight.div_ceil(4),
            parents_confirmed,
            seen,
        }))
    }

    async fn fee_estimates<X: ExchangeWallet>(&self, x: &X) -> Result<Vec<(u32, f64)>> {
        let v: Value = serde_json::from_str(&self.get(x, "/fee-estimates").await?)?;
        Ok(clean_estimates(
            v.as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, r)| Some((k.parse::<u32>().ok()?, r.as_f64()?)))
                .collect(),
        ))
    }

    async fn tx<X: ExchangeWallet>(&self, x: &X, txid: &Txid) -> Result<Option<Transaction>> {
        let raw = self.get(x, &format!("/tx/{txid}/hex")).await?;
        let tx: Transaction = deserialize_hex(raw.trim())?;
        ensure!(
            tx.compute_txid() == *txid,
            "the Bitcoin API returned another transaction"
        );
        Ok(Some(tx))
    }

    async fn find_tx<X: ExchangeWallet>(&self, x: &X, txid: &Txid) -> Result<Option<Located>> {
        let path = format!("/tx/{txid}");
        let r = self.ask(x, "GET", &path, None).await?;
        if r.status == 404 || r.status == 400 {
            return Ok(None);
        }
        if !ok(r.status) {
            bail!("Bitcoin API {path}: {}", status_text(r.status));
        }
        let v: Value = serde_json::from_str(&r.body)?;
        let Some(tx) = self.tx(x, txid).await? else {
            return Ok(None);
        };
        let confirmed = v["status"]["confirmed"].as_bool();
        Ok(Some(Located {
            tx,
            block: v["status"]["block_height"]
                .as_u64()
                .filter(|_| confirmed == Some(true))
                .map(|h| h as u32),
            time: v["status"]["block_time"]
                .as_u64()
                .filter(|_| confirmed == Some(true)),
            confirmed,
        }))
    }

    async fn block_time<X: ExchangeWallet>(&self, x: &X, height: u32) -> Result<Option<u64>> {
        let hash = BlockHash::from_str(
            self.get(x, &format!("/block-height/{height}"))
                .await?
                .trim(),
        )?;
        let v: Value = serde_json::from_str(&self.get(x, &format!("/block/{hash}")).await?)?;
        Ok(v["timestamp"].as_u64())
    }
}

/// How an HTTP status reads in an error, as the desktop's client writes it.
fn status_text(s: u16) -> String {
    let reason = match s {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    };
    if reason.is_empty() {
        s.to_string()
    } else {
        format!("{s} {reason}")
    }
}

/// Bitcoin Core over JSON-RPC (`http://user:password@127.0.0.1:8332`).
pub struct CoreRpc {
    url: String,
    auth: String,
}

impl CoreRpc {
    pub fn new(url: &str) -> Result<Self> {
        let mut u = url::Url::parse(url.trim())?;
        // The RPC password goes with every call: in the clear only to this computer.
        ensure!(
            u.scheme() == "https" || (u.scheme() == "http" && loopback(&u)),
            "a Bitcoin Core node on this computer (http://user:pass@127.0.0.1:8332) or over https"
        );
        let user = u.username().to_string();
        let pass = u.password().unwrap_or("").to_string();
        u.set_username("").map_err(|_| anyhow!("bad RPC URL"))?;
        u.set_password(None).map_err(|_| anyhow!("bad RPC URL"))?;
        Ok(Self {
            url: u.to_string(),
            auth: format!("Basic {}", base64(format!("{user}:{pass}").as_bytes())),
        })
    }

    async fn call<X: ExchangeWallet>(&self, x: &X, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "1.0", "id": "gk", "method": method, "params": params});
        let r = x
            .host()
            .http(HttpRequest {
                method: "POST".into(),
                url: self.url.clone(),
                headers: vec![
                    ("authorization".into(), self.auth.clone()),
                    ("content-type".into(), "application/json".into()),
                ],
                body: Some(serde_json::to_vec(&body)?),
                timeout_ms: TIMEOUT_MS,
                max_bytes: MAX_REPLY_BYTES as u32,
            })
            .await?;
        let r: Value = serde_json::from_slice(&r.body)?;
        if !r["error"].is_null() {
            bail!(
                "bitcoind {method}: {}",
                r["error"]["message"].as_str().unwrap_or("error")
            );
        }
        Ok(r["result"].clone())
    }

    async fn tip<X: ExchangeWallet>(&self, x: &X) -> Result<u32> {
        Ok(self
            .call(x, "getblockcount", json!([]))
            .await?
            .as_u64()
            .context("height")? as u32)
    }

    async fn outputs<X: ExchangeWallet>(&self, x: &X, address: &Address) -> Result<Vec<Utxo>> {
        let mut tries = 0;
        let r = loop {
            let r = self
                .call(
                    x,
                    "scantxoutset",
                    json!(["start", [format!("addr({address})")]]),
                )
                .await;
            match r {
                Err(e) if tries < SCAN_TRIES && e.to_string().contains(SCAN_BUSY) => {
                    tries += 1;
                    x.sleep(ms(SCAN_WAIT) as u32).await;
                }
                r => break r?,
            }
        };
        r["unspents"]
            .as_array()
            .context("unexpected scantxoutset reply")?
            .iter()
            .map(|u| {
                Ok(Utxo {
                    outpoint: OutPoint::new(
                        Txid::from_str(u["txid"].as_str().context("txid")?)?,
                        u["vout"].as_u64().context("vout")? as u32,
                    ),
                    value: Amount::from_btc(u["amount"].as_f64().context("amount")?)?,
                    height: u["height"].as_u64().map(|h| h as u32),
                })
            })
            .collect()
    }

    async fn is_spent<X: ExchangeWallet>(&self, x: &X, op: &OutPoint) -> Result<bool> {
        Ok(self
            .call(x, "gettxout", json!([op.txid.to_string(), op.vout, true]))
            .await?
            .is_null())
    }

    async fn in_block<X: ExchangeWallet>(
        &self,
        x: &X,
        txid: &Txid,
        height: u32,
    ) -> Result<Option<bool>> {
        let hash = self.call(x, "getblockhash", json!([height])).await?;
        let block = self.call(x, "getblock", json!([hash, 1])).await?;
        let id = txid.to_string();
        Ok(block["tx"]
            .as_array()
            .map(|t| t.iter().any(|x| x.as_str() == Some(id.as_str()))))
    }

    async fn spender<X: ExchangeWallet>(
        &self,
        x: &X,
        op: &OutPoint,
        from: u32,
    ) -> Result<Option<Transaction>> {
        let spends = |tx: &Transaction| tx.input.iter().any(|i| i.previous_output == *op);
        if let Ok(r) = self
            .call(
                x,
                "gettxspendingprevout",
                json!([[{"txid": op.txid.to_string(), "vout": op.vout}]]),
            )
            .await
            && let Some(id) = r[0]["spendingtxid"].as_str()
        {
            let raw = self.call(x, "getrawtransaction", json!([id])).await?;
            let tx: Transaction = deserialize_hex(raw.as_str().context("raw tx")?)?;
            if spends(&tx) {
                return Ok(Some(tx));
            }
        }
        let tip = self.tip(x).await?;
        for h in from.max(tip.saturating_sub(2_000))..=tip {
            let hash = self.call(x, "getblockhash", json!([h])).await?;
            let raw = self.call(x, "getblock", json!([hash, 0])).await?;
            let block: krypton_swap::bitcoin::Block =
                deserialize_hex(raw.as_str().context("block")?)?;
            if let Some(tx) = block.txdata.into_iter().find(|t| spends(t)) {
                return Ok(Some(tx));
            }
        }
        Ok(None)
    }

    async fn broadcast<X: ExchangeWallet>(&self, x: &X, tx: &Transaction) -> Result<Txid> {
        let r = self
            .call(x, "sendrawtransaction", json!([serialize_hex(tx)]))
            .await?;
        Ok(Txid::from_str(r.as_str().context("txid")?)?)
    }

    async fn fee_rate<X: ExchangeWallet>(&self, x: &X) -> Result<FeeRate> {
        let r = self.call(x, "estimatesmartfee", json!([3])).await.ok();
        let btc_per_kvb = r.and_then(|v| v["feerate"].as_f64()).unwrap_or(0.00002);
        let sat_vb = (btc_per_kvb * 1e8 / 1000.0).ceil().clamp(1.0, MAX_FEE_RATE) as u64;
        FeeRate::from_sat_per_vb(sat_vb).context("fee rate")
    }

    async fn unconfirmed<X: ExchangeWallet>(
        &self,
        x: &X,
        txid: &Txid,
    ) -> Result<Option<Unconfirmed>> {
        let Ok(v) = self
            .call(x, "getmempoolentry", json!([txid.to_string()]))
            .await
        else {
            return Ok(None);
        };
        let (Some(fee), Some(vsize)) = (v["fees"]["base"].as_f64(), v["vsize"].as_u64()) else {
            return Ok(None);
        };
        if vsize == 0 || !fee.is_finite() || !(0.0..21e6).contains(&fee) {
            return Ok(None);
        }
        Ok(Some(Unconfirmed {
            fee: (fee * 1e8).round() as u64,
            vsize,
            parents_confirmed: v["ancestorcount"].as_u64() == Some(1),
            seen: v["time"].as_u64().filter(|t| *t > 0),
        }))
    }

    async fn fee_estimates<X: ExchangeWallet>(&self, x: &X) -> Result<Vec<(u32, f64)>> {
        let mut out = Vec::new();
        for n in [1u32, 2, 3, 6, 12, 24, 144] {
            if let Ok(v) = self.call(x, "estimatesmartfee", json!([n])).await
                && let Some(btc_per_kvb) = v["feerate"].as_f64()
            {
                out.push((n, btc_per_kvb * 1e8 / 1000.0));
            }
        }
        Ok(clean_estimates(out))
    }

    async fn tx<X: ExchangeWallet>(&self, x: &X, txid: &Txid) -> Result<Option<Transaction>> {
        let Ok(raw) = self
            .call(x, "getrawtransaction", json!([txid.to_string()]))
            .await
        else {
            return Ok(None);
        };
        let tx: Transaction = deserialize_hex(raw.as_str().context("raw tx")?)?;
        ensure!(
            tx.compute_txid() == *txid,
            "bitcoind returned another transaction"
        );
        Ok(Some(tx))
    }

    async fn find_tx<X: ExchangeWallet>(
        &self,
        x: &X,
        txid: &Txid,
        hint: Option<u32>,
    ) -> Result<Option<Located>> {
        let ours = |e: &anyhow::Error| e.to_string().starts_with("bitcoind ");
        let mut r = self
            .call(x, "getrawtransaction", json!([txid.to_string(), true]))
            .await;
        if let (Err(e), Some(h)) = (&r, hint)
            && ours(e)
        {
            let hash = self.call(x, "getblockhash", json!([h])).await?;
            r = self
                .call(
                    x,
                    "getrawtransaction",
                    json!([txid.to_string(), true, hash]),
                )
                .await;
        }
        let v = match r {
            Ok(v) => v,
            Err(e) if ours(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let tx: Transaction = deserialize_hex(v["hex"].as_str().context("raw tx")?)?;
        ensure!(
            tx.compute_txid() == *txid,
            "bitcoind returned another transaction"
        );
        let (block, time) = match v["blockhash"].as_str() {
            Some(h) => {
                let hd = self.call(x, "getblockheader", json!([h])).await?;
                (hd["height"].as_u64().map(|x| x as u32), hd["time"].as_u64())
            }
            None => (None, None),
        };
        Ok(Some(Located {
            tx,
            block,
            time,
            confirmed: Some(v["blockhash"].is_string()),
        }))
    }

    async fn block_time<X: ExchangeWallet>(&self, x: &X, height: u32) -> Result<Option<u64>> {
        let hash = self.call(x, "getblockhash", json!([height])).await?;
        Ok(self.call(x, "getblockheader", json!([hash])).await?["time"].as_u64())
    }
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= c.len() {
                s.push(T[(n >> shift) as usize & 63] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_auth_is_base64() {
        assert_eq!(base64(b"gk:gk"), "Z2s6Z2s=");
        assert_eq!(base64(b"user:password"), "dXNlcjpwYXNzd29yZA==");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[test]
    fn the_settings_rules_are_those_of_the_desktop() {
        assert!(Chain::connect("esplora:https://mempool.space/api").is_ok());
        assert!(Chain::connect("http://127.0.0.1:3002").is_ok());
        assert!(Chain::connect("esplora:http://mempool.space/api").is_err());
        assert!(Chain::connect("rpc:http://gk:gk@127.0.0.1:18443").is_ok());
        assert!(Chain::connect("rpc:http://gk:gk@example.com:18443").is_err());
        let Ok(Chain::Esplora(e)) = Chain::connect("https://mempool.space/api/") else {
            panic!("esplora");
        };
        assert_eq!(
            e.bases,
            ["https://mempool.space/api", "https://blockstream.info/api"]
        );
        assert_eq!(status_text(404), "404 Not Found");
    }
}
