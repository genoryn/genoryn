//! BTC ⇄ GNR atomic swaps, Bitcoin side (see `docs/spec/atomic-swaps.md`).
//!
//! The BTC seller locks bitcoin in a hash time-locked contract (HTLC): the GNR seller can
//! take it with the 32-byte secret behind `hash`, the BTC seller can take it back after
//! `refund_height`. The GNR seller learns the secret when the BTC seller claims the GNR,
//! so either both sides get paid or both get their coins back.
//!
//! Terms are exchanged, never scripts: each side rebuilds the script from the terms and
//! checks the funding output itself.

use bitcoin::absolute::LockTime;
use bitcoin::blockdata::script::Builder;
use bitcoin::hashes::{Hash, sha256};
use bitcoin::opcodes::all::{
    OP_CHECKSIG, OP_CLTV, OP_DROP, OP_ELSE, OP_ENDIF, OP_EQUALVERIFY, OP_IF, OP_SHA256, OP_SIZE,
};
use bitcoin::secp256k1::{Message, Secp256k1, SecretKey};
use bitcoin::sighash::{EcdsaSighashType, SighashCache};
use bitcoin::transaction::Version;
use bitcoin::{
    Address, Amount, FeeRate, Network, OutPoint, PublicKey, Script, ScriptBuf, Sequence,
    Transaction, TxIn, TxOut, Witness,
};
use rand_core::{OsRng, RngCore};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use bitcoin;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SwapError {
    #[error("the refund height must be a block height above zero")]
    BadLockTime,
    #[error("this key does not match the contract")]
    WrongKey,
    #[error("this secret does not match the contract's hash")]
    WrongSecret,
    #[error("the fee leaves less than the dust limit of {0} sat")]
    Dust(u64),
    #[error("fee rate overflow")]
    Fee,
    #[error("signing failed: {0}")]
    Sign(String),
    #[error("unsafe timelocks: {0}")]
    Timelocks(&'static str),
}

pub type Result<T> = std::result::Result<T, SwapError>;

/// The swap secret. Its SHA-256 is the hash lock on both chains.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct Secret([u8; 32]);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Secret {
    pub fn generate() -> Self {
        let mut s = [0u8; 32];
        OsRng.fill_bytes(&mut s);
        Self(s)
    }
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Self(b)
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
    pub fn hash(&self) -> [u8; 32] {
        sha256::Hash::hash(&self.0).to_byte_array()
    }
}

fn tagged(tag: &str, seed: &[u8], swap: u32, counter: u32) -> [u8; 32] {
    let t = sha256::Hash::hash(tag.as_bytes()).to_byte_array();
    let mut m = Vec::with_capacity(64 + seed.len() + 8);
    m.extend_from_slice(&t);
    m.extend_from_slice(&t);
    m.extend_from_slice(seed);
    m.extend_from_slice(&swap.to_le_bytes());
    m.extend_from_slice(&counter.to_le_bytes());
    let h = sha256::Hash::hash(&m).to_byte_array();
    m.zeroize();
    h
}

/// The Bitcoin key of swap number `swap`, derived from the wallet seed so a swap in
/// progress can be finished (claimed or refunded) after restoring from the 24 words.
pub fn derive_key(seed: &[u8], swap: u32) -> SecretKey {
    (0u32..)
        .find_map(|c| SecretKey::from_slice(&tagged("Genoryn/swap/btc-key", seed, swap, c)).ok())
        .expect("a valid key is found within a few tries")
}

/// The secret of swap number `swap` when this wallet is the BTC seller.
pub fn derive_secret(seed: &[u8], swap: u32) -> Secret {
    Secret(tagged("Genoryn/swap/secret", seed, swap, 0))
}

pub fn public_key(sk: &SecretKey) -> PublicKey {
    PublicKey::new(sk.public_key(&Secp256k1::signing_only()))
}

/// Terms of the Bitcoin HTLC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Htlc {
    /// SHA-256 of the secret.
    pub hash: [u8; 32],
    /// The GNR seller's key: spends with the secret.
    pub claim: PublicKey,
    /// The BTC seller's key: spends from `refund_height` on.
    pub refund: PublicKey,
    pub refund_height: u32,
}

/// Where the BTC seller's deposit landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Funding {
    pub outpoint: OutPoint,
    pub value: Amount,
}

enum Path<'a> {
    Claim(&'a Secret),
    Refund,
}

impl Htlc {
    pub fn new(
        hash: [u8; 32],
        claim: PublicKey,
        refund: PublicKey,
        refund_height: u32,
    ) -> Result<Self> {
        if refund_height == 0 || LockTime::from_height(refund_height).is_err() {
            return Err(SwapError::BadLockTime);
        }
        if !claim.compressed || !refund.compressed {
            return Err(SwapError::WrongKey);
        }
        Ok(Self {
            hash,
            claim,
            refund,
            refund_height,
        })
    }

    fn lock_time(&self) -> LockTime {
        LockTime::from_height(self.refund_height).expect("checked in new")
    }

    /// `IF SIZE 32 EQUALVERIFY SHA256 <hash> EQUALVERIFY <claim>
    ///  ELSE <refund_height> CLTV DROP <refund> ENDIF CHECKSIG`
    pub fn script(&self) -> ScriptBuf {
        Builder::new()
            .push_opcode(OP_IF)
            .push_opcode(OP_SIZE)
            .push_int(32)
            .push_opcode(OP_EQUALVERIFY)
            .push_opcode(OP_SHA256)
            .push_slice(self.hash)
            .push_opcode(OP_EQUALVERIFY)
            .push_key(&self.claim)
            .push_opcode(OP_ELSE)
            .push_lock_time(self.lock_time())
            .push_opcode(OP_CLTV)
            .push_opcode(OP_DROP)
            .push_key(&self.refund)
            .push_opcode(OP_ENDIF)
            .push_opcode(OP_CHECKSIG)
            .into_script()
    }

    pub fn script_pubkey(&self) -> ScriptBuf {
        ScriptBuf::new_p2wsh(&self.script().wscript_hash())
    }

    /// The P2WSH address the BTC seller pays into.
    pub fn address(&self, network: Network) -> Address {
        Address::p2wsh(&self.script(), network)
    }

    /// Outputs of `tx` that fund this contract.
    pub fn find_funding(&self, tx: &Transaction) -> Vec<Funding> {
        let spk = self.script_pubkey();
        let txid = tx.compute_txid();
        tx.output
            .iter()
            .enumerate()
            .filter(|(_, o)| o.script_pubkey == spk)
            .map(|(i, o)| Funding {
                outpoint: OutPoint::new(txid, i as u32),
                value: o.value,
            })
            .collect()
    }

    /// The GNR seller takes the bitcoin with the secret (learned from the GNR claim).
    pub fn claim(
        &self,
        funding: Funding,
        dest: &Script,
        rate: FeeRate,
        key: &SecretKey,
        secret: &Secret,
    ) -> Result<Transaction> {
        if public_key(key) != self.claim {
            return Err(SwapError::WrongKey);
        }
        if secret.hash() != self.hash {
            return Err(SwapError::WrongSecret);
        }
        self.spend(funding, dest, rate, key, Path::Claim(secret))
    }

    /// Whether input 0 of `tx` carries a valid signature of the refund key over `tx`, spending
    /// `value` from this contract (`SIGHASH_ALL`, the witness's first item).
    pub fn refund_signed(&self, tx: &Transaction, value: Amount) -> bool {
        let Some(raw) = tx.input.first().and_then(|i| i.witness.nth(0)) else {
            return false;
        };
        let Ok(sig) = bitcoin::ecdsa::Signature::from_slice(raw) else {
            return false;
        };
        if sig.sighash_type != EcdsaSighashType::All {
            return false;
        }
        let Ok(sighash) =
            SighashCache::new(tx).p2wsh_signature_hash(0, &self.script(), value, sig.sighash_type)
        else {
            return false;
        };
        Secp256k1::verification_only()
            .verify_ecdsa(
                &Message::from_digest(sighash.to_byte_array()),
                &sig.signature,
                &self.refund.inner,
            )
            .is_ok()
    }

    /// The BTC seller takes the bitcoin back. Final (minable) once the chain is at
    /// `refund_height`, i.e. in blocks above it.
    pub fn refund(
        &self,
        funding: Funding,
        dest: &Script,
        rate: FeeRate,
        key: &SecretKey,
    ) -> Result<Transaction> {
        if public_key(key) != self.refund {
            return Err(SwapError::WrongKey);
        }
        self.spend(funding, dest, rate, key, Path::Refund)
    }

    fn spend(
        &self,
        funding: Funding,
        dest: &Script,
        rate: FeeRate,
        key: &SecretKey,
        path: Path,
    ) -> Result<Transaction> {
        // Sign once to learn the size, then again with the fee for that size (+1 vB for
        // a signature that comes out a byte longer).
        // CLTV needs a non-final sequence and nLockTime at or above the script's.
        let lock_time = match path {
            Path::Claim(_) => LockTime::ZERO,
            Path::Refund => self.lock_time(),
        };
        let seq = Sequence::ENABLE_RBF_NO_LOCKTIME;
        let draft = self.signed(funding, dest, Amount::ZERO, key, &path, lock_time, seq)?;
        let fee = rate
            .fee_vb(draft.vsize() as u64 + 1)
            .ok_or(SwapError::Fee)?;
        self.signed(funding, dest, fee, key, &path, lock_time, seq)
    }

    #[allow(clippy::too_many_arguments)]
    fn signed(
        &self,
        funding: Funding,
        dest: &Script,
        fee: Amount,
        key: &SecretKey,
        path: &Path,
        lock_time: LockTime,
        sequence: Sequence,
    ) -> Result<Transaction> {
        let dust = dest.minimal_non_dust();
        let value = funding
            .value
            .checked_sub(fee)
            .filter(|v| *v >= dust)
            .ok_or(SwapError::Dust(dust.to_sat()))?;
        let mut tx = Transaction {
            version: Version::TWO,
            lock_time,
            input: vec![TxIn {
                previous_output: funding.outpoint,
                script_sig: ScriptBuf::new(),
                sequence,
                witness: Witness::new(),
            }],
            output: vec![TxOut {
                value,
                script_pubkey: dest.to_owned(),
            }],
        };
        let script = self.script();
        let sighash = SighashCache::new(&tx)
            .p2wsh_signature_hash(0, &script, funding.value, EcdsaSighashType::All)
            .map_err(|e| SwapError::Sign(e.to_string()))?;
        let sig = Secp256k1::signing_only()
            .sign_ecdsa(&Message::from_digest(sighash.to_byte_array()), key);
        let sig = bitcoin::ecdsa::Signature {
            signature: sig,
            sighash_type: EcdsaSighashType::All,
        }
        .to_vec();
        tx.input[0].witness = match path {
            Path::Claim(s) => {
                Witness::from_slice(&[sig, s.as_bytes().to_vec(), vec![1], script.to_bytes()])
            }
            Path::Refund => Witness::from_slice(&[sig, Vec::new(), script.to_bytes()]),
        };
        Ok(tx)
    }

    /// The secret, if `tx` claims this contract (the BTC seller watches for it when it
    /// claims on Bitcoin first in the reverse flow, and for the record otherwise).
    pub fn find_secret(&self, tx: &Transaction) -> Option<Secret> {
        // Any spend through this contract's script that reveals the secret, whatever else
        // its witness holds: only relay policy, not consensus, makes the claim's branch
        // argument exactly 0x01, and a miner may take a claim that is valid either way.
        let script = self.script().to_bytes();
        tx.input
            .iter()
            .filter(|i| i.witness.last() == Some(script.as_slice()))
            .find_map(|i| {
                i.witness.iter().filter(|w| w.len() == 32).find_map(|w| {
                    let s = Secret(w.try_into().ok()?);
                    (s.hash() == self.hash).then_some(s)
                })
            })
    }
}

/// Refund heights of one swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Timelocks {
    pub btc_refund_height: u32,
    pub gnr_refund_height: u64,
}

/// Timelock and confirmation policy of a network pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// How long the bitcoin stays locked.
    pub btc_lock_blocks: u32,
    /// How long the GNR stays locked.
    pub gnr_lock_blocks: u64,
    /// Seconds per block for the timelock check: Bitcoin blocks counted fast and GNR
    /// blocks counted slow, so the GNR seller's window to claim the bitcoin is never
    /// overestimated.
    pub btc_fast_secs: u64,
    pub gnr_slow_secs: u64,
    /// After the GNR lock expires, the GNR seller has at least this long to claim the bitcoin.
    pub min_window_secs: u64,
    /// The BTC seller claims the GNR at least this many blocks before the GNR lock expires.
    pub claim_margin: u64,
    /// Confirmations the GNR seller waits for on the bitcoin deposit before locking GNR.
    pub btc_confirmations: u32,
    /// Confirmations the BTC seller waits for on the GNR lock before revealing the secret
    /// (and, in the GNR-first flow, before paying).
    pub gnr_confirmations: u64,
    // GNR-first flow (the GNR seller locks first and holds the secret):
    /// How long the GNR stays locked: covers the buyer's confirmations, payment and the
    /// whole bitcoin lock, plus the buyer's window to claim.
    pub gnr_lock2_blocks: u64,
    /// The same when the buyer's wallet is from 1.0.43 on, whose bitcoin lock and claim
    /// window are shorter: the GNR of a swap nobody pays comes back sooner.
    pub gnr_lock2_fast_blocks: u64,
    /// How long the buyer's bitcoin stays locked.
    pub btc_lock2_blocks: u32,
    /// Seconds per block for the buyer's check: bitcoin blocks counted slow and GNR blocks
    /// fast, so the buyer's window to claim the GNR is never overestimated.
    pub btc_slow_secs: u64,
    pub gnr_fast_secs: u64,
    /// After the bitcoin lock expires (the latest the seller can reveal the secret), the
    /// buyer still has at least this long to claim the GNR.
    pub min_window2_secs: u64,
    /// The seller takes the bitcoin at least this many blocks before the bitcoin lock ends.
    pub btc_claim_margin: u32,
    /// The buyer pays within this long after the GNR lock has confirmed.
    pub pay_window_secs: u64,
    /// How long the Bitcoin server (or the GNR node) may be away before a swap says so: a
    /// server that misses one answer is nothing its owner needs to read about.
    pub server_grace_secs: u64,
}

/// No swap may run longer than a week, whatever the other side proposes.
pub const MAX_SWAP_SECS: u64 = 7 * 24 * 3600;

impl Timing {
    /// Bitcoin mainnet: 288 blocks (about 48 h) against 720 GNR blocks (about 12 h).
    pub const MAINNET: Self = Self {
        btc_lock_blocks: 288,
        gnr_lock_blocks: 720,
        btc_fast_secs: 480,
        gnr_slow_secs: 90,
        min_window_secs: 12 * 3600,
        claim_margin: 120,
        btc_confirmations: 2,
        gnr_confirmations: 30,
        // GNR locked for about 21 hours at most (if the buyer never pays), bitcoin for
        // about 3 hours. What a buyer checks before paying (`check_pay`): the GNR lock
        // outlasts the bitcoin lock counted slow (18 x 20 min = 6 h), the payment window
        // (2 h) and the buyer's window to claim (4 h), with GNR blocks counted fast
        // (45 s) and 120 blocks kept back: 1,080 blocks. The seller adds 180 blocks for
        // the lock's confirmations. A buyer's wallet older than 1.0.43 asks for 1,720,
        // so for it the seller locks 1,900 (about 32 hours).
        gnr_lock2_blocks: 1_900,
        gnr_lock2_fast_blocks: 1_260,
        btc_lock2_blocks: 18,
        btc_slow_secs: 1_200,
        gnr_fast_secs: 45,
        min_window2_secs: 4 * 3600,
        // The seller reveals the secret only with 10 blocks of the bitcoin lock left, so a
        // claim that waits in a busy mempool has time to be bumped and mined.
        btc_claim_margin: 10,
        pay_window_secs: 2 * 3600,
        server_grace_secs: 120,
    };
    /// Short locks for test networks (signet, regtest, GNR devnet).
    pub const TEST: Self = Self {
        btc_lock_blocks: 40,
        gnr_lock_blocks: 30,
        btc_fast_secs: 60,
        gnr_slow_secs: 10,
        min_window_secs: 600,
        claim_margin: 5,
        btc_confirmations: 1,
        gnr_confirmations: 2,
        gnr_lock2_blocks: 120,
        gnr_lock2_fast_blocks: 105,
        btc_lock2_blocks: 20,
        btc_slow_secs: 30,
        gnr_fast_secs: 10,
        min_window2_secs: 120,
        btc_claim_margin: 1,
        pay_window_secs: 120,
        server_grace_secs: 0,
    };

    pub fn for_network(n: Network) -> Self {
        if n == Network::Bitcoin {
            Self::MAINNET
        } else {
            Self::TEST
        }
    }

    pub fn plan(&self, btc_tip: u32, gnr_tip: u64) -> Timelocks {
        Timelocks {
            btc_refund_height: btc_tip + self.btc_lock_blocks,
            gnr_refund_height: gnr_tip + self.gnr_lock_blocks,
        }
    }

    /// The GNR seller's check before locking GNR: the BTC seller still has time to claim
    /// after the confirmations, and once the GNR lock expires there is still at least
    /// [`Timing::min_window_secs`] left on the bitcoin lock.
    /// The heights come from the other side: the arithmetic saturates, so no value can
    /// wrap around into one that passes.
    pub fn check(&self, t: &Timelocks, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        if t.gnr_refund_height <= gnr_tip.saturating_add(self.gnr_confirmations + self.claim_margin)
        {
            return Err(SwapError::Timelocks("the GNR lock expires too soon"));
        }
        if t.btc_refund_height <= btc_tip {
            return Err(SwapError::Timelocks("the bitcoin lock has already expired"));
        }
        let btc = u64::from(t.btc_refund_height - btc_tip) * self.btc_fast_secs;
        let gnr = (t.gnr_refund_height - gnr_tip).saturating_mul(self.gnr_slow_secs);
        if btc < gnr.saturating_add(self.min_window_secs) {
            return Err(SwapError::Timelocks(
                "the bitcoin lock must outlast the GNR lock by a safe margin",
            ));
        }
        Ok(())
    }

    /// GNR confirmations the buyer waits for on the seller's lock before paying, by what
    /// the buyer is about to pay: undoing a lock means rewriting that many blocks (and
    /// the ones mined while the bitcoin payment confirms), which must cost more than the
    /// payment is worth. Up to 0.001 BTC: 3 blocks; up to 0.01 BTC: 6; up to 0.1 BTC: 15;
    /// more: `gnr_confirmations`.
    pub fn gnr_confs_for(&self, sats: u64) -> u64 {
        let tier = match sats {
            0..=100_000 => 3,
            100_001..=1_000_000 => 6,
            1_000_001..=10_000_000 => 15,
            _ => self.gnr_confirmations,
        };
        tier.min(self.gnr_confirmations)
    }

    /// Bitcoin confirmations the seller waits for on the payment before revealing the
    /// secret, by what is paid: undoing the payment must cost more than it is worth. Up to
    /// 0.01 BTC: 1; up to 0.1 BTC: `btc_confirmations`; up to 1 BTC: 3; more: 4 (the
    /// bitcoin lock of 18 blocks leaves the claim time for that). Test networks: 1.
    pub fn btc_confs_for(&self, sats: u64) -> u32 {
        if self.btc_confirmations <= 1 {
            return 1;
        }
        match sats {
            0..=1_000_000 => 1,
            1_000_001..=10_000_000 => self.btc_confirmations,
            10_000_001..=100_000_000 => self.btc_confirmations.max(3),
            _ => self.btc_confirmations.max(4),
        }
    }

    /// GNR-first flow, the buyer's check before paying: the GNR stays locked long enough
    /// for the payment window, the whole bitcoin lock and the claim window after it, and
    /// nothing lasts longer than a week.
    pub fn check_pay(&self, t: &Timelocks, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        if t.btc_refund_height
            <= btc_tip.saturating_add(self.btc_confirmations + self.btc_claim_margin)
        {
            return Err(SwapError::Timelocks("the bitcoin lock is too short"));
        }
        if t.gnr_refund_height <= gnr_tip.saturating_add(self.claim_margin) {
            return Err(SwapError::Timelocks("the GNR lock expires too soon"));
        }
        let gnr =
            (t.gnr_refund_height - gnr_tip - self.claim_margin).saturating_mul(self.gnr_fast_secs);
        let btc = u64::from(t.btc_refund_height - btc_tip) * self.btc_slow_secs;
        if gnr < btc + self.pay_window_secs + self.min_window2_secs {
            return Err(SwapError::Timelocks(
                "the GNR lock must outlast the bitcoin lock by a safe margin",
            ));
        }
        if (t.gnr_refund_height - gnr_tip).saturating_mul(60) > MAX_SWAP_SECS
            || u64::from(t.btc_refund_height - btc_tip) * 600 > MAX_SWAP_SECS
        {
            return Err(SwapError::Timelocks(
                "a swap may not last longer than a week",
            ));
        }
        Ok(())
    }

    /// GNR-first flow: whether the seller may still take the bitcoin (reveal the secret)
    /// at `btc_tip`, early enough that the buyer cannot refund it first.
    pub fn may_claim_btc(&self, t: &Timelocks, btc_tip: u32) -> bool {
        btc_tip.saturating_add(self.btc_claim_margin) < t.btc_refund_height
    }

    /// Whether the BTC seller may still claim the GNR (reveal the secret) at `gnr_tip`.
    pub fn may_claim_gnr(&self, t: &Timelocks, gnr_tip: u64) -> bool {
        gnr_tip.saturating_add(self.claim_margin) < t.gnr_refund_height
    }
}

pub mod board;
pub mod btc;
pub mod deposit;
pub mod engine;
pub mod price;
pub mod refund;
pub mod watch;

#[cfg(test)]
mod tests;
