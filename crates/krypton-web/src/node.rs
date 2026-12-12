//! The node API (`/v1/...`) over [`Host::http`], as `krypton_light::client::NodeClient`
//! asks it: every answer that matters is checked here or by the wallet, and none may be
//! larger than the request allows.

use crate::host::{Host, HttpRequest};
use anyhow::{Context, Result, anyhow, bail, ensure};
use krypton_core::mmr::{MmrNode, MmrProof};
use krypton_core::tree::Frontier;
use krypton_core::types::{Block, BlockHeader, Transaction};
use krypton_core::{ChainParams, Hash32};
use krypton_crypto::field::{Digest, digest_from_bytes};
use krypton_light::{CompactBlock, FlyProof};
use serde::Deserialize;

/// Compact-block batches are at most 16 MiB at the node.
const MAX_COMPACT: u32 = 24 << 20;
const MAX_BLOCK: u32 = 24 << 20;
const MAX_JSON: u32 = 4 << 20;
const MAX_SMALL: u32 = 64 << 10;
// Every answer stays below the size whose buffer is kept for key derivations.
const _: () = assert!(
    (MAX_COMPACT as usize) < crate::big_alloc::LARGE
        && (MAX_BLOCK as usize) < crate::big_alloc::LARGE
);
const TIMEOUT_MS: u32 = 60_000;
/// Leaves in one chunk of the note tree a private witness downloads.
const CHUNK_LEVEL: u8 = 12;
const TREE_DEPTH: usize = 40;

/// Whether `u` may be saved as a node or service address: https to a named host, or plain
/// http to this computer; never with a user name or password in it.
pub fn url_ok(u: &str) -> bool {
    u.trim().len() <= 200 && request_ok(u)
}

/// Whether the engine may send a request to `u`. The same rules as [`url_ok`], with room for
/// long queries (a FlyClient sample lists dozens of heights).
pub fn request_ok(u: &str) -> bool {
    let u = u.trim();
    if u.len() > 4096 || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Ok(p) = url::Url::parse(u) else {
        return false;
    };
    if !p.username().is_empty() || p.password().is_some() {
        return false;
    }
    let host = p.host_str().unwrap_or("");
    match p.scheme() {
        "https" => !host.is_empty(),
        "http" => {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|a| a.is_loopback())
                || host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::Ipv6Addr>()
                    .is_ok_and(|a| a.is_loopback())
        }
        _ => false,
    }
}

/// A request to `url` through the host, refused unless [`request_ok`].
pub async fn fetch<H: Host>(
    host: &H,
    method: &str,
    url: &str,
    body: Option<Vec<u8>>,
    max: u32,
    timeout_ms: u32,
) -> Result<(u16, Vec<u8>)> {
    ensure!(
        request_ok(url),
        "only https:// addresses are reached: {url}"
    );
    let headers = if body.is_some() {
        vec![(
            "content-type".to_string(),
            "application/octet-stream".to_string(),
        )]
    } else {
        vec![]
    };
    let r = host
        .http(HttpRequest {
            method: method.into(),
            url: url.into(),
            headers,
            body,
            timeout_ms,
            max_bytes: max,
        })
        .await?;
    ensure!(r.body.len() <= max as usize, "response too large");
    Ok((r.status, r.body))
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct NodeInfo {
    pub network: String,
    pub chain_id: String,
    pub version: String,
    pub height: u64,
    pub tip: String,
    pub genesis: String,
    pub difficulty: String,
    pub supply: u64,
    pub peers: usize,
    pub mempool: usize,
    #[serde(default)]
    pub hashrate: f64,
    #[serde(default)]
    pub reward_pool: u64,
    #[serde(default)]
    pub next_subsidy: u64,
    #[serde(default)]
    pub stats: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct FeeRates {
    pub economy_per_kb: u64,
    pub normal_per_kb: u64,
    pub fast_per_kb: u64,
}

#[derive(Deserialize)]
struct SubtreeResp {
    leaves: Vec<String>,
    upper: Vec<String>,
    root: String,
}

fn digest_hex(s: &str) -> Result<Digest> {
    let b: [u8; 32] = hex::decode(s)?.try_into().map_err(|_| anyhow!("length"))?;
    Ok(digest_from_bytes(&b)?)
}

/// One chunk of the note tree: its leaves, the path above it and the root it hashes to.
#[derive(Clone)]
pub struct Chunk {
    pub leaves: Vec<Digest>,
    pub upper: Vec<Digest>,
    pub root: Digest,
}

impl Chunk {
    pub fn index(pos: u64) -> u64 {
        pos >> CHUNK_LEVEL
    }

    /// The path of `pos` (inside this chunk), checked against the chunk's root.
    pub fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        let chunk = Self::index(pos);
        let mut t = krypton_core::tree::MemTree::new();
        for l in &self.leaves {
            t.append(*l);
        }
        let local = pos - (chunk << CHUNK_LEVEL);
        let mut path = Vec::with_capacity(TREE_DEPTH);
        let e = krypton_core::tree::empty_roots();
        for level in 0..CHUNK_LEVEL {
            let idx = (local >> level) ^ 1;
            let sib = if (idx << level) >= self.leaves.len() as u64 {
                e[level as usize]
            } else {
                krypton_core::tree::node_at(&t, self.leaves.len() as u64, level, idx)
            };
            path.push(sib);
        }
        path.extend(self.upper.iter().copied());
        let leaf = self
            .leaves
            .get(local as usize)
            .context("position outside chunk")?;
        let mut cur = *leaf;
        for (k, s) in path.iter().enumerate() {
            cur = if (pos >> k) & 1 == 0 {
                krypton_crypto::rescue::merkle_node(&cur, s)
            } else {
                krypton_crypto::rescue::merkle_node(s, &cur)
            };
        }
        ensure!(
            cur == self.root,
            "subtree witness does not hash to the reported root"
        );
        Ok((path, self.root))
    }
}

/// One node, by its base address.
pub struct Node<'a, H: Host> {
    pub host: &'a H,
    pub base: String,
}

impl<'a, H: Host> Node<'a, H> {
    pub fn new(host: &'a H, base: &str) -> Result<Self> {
        let base = base.trim().trim_end_matches('/').to_string();
        ensure!(url_ok(&base), "use https:// for remote nodes: {base}");
        Ok(Self { host, base })
    }

    async fn raw(&self, path: &str, max: u32) -> Result<(u16, Vec<u8>)> {
        fetch(
            self.host,
            "GET",
            &format!("{}{}", self.base, path),
            None,
            max,
            TIMEOUT_MS,
        )
        .await
        .with_context(|| format!("GET {path}"))
    }

    /// A successful answer, or the node's own `{"error": ...}` sentence.
    async fn get(&self, path: &str, max: u32) -> Result<Vec<u8>> {
        let (status, body) = self.raw(path, max).await?;
        if !(200..300).contains(&status) {
            let msg = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(200).collect());
            bail!("{msg} (HTTP {status}, {path})");
        }
        Ok(body)
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, path: &str, max: u32) -> Result<T> {
        Ok(serde_json::from_slice(&self.get(path, max).await?)?)
    }

    /// `None` for 404.
    async fn get_opt(&self, path: &str, max: u32) -> Result<Option<Vec<u8>>> {
        let (status, body) = self.raw(path, max).await?;
        if status == 404 {
            return Ok(None);
        }
        ensure!((200..300).contains(&status), "HTTP {status}, {path}");
        Ok(Some(body))
    }

    pub async fn info(&self) -> Result<NodeInfo> {
        self.json("/v1/info", MAX_SMALL).await
    }

    /// [`Node::info`] from a node that answers within a few seconds (one that does not is
    /// skipped rather than waited for).
    pub async fn info_quick(&self) -> Result<NodeInfo> {
        let (status, body) = fetch(
            self.host,
            "GET",
            &format!("{}/v1/info", self.base),
            None,
            MAX_SMALL,
            8_000,
        )
        .await
        .context("GET /v1/info")?;
        ensure!((200..300).contains(&status), "HTTP {status}, /v1/info");
        Ok(serde_json::from_slice(&body)?)
    }

    pub async fn header(&self, height: u64) -> Result<BlockHeader> {
        self.json(&format!("/v1/header/{height}"), MAX_SMALL).await
    }

    pub async fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        let b = self
            .get(
                &format!("/v1/compact?from={from}&count={count}"),
                MAX_COMPACT,
            )
            .await?;
        krypton_light::decode_compact_list(&b)
    }

    pub async fn frontier(&self, height: u64) -> Result<Frontier> {
        let b = self
            .get(&format!("/v1/frontier/{height}"), MAX_SMALL)
            .await?;
        Frontier::from_bytes(&b).context("bad frontier encoding")
    }

    /// The chunk of the note tree around a position: the node learns only the chunk.
    pub async fn chunk(&self, chunk: u64) -> Result<Chunk> {
        let r: SubtreeResp = self.json(&format!("/v1/subtree/{chunk}"), MAX_JSON).await?;
        ensure!(
            r.leaves.len() <= 1 << CHUNK_LEVEL
                && r.upper.len() + CHUNK_LEVEL as usize == TREE_DEPTH,
            "the node's witness has the wrong shape"
        );
        Ok(Chunk {
            leaves: r
                .leaves
                .iter()
                .map(|s| digest_hex(s))
                .collect::<Result<_>>()?,
            upper: r
                .upper
                .iter()
                .map(|s| digest_hex(s))
                .collect::<Result<_>>()?,
            root: digest_hex(&r.root)?,
        })
    }

    /// Submits a transaction, as `NodeClient::submit` does: the error is a
    /// [`krypton_light::Refused`] only when the node answered that it refuses it (HTTP 4xx
    /// with its reason); after any other error the node may have taken and relayed it.
    pub async fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        let (status, body) = fetch(
            self.host,
            "POST",
            &format!("{}/v1/tx", self.base),
            Some(tx.to_bytes()),
            MAX_SMALL,
            TIMEOUT_MS,
        )
        .await
        .context("the node did not confirm the transaction")?;
        if !(200..300).contains(&status) {
            let reason = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string));
            // 408 and 429 say the node did not get to the transaction, not what it is.
            if (400..500).contains(&status)
                && status != 408
                && status != 429
                && let Some(reason) = reason
            {
                return Err(krypton_light::Refused(reason.chars().take(300).collect()).into());
            }
            bail!(
                "the node did not confirm the transaction (HTTP {status}): {}",
                String::from_utf8_lossy(&body)
                    .chars()
                    .take(300)
                    .collect::<String>()
            );
        }
        let v: serde_json::Value = serde_json::from_slice(&body)
            .context("the node's answer to the transaction cannot be read")?;
        let id = v["txid"].as_str().context("txid")?;
        hex::decode(id)?.try_into().map_err(|_| anyhow!("txid"))
    }

    pub async fn mmr_proof(&self, leaf: u64, at: u64) -> Result<MmrProof> {
        self.json(&format!("/v1/mmrproof?leaf={leaf}&at={at}"), MAX_JSON)
            .await
    }

    /// The node's tip, verified FlyClient-style, as `NodeClient::verified_tip` does it.
    pub async fn verified_tip(
        &self,
        params: &ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&BlockHeader>,
    ) -> Result<BlockHeader> {
        let genesis = krypton_core::consensus::genesis_block(params).hash();
        for attempt in 0..2 {
            let info = self.info().await?;
            if let Some(k) = known
                && hex::encode(k.hash()) == info.tip
            {
                return Ok(k.clone());
            }
            if info.height == 0 {
                ensure!(
                    params.checkpoint.is_none(),
                    "the node's chain ends before this release's checkpoint"
                );
                let g = self.header(0).await?;
                ensure!(g.hash() == genesis, "node serves another chain");
                return Ok(g);
            }
            let mut heights = krypton_light::sample_heights(info.height, 48, rand::random());
            heights.insert(0, 0);
            if let Some(cp) = params.checkpoint {
                heights.push(cp.height);
            }
            heights.sort_unstable();
            heights.dedup();
            let q: Vec<String> = heights.iter().map(|h| h.to_string()).collect();
            let p: FlyProof = self
                .json(&format!("/v1/flyclient?heights={}", q.join(",")), MAX_JSON)
                .await?;
            if p.tip.height != info.height {
                ensure!(
                    attempt == 0 && p.tip.height > info.height && p.tip.height - info.height <= 3,
                    "the node proved a tip at another height than it reported"
                );
                continue;
            }
            let expected: Vec<u64> = heights.into_iter().filter(|h| *h < p.tip.height).collect();
            krypton_light::verify_flyclient(params, &genesis, pow, &p, &expected)?;
            return Ok(p.tip);
        }
        bail!("the node's tip kept moving; try again")
    }

    /// Whether `h` is part of the chain committed by the verified `tip`.
    pub async fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        if h.height >= tip.height {
            return Ok(h.height == tip.height && h.hash() == tip.hash());
        }
        let p = self.mmr_proof(h.height, tip.height).await?;
        Ok(p.leaf_index == h.height
            && p.leaves == tip.height
            && krypton_core::mmr::verify(
                &tip.mmr_root,
                &MmrNode::leaf(&h.hash(), h.difficulty),
                &p,
            ))
    }

    /// The total work of the chain ending at the verified `tip`.
    pub async fn tip_work(&self, tip: &BlockHeader, genesis: &BlockHeader) -> Result<u128> {
        if tip.height == 0 {
            return Ok(tip.difficulty);
        }
        let p = self.mmr_proof(0, tip.height).await?;
        ensure!(p.leaf_index == 0 && p.leaves == tip.height, "proof shape");
        let (_, total) = krypton_core::mmr::verify_work(
            &tip.mmr_root,
            &MmrNode::leaf(&genesis.hash(), genesis.difficulty),
            &p,
        )
        .context("the node's work proof does not match its tip")?;
        Ok(total.saturating_add(tip.difficulty))
    }

    /// Ids in the mempool as far as the node lists them, and whether that is the whole
    /// pool (a node lists only part of a long one).
    pub async fn mempool(&self) -> Result<(Vec<Hash32>, bool)> {
        let v: serde_json::Value = self.json("/v1/mempool", MAX_JSON).await?;
        let ids: Vec<Hash32> = v["txs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| hex::decode(t["txid"].as_str()?).ok()?.try_into().ok())
                    .take(2000)
                    .collect()
            })
            .unwrap_or_default();
        let whole = v["count"].as_u64() == Some(ids.len() as u64);
        Ok((ids, whole))
    }

    pub async fn pending_tx(&self, txid: &Hash32) -> Result<Option<Transaction>> {
        let Some(b) = self
            .get_opt(&format!("/v1/rawtx/{}", hex::encode(txid)), 1 << 20)
            .await?
        else {
            return Ok(None);
        };
        let tx = Transaction::from_bytes(&b)?;
        ensure!(tx.txid() == *txid, "the node returned another transaction");
        Ok(Some(tx))
    }

    pub async fn tx_height(&self, txid: &Hash32) -> Result<Option<u64>> {
        let Some(b) = self
            .get_opt(&format!("/v1/tx/{}", hex::encode(txid)), MAX_SMALL)
            .await?
        else {
            return Ok(None);
        };
        let v: serde_json::Value = serde_json::from_slice(&b)?;
        Ok(v["height"].as_u64().filter(|_| v["status"] == "confirmed"))
    }

    pub async fn raw_block(&self, height: u64) -> Result<Block> {
        let b = self
            .get(&format!("/v1/rawblock/{height}"), MAX_BLOCK)
            .await?;
        Ok(Block::from_bytes(&b)?)
    }

    pub async fn nullifier_spent(&self, nf: &Hash32) -> Result<Option<u64>> {
        let v: serde_json::Value = self
            .json(&format!("/v1/nullifier/{}", hex::encode(nf)), MAX_SMALL)
            .await?;
        Ok(v["spent_height"].as_u64())
    }

    /// The full address behind a short one, checked to hash to it.
    pub async fn resolve_short(&self, short: &str) -> Result<String> {
        let (net, id) = krypton_core::address::Address::parse_short(short)?;
        let v: serde_json::Value = self
            .json(&format!("/v1/address/{}", short.trim()), MAX_SMALL)
            .await?;
        let full = v["address"].as_str().context("address")?.to_string();
        let a = krypton_core::address::Address::decode(&full)?;
        ensure!(
            a.network == net && a.short_id() == id,
            "node returned an address that does not match the short address"
        );
        Ok(full)
    }

    pub async fn resolves(&self, short: &str) -> Result<bool> {
        let (status, _) = self
            .raw(&format!("/v1/address/{}", short.trim()), MAX_SMALL)
            .await
            .context("node unreachable")?;
        match status {
            200 => Ok(true),
            404 => Ok(false),
            s => bail!("HTTP {s}"),
        }
    }

    pub async fn publish_address(&self, address: &str) -> Result<String> {
        let (status, body) = fetch(
            self.host,
            "POST",
            &format!("{}/v1/address", self.base),
            Some(address.as_bytes().to_vec()),
            MAX_SMALL,
            TIMEOUT_MS,
        )
        .await
        .context("node unreachable")?;
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        if !(200..300).contains(&status) {
            bail!(
                "{}",
                v["error"]
                    .as_str()
                    .unwrap_or("the node refused the address")
            );
        }
        Ok(v["short"].as_str().context("short")?.to_string())
    }

    pub async fn fee_rates(&self) -> Result<Option<FeeRates>> {
        let Some(b) = self.get_opt("/v1/fee", MAX_SMALL).await? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(&b)?))
    }

    /// POSTs JSON to a `/v1/` path; the node's JSON answer.
    pub async fn post_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let r = self
            .host
            .http(HttpRequest {
                method: "POST".into(),
                url: format!("{}{}", self.base, path),
                headers: vec![("content-type".into(), "application/json".into())],
                body: Some(serde_json::to_vec(body)?),
                timeout_ms: TIMEOUT_MS,
                max_bytes: MAX_SMALL,
            })
            .await?;
        ensure!(r.body.len() <= MAX_SMALL as usize, "response too large");
        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
        if !(200..300).contains(&r.status) {
            bail!(
                "{} (HTTP {})",
                v["error"].as_str().unwrap_or("refused"),
                r.status
            );
        }
        Ok(v)
    }

    /// Informational JSON (`/v1/stats`, `/v1/peers`, ...), at most `max` bytes.
    pub async fn view(&self, path: &str, max: u32) -> Result<serde_json::Value> {
        ensure!(path.starts_with("/v1/"), "not a node path");
        self.json(path, max).await
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::host::HttpResponse;
    use std::cell::RefCell;

    #[test]
    fn a_long_flyclient_sample_may_be_requested() {
        let heights: Vec<String> = (0..60).map(|i| (55_000 + i * 11).to_string()).collect();
        let sample = format!(
            "https://genoryn.io/v1/flyclient?heights={}",
            heights.join(",")
        );
        assert!(sample.len() > 200);
        assert!(request_ok(&sample));
        assert!(!url_ok(&sample), "a saved address stays short");
        assert!(url_ok("https://genoryn.io"));
        for bad in [
            "http://192.0.2.1:30334/v1/info",
            "https://user:pw@genoryn.io/v1/info",
            "ftp://genoryn.io/v1/info",
            "https://genoryn.io/v1/info?x= y",
        ] {
            assert!(!request_ok(bad), "{bad}");
        }
        assert!(!request_ok(&format!(
            "https://genoryn.io/{}",
            "a".repeat(4100)
        )));
    }

    /// A node that gives one answer (or a transport error) to everything.
    struct Scripted(RefCell<Option<(u16, Vec<u8>)>>);

    impl Host for Scripted {
        async fn http(&self, _req: HttpRequest) -> Result<HttpResponse> {
            match self.0.borrow().clone() {
                Some((status, body)) => Ok(HttpResponse { status, body }),
                None => bail!("connection reset"),
            }
        }
        async fn get(&self, _key: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn set(&self, _key: &str, _value: &[u8]) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _key: &str) -> Result<()> {
            Ok(())
        }
        fn now_ms(&self) -> u64 {
            0
        }
        async fn sleep(&self, _ms: u32) {}
    }

    fn answer(h: &Scripted, status: u16, body: &str) {
        *h.0.borrow_mut() = Some((status, body.as_bytes().to_vec()));
    }

    fn run<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    fn tx() -> Transaction {
        use krypton_core::types::{HexHash, NOTE_CIPHERTEXT_LEN, Output, TX_VERSION, TxKind};
        let out = |b: u8| Output {
            cm: [b; 32],
            ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
        };
        Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: [0; 32],
            nullifiers: [HexHash([1; 32]), HexHash([2; 32])],
            outputs: [out(3), out(4)],
            fee: 1,
            mint: 0,
            expiry_height: 10,
            lock: None,
            proof: vec![],
            asset: None,
        }
    }

    /// Only a node's explicit refusal is one; after any other failure the node may have
    /// taken the transaction (the wallet then keeps it as sent).
    #[test]
    fn a_refusal_is_told_from_an_unknown_outcome() {
        let h = Scripted(RefCell::new(None));
        let n = Node::new(&h, "http://127.0.0.1:1").unwrap();
        let t = tx();
        let refused = |e: anyhow::Error| krypton_light::refused(&e);
        run(async {
            answer(&h, 400, r#"{"error":"nullifier already spent"}"#);
            let e = n.submit(&t).await.unwrap_err();
            assert!(e.to_string().contains("nullifier already spent"));
            assert!(refused(e));
            answer(&h, 422, r#"{"error":"bad proof"}"#);
            assert!(refused(n.submit(&t).await.unwrap_err()));
            for (status, body) in [
                (400, "not json"),
                (408, r#"{"error":"timeout"}"#),
                (429, r#"{"error":"slow down"}"#),
                (500, r#"{"error":"internal"}"#),
                (503, ""),
                (200, "garbled"),
                (200, r#"{"no":"txid"}"#),
            ] {
                answer(&h, status, body);
                assert!(!refused(n.submit(&t).await.unwrap_err()), "{status} {body}");
            }
            *h.0.borrow_mut() = None;
            assert!(!refused(n.submit(&t).await.unwrap_err()), "transport");
            let id = hex::encode(t.txid());
            answer(&h, 200, &format!(r#"{{"txid":"{id}"}}"#));
            assert_eq!(n.submit(&t).await.unwrap(), t.txid());
        });
    }

    /// The pool counts only when the node listed all of it (as `NodeClient` reads it).
    #[test]
    fn the_pool_is_complete_or_nothing() {
        let h = Scripted(RefCell::new(None));
        let n = Node::new(&h, "http://127.0.0.1:1").unwrap();
        let a = "11".repeat(32);
        let b = "22".repeat(32);
        run(async {
            answer(
                &h,
                200,
                &format!(r#"{{"count":2,"txs":[{{"txid":"{a}"}},{{"txid":"{b}"}}]}}"#),
            );
            let (ids, whole) = n.mempool().await.unwrap();
            assert!(whole);
            assert_eq!(ids, vec![[0x11; 32], [0x22; 32]]);
            answer(
                &h,
                200,
                &format!(r#"{{"count":900,"txs":[{{"txid":"{a}"}}]}}"#),
            );
            let (ids, whole) = n.mempool().await.unwrap();
            assert!(!whole && ids.len() == 1);
        });
    }
}
