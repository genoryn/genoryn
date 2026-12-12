//! Reading and writing Bitcoin for swaps: an Esplora HTTP API (mempool.space, Blockstream
//! or your own) or a Bitcoin Core node over JSON-RPC.

use anyhow::Result;
#[cfg(feature = "net")]
use anyhow::{Context, anyhow, bail};
#[cfg(feature = "net")]
use bitcoin::consensus::encode::serialize_hex;
use bitcoin::{Address, Amount, FeeRate, Network, OutPoint, Transaction, Txid};
#[cfg(feature = "net")]
use serde_json::{Value, json};
#[cfg(feature = "net")]
use std::str::FromStr;
use std::time::Duration;

/// An output paying a watched address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Utxo {
    pub outpoint: OutPoint,
    pub value: Amount,
    /// Height of the block that confirmed it (`None` while in the mempool).
    pub height: Option<u32>,
}

/// What a transaction that is not in a block yet pays, as its server tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unconfirmed {
    pub fee: u64,
    pub vsize: u64,
    /// Everything it spends is in a block, so miners judge it by its own fee alone.
    pub parents_confirmed: bool,
    /// When the server first saw it (Unix time), where the server tells.
    pub seen: Option<u64>,
}

impl Unconfirmed {
    /// sat per virtual byte.
    pub fn rate(&self) -> f64 {
        self.fee as f64 / self.vsize.max(1) as f64
    }
}

/// The most inputs of a waiting transaction that are looked up one by one.
pub const MAX_PARENT_LOOKUPS: usize = 8;
/// The most requests one look at an address a stranger can pay costs
/// ([`BtcChain::unspent_within`]): a deposit or a swap's contract has a few outputs.
pub const STRANGER_LOOKUPS: usize = 64;

pub trait BtcChain {
    fn tip(&self) -> Result<u32>;
    /// Outputs paying `address`: at least every unspent one, confirmed or not.
    fn outputs(&self, address: &Address) -> Result<Vec<Utxo>>;
    fn is_spent(&self, op: &OutPoint) -> Result<bool>;
    /// The transaction spending `op`, confirmed or in the mempool. `from` is a block height
    /// at or below the one that confirmed `op` (where to start looking, if needed).
    fn spender(&self, op: &OutPoint, from: u32) -> Result<Option<Transaction>>;
    fn broadcast(&self, tx: &Transaction) -> Result<Txid>;
    /// A fee rate that confirms within about half an hour.
    fn fee_rate(&self) -> Result<FeeRate>;
    /// Transaction `txid`, checked against its id, when the server gives it; `None` when it
    /// cannot. A signature commits to the amount of the output it spends only, so the amounts
    /// a wallet signs for are read from the transactions themselves where possible.
    fn tx(&self, _txid: &Txid) -> Result<Option<Transaction>> {
        Ok(None)
    }
    /// The outputs paying `address` that nothing has spent, confirmed or not.
    fn unspent(&self, address: &Address) -> Result<Vec<Utxo>> {
        unspent_of(self, address)
    }
    /// [`Self::unspent`] for a look that a stranger can cause (an address someone else
    /// chose, or one anyone can pay dust to): at most `*budget` requests to the server,
    /// counted down. `Ok(None)` when the address cannot be read within them: a server that
    /// refuses its list of unspent outputs, or more outputs than are left to look at one by
    /// one. An error says the server did not answer, or the budget was spent before.
    fn unspent_within(&self, address: &Address, budget: &mut usize) -> Result<Option<Vec<Utxo>>> {
        anyhow::ensure!(*budget > 0, "no Bitcoin lookups left for now");
        *budget -= 1;
        let outs = self.outputs(address)?;
        if outs.len() > *budget {
            return Ok(None);
        }
        let mut coins: Vec<Utxo> = Vec::new();
        for u in outs {
            if coins.iter().any(|c| c.outpoint == u.outpoint) {
                continue;
            }
            *budget -= 1;
            if !self.is_spent(&u.outpoint)? {
                coins.push(u);
            }
        }
        Ok(Some(coins))
    }
    /// Whether [`Self::unspent`] shows payments that are not in a block yet. A server that
    /// does not (Bitcoin Core's `scantxoutset`) is asked about a wallet's own change one
    /// output at a time ([`Self::is_spent`] knows the mempool).
    fn lists_unconfirmed(&self) -> bool {
        true
    }
    /// Whether transaction `txid` is in the block at `height`; `None` when the server cannot
    /// say. Only read, for what a swap's proof shows of its payment.
    fn in_block(&self, _txid: &Txid, _height: u32) -> Result<Option<bool>> {
        Ok(None)
    }
    /// What the waiting transaction `txid` pays; `None` when it is in a block already, or
    /// when the server cannot say. Only read, to tell a person why a deposit waits.
    fn unconfirmed(&self, _txid: &Txid) -> Result<Option<Unconfirmed>> {
        Ok(None)
    }
    /// Fee rates (sat/vB) that get a transaction into a block within so many blocks, the
    /// soonest first. Empty when the server gives none.
    fn fee_estimates(&self) -> Result<Vec<(u32, f64)>> {
        Ok(vec![])
    }
    /// Transaction `txid` and the block that holds it, when the server knows it; `None`
    /// when it does not. `hint`: a block it may be in, for a server that finds a confirmed
    /// transaction only in its block (Bitcoin Core without -txindex). Only read, for what a
    /// wallet shows and proves of where its bitcoin went.
    fn find_tx(&self, txid: &Txid, hint: Option<u32>) -> Result<Option<Located>> {
        let Some(tx) = self.tx(txid)? else {
            return Ok(None);
        };
        let at = match hint {
            Some(h) if self.in_block(txid, h)? == Some(true) => Some(h),
            _ => None,
        };
        Ok(Some(Located {
            tx,
            block: at,
            time: match at {
                Some(h) => self.block_time(h)?,
                None => None,
            },
            confirmed: at.map(|_| true),
        }))
    }
    /// When block `height` was made (Unix time), where the server says. Only read.
    fn block_time(&self, _height: u32) -> Result<Option<u64>> {
        Ok(None)
    }
    /// Whether [`Self::spender`] is one request (an Esplora server), not a read of every
    /// block since the output (Bitcoin Core).
    fn spender_direct(&self) -> bool {
        true
    }
}

/// A transaction with where the server says it is ([`BtcChain::find_tx`]).
#[derive(Clone, Debug)]
pub struct Located {
    pub tx: Transaction,
    /// The block that holds it and that block's time.
    pub block: Option<u32>,
    pub time: Option<u64>,
    /// Whether it is in a block; `None` when the server does not say.
    pub confirmed: Option<bool>,
}

/// Estimates as servers give them, made safe to use: finite, above zero, capped, in order.
pub fn clean_estimates(mut v: Vec<(u32, f64)>) -> Vec<(u32, f64)> {
    v.retain(|(n, r)| *n >= 1 && r.is_finite() && *r > 0.0);
    for (_, r) in v.iter_mut() {
        *r = r.min(MAX_FEE_RATE);
    }
    v.sort_by_key(|(n, _)| *n);
    v.dedup_by_key(|(n, _)| *n);
    v
}

/// How far back a swap's payment is looked for (blocks, four days): reports arrive within
/// hours of the swap, and a server that scans blocks for the spender (Bitcoin Core) must
/// not be sent far back for a payment that is not there.
pub const CLAIM_LOOKBACK: u32 = 576;

/// What the chain shows was taken out of the swap contract `htlc` with `secret`: the
/// bitcoin (sat) that the transaction spending `funding` pays out, if that transaction
/// spends nothing else, spends it by the contract's script and reveals the secret.
/// 0 when there is no such transaction (yet).
pub fn claimed_from(
    chain: &(impl BtcChain + ?Sized),
    htlc: &crate::Htlc,
    funding: &OutPoint,
    funded_height: u32,
    secret: &[u8; 32],
) -> Result<u64> {
    Ok(claim_of(chain, htlc, funding, funded_height, secret)?.map_or(0, |c| c.1))
}

/// [`claimed_from`] with the transaction that did it: its id and what it pays out (sat).
/// `None` when no transaction took the bitcoin out of the contract with the secret (yet).
pub fn claim_of(
    chain: &(impl BtcChain + ?Sized),
    htlc: &crate::Htlc,
    funding: &OutPoint,
    funded_height: u32,
    secret: &[u8; 32],
) -> Result<Option<(Txid, u64)>> {
    let tip = chain.tip()?;
    anyhow::ensure!(
        funded_height > 0
            && funded_height <= tip
            && funded_height.saturating_add(CLAIM_LOOKBACK) >= tip,
        "the payment of this swap is not in a recent Bitcoin block"
    );
    let Some(tx) = chain.spender(funding, funded_height)? else {
        return Ok(None);
    };
    let script = htlc.script();
    let by_contract = tx.input.len() == 1
        && tx.input[0].previous_output == *funding
        && tx.input[0].witness.last() == Some(script.as_bytes())
        && tx.input[0].witness.iter().any(|w| w == secret);
    Ok(by_contract.then(|| {
        (
            tx.compute_txid(),
            tx.output
                .iter()
                .fold(0u64, |a, o| a.saturating_add(o.value.to_sat())),
        )
    }))
}

/// The unspent outputs of `address`, from its outputs and one look at each.
fn unspent_of<C: BtcChain + ?Sized>(chain: &C, address: &Address) -> Result<Vec<Utxo>> {
    let mut coins: Vec<Utxo> = Vec::new();
    for u in chain.outputs(address)? {
        if !coins.iter().any(|c| c.outpoint == u.outpoint) && !chain.is_spent(&u.outpoint)? {
            coins.push(u);
        }
    }
    Ok(coins)
}

#[cfg(feature = "net")]
fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .user_agent("genoryn-krypton-wallet")
        .build()?)
}

/// No Bitcoin server answered (no connection, a timeout, an error of the server itself, or
/// its refusal of too many requests): nothing about the chain was learned, and asking again
/// later is all there is to do. It names the servers that were tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away(pub String);

impl std::fmt::Display for Away {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no Bitcoin server answered ({} tried)", self.0)
    }
}

impl std::error::Error for Away {}

/// Whether `e` says that the Bitcoin server was away (see [`Away`]).
pub fn away(e: &anyhow::Error) -> Option<&Away> {
    e.chain().find_map(|c| c.downcast_ref::<Away>())
}

/// The public servers that stand in for a public one that does not answer. Each speaks the
/// same API and follows the same chain. The two stand in for each other whichever of them
/// the setting names; any other server (the owner's own) has none, so the wallet's
/// addresses are shown to no server but that one.
pub fn stand_ins(base: &str) -> &'static [&'static str] {
    match base {
        "https://mempool.space/api" => &["https://blockstream.info/api"],
        "https://blockstream.info/api" => &["https://mempool.space/api"],
        "https://mempool.space/testnet/api" => &["https://blockstream.info/testnet/api"],
        "https://blockstream.info/testnet/api" => &["https://mempool.space/testnet/api"],
        _ => &[],
    }
}

/// Which server of a group answered last, and whether the whole group was just found away.
#[cfg(feature = "net")]
#[derive(Clone, Copy)]
struct Seen {
    /// The server to ask first, and since when (the first one again after [`RETURN`]).
    first: usize,
    since: std::time::Instant,
    /// Until then requests fail at once: no server could be reached a moment ago.
    away_until: Option<std::time::Instant>,
    /// The highest block any server of the group told of, and when: a server that is
    /// blocks behind it is not believed (see [`TIP_SLACK`]).
    tip: Option<(u32, std::time::Instant)>,
}

#[cfg(feature = "net")]
static SEEN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Seen>>> =
    std::sync::LazyLock::new(Default::default);
/// A stand-in is asked first for this long, then the server of the setting again.
pub const RETURN: Duration = Duration::from_secs(300);
/// After no server could be reached at all, further requests fail at once for this long.
/// A server that was reached and refused (an error of its own, too many requests) does
/// not start the pause: it may refuse one kind of request and answer every other.
pub const AWAY_PAUSE: Duration = Duration::from_secs(20);
/// A server that tells of a tip more than this many blocks below the highest one a server
/// of the group told of is behind the chain: its tip is not taken. Swaps decide by the tip
/// whether a lock has ended, and one server standing in for another must not turn the
/// clock back. Two servers that follow the same chain differ by a block for moments.
pub const TIP_SLACK: u32 = 2;
/// For how long the highest tip is remembered (a chain does not shrink; a test network
/// that was started again does).
pub const TIP_MEMORY: Duration = Duration::from_secs(1800);
/// Between the two rounds through the servers.
pub const ROUND_PAUSE: Duration = Duration::from_millis(400);

/// The highest fee rate (sat/vB) taken from a Bitcoin server: above any rate the network has
/// needed to confirm within hours, so a broken or hostile server cannot make a payment burn its
/// value in fees.
pub const MAX_FEE_RATE: f64 = 500.0;

/// Whether `url` is plain http to this computer: the host is exactly a loopback name or
/// address, with no user name in front of it (so `http://127.0.0.1.example.com` or
/// `http://127.0.0.1:1@example.com` is not).
pub fn is_local_http(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|u| {
        u.scheme() == "http" && u.username().is_empty() && u.password().is_none() && loopback(&u)
    })
}

/// Whether `url` is a Bitcoin Core RPC address on this computer: plain http to a loopback
/// host, with the RPC user name and password in front of it allowed.
pub fn is_local_rpc(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|u| u.scheme() == "http" && loopback(&u))
}

/// Whether `url` is https to a named host, with no user name in front of it.
pub fn is_remote_https(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.host_str().is_some_and(|h| !h.is_empty())
    })
}

pub fn loopback(u: &url::Url) -> bool {
    u.host_str().is_some_and(|h| {
        h.eq_ignore_ascii_case("localhost")
            || h.parse::<std::net::Ipv4Addr>()
                .is_ok_and(|a| a.is_loopback())
            || h.trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::Ipv6Addr>()
                .is_ok_and(|a| a.is_loopback())
    })
}

/// Default public Esplora API for a network.
pub fn default_esplora(n: Network) -> &'static str {
    match n {
        Network::Bitcoin => "https://mempool.space/api",
        Network::Testnet => "https://mempool.space/testnet/api",
        Network::Testnet4 => "https://mempool.space/testnet4/api",
        Network::Signet => "https://mempool.space/signet/api",
        _ => "http://127.0.0.1:3002",
    }
}

/// `esplora:<url>` or `rpc:<url with user:password>`; a bare URL means Esplora.
#[cfg(feature = "net")]
pub fn connect(spec: &str) -> Result<Box<dyn BtcChain + Send + Sync>> {
    let spec = spec.trim();
    if let Some(u) = spec.strip_prefix("rpc:") {
        Ok(Box::new(CoreRpc::new(u)?))
    } else {
        Ok(Box::new(Esplora::new(
            spec.strip_prefix("esplora:").unwrap_or(spec),
        )?))
    }
}

#[cfg(feature = "net")]
pub struct Esplora {
    /// The server of the setting, then its stand-ins.
    bases: Vec<String>,
    http: reqwest::blocking::Client,
}

/// The most a Bitcoin server's answer is read (a transaction list, or a 4 MB transaction in
/// hex): a hostile server cannot make the wallet or node hold more.
pub const MAX_REPLY_BYTES: u64 = 16 * 1024 * 1024;

/// The body of a reply, at most [`MAX_REPLY_BYTES`].
#[cfg(feature = "net")]
fn body(r: reqwest::blocking::Response) -> Result<String> {
    use std::io::Read;
    let mut s = String::new();
    r.take(MAX_REPLY_BYTES + 1).read_to_string(&mut s)?;
    anyhow::ensure!(
        s.len() as u64 <= MAX_REPLY_BYTES,
        "the Bitcoin server's answer is too large"
    );
    Ok(s)
}

#[cfg(feature = "net")]
impl Esplora {
    pub fn new(base: &str) -> Result<Self> {
        let base = base.trim().trim_end_matches('/').to_string();
        anyhow::ensure!(
            is_remote_https(&base) || is_local_http(&base),
            "the Bitcoin API must use https (or run on this computer)"
        );
        let mut bases = vec![base];
        bases.extend(stand_ins(&bases[0]).iter().map(|s| s.to_string()));
        Ok(Self {
            bases,
            http: http()?,
        })
    }

    /// A server with the stand-ins named here (tests: servers on this computer).
    pub fn with_stand_ins(base: &str, others: &[&str]) -> Result<Self> {
        let mut e = Self::new(base)?;
        e.bases.truncate(1);
        for o in others {
            let o = o.trim().trim_end_matches('/').to_string();
            anyhow::ensure!(
                is_remote_https(&o) || is_local_http(&o),
                "the Bitcoin API must use https (or run on this computer)"
            );
            e.bases.push(o);
        }
        Ok(e)
    }

    /// The servers by name, as an error tells them.
    fn names(&self) -> String {
        self.bases
            .iter()
            .map(|b| {
                reqwest::Url::parse(b)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| b.clone())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// One request, to the server that answered last and, when it does not answer, to the
    /// others, twice round. An answer is any reply but an error of the server itself (5xx)
    /// or its refusal of too many requests (429): "not found" is an answer.
    fn ask(
        &self,
        what: &dyn Fn(&str) -> reqwest::blocking::RequestBuilder,
    ) -> Result<(reqwest::StatusCode, String)> {
        let now = std::time::Instant::now();
        let key = &self.bases[0];
        let first = {
            let mut m = SEEN.lock().unwrap_or_else(|p| p.into_inner());
            let s = m.entry(key.clone()).or_insert(Seen {
                first: 0,
                since: now,
                away_until: None,
                tip: None,
            });
            if s.away_until.is_some_and(|t| now < t) {
                return Err(Away(self.names()).into());
            }
            if s.first != 0 && now.duration_since(s.since) >= RETURN {
                s.first = 0;
                s.since = now;
            }
            s.first.min(self.bases.len() - 1)
        };
        let n = self.bases.len();
        // Whether any server was reached (and refused): then the others are not kept from
        // being asked the next thing.
        let mut reached = false;
        for round in 0..2 {
            for k in 0..n {
                let i = (first + k) % n;
                let got = what(&self.bases[i]).send().ok().and_then(|r| {
                    reached = true;
                    let status = r.status();
                    (!status.is_server_error() && status != reqwest::StatusCode::TOO_MANY_REQUESTS)
                        .then(|| body(r).ok().map(|b| (status, b)))
                        .flatten()
                });
                if let Some(answer) = got {
                    let mut m = SEEN.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(s) = m.get_mut(key) {
                        if s.first != i {
                            s.first = i;
                            s.since = std::time::Instant::now();
                        }
                        s.away_until = None;
                    }
                    return Ok(answer);
                }
            }
            if round == 0 {
                std::thread::sleep(ROUND_PAUSE);
            }
        }
        if !reached && let Some(s) = SEEN.lock().unwrap_or_else(|p| p.into_inner()).get_mut(key) {
            s.away_until = Some(std::time::Instant::now() + AWAY_PAUSE);
        }
        Err(Away(self.names()).into())
    }

    /// The tip one server tells of, asked once (`None`: it did not answer with a height).
    fn tip_of(&self, i: usize) -> Option<u32> {
        let r = self
            .http
            .get(format!("{}/blocks/tip/height", self.bases[i]))
            .send()
            .ok()?;
        if !r.status().is_success() {
            return None;
        }
        body(r).ok()?.trim().parse().ok()
    }

    fn get(&self, path: &str) -> Result<String> {
        let (status, body) = self.ask(&|base| self.http.get(format!("{base}{path}")))?;
        if !status.is_success() {
            bail!(
                "Bitcoin API {path}: {status} {}",
                body.chars().take(200).collect::<String>()
            );
        }
        Ok(body)
    }
    /// The server's own list of the unspent outputs of an address: complete, however
    /// many other payments the address has seen (its transaction list is one page).
    fn utxo(&self, address: &Address) -> Result<Vec<Utxo>> {
        let v: Value = serde_json::from_str(&self.get(&format!("/address/{address}/utxo"))?)?;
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
}

#[cfg(feature = "net")]
impl BtcChain for Esplora {
    fn tip(&self) -> Result<u32> {
        let mut h: u32 = self.get("/blocks/tip/height")?.trim().parse()?;
        // One server alone is taken at its word, as it always was.
        if self.bases.len() == 1 {
            return Ok(h);
        }
        let key = &self.bases[0];
        let known = SEEN
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .and_then(|s| s.tip)
            .filter(|(_, at)| at.elapsed() < TIP_MEMORY)
            .map(|(t, _)| t);
        if let Some(top) = known.filter(|top| h.saturating_add(TIP_SLACK) < *top) {
            // The server that answered is blocks behind what another one told of: the
            // others are asked, and the one furthest ahead is asked first from now on.
            let mut best = None;
            for i in 0..self.bases.len() {
                if let Some(t) = self.tip_of(i).filter(|t| best.is_none_or(|(b, _)| *t > b)) {
                    best = Some((t, i));
                }
            }
            match best.filter(|(t, _)| t.saturating_add(TIP_SLACK) >= top) {
                Some((t, i)) => {
                    h = t;
                    if let Some(s) = SEEN.lock().unwrap_or_else(|p| p.into_inner()).get_mut(key) {
                        s.first = i;
                        s.since = std::time::Instant::now();
                    }
                }
                // Every server that answers is behind: nothing is known of the tip.
                None => return Err(Away(self.names()).into()),
            }
        }
        if let Some(s) = SEEN.lock().unwrap_or_else(|p| p.into_inner()).get_mut(key) {
            let top = known.map_or(h, |k| k.max(h));
            s.tip = Some((top, std::time::Instant::now()));
        }
        Ok(h)
    }
    fn outputs(&self, address: &Address) -> Result<Vec<Utxo>> {
        let txs: Value = serde_json::from_str(&self.get(&format!("/address/{address}/txs"))?)?;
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
    fn is_spent(&self, op: &OutPoint) -> Result<bool> {
        let v: Value =
            serde_json::from_str(&self.get(&format!("/tx/{}/outspend/{}", op.txid, op.vout))?)?;
        Ok(v["spent"].as_bool().unwrap_or(false))
    }
    fn in_block(&self, txid: &Txid, height: u32) -> Result<Option<bool>> {
        let s: Value = serde_json::from_str(&self.get(&format!("/tx/{txid}/status"))?)?;
        Ok(Some(
            s["confirmed"].as_bool() == Some(true)
                && s["block_height"].as_u64() == Some(u64::from(height)),
        ))
    }
    fn spender(&self, op: &OutPoint, _from: u32) -> Result<Option<Transaction>> {
        let v: Value =
            serde_json::from_str(&self.get(&format!("/tx/{}/outspend/{}", op.txid, op.vout))?)?;
        let Some(id) = v["txid"]
            .as_str()
            .filter(|_| v["spent"].as_bool() == Some(true))
        else {
            return Ok(None);
        };
        let id = Txid::from_str(id)?;
        let raw = self.get(&format!("/tx/{id}/hex"))?;
        let tx: Transaction = bitcoin::consensus::encode::deserialize_hex(raw.trim())?;
        anyhow::ensure!(
            tx.compute_txid() == id,
            "the Bitcoin API returned another transaction"
        );
        Ok(Some(tx))
    }
    fn broadcast(&self, tx: &Transaction) -> Result<Txid> {
        let hex = serialize_hex(tx);
        let (status, body) =
            self.ask(&|base| self.http.post(format!("{base}/tx")).body(hex.clone()))?;
        if !status.is_success() {
            // A server that has it already (a send whose answer was lost, or sent through
            // the other server a moment ago): it is sent.
            if already_known(&body) {
                return Ok(tx.compute_txid());
            }
            bail!(
                "Bitcoin broadcast refused: {}",
                body.chars().take(300).collect::<String>()
            );
        }
        Ok(Txid::from_str(body.trim())?)
    }
    /// The server's own list of unspent outputs; if it does not give one (some refuse it
    /// for busy addresses), the outputs are looked at one by one instead.
    fn unspent(&self, address: &Address) -> Result<Vec<Utxo>> {
        self.utxo(address).or_else(|_| unspent_of(self, address))
    }
    /// The server's own list only, one request: a refusal is not followed by a look at
    /// every output, which for an address paid thousands of times is thousands of requests.
    fn unspent_within(&self, address: &Address, budget: &mut usize) -> Result<Option<Vec<Utxo>>> {
        anyhow::ensure!(*budget > 0, "no Bitcoin lookups left for now");
        *budget -= 1;
        match self.utxo(address) {
            Ok(v) => Ok(Some(v)),
            Err(e) if away(&e).is_some() => Err(e),
            Err(_) => Ok(None),
        }
    }
    fn fee_rate(&self) -> Result<FeeRate> {
        let v: Value = serde_json::from_str(&self.get("/fee-estimates")?)?;
        let r = v["3"].as_f64().or_else(|| v["6"].as_f64()).unwrap_or(2.0);
        FeeRate::from_sat_per_vb(r.ceil().clamp(1.0, MAX_FEE_RATE) as u64).context("fee rate")
    }
    fn unconfirmed(&self, txid: &Txid) -> Result<Option<Unconfirmed>> {
        let v: Value = serde_json::from_str(&self.get(&format!("/tx/{txid}"))?)?;
        if v["status"]["confirmed"].as_bool() != Some(false) {
            return Ok(None);
        }
        let (Some(fee), Some(weight)) = (v["fee"].as_u64(), v["weight"].as_u64()) else {
            return Ok(None);
        };
        if weight == 0 {
            return Ok(None);
        }
        // Its own parents, one look each: a transaction that spends waiting ones is not
        // judged by its own fee alone.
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
                let st: Value = serde_json::from_str(&self.get(&format!("/tx/{id}/status"))?)?;
                if st["confirmed"].as_bool() != Some(true) {
                    parents_confirmed = false;
                    break;
                }
            }
        }
        // mempool.space tells when it first saw a transaction; other servers do not.
        let seen = self
            .get(&format!("/v1/transaction-times?txId[]={txid}"))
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
    fn fee_estimates(&self) -> Result<Vec<(u32, f64)>> {
        let v: Value = serde_json::from_str(&self.get("/fee-estimates")?)?;
        Ok(clean_estimates(
            v.as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, r)| Some((k.parse::<u32>().ok()?, r.as_f64()?)))
                .collect(),
        ))
    }
    fn tx(&self, txid: &Txid) -> Result<Option<Transaction>> {
        let raw = self.get(&format!("/tx/{txid}/hex"))?;
        let tx: Transaction = bitcoin::consensus::encode::deserialize_hex(raw.trim())?;
        anyhow::ensure!(
            tx.compute_txid() == *txid,
            "the Bitcoin API returned another transaction"
        );
        Ok(Some(tx))
    }
    fn find_tx(&self, txid: &Txid, _hint: Option<u32>) -> Result<Option<Located>> {
        let path = format!("/tx/{txid}");
        let (status, body) = self.ask(&|base| self.http.get(format!("{base}{path}")))?;
        // A transaction the server does not know is answered 404 (or 400 by some).
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::BAD_REQUEST {
            return Ok(None);
        }
        if !status.is_success() {
            bail!("Bitcoin API {path}: {status}");
        }
        let v: Value = serde_json::from_str(&body)?;
        let Some(tx) = self.tx(txid)? else {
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
    fn block_time(&self, height: u32) -> Result<Option<u64>> {
        let hash =
            bitcoin::BlockHash::from_str(self.get(&format!("/block-height/{height}"))?.trim())?;
        let v: Value = serde_json::from_str(&self.get(&format!("/block/{hash}"))?)?;
        Ok(v["timestamp"].as_u64())
    }
}

/// What a server says to a transaction it has in its mempool or in a block already.
pub fn already_known(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    b.contains("txn-already-known")
        || b.contains("txn-already-in-mempool")
        || b.contains("already in block chain")
        || b.contains("transaction already in")
        || b.contains("already in utxo set")
}

/// What Bitcoin Core answers to a `scantxoutset` while another one runs, and how long a
/// look waits for its turn (5 seconds in all).
pub const SCAN_BUSY: &str = "Scan already in progress";
pub const SCAN_TRIES: u32 = 20;
pub const SCAN_WAIT: Duration = Duration::from_millis(250);

/// Bitcoin Core over JSON-RPC (`http://user:password@127.0.0.1:8332`).
#[cfg(feature = "net")]
pub struct CoreRpc {
    url: reqwest::Url,
    user: String,
    pass: String,
    http: reqwest::blocking::Client,
}

#[cfg(feature = "net")]
impl CoreRpc {
    pub fn new(url: &str) -> Result<Self> {
        let mut u = reqwest::Url::parse(url.trim())?;
        // The RPC password goes with every call: in the clear only to this computer.
        anyhow::ensure!(
            u.scheme() == "https" || (u.scheme() == "http" && loopback(&u)),
            "a Bitcoin Core node on this computer (http://user:pass@127.0.0.1:8332) or over https"
        );
        let user = u.username().to_string();
        let pass = u.password().unwrap_or("").to_string();
        u.set_username("").map_err(|_| anyhow!("bad RPC URL"))?;
        u.set_password(None).map_err(|_| anyhow!("bad RPC URL"))?;
        Ok(Self {
            url: u,
            user,
            pass,
            http: http()?,
        })
    }
    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let r: Value = serde_json::from_str(&body(
            self.http
                .post(self.url.clone())
                .basic_auth(&self.user, Some(&self.pass))
                .json(&json!({"jsonrpc": "1.0", "id": "gk", "method": method, "params": params}))
                .send()?,
        )?)?;
        if !r["error"].is_null() {
            bail!(
                "bitcoind {method}: {}",
                r["error"]["message"].as_str().unwrap_or("error")
            );
        }
        Ok(r["result"].clone())
    }
}

#[cfg(feature = "net")]
impl BtcChain for CoreRpc {
    fn tip(&self) -> Result<u32> {
        Ok(self
            .call("getblockcount", json!([]))?
            .as_u64()
            .context("height")? as u32)
    }
    fn outputs(&self, address: &Address) -> Result<Vec<Utxo>> {
        // Bitcoin Core runs one scan at a time, for all its callers: a look that meets
        // another one (this wallet's own, or another program's) asks again for a few
        // seconds before it gives up.
        let mut tries = 0;
        let r = loop {
            let r = self.call(
                "scantxoutset",
                json!(["start", [format!("addr({address})")]]),
            );
            match r {
                Err(e) if tries < SCAN_TRIES && e.to_string().contains(SCAN_BUSY) => {
                    tries += 1;
                    std::thread::sleep(SCAN_WAIT);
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
    fn is_spent(&self, op: &OutPoint) -> Result<bool> {
        Ok(self
            .call("gettxout", json!([op.txid.to_string(), op.vout, true]))?
            .is_null())
    }
    fn lists_unconfirmed(&self) -> bool {
        false
    }
    fn in_block(&self, txid: &Txid, height: u32) -> Result<Option<bool>> {
        let hash = self.call("getblockhash", json!([height]))?;
        let block = self.call("getblock", json!([hash, 1]))?;
        let id = txid.to_string();
        Ok(block["tx"]
            .as_array()
            .map(|t| t.iter().any(|x| x.as_str() == Some(id.as_str()))))
    }
    fn spender(&self, op: &OutPoint, from: u32) -> Result<Option<Transaction>> {
        let spends = |tx: &Transaction| tx.input.iter().any(|i| i.previous_output == *op);
        let decode = |hex: &str| -> Result<Transaction> {
            Ok(bitcoin::consensus::encode::deserialize_hex(hex)?)
        };
        // Mempool first (Bitcoin Core 24+), then the blocks since `from`.
        if let Ok(r) = self.call(
            "gettxspendingprevout",
            json!([[{"txid": op.txid.to_string(), "vout": op.vout}]]),
        ) && let Some(id) = r[0]["spendingtxid"].as_str()
        {
            let raw = self.call("getrawtransaction", json!([id]))?;
            let tx = decode(raw.as_str().context("raw tx")?)?;
            if spends(&tx) {
                return Ok(Some(tx));
            }
        }
        let tip = self.tip()?;
        for h in from.max(tip.saturating_sub(2_000))..=tip {
            let hash = self.call("getblockhash", json!([h]))?;
            let raw = self.call("getblock", json!([hash, 0]))?;
            let block: bitcoin::Block =
                bitcoin::consensus::encode::deserialize_hex(raw.as_str().context("block")?)?;
            if let Some(tx) = block.txdata.into_iter().find(|t| spends(t)) {
                return Ok(Some(tx));
            }
        }
        Ok(None)
    }
    fn broadcast(&self, tx: &Transaction) -> Result<Txid> {
        let r = self.call("sendrawtransaction", json!([serialize_hex(tx)]))?;
        Ok(Txid::from_str(r.as_str().context("txid")?)?)
    }
    fn fee_rate(&self) -> Result<FeeRate> {
        let r = self.call("estimatesmartfee", json!([3])).ok();
        let btc_per_kvb = r.and_then(|v| v["feerate"].as_f64()).unwrap_or(0.00002);
        let sat_vb = (btc_per_kvb * 1e8 / 1000.0).ceil().clamp(1.0, MAX_FEE_RATE) as u64;
        FeeRate::from_sat_per_vb(sat_vb).context("fee rate")
    }
    fn unconfirmed(&self, txid: &Txid) -> Result<Option<Unconfirmed>> {
        // Not in the mempool: in a block, or unknown to this node.
        let Ok(v) = self.call("getmempoolentry", json!([txid.to_string()])) else {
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
    fn fee_estimates(&self) -> Result<Vec<(u32, f64)>> {
        let mut out = Vec::new();
        for n in [1u32, 2, 3, 6, 12, 24, 144] {
            if let Ok(v) = self.call("estimatesmartfee", json!([n]))
                && let Some(btc_per_kvb) = v["feerate"].as_f64()
            {
                out.push((n, btc_per_kvb * 1e8 / 1000.0));
            }
        }
        Ok(clean_estimates(out))
    }
    fn tx(&self, txid: &Txid) -> Result<Option<Transaction>> {
        // Without -txindex Bitcoin Core finds only mempool and wallet transactions.
        let Ok(raw) = self.call("getrawtransaction", json!([txid.to_string()])) else {
            return Ok(None);
        };
        let tx: Transaction =
            bitcoin::consensus::encode::deserialize_hex(raw.as_str().context("raw tx")?)?;
        anyhow::ensure!(
            tx.compute_txid() == *txid,
            "bitcoind returned another transaction"
        );
        Ok(Some(tx))
    }
    fn find_tx(&self, txid: &Txid, hint: Option<u32>) -> Result<Option<Located>> {
        // An error of bitcoind's own ("No such mempool or blockchain transaction") says it
        // does not have it; one of the connection is passed on.
        let ours = |e: &anyhow::Error| e.to_string().starts_with("bitcoind ");
        let mut r = self.call("getrawtransaction", json!([txid.to_string(), true]));
        if let (Err(e), Some(h)) = (&r, hint)
            && ours(e)
        {
            // Without -txindex a confirmed transaction is found in its block only.
            let hash = self.call("getblockhash", json!([h]))?;
            r = self.call("getrawtransaction", json!([txid.to_string(), true, hash]));
        }
        let v = match r {
            Ok(v) => v,
            Err(e) if ours(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let tx: Transaction =
            bitcoin::consensus::encode::deserialize_hex(v["hex"].as_str().context("raw tx")?)?;
        anyhow::ensure!(
            tx.compute_txid() == *txid,
            "bitcoind returned another transaction"
        );
        let (block, time) = match v["blockhash"].as_str() {
            Some(h) => {
                let hd = self.call("getblockheader", json!([h]))?;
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
    fn block_time(&self, height: u32) -> Result<Option<u64>> {
        let hash = self.call("getblockhash", json!([height]))?;
        Ok(self.call("getblockheader", json!([hash]))?["time"].as_u64())
    }
    fn spender_direct(&self) -> bool {
        false
    }
}

#[cfg(all(test, feature = "net"))]
mod tests {
    use super::*;

    #[test]
    fn only_this_computer_counts_as_local() {
        for u in [
            "http://127.0.0.1:3002",
            "http://localhost:3002/api",
            "http://[::1]:3002",
            "http://127.0.0.2:8080",
        ] {
            assert!(is_local_http(u), "{u}");
        }
        for u in [
            "http://127.0.0.1.example.com/api",
            "http://127.0.0.1:1@example.com/",
            "http://localhost.example.com",
            "http://user@127.0.0.1:3002",
            "https://127.0.0.1:3002",
            "http://10.0.0.1:3002",
            "ftp://127.0.0.1",
        ] {
            assert!(!is_local_http(u), "{u}");
        }
        assert!(is_local_rpc("http://user:pass@127.0.0.1:8332"));
        assert!(!is_local_rpc("http://user:pass@127.0.0.1.example.com:8332"));
        assert!(!is_local_rpc("http://127.0.0.1:1@example.com:8332"));
        assert!(is_remote_https("https://mempool.space/api"));
        assert!(!is_remote_https("https://user@mempool.space/api"));
        assert!(!is_remote_https("http://mempool.space/api"));
        assert!(Esplora::new("http://127.0.0.1.example.com/api").is_err());
        assert!(CoreRpc::new("http://u:p@example.com:8332").is_err());
        assert!(CoreRpc::new("http://u:p@127.0.0.1:8332").is_ok());
    }

    /// A server on this computer that gives every request the same answer; its address.
    fn server(status: u16, body: &'static str) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut b = [0u8; 2048];
                let mut seen = Vec::new();
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => seen.extend_from_slice(&b[..n]),
                    }
                }
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        at
    }

    /// An Esplora stand-in that refuses the list of unspent outputs of every address, as
    /// servers do for busy ones, and shows one transaction paying `address` `n` times. It
    /// counts the requests it gets.
    fn dusted(
        address: &Address,
        n: usize,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let spk = address.script_pubkey().to_hex_string();
        let vout: Vec<Value> = (0..n)
            .map(|_| json!({"scriptpubkey": spk, "value": 546}))
            .collect();
        let txs = json!([{"txid": "aa".repeat(32), "status": {"block_height": 100}, "vout": vout}])
            .to_string();
        let count = std::sync::Arc::new(AtomicUsize::new(0));
        let seen_by = count.clone();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                seen_by.fetch_add(1, Ordering::SeqCst);
                let mut b = [0u8; 2048];
                let mut seen = Vec::new();
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => seen.extend_from_slice(&b[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&seen);
                let (status, body) = if line.contains("/utxo") {
                    (400, "Too many unspent transaction outputs".to_string())
                } else if line.contains("/txs") {
                    (200, txs.clone())
                } else {
                    (200, r#"{"spent":false}"#.to_string())
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (at, count)
    }

    /// Final review of 1.0.67, 1: an address someone paid hundreds of times, on a server that
    /// refuses its list of unspent outputs. `unspent` then looks at every output, one request
    /// each; `unspent_within` asks once and says it cannot read the address.
    #[test]
    fn a_dusted_address_costs_one_request_within_a_budget() {
        use std::sync::atomic::Ordering;
        let address = crate::deposit::address(&[3; 64], 2, Network::Regtest);
        let (at, count) = dusted(&address, 300);
        let e = Esplora::with_stand_ins(&at, &[]).unwrap();
        assert_eq!(e.unspent(&address).unwrap().len(), 300);
        assert!(
            count.load(Ordering::SeqCst) > 300,
            "the fallback: one request an output"
        );
        count.store(0, Ordering::SeqCst);
        let mut budget = 10;
        assert_eq!(e.unspent_within(&address, &mut budget).unwrap(), None);
        assert_eq!((count.load(Ordering::SeqCst), budget), (1, 9));
        let mut none = 0;
        assert!(e.unspent_within(&address, &mut none).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // A server that does not answer at all is no answer, not an unreadable address.
        let away = Esplora::with_stand_ins(&nobody(), &[]).unwrap();
        assert!(away.unspent_within(&address, &mut budget).is_err());
    }

    /// The same bound for a server that lists outputs (Bitcoin Core): more outputs than the
    /// budget leaves are not looked at one by one.
    #[test]
    fn a_listing_server_looks_at_no_more_outputs_than_the_budget() {
        use std::cell::Cell;
        struct Many(usize, Cell<usize>);
        impl BtcChain for Many {
            fn tip(&self) -> Result<u32> {
                Ok(1)
            }
            fn outputs(&self, _: &Address) -> Result<Vec<Utxo>> {
                self.1.set(self.1.get() + 1);
                Ok((0..self.0)
                    .map(|i| Utxo {
                        outpoint: OutPoint::new(
                            Txid::from_str(&"11".repeat(32)).unwrap(),
                            i as u32,
                        ),
                        value: Amount::from_sat(546),
                        height: Some(1),
                    })
                    .collect())
            }
            fn is_spent(&self, _: &OutPoint) -> Result<bool> {
                self.1.set(self.1.get() + 1);
                Ok(false)
            }
            fn spender(&self, _: &OutPoint, _: u32) -> Result<Option<Transaction>> {
                Ok(None)
            }
            fn broadcast(&self, _: &Transaction) -> Result<Txid> {
                bail!("no")
            }
            fn fee_rate(&self) -> Result<FeeRate> {
                Ok(FeeRate::from_sat_per_vb(1).unwrap())
            }
        }
        let address = crate::deposit::address(&[3; 64], 2, Network::Regtest);
        let busy = Many(3_000, Cell::new(0));
        let mut budget = 20;
        assert_eq!(busy.unspent_within(&address, &mut budget).unwrap(), None);
        assert_eq!(busy.1.get(), 1);
        let few = Many(3, Cell::new(0));
        let mut budget = 20;
        assert_eq!(
            few.unspent_within(&address, &mut budget)
                .unwrap()
                .unwrap()
                .len(),
            3
        );
        assert_eq!((few.1.get(), budget), (4, 16));
    }

    /// An address on this computer where nothing listens.
    fn nobody() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    }

    #[test]
    fn another_server_stands_in_for_one_that_does_not_answer() {
        // No connection at all, an error of the server itself, too many requests: each time
        // the stand-in is asked, and its answer is the answer.
        for bad in [nobody(), server(503, "busy"), server(429, "slow down")] {
            let good = server(200, "978622");
            let e = Esplora::with_stand_ins(&bad, &[&good]).unwrap();
            assert_eq!(e.tip().unwrap(), 978_622);
            // The one that answered is asked first from now on.
            assert_eq!(SEEN.lock().unwrap().get(&bad).unwrap().first, 1);
            assert_eq!(e.tip().unwrap(), 978_622);
        }
        // The public servers stand in for each other; a server of the owner's has nobody.
        let e = Esplora::new("https://mempool.space/api").unwrap();
        assert_eq!(
            e.bases,
            ["https://mempool.space/api", "https://blockstream.info/api"]
        );
        assert_eq!(
            Esplora::new("https://btc.example.org/api")
                .unwrap()
                .bases
                .len(),
            1
        );
        assert_eq!(
            Esplora::new("http://127.0.0.1:3002").unwrap().bases.len(),
            1
        );
    }

    #[test]
    fn not_found_is_an_answer_and_nobody_answering_is_away() {
        // "Not found" comes from a server that works: the stand-in is not asked.
        let (a, b) = (server(404, "Transaction not found"), server(200, "978622"));
        let e = Esplora::with_stand_ins(&a, &[&b]).unwrap();
        let err = e.tip().unwrap_err();
        assert!(away(&err).is_none(), "{err:#}");
        assert!(format!("{err:#}").contains("404"), "{err:#}");
        // Nobody answers: the error says so and names the servers, with any context around it.
        let (a, b) = (nobody(), nobody());
        let e = Esplora::with_stand_ins(&a, &[&b]).unwrap();
        let t = std::time::Instant::now();
        let err = e.tip().context("looking at the chain").unwrap_err();
        assert_eq!(away(&err), Some(&Away("127.0.0.1, 127.0.0.1".into())));
        assert_eq!(
            away(&err).unwrap().to_string(),
            "no Bitcoin server answered (127.0.0.1, 127.0.0.1 tried)"
        );
        assert!(t.elapsed() >= ROUND_PAUSE, "asked twice round");
        // Asked again at once, it fails at once instead of trying everything again.
        let t = std::time::Instant::now();
        assert!(away(&e.tip().unwrap_err()).is_some());
        assert!(t.elapsed() < ROUND_PAUSE);
        // Servers that are reached and refuse are away as well, but are asked again the
        // next time: one that refuses one thing may answer the next.
        let (a, b) = (server(503, "busy"), server(429, "slow down"));
        let e = Esplora::with_stand_ins(&a, &[&b]).unwrap();
        assert!(away(&e.tip().unwrap_err()).is_some());
        assert!(SEEN.lock().unwrap().get(&a).unwrap().away_until.is_none());
        let t = std::time::Instant::now();
        assert!(away(&e.tip().unwrap_err()).is_some());
        assert!(t.elapsed() >= ROUND_PAUSE, "asked again, twice round");
    }

    /// A server on this computer whose answer the test changes as it goes; its address.
    fn changing(answer: std::sync::Arc<std::sync::Mutex<(u16, String)>>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut b = [0u8; 2048];
                let mut seen = Vec::new();
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => seen.extend_from_slice(&b[..n]),
                    }
                }
                let (status, body) = answer.lock().unwrap().clone();
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        at
    }

    #[test]
    fn a_server_that_is_blocks_behind_does_not_turn_the_clock_back() {
        use std::sync::{Arc, Mutex};
        let say = |n: u32| (200u16, n.to_string());
        let (sa, sb) = (
            Arc::new(Mutex::new((503u16, String::new()))),
            Arc::new(Mutex::new(say(1000))),
        );
        let (a, b) = (changing(sa.clone()), changing(sb.clone()));
        let e = Esplora::with_stand_ins(&a, &[&b]).unwrap();
        // The first server is away: the stand-in tells of block 1000.
        assert_eq!(e.tip().unwrap(), 1000);
        // A block or two of difference is two servers following one chain.
        *sb.lock().unwrap() = say(999);
        assert_eq!(e.tip().unwrap(), 999);
        // The stand-in goes away, and the first server is back, ten blocks behind: a swap
        // would take a lock that has ended for one that has not. Its tip is not taken.
        *sb.lock().unwrap() = (503, String::new());
        *sa.lock().unwrap() = say(990);
        let err = e.tip().unwrap_err();
        assert!(away(&err).is_some(), "{err:#}");
        // With the stand-in back, the server that is ahead is the one believed, and the
        // one asked first from then on.
        *sb.lock().unwrap() = say(1001);
        SEEN.lock().unwrap().get_mut(&a).unwrap().first = 0;
        assert_eq!(e.tip().unwrap(), 1001);
        assert_eq!(SEEN.lock().unwrap().get(&a).unwrap().first, 1);
        // The first server caught up: it is believed again.
        *sa.lock().unwrap() = say(1001);
        *sb.lock().unwrap() = (503, String::new());
        assert_eq!(e.tip().unwrap(), 1001);
        // A server the owner set has no stand-in and is taken at its word, as before.
        let sc = Arc::new(Mutex::new(say(500)));
        let one = Esplora::with_stand_ins(&changing(sc.clone()), &[]).unwrap();
        assert_eq!(one.tip().unwrap(), 500);
        *sc.lock().unwrap() = say(400);
        assert_eq!(one.tip().unwrap(), 400);
    }

    /// On the internet (run by hand with --ignored): the stand-in answers everything a swap
    /// asks, the same as the first server does.
    #[test]
    #[ignore]
    fn the_public_servers_answer_alike() {
        let first = Esplora::with_stand_ins("https://mempool.space/api", &[]).unwrap();
        let other = Esplora::with_stand_ins(&nobody(), &["https://blockstream.info/api"]).unwrap();
        let (a, b) = (first.tip().unwrap(), other.tip().unwrap());
        assert!(a.abs_diff(b) <= 2, "{a} {b}");
        // The first transaction between two people (block 170), long since spent.
        let id = Txid::from_str("f4184fc596403b9d638783cf57adfe4c75c605f6356fbc91338530e9831e9e16")
            .unwrap();
        let op = OutPoint::new(id, 1);
        for e in [&first, &other] {
            assert_eq!(e.tx(&id).unwrap().unwrap().compute_txid(), id);
            assert_eq!(e.in_block(&id, 170).unwrap(), Some(true));
            assert!(e.is_spent(&op).unwrap());
            assert!(e.spender(&op, 0).unwrap().is_some());
            assert!(e.unconfirmed(&id).unwrap().is_none(), "confirmed long ago");
            assert!(e.fee_rate().is_ok());
            assert!(!e.fee_estimates().unwrap().is_empty());
        }
        let addr = Address::from_str("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4")
            .unwrap()
            .assume_checked();
        // A busy address: the servers page its history differently (a swap's addresses see
        // one or two payments), so the shorter list is part of the longer one.
        let (x, y) = (first.outputs(&addr).unwrap(), other.outputs(&addr).unwrap());
        let (long, short) = if x.len() >= y.len() {
            (&x, &y)
        } else {
            (&y, &x)
        };
        assert!(!short.is_empty());
        assert!(short.iter().filter(|u| u.height.is_some()).all(|u| {
            long.iter()
                .any(|v| v.outpoint == u.outpoint && v.value == u.value)
        }));
    }

    #[test]
    fn a_transaction_the_network_has_already_counts_as_sent() {
        assert!(already_known(
            "sendrawtransaction RPC error: {\"code\":-27,\"message\":\"Transaction already in block chain\"}"
        ));
        assert!(already_known(
            "sendrawtransaction RPC error: {\"code\":-27,\"message\":\"txn-already-known\"}"
        ));
        assert!(!already_known(
            "sendrawtransaction RPC error: {\"code\":-26,\"message\":\"min relay fee not met\"}"
        ));
        assert!(!already_known("bad-txns-inputs-missingorspent"));
    }

    #[test]
    fn fee_estimates_from_a_server_are_made_safe() {
        let v = clean_estimates(vec![
            (6, 1.3),
            (1, 2.5),
            (0, 9.0),
            (3, f64::NAN),
            (2, -1.0),
            (144, 0.2),
            (4, 1e9),
            (1, 7.0),
        ]);
        assert_eq!(v, vec![(1, 2.5), (4, MAX_FEE_RATE), (6, 1.3), (144, 0.2)]);
        let u = Unconfirmed {
            fee: 282,
            vsize: 141,
            parents_confirmed: true,
            seen: None,
        };
        assert_eq!(u.rate(), 2.0);
    }
}
