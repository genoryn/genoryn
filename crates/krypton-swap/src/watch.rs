//! What a node needs to watch a swap and finish it while both wallets are away (1.0.62).
//!
//! Both wallets of a swap hand this to the nodes they use. A node that watches swaps then
//! does what either wallet would have done, and nothing else:
//!
//! * the seller took the bitcoin (its secret is on the Bitcoin chain): it claims the GNR for
//!   the buyer, before the lock ends;
//! * nobody took the bitcoin by the end of its lock: it sends the buyer's own signed refund;
//! * the GNR lock ended and no secret appeared: it refunds the GNR to the seller.
//!
//! Every one of these pays only the coins' owner, as the chains fix it: the GNR to the
//! outputs the lock terms name, the bitcoin to the address the buyer signed. A watcher holds
//! no key and no secret of either side, so it can neither take the coins nor send them
//! anywhere else; at worst it does nothing, and the wallets and other watchers still do.

use crate::{Funding, Htlc};
use anyhow::{Context, Result, ensure};
use bitcoin::{Amount, OutPoint, PublicKey, Transaction, Txid};
use krypton_core::Network;
use krypton_core::lock::LockTerms;
use krypton_wallet_core::swap::SpendHelp;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Signed bitcoin refunds a buyer hands over (at rising fees).
pub const MAX_REFUNDS: usize = 4;
/// The longest a signed refund may be (hex characters).
const MAX_REFUND_HEX: usize = 2 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Watch {
    /// The GNR network of the lock.
    pub network: Network,
    pub terms: LockTerms,
    /// The GNR in the lock (krypton), the claim fee included.
    pub value: u64,
    /// Where the lock note is in the note tree.
    pub pos: u64,
    /// The buyer's help: its claim with the secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<SpendHelp>,
    /// The seller's help: its refund from the refund height on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refund: Option<SpendHelp>,
    /// The bitcoin side, once the buyer has paid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc: Option<BtcWatch>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BtcWatch {
    /// Bitcoin network name (`bitcoin`, `signet`, `regtest`, ...).
    pub network: String,
    pub claim_pub: String,
    pub refund_pub: String,
    pub refund_height: u32,
    /// The payment into the contract.
    pub txid: String,
    pub vout: u32,
    pub sats: u64,
    /// The buyer's refunds, signed for `refund_height` (consensus-encoded, hex).
    #[serde(default)]
    pub refunds: Vec<String>,
}

impl BtcWatch {
    pub fn htlc(&self, hash: [u8; 32]) -> Result<Htlc> {
        Ok(Htlc::new(
            hash,
            PublicKey::from_str(&self.claim_pub).context("bad claim key")?,
            PublicKey::from_str(&self.refund_pub).context("bad refund key")?,
            self.refund_height,
        )?)
    }

    pub fn funding(&self) -> Result<Funding> {
        Ok(Funding {
            outpoint: OutPoint::new(Txid::from_str(&self.txid).context("bad txid")?, self.vout),
            value: Amount::from_sat(self.sats),
        })
    }

    /// The signed refunds, each checked to spend exactly this contract's payment through its
    /// refund branch, final from `refund_height` on.
    pub fn refund_txs(&self, htlc: &Htlc) -> Result<Vec<Transaction>> {
        refund_txs(htlc, self.funding()?, &self.refunds)
    }
}

/// Signed refunds of the contract `htlc` paid by `funding`: each spends exactly that output,
/// through the refund branch, signed by the refund key, and is final from the contract's
/// refund height on.
pub fn refund_txs(htlc: &Htlc, funding: Funding, refunds: &[String]) -> Result<Vec<Transaction>> {
    ensure!(refunds.len() <= MAX_REFUNDS, "too many bitcoin refunds");
    let script = htlc.script();
    refunds
        .iter()
        .map(|h| {
            ensure!(h.len() <= MAX_REFUND_HEX, "a bitcoin refund is too long");
            let tx: Transaction = bitcoin::consensus::encode::deserialize_hex(h)
                .context("a bitcoin refund is damaged")?;
            ensure!(
                tx.input.len() == 1 && tx.input[0].previous_output == funding.outpoint,
                "a bitcoin refund does not spend the swap's payment"
            );
            ensure!(
                tx.lock_time
                    == bitcoin::absolute::LockTime::from_height(htlc.refund_height)
                        .context("bad refund height")?,
                "a bitcoin refund is not for the contract's refund height"
            );
            let w = &tx.input[0].witness;
            ensure!(
                w.len() == 3
                    && w.nth(1).is_some_and(|b| b.is_empty())
                    && w.last() == Some(script.as_bytes()),
                "a bitcoin refund does not use the contract's refund branch"
            );
            ensure!(
                htlc.refund_signed(&tx, funding.value),
                "a bitcoin refund is not signed by the buyer"
            );
            Ok(tx)
        })
        .collect()
}

impl Watch {
    /// The lock note's commitment: what the watch is known by.
    pub fn key(&self) -> String {
        hex::encode(self.terms.commitment(self.value))
    }

    /// Checks that every part opens what the lock and the contract fix.
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.claim.is_some() || self.refund.is_some(),
            "a watch needs the help of one side"
        );
        if let Some(h) = &self.claim {
            h.check(self.network, self.value, &self.terms.claim_outputs)?;
        }
        if let Some(h) = &self.refund {
            h.check(self.network, self.value, &self.terms.refund_outputs)?;
        }
        if let Some(b) = &self.btc {
            ensure!(b.network.len() <= 16, "bad Bitcoin network");
            ensure!(b.sats > 0, "bad payment amount");
            let htlc = b.htlc(self.terms.hash)?;
            b.refund_txs(&htlc)?;
        }
        Ok(())
    }

    /// Takes in what another copy of the same watch adds (the other side's help, the
    /// bitcoin payment, signed refunds). The lock itself never changes.
    pub fn merge(&mut self, o: Watch) {
        if self.claim.is_none() {
            self.claim = o.claim;
        }
        if self.refund.is_none() {
            self.refund = o.refund;
        }
        match (&mut self.btc, o.btc) {
            (None, b) => self.btc = b,
            (Some(a), Some(b)) if a.txid == b.txid && a.vout == b.vout => {
                for r in b.refunds {
                    if a.refunds.len() < MAX_REFUNDS && !a.refunds.contains(&r) {
                        a.refunds.push(r);
                    }
                }
            }
            _ => {}
        }
    }
}
