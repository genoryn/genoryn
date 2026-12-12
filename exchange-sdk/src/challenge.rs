//! Off-chain sender check (optional).
//!
//! The exchange issues a challenge `gxc1.<exchange_id>.<expiry>.<nonce>.<tag>`: a random
//! 128-bit nonce, the exchange's id and an expiry (unix seconds), authenticated with a MAC
//! under the exchange's own secret. The customer pays a tiny amount to the exchange's
//! address with the challenge as the (encrypted) memo and hands over that payment's proof.
//! The exchange checks the proof on its own node, that the memo is exactly an unused,
//! unexpired challenge it issued, and marks it used.
//!
//! This shows only that whoever made that payment controlled the funds spent in that one
//! transaction after the challenge was issued. It does not show who the customer is, nor
//! where any funds came from.

use crate::secrets::{ExchangeKeys, ct_eq};
use anyhow::{Context, Result, bail, ensure};
use rand::RngCore;

pub const PREFIX: &str = "gxc1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub exchange_id: String,
    pub expires_at: u64,
    pub nonce: [u8; 16],
}

impl Challenge {
    pub fn new(exchange_id: &str, expires_at: u64) -> Self {
        let mut nonce = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        Self {
            exchange_id: exchange_id.to_string(),
            expires_at,
            nonce,
        }
    }

    pub fn nonce_hex(&self) -> String {
        hex::encode(self.nonce)
    }

    fn tag(&self, keys: &ExchangeKeys) -> [u8; 16] {
        let msg = format!(
            "{PREFIX}|{}|{}|{}",
            self.exchange_id,
            self.expires_at,
            self.nonce_hex()
        );
        let h = blake3::keyed_hash(&keys.challenge, msg.as_bytes());
        h.as_bytes()[..16].try_into().expect("16")
    }

    /// The text the customer puts in the memo (at most 98 bytes; memos hold 128).
    pub fn encode(&self, keys: &ExchangeKeys) -> String {
        format!(
            "{PREFIX}.{}.{}.{}.{}",
            self.exchange_id,
            self.expires_at,
            self.nonce_hex(),
            hex::encode(self.tag(keys))
        )
    }

    /// Parses a challenge and checks its MAC and that it was issued by `exchange_id`.
    /// Expiry and single use are the caller's to check (they need the clock and the store).
    pub fn decode(s: &str, keys: &ExchangeKeys, exchange_id: &str) -> Result<Self> {
        ensure!(
            s.len() <= 128 && s.is_ascii(),
            "not a challenge of this exchange"
        );
        let parts: Vec<&str> = s.split('.').collect();
        ensure!(
            parts.len() == 5 && parts[0] == PREFIX,
            "not a challenge of this exchange"
        );
        ensure!(
            parts[1] == exchange_id,
            "this challenge was issued by another exchange"
        );
        let expires_at: u64 = parts[2]
            .parse()
            .ok()
            .filter(|_| parts[2].len() <= 20 && !parts[2].starts_with('+'))
            .context("not a challenge of this exchange")?;
        let nonce: [u8; 16] = decode16(parts[3]).context("not a challenge of this exchange")?;
        let tag: [u8; 16] = decode16(parts[4]).context("not a challenge of this exchange")?;
        let c = Self {
            exchange_id: parts[1].to_string(),
            expires_at,
            nonce,
        };
        if !ct_eq(&c.tag(keys), &tag) {
            bail!("this challenge was not issued by this exchange (or was altered)");
        }
        Ok(c)
    }
}

fn decode16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 || s.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    hex::decode(s).ok()?.try_into().ok()
}

/// What a verified challenge payment shows, said plainly in every answer.
pub const STATEMENT: &str = "This shows only that whoever made this payment controlled the funds spent in this one transaction, after the challenge was issued. It does not prove identity, ownership of any address or wallet, or the source of funds. Payment proofs are sensitive: store and share them only as your policy requires.";

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(s: &str) -> ExchangeKeys {
        ExchangeKeys::from_secret(&format!("{s:0>40}")).unwrap()
    }

    #[test]
    fn round_trip_and_fits_a_memo() {
        let k = keys("a");
        let c = Challenge::new("bestexchange1234", 9_999_999_999);
        let s = c.encode(&k);
        assert!(s.len() <= 128, "{}", s.len());
        assert!(s.starts_with("gxc1.bestexchange1234."));
        assert_eq!(Challenge::decode(&s, &k, "bestexchange1234").unwrap(), c);
        assert_ne!(Challenge::new("x", 1).nonce, Challenge::new("x", 1).nonce);
    }

    #[test]
    fn tampering_and_foreign_challenges_are_refused() {
        let k = keys("a");
        let c = Challenge::new("ex", 2_000_000_000);
        let s = c.encode(&k);
        assert!(
            Challenge::decode(&s, &keys("b"), "ex").is_err(),
            "other secret"
        );
        assert!(
            Challenge::decode(&s, &k, "other")
                .unwrap_err()
                .to_string()
                .contains("another exchange")
        );
        let later = s.replace(".2000000000.", ".2000000001.");
        assert!(
            Challenge::decode(&later, &k, "ex").is_err(),
            "expiry altered"
        );
        let mut flipped = s.clone().into_bytes();
        let i = flipped.len() - 40;
        flipped[i] = if flipped[i] == b'0' { b'1' } else { b'0' };
        let flipped = String::from_utf8(flipped).unwrap();
        assert!(
            Challenge::decode(&flipped, &k, "ex").is_err(),
            "nonce altered"
        );
        assert!(Challenge::decode(&s.to_uppercase(), &k, "ex").is_err());
        assert!(Challenge::decode(&format!("{s}.x"), &k, "ex").is_err());
        assert!(Challenge::decode("gxc1.ex.+5.aa.bb", &k, "ex").is_err());
        assert!(Challenge::decode("", &k, "ex").is_err());
    }
}
