//! The exchange's own node. Reads and verification go through the GENORYN client
//! (`NodeClient`); on top of it, the SDK reads `/v1/info` and `/v1/peers` without following
//! redirects, and submits transactions itself so that a refusal by the node (a 4xx answer
//! with its reason: nothing was accepted) is told apart from an uncertain outcome (a
//! timeout, a 5xx from a proxy, an unreadable answer: the node may have taken it).

use anyhow::{Context, Result, bail, ensure};
use krypton_core::Hash32;
use krypton_core::tree::Frontier;
use krypton_core::types::{BlockHeader, Transaction};
use krypton_crypto::field::Digest;
use krypton_light::CompactBlock;
use krypton_light::client::NodeClient;
use krypton_wallet_core::ChainSource;
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// Errors of [`Node::submit`] start with one of these.
pub const REFUSED: &str = "REFUSED: ";
pub const UNCERTAIN: &str = "UNCERTAIN: ";

pub struct Node {
    pub client: NodeClient,
    http: reqwest::blocking::Client,
    base: String,
}

fn read_limited(r: reqwest::blocking::Response, max: u64) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    r.take(max + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= max, "the node's answer is too large");
    Ok(b)
}

impl Node {
    pub fn new(url: &str) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("genoryn-exchange/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            client: NodeClient::new(url)?,
            http,
            base: url.trim_end_matches('/').to_string(),
        })
    }

    fn get_json(&self, path: &str, max: u64) -> Result<Value> {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .context("the node cannot be reached")?;
        let s = r.status();
        ensure!(
            !s.is_redirection(),
            "the node answered {path} with a redirect: refused (node_url must be the node itself)"
        );
        ensure!(
            s.is_success(),
            "the node answered {path} with HTTP {}",
            s.as_u16()
        );
        Ok(serde_json::from_slice(&read_limited(r, max)?)?)
    }

    pub fn info(&self) -> Result<Value> {
        self.get_json("/v1/info", 256 * 1024)
    }

    /// The heights the node's peers reported (at most 1000 of them).
    pub fn peer_heights(&self) -> Result<Vec<u64>> {
        let v = self.get_json("/v1/peers", 1 << 20)?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| p["height"].as_u64())
                    .take(1000)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Submits `tx`. `Err` starts with [`REFUSED`] only when the node answered that it
    /// refuses it (HTTP 4xx other than 408/429, with a JSON reason); every other failure
    /// starts with [`UNCERTAIN`].
    pub fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        let r = match self
            .http
            .post(format!("{}/v1/tx", self.base))
            .body(tx.to_bytes())
            .send()
        {
            Ok(r) => r,
            Err(e) => bail!("{UNCERTAIN}the node did not confirm the transaction: {e}"),
        };
        let s = r.status();
        if !s.is_success() {
            let body = read_limited(r, 4096).unwrap_or_default();
            let reason = serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string));
            if s.is_client_error()
                && s != reqwest::StatusCode::REQUEST_TIMEOUT
                && s != reqwest::StatusCode::TOO_MANY_REQUESTS
                && let Some(reason) = reason
            {
                bail!("{REFUSED}{}", reason.chars().take(300).collect::<String>());
            }
            bail!("{UNCERTAIN}the node answered HTTP {}", s.as_u16());
        }
        let id = read_limited(r, 64 * 1024)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["txid"].as_str().and_then(|s| hex::decode(s).ok()))
            .and_then(|b| Hash32::try_from(b).ok());
        match id {
            Some(id) if id == tx.txid() => Ok(id),
            _ => bail!("{UNCERTAIN}the node's answer to the transaction cannot be read"),
        }
    }
}

/// The node as the wallet's chain source for sending: everything through the GENORYN
/// client, except the submission ([`Node::submit`]).
pub struct SendVia<'a>(pub &'a Node);

impl ChainSource for SendVia<'_> {
    fn tip_height(&self) -> Result<u64> {
        Ok(self.0.client.info()?.height)
    }
    fn header(&self, height: u64) -> Result<BlockHeader> {
        self.0.client.header(height)
    }
    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        self.0.client.compact_blocks(from, count)
    }
    fn frontier(&self, height: u64) -> Result<Frontier> {
        self.0.client.frontier(height)
    }
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        self.0.client.subtree_witness(pos)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        let r = self.0.submit(tx);
        // The wallet engine of 1.0.69 undoes a send only on this signal; any other error
        // makes it keep the send as sent (and say so through `unacknowledged`).
        #[cfg(krypton_refused)]
        if let Err(e) = &r
            && let Some(reason) = e.to_string().strip_prefix(REFUSED)
        {
            return Err(krypton_light::Refused(reason.to_string()).into());
        }
        r
    }
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        self.0.client.verified_tip(params, pow, known).map(Some)
    }
    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        self.0.client.header_in(h, tip)
    }
    fn tip_work(&self, tip: &BlockHeader) -> Result<Option<u128>> {
        self.0.client.tip_work(tip).map(Some)
    }
}

/// Whether a send failed because the node explicitly refused the transaction (nothing was
/// accepted, so trying again cannot pay twice): the GENORYN signal where the crates have it
/// (1.0.69), else this SDK's own submission's answer.
pub fn is_refusal(e: &anyhow::Error) -> bool {
    #[cfg(krypton_refused)]
    if krypton_light::refused(e) {
        return true;
    }
    e.to_string().starts_with(REFUSED)
}

/// The node's reason for a refusal ([`is_refusal`]).
pub fn refusal_reason(e: &anyhow::Error) -> String {
    let s = e.to_string();
    let s = s
        .strip_prefix(REFUSED)
        .or_else(|| s.strip_prefix("transaction rejected: "))
        .unwrap_or(&s);
    s.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// What a wallet says about a send no node has confirmed taking yet (1.0.69); `None` where
/// the wallet engine does not tell (1.0.68), or once a node took it.
pub fn unacknowledged(w: &krypton_wallet_core::Wallet, txid: &Hash32) -> Option<String> {
    #[cfg(krypton_refused)]
    {
        w.unacknowledged(txid)
    }
    #[cfg(not(krypton_refused))]
    {
        let _ = (w, txid);
        None
    }
}

/// The median of `heights` if at least three peers reported one.
pub fn median3(heights: &[u64]) -> Option<u64> {
    if heights.len() < 3 {
        return None;
    }
    let mut v = heights.to_vec();
    v.sort_unstable();
    Some(v[v.len() / 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_needs_three_peers() {
        assert_eq!(median3(&[]), None);
        assert_eq!(median3(&[5, 1_000_000]), None);
        assert_eq!(
            median3(&[5, 1_000_000, 6]),
            Some(6),
            "one liar does not move it"
        );
        assert_eq!(median3(&[1, 2, 3, 4]), Some(3));
    }

    /// A tiny HTTP server answering every request with `status` and `body`.
    fn serve(status: &'static str, body: &'static str) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().take(4) {
                let mut s = s.unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n = std::io::Read::read(&mut s, &mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_ascii_lowercase();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if req.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nLocation: http://192.0.2.1/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut s, resp.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    fn tx() -> Transaction {
        use krypton_core::types::*;
        Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: [0; 32],
            nullifiers: [HexHash([1; 32]), HexHash([2; 32])],
            outputs: [
                Output {
                    cm: [3; 32],
                    ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
                },
                Output {
                    cm: [4; 32],
                    ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
                },
            ],
            fee: 1,
            mint: 0,
            expiry_height: 9,
            lock: None,
            proof: vec![],
            asset: None,
        }
    }

    #[test]
    fn refusal_and_uncertainty_are_told_apart() {
        let t = tx();
        let refused = Node::new(&serve("400 Bad Request", r#"{"error":"double spend"}"#)).unwrap();
        let e = refused.submit(&t).unwrap_err().to_string();
        assert!(e.starts_with(REFUSED) && e.contains("double spend"), "{e}");
        for (status, body) in [
            ("502 Bad Gateway", r#"{"error":"upstream"}"#),
            ("504 Gateway Timeout", ""),
            ("408 Request Timeout", r#"{"error":"slow"}"#),
            ("429 Too Many Requests", r#"{"error":"busy"}"#),
            ("400 Bad Request", "not json"),
            ("200 OK", "garbage"),
            ("200 OK", r#"{"txid":"00"}"#),
        ] {
            let n = Node::new(&serve(status, body)).unwrap();
            let e = n.submit(&t).unwrap_err().to_string();
            assert!(e.starts_with(UNCERTAIN), "{status} {body}: {e}");
        }
        let n = Node::new("http://127.0.0.1:1").unwrap();
        assert!(n.submit(&t).unwrap_err().to_string().starts_with(UNCERTAIN));
    }

    #[test]
    fn the_wallet_engine_gets_the_refusal_signal() {
        let t = tx();
        let refused = Node::new(&serve("400 Bad Request", r#"{"error":"double spend"}"#)).unwrap();
        let e = SendVia(&refused).submit(&t).unwrap_err();
        assert!(is_refusal(&e));
        assert_eq!(refusal_reason(&e), "double spend");
        #[cfg(krypton_refused)]
        assert!(
            krypton_light::refused(&e),
            "1.0.69: the wallet engine undoes the send only on this signal"
        );
        let unsure = Node::new(&serve("502 Bad Gateway", r#"{"error":"upstream"}"#)).unwrap();
        let e = SendVia(&unsure).submit(&t).unwrap_err();
        assert!(!is_refusal(&e), "{e}");
        #[cfg(krypton_refused)]
        assert!(!krypton_light::refused(&e));
        let gone = Node::new("http://127.0.0.1:1").unwrap();
        assert!(!is_refusal(&SendVia(&gone).submit(&t).unwrap_err()));
        #[cfg(krypton_refused)]
        assert!(is_refusal(
            &krypton_light::Refused("fee too low".into()).into()
        ));
        assert!(!is_refusal(&anyhow::anyhow!(
            "transaction rejected: 502 Bad Gateway"
        )));
    }

    #[test]
    fn redirects_are_refused() {
        let n = Node::new(&serve("302 Found", "")).unwrap();
        assert!(n.info().unwrap_err().to_string().contains("redirect"));
    }
}
