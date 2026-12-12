//! The swap protocol between two wallets and the steps each side takes on its own.
//!
//! **GNR first** (from 1.0.23, flow 2): the GNR is locked before anyone pays, so a buyer
//! never sends bitcoin to someone who does not have the GNR. Three codes pass between the
//! two people (copy and paste, or the offer board):
//!
//! 1. **Request** (buyer → GNR seller): amounts, the buyer's bitcoin refund key and its
//!    GNR claim outputs.
//! 2. **Accept** (GNR seller → buyer): the hash lock (the seller holds the secret), the
//!    seller's bitcoin claim key and the full GNR lock terms. The seller's wallet locks
//!    the GNR at once; the buyer's wallet knows the lock note and spots it on chain.
//! 3. **Funded** (buyer → GNR seller): sent once the buyer has paid. The buyer's wallet
//!    shows where to pay only after the lock has confirmed with exactly the agreed amount,
//!    payable only to the buyer, and lasting long enough.
//!
//! Then the seller takes the bitcoin with the secret, which the buyer's wallet reads from
//! that bitcoin transaction to claim the GNR. Timeouts refund both: the bitcoin after
//! about 6 hours, the GNR after about 32. No swap may last longer than a week.
//!
//! **Insured** (from 1.0.62, protocol 3): the request carries the buyer's help for its
//! claim, the accept the seller's help for its refund, the funded code the buyer's signed
//! bitcoin refunds ([`SpendHelp`], [`crate::watch`]). So each side's spend can be finished
//! by the other side's wallet, or by a node watching the swap, while its own wallet is
//! closed: the seller claims the buyer's GNR when it takes the bitcoin, the buyer refunds
//! the seller's GNR when the swap did not happen, and the seller sends the buyer's refund
//! when it did not take the bitcoin. None of them can pay anybody but the owner.
//!
//! Swaps started before 1.0.23 (flow 0: bitcoin first, the buyer holds the secret) finish
//! as they began; new ones are never started that way.

use crate::btc::{BtcChain, Utxo};
use crate::{
    Funding, Htlc, MAX_SWAP_SECS, Secret, Timelocks, Timing, derive_key, derive_secret, public_key,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use bitcoin::{Address, Amount, OutPoint, PublicKey, Txid};
use krypton_core::Network;
use krypton_core::lock::LockMode;
use krypton_core::lock::{HexCm, LockTerms};
use krypton_core::types::Transaction;
use krypton_wallet_core::swap::{LockRecord, LockRole, SpendHelp};
use krypton_wallet_core::{ChainSource, DEFAULT_FEE, Wallet};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

pub const CODE_PREFIX: &str = "gks1";
/// What a wallet says of itself in its request (the buyer) or its accept (the seller).
/// From 2 (release 1.0.43) a buyer works with the shorter locks
/// (`Timing::gnr_lock2_fast_blocks`); from 3 (release 1.0.62) both sides hand over their
/// help, and a swap is made only between wallets that do.
pub const PROTOCOL: u8 = 3;
/// The buyer's protocol from which the shorter GNR lock is used.
const FAST_LOCKS: u8 = 2;
/// Said to a wallet whose counterpart is older than 1.0.62.
pub const OLD_BUYER: &str = "the buyer's wallet is older than 1.0.62, and since 1.0.62 a swap is made only between wallets that can finish it for each other. Ask the buyer to update. Nothing was locked";
pub const OLD_SELLER: &str = "the seller's wallet is older than 1.0.62, and since 1.0.62 a swap is made only between wallets that can finish it for each other. Ask the seller to update. Nothing was paid";
/// Blocks after the GNR refund height before the buyer's wallet refunds the seller's GNR
/// for it: the seller's own wallet goes first.
const HELP_REFUND_DELAY: u64 = 10;
/// Bitcoin blocks between two sends of the buyer's signed refunds by the seller's wallet.
const RESEND_BTC_REFUND_BLOCKS: u32 = 6;
/// A seller's wallet locks GNR for at most this many buyers at a time whose bitcoin it
/// could not see beforehand. A taker who never pays can hold up this many of a seller's
/// offers, not all of them.
pub const MAX_UNPAID_LOCKS: usize = 2;

/// A buyer's word that the bitcoin of a swap is ready: the public key of an address of
/// the buyer's own wallet (`crate::deposit`) and its signature over the request. The
/// seller's wallet looks the address up on the Bitcoin chain before it locks.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Prepaid {
    pub key: String,
    pub sig: String,
}

fn prepaid_digest(id: &str, gnr: u64, sats: u64, refund_pub: &str, btc_network: &str) -> [u8; 32] {
    use bitcoin::hashes::{Hash, sha256};
    let parts: [&[u8]; 5] = [
        id.as_bytes(),
        &gnr.to_le_bytes(),
        &sats.to_le_bytes(),
        refund_pub.as_bytes(),
        btc_network.as_bytes(),
    ];
    sha256::Hash::hash(&krypton_crypto::hash::tagged_parts(
        "Krypton/swap/prepaid/v1",
        &parts,
    ))
    .to_byte_array()
}

fn sign_prepaid(digest: [u8; 32], key: &bitcoin::secp256k1::SecretKey) -> Prepaid {
    use bitcoin::secp256k1::{Message, Secp256k1};
    let secp = Secp256k1::signing_only();
    Prepaid {
        key: hex::encode(key.public_key(&secp).serialize()),
        sig: hex::encode(
            secp.sign_ecdsa(&Message::from_digest(digest), key)
                .serialize_compact(),
        ),
    }
}

/// The address a request says its bitcoin waits at, if it says so and the address's key
/// signed this very request. Whether the bitcoin is there is for the caller to look up.
pub fn prepaid_address(code: &str, network: bitcoin::Network) -> Result<Option<Address>> {
    use bitcoin::secp256k1::{Message, PublicKey as Key, Secp256k1, ecdsa::Signature};
    let Msg::Request2 {
        id,
        btc_network,
        gnr,
        sats,
        refund_pub,
        prepaid: Some(p),
        ..
    } = Msg::decode(code)?
    else {
        return Ok(None);
    };
    ensure!(p.key.len() == 66 && p.sig.len() == 128, "bad deposit proof");
    let key = Key::from_slice(&hex::decode(&p.key)?).context("bad deposit key")?;
    let sig = Signature::from_compact(&hex::decode(&p.sig)?).context("bad deposit signature")?;
    Secp256k1::verification_only()
        .verify_ecdsa(
            &Message::from_digest(prepaid_digest(&id, gnr, sats, &refund_pub, &btc_network)),
            &sig,
            &key,
        )
        .map_err(|_| anyhow!("the deposit proof is not for this request"))?;
    Ok(Some(Address::p2wpkh(
        &bitcoin::CompressedPublicKey(key),
        network,
    )))
}
/// What a seller's wallet shows the board of the deposit a request names
/// ([`crate::board::Promise`]); `None` when it names none.
pub fn promise_of(code: &str, release: String) -> Result<Option<crate::board::Promise>> {
    let Msg::Request2 {
        id,
        btc_network,
        gnr,
        sats,
        refund_pub,
        prepaid: Some(p),
        ..
    } = Msg::decode(code)?
    else {
        return Ok(None);
    };
    Ok(Some(crate::board::Promise {
        id,
        gnr,
        sats,
        refund_pub,
        btc_network,
        key: p.key,
        sig: p.sig,
        release,
    }))
}

/// The deposit address a promise is for, when that address's key signed the request it
/// comes from.
pub fn promise_address(p: &crate::board::Promise) -> Result<Address> {
    use bitcoin::secp256k1::{Message, PublicKey as Key, Secp256k1, ecdsa::Signature};
    ensure!(
        p.id.len() <= 64 && p.refund_pub.len() <= 80 && p.btc_network.len() <= 16,
        "bad promise"
    );
    ensure!(
        p.key.len() == 66 && p.sig.len() == 128 && p.release.len() == 64,
        "bad promise"
    );
    ensure!(
        p.sats > 0 && p.sats <= crate::board::MAX_OFFER_SATS,
        "bad promise amount"
    );
    let network = parse_net(&p.btc_network)?;
    let key = Key::from_slice(&hex::decode(&p.key)?).context("bad deposit key")?;
    let sig = Signature::from_compact(&hex::decode(&p.sig)?).context("bad deposit signature")?;
    Secp256k1::verification_only()
        .verify_ecdsa(
            &Message::from_digest(prepaid_digest(
                &p.id,
                p.gnr,
                p.sats,
                &p.refund_pub,
                &p.btc_network,
            )),
            &sig,
            &key,
        )
        .map_err(|_| anyhow!("the promise is not signed by its deposit"))?;
    Ok(Address::p2wpkh(&bitcoin::CompressedPublicKey(key), network))
}

const STORE_KEY: &str = "swaps";
/// A swap whose bitcoin deposit has not arrived this long after it started is given up.
pub const DEPOSIT_TIMEOUT_SECS: u64 = 3 * 3600;
/// The GNR-first flow.
pub const FLOW_GNR_FIRST: u8 = 2;
/// Wallets older than this answer only the bitcoin-first flow.
pub const UPDATE_HINT: &str = "this swap code comes from a wallet older than 1.0.23; ask the other side to update (now the GNR is locked first, so nobody pays before the coins are there)";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    BtcSeller,
    GnrSeller,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// BTC seller: request sent, waiting for the accept code.
    Requested,
    /// GNR seller: accept sent, waiting for the funded code.
    Accepted,
    /// BTC seller: waiting for the bitcoin deposit into the HTLC address.
    AwaitDeposit,
    /// Deposit made: the GNR seller waits for its confirmations, the BTC seller for the lock.
    Deposited,
    /// GNR locked: the BTC seller waits for confirmations, the GNR seller for the secret.
    Locked,
    /// Our claim was sent (GNR claim, or bitcoin claim with the secret).
    Claiming,
    Done,
    /// Our refund was sent (GNR or bitcoin).
    Refunding,
    Refunded,
    /// Stopped before anything of ours was locked.
    Failed,
}

impl Stage {
    pub fn finished(self) -> bool {
        matches!(self, Stage::Done | Stage::Refunded | Stage::Failed)
    }
}

impl Swap {
    /// Whether this side can still walk away: nothing of its own is locked yet.
    pub fn cancellable(&self) -> bool {
        match (self.role, self.flow) {
            // Not once the wallet has sent the payment itself, even before it is seen.
            (Role::BtcSeller, FLOW_GNR_FIRST) => {
                matches!(
                    self.stage,
                    Stage::Requested | Stage::Accepted | Stage::AwaitDeposit
                ) && self.paid_tx.is_none()
            }
            (Role::GnrSeller, FLOW_GNR_FIRST) => {
                self.stage == Stage::Accepted && self.lock_cm.is_none()
            }
            (Role::BtcSeller, _) => matches!(self.stage, Stage::Requested | Stage::AwaitDeposit),
            (Role::GnrSeller, _) => self.stage == Stage::Accepted,
        }
    }
    /// Started in the GNR-first flow.
    pub fn gnr_first(&self) -> bool {
        self.flow == FLOW_GNR_FIRST
    }
    /// Ended (cancelled or expired) before this side locked anything: no bitcoin deposit
    /// (BTC seller), no GNR lock (GNR seller).
    pub fn ended_unlocked(&self) -> bool {
        self.stage == Stage::Failed
            && match self.role {
                Role::BtcSeller => self.deposit.is_none(),
                Role::GnrSeller => self.lock_cm.is_none(),
            }
    }
    /// A given-up BTC seller swap whose contract address is still watched, in case the
    /// bitcoin is paid anyway: it is then refunded at the timelock.
    fn watching(&self) -> bool {
        self.role == Role::BtcSeller
            && self.stage == Stage::Failed
            && self.deposit.is_none()
            && self.btc_refund_height.is_some()
            && self.btc_claim_pub.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Deposit {
    pub txid: String,
    pub vout: u32,
    pub sats: u64,
    /// The bitcoin block that confirmed it, once known.
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Swap {
    pub id: String,
    /// Swap number in this wallet: derives its keys, secret and outputs.
    pub index: u32,
    pub role: Role,
    pub gnr_network: Network,
    /// Bitcoin network name (`bitcoin`, `signet`, `regtest`, ...).
    pub btc_network: String,
    /// GNR in the lock (krypton), including the claim fee.
    pub gnr: u64,
    pub sats: u64,
    #[serde(with = "hex::serde")]
    pub hash: [u8; 32],
    pub claim_fee: u64,
    pub claim_outputs: [HexCm; 2],
    pub btc_refund_pub: String,
    pub btc_claim_pub: Option<String>,
    pub gnr_refund_height: Option<u64>,
    pub refund_outputs: Option<[HexCm; 2]>,
    pub refund_fee: Option<u64>,
    pub btc_refund_height: Option<u32>,
    pub deposit: Option<Deposit>,
    /// This wallet's bitcoin address: payout (GNR seller) or refund (BTC seller).
    pub btc_address: String,
    pub stage: Stage,
    /// The latest code to give the other side.
    pub code: Option<String>,
    pub lock_cm: Option<String>,
    /// Our bitcoin claim or refund.
    pub btc_spend: Option<String>,
    /// What is happening now, in one sentence.
    pub status: String,
    pub log: Vec<(u64, String)>,
    pub created: u64,
    /// 0: bitcoin first (before 1.0.23); 2: GNR first.
    #[serde(default)]
    pub flow: u8,
    /// GNR-first buyer: pay before this time (unix seconds), or the swap ends unpaid.
    #[serde(default)]
    pub pay_by: Option<u64>,
    /// GNR-first buyer: the secret, read from the seller's bitcoin claim.
    #[serde(default)]
    pub learned: Option<String>,
    /// GNR seller: the note set aside for the offer this swap came from (hex of its
    /// commitment). The lock spends exactly it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_note: Option<String>,
    /// BTC seller: the number of the deposit address that holds this swap's bitcoin
    /// (`crate::deposit`), when it came from a buy offer whose bitcoin was paid in
    /// advance. The wallet then pays the contract by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fund: Option<u32>,
    /// That payment into the contract, once sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_tx: Option<String>,
    /// GNR seller: how many blocks the lock was made for (the shorter lock when the
    /// buyer's wallet knows it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_blocks: Option<u64>,
    /// The buyer's bitcoin was at an address of the buyer's wallet when the swap began:
    /// the buyer's wallet knows it of its own swaps, the seller's wallet looked it up.
    #[serde(default)]
    pub prepaid: bool,
    /// BTC seller paying from a deposit (1.0.46): what is left after the payment goes to
    /// this deposit address of the wallet, not to `btc_address` (a Quick Swap offer
    /// keeps the rest of its bitcoin there, for the rest of the offer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_to: Option<u32>,
    /// GNR-first buyer: bitcoin paid into the contract besides the swap's own payment (a
    /// second payment, or one short of the amount) has been looked for and taken back.
    #[serde(default)]
    pub extras_done: bool,
    /// When the contract was last looked at without anything taken back (unix seconds). It
    /// is looked at again an hour later (sooner while a payment into it waits for a block),
    /// until the look-back ends: a payment may still come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras_at: Option<u64>,
    /// How many looks in a row found a payment into the contract waiting for a block.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub extras_waits: u8,
    /// When the Bitcoin tip was first seen past the look-back (unix seconds): the look ends
    /// only once a later look an hour on still sees it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extras_past: Option<u64>,
    /// The other side's help (protocol 3): the buyer's claim (kept by the seller), the
    /// seller's refund (kept by the buyer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_help: Option<SpendHelp>,
    /// The buyer's signed bitcoin refunds: made by the buyer's wallet, kept by both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub btc_refunds: Vec<String>,
    /// A spend this wallet sent for the other side (its transaction and the GNR block it
    /// expires after).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helped: Option<(String, u64)>,
    /// Seller: the GNR was refunded to this wallet after it had taken the bitcoin (the
    /// buyer's claim never came); it is owed to the buyer.
    #[serde(default)]
    pub gave_back: bool,
    /// Seller: what it sent the buyer for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_whole: Option<String>,
    /// Seller: the bitcoin block of the last send of the buyer's signed refunds, how many
    /// sends there were (each one the next dearer refund), and whether that is over (the
    /// contract's payment is spent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btc_refund_sent: Option<u32>,
    #[serde(default)]
    pub btc_refund_tries: u8,
    #[serde(default)]
    pub btc_refunds_done: bool,
    /// How much of this swap the watching nodes have: 1 the lock and both helps, 2 also
    /// the bitcoin payment and its signed refunds.
    #[serde(default)]
    pub watched: u8,
    /// Since when the Bitcoin server (or the GNR node) has not answered, while it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away_since: Option<u64>,
}

/// How long after the bitcoin lock ends a buyer's wallet still looks for bitcoin left in
/// the contract (blocks, about two weeks).
const EXTRAS_LOOK_BLOCKS: u32 = 2_016;
/// A contract found empty is looked at again this long after (seconds).
const EXTRAS_EVERY_SECS: u64 = 3600;

/// GNR this wallet locked in a swap that this copy of the wallet has no record of: the
/// swap was started by the same wallet on another computer (or its record was lost).
#[derive(Clone, Debug, Serialize)]
pub struct Elsewhere {
    /// The number of the swap the lock belongs to.
    pub swap: u32,
    pub value: u64,
    /// The block that holds the lock, and the block from which it can be refunded.
    pub height: Option<u64>,
    pub refund_height: u64,
    /// This wallet has sent the refund.
    pub refunding: bool,
}

/// How long past the payment window a swap waits for a payment its own wallet sent to
/// show up on the Bitcoin chain.
pub const PAID_UNSEEN_SECS: u64 = 6 * 3600;

/// A lock whose swap runs elsewhere is refunded by this copy this many blocks after its
/// refund height, if it is still there: the copy that runs the swap goes first.
pub const ELSEWHERE_REFUND_DELAY: u64 = 30;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Msg {
    /// GNR first: the buyer asks; no hash lock yet (the seller holds the secret).
    Request2 {
        id: String,
        gnr_network: Network,
        btc_network: String,
        gnr: u64,
        sats: u64,
        claim_fee: u64,
        claim_outputs: [HexCm; 2],
        refund_pub: String,
        /// The buyer's wallet: [`PROTOCOL`] (0 before 1.0.43).
        #[serde(default)]
        v: u8,
        /// The bitcoin waits at an address of the buyer's wallet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prepaid: Option<Prepaid>,
        /// The buyer's help for its claim (protocol 3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        help: Option<SpendHelp>,
    },
    /// GNR first: the seller's hash lock, bitcoin claim key and GNR lock terms.
    Accept2 {
        id: String,
        #[serde(with = "hex::serde")]
        hash: [u8; 32],
        claim_pub: String,
        gnr_refund_height: u64,
        refund_outputs: [HexCm; 2],
        refund_fee: u64,
        /// The seller's wallet: [`PROTOCOL`] (0 before 1.0.62).
        #[serde(default)]
        v: u8,
        /// The seller's help for its refund (protocol 3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        help: Option<SpendHelp>,
    },
    Request {
        id: String,
        gnr_network: Network,
        btc_network: String,
        gnr: u64,
        sats: u64,
        #[serde(with = "hex::serde")]
        hash: [u8; 32],
        claim_fee: u64,
        claim_outputs: [HexCm; 2],
        refund_pub: String,
    },
    Accept {
        id: String,
        claim_pub: String,
        gnr_refund_height: u64,
        refund_outputs: [HexCm; 2],
        refund_fee: u64,
    },
    Funded {
        id: String,
        btc_refund_height: u32,
        txid: String,
        vout: u32,
        /// The buyer's signed bitcoin refunds, final at `btc_refund_height` (protocol 3).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refunds: Vec<String>,
    },
}

impl Msg {
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("serializable");
        format!(
            "{CODE_PREFIX}{}",
            krypton_core::address::base32_encode(&json)
        )
    }
    pub fn decode(code: &str) -> Result<Self> {
        let c: String = code.split_whitespace().collect::<String>().to_lowercase();
        let body = c
            .strip_prefix(CODE_PREFIX)
            .context("this is not a Genoryn swap code (it starts with gks1)")?;
        let json =
            krypton_core::address::base32_decode(body).context("the swap code is damaged")?;
        serde_json::from_slice(&json).context("the swap code is damaged or from a newer wallet")
    }
    pub fn id(&self) -> &str {
        match self {
            Msg::Request { id, .. }
            | Msg::Accept { id, .. }
            | Msg::Funded { id, .. }
            | Msg::Request2 { id, .. }
            | Msg::Accept2 { id, .. } => id,
        }
    }
}

/// The swaps this wallet keeps. Each record is read on its own: one this version cannot
/// read (from a newer wallet, or damaged) is skipped here and kept by [`save`], never
/// dropped, since a swap's bitcoin can only be recovered with its record.
pub fn load(w: &Wallet) -> Vec<Swap> {
    w.app_data(STORE_KEY)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|x| serde_json::from_value(x).ok())
        .collect()
}

pub fn save(w: &mut Wallet, swaps: &[Swap]) -> Result<()> {
    let stored = w.app_data(STORE_KEY).cloned();
    let mut out = serde_json::to_value(swaps)?;
    match stored {
        Some(serde_json::Value::Array(old)) => {
            let unread = old
                .into_iter()
                .filter(|x| serde_json::from_value::<Swap>(x.clone()).is_err());
            if let Some(a) = out.as_array_mut() {
                a.extend(unread);
            }
        }
        // Not a list at all: set aside, not overwritten.
        Some(other) if !other.is_null() => {
            let key = format!("{STORE_KEY}_unreadable_{}", now());
            w.set_app_data(&key, other)?;
        }
        _ => {}
    }
    w.set_app_data(STORE_KEY, out)
}

/// Outputs of this wallet's deposit addresses that it spent itself, with when (1.0.46).
/// A Bitcoin server may still list them as unspent for a moment after the spend, and a
/// second payment from them would replace the first (they signal replace-by-fee).
const SPENT_KEY: &str = "btc_spent";
/// Long enough for every Bitcoin server to have seen the spend. A coin it still lists
/// as unspent after that was not spent after all (the transaction was dropped).
const SPENT_KEEP_SECS: u64 = 15 * 60;

fn spent_list(w: &Wallet) -> Vec<(String, u64)> {
    w.app_data(SPENT_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn spent_coins(w: &Wallet) -> std::collections::HashSet<String> {
    let t = now();
    spent_list(w)
        .into_iter()
        .filter(|(_, at)| at + SPENT_KEEP_SECS > t)
        .map(|(o, _)| o)
        .collect()
}

fn note_spent(w: &mut Wallet, tx: &bitcoin::Transaction) {
    let t = now();
    let mut v = spent_list(w);
    v.retain(|(_, at)| at + SPENT_KEEP_SECS > t);
    v.extend(tx.input.iter().map(|i| (i.previous_output.to_string(), t)));
    if let Ok(x) = serde_json::to_value(&v) {
        let _ = w.set_app_data(SPENT_KEY, x);
    }
    note_own(w, tx, t);
}

/// What the payments this wallet sent from its deposit addresses pay (1.0.57): outpoint,
/// sat, the output's script as hex, and when. The change of a payment is among them. A
/// Bitcoin server lists a new output a moment after the payment, and some list it only
/// once it is in a block; the wallet built the payment, so it knows its change without
/// asking. That is how a second payment follows the first at once, and how the page tells
/// change from bitcoin someone sent. The payments into swap contracts are among them too:
/// a contract this wallet has paid is never paid a second time, also when the program
/// stopped before the swap's own record of the payment was written.
const OWN_KEY: &str = "btc_own";
/// How long an entry is kept to tell change from a deposit: longer than any payment waits.
const OWN_KEEP_SECS: u64 = 14 * 86_400;
const OWN_MAX: usize = 400;
/// How long change is spent on the wallet's own word while a Bitcoin server that lists
/// waiting payments does not list it: as long as a spent coin is remembered, so that what
/// the wallet spent of it in that time is known here and no server is asked. After that
/// the server's word stands: a payment it has not shown by then was dropped.
const OWN_TRUST_SECS: u64 = SPENT_KEEP_SECS;
/// A Bitcoin server that lists a payment only once it is in a block (Bitcoin Core) is
/// asked about change itself, one output at a time, for this long after the payment.
const OWN_ASK_SECS: u64 = 86_400;
/// Change such a server said was spent: not asked about again while the program runs.
static OWN_GONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

type OwnOutput = (String, u64, String, u64);

fn own_list(w: &Wallet) -> Vec<OwnOutput> {
    w.app_data(OWN_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn note_own(w: &mut Wallet, tx: &bitcoin::Transaction, t: u64) {
    let id = tx.compute_txid();
    let mut v = own_list(w);
    v.retain(|(_, _, _, at)| at + OWN_KEEP_SECS > t);
    v.extend(tx.output.iter().enumerate().map(|(n, o)| {
        (
            OutPoint::new(id, n as u32).to_string(),
            o.value.to_sat(),
            o.script_pubkey.to_hex_string(),
            t,
        )
    }));
    if v.len() > OWN_MAX {
        v.drain(..v.len() - OWN_MAX);
    }
    if let Ok(x) = serde_json::to_value(&v) {
        let _ = w.set_app_data(OWN_KEY, x);
    }
}

/// What a swap that the wallet pays itself says while the wallet's bitcoin does not cover
/// the payment. The wallet tries again with every step, and nobody is asked to pay by
/// hand: a payment made by hand beside the wallet's own would be a second one.
pub const SHORT_NOW: &str = "Your wallet pays this swap by itself, and its bitcoin does not cover the payment and the fee right now. It pays as soon as the bitcoin is there; if it is not there in time, the swap ends, nothing is paid and the seller's GNR returns to them. Do not pay by hand.";

/// Why bitcoin at a deposit address is not in a block yet ([`Engine::waiting`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    /// The coins not in a block, and what they hold (sat).
    pub coins: usize,
    pub sats: u64,
    /// What the slowest of their payments pays (sat/vB). `None`: the Bitcoin server does
    /// not say, or it cannot be told from one look.
    pub rate: Option<f64>,
    /// `rate` counts a payment together with the waiting payment it spends.
    pub together: bool,
    /// What the next block takes at the moment (sat/vB).
    pub next: Option<f64>,
    /// Within how many blocks `rate` is enough, by the server's estimates. `None`: it is
    /// below all of them, or not known.
    pub blocks: Option<u32>,
    /// When the Bitcoin server first saw the oldest of them (Unix time), where it tells.
    pub since: Option<u64>,
}

/// A way to speed up waiting bitcoin ([`Engine::bump_plan`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Bump {
    /// The waiting coins it sends on, and what they hold (sat).
    pub coins: Vec<Utxo>,
    pub value: u64,
    /// What the new payment pays (sat/vB) and costs (sat).
    pub rate: u64,
    pub fee: u64,
    /// What it and the payments it spends pay together (sat/vB): what a miner looks at.
    pub together: u64,
}

/// What a seller's wallet says to a request that names no bitcoin.
pub const NOT_SHOWN: &str = "this request does not say where its bitcoin is. A swap starts only when your wallet can see the buyer's bitcoin: ask the buyer to update the wallet (1.0.56 or newer) and to make the request again, from its Bitcoin balance. Nothing was locked";

/// Why speeding up is not offered, as a word (the wallet's page has the sentences): nothing
/// that came from outside waits; it already pays enough for the next blocks; the Bitcoin
/// server does not say what the payment pays; the payment it spends waits too, so a higher
/// fee here would not be enough; it would cost more than [`BUMP_FEE_SHARE`] allows.
pub const BUMP_NONE: &str = "none";
pub const BUMP_ENOUGH: &str = "enough";
pub const BUMP_UNKNOWN: &str = "unknown";
pub const BUMP_PARENTS: &str = "parents";
pub const BUMP_COSTLY: &str = "costly";
/// Speeding up never costs more than this share of what it moves (a twentieth).
pub const BUMP_FEE_SHARE: u64 = 20;
/// The most waiting payments looked up for one address.
const MAX_BUMP_PARENTS: usize = 4;
/// Virtual size of one input from a deposit address (pay-to-witness-public-key-hash).
const INPUT_VSIZE: u64 = 68;

/// A lock this wallet funded that none of its swap records knows: unspent, and no swap
/// with its number.
fn orphan(l: &LockRecord, swaps: &[Swap]) -> bool {
    l.role == LockRole::Refunder
        && l.spent_height.is_none()
        && !swaps
            .iter()
            .any(|s| s.index == l.swap && s.role == Role::GnrSeller)
}

/// A swap that ended but may still owe something, looked at until it does not: the
/// seller's lock its buyer did not claim yet, GNR a seller owes its buyer, the buyer's
/// refund a seller sends, the seller's GNR a buyer refunds.
pub fn lingering(w: &Wallet, s: &Swap) -> bool {
    if !s.gnr_first() {
        return false;
    }
    let lock = s
        .lock_cm
        .as_deref()
        .and_then(|cm| w.locks().iter().find(|l| hex::encode(l.cm) == cm));
    let unspent = lock.is_some_and(|l| l.spent_height.is_none());
    match s.role {
        Role::GnrSeller => {
            (s.stage == Stage::Done && unspent)
                || (s.stage == Stage::Done && owes_gnr(w, s))
                || (s.btc_spend.is_none()
                    && s.deposit.is_some()
                    && !s.btc_refunds.is_empty()
                    && !s.btc_refunds_done)
        }
        Role::BtcSeller => {
            s.peer_help.is_some()
                && s.learned.is_none()
                && unspent
                && lock.is_some_and(|l| l.position.is_some())
        }
    }
}

/// Seller: the GNR this wallet's buyer paid for came back here (its lock was refunded,
/// by this wallet or anyone) and is not sent on to the buyer yet. Only once this wallet
/// took the bitcoin, which is what its swap's `Done` stage means.
fn owes_gnr(w: &Wallet, s: &Swap) -> bool {
    s.role == Role::GnrSeller
        && s.peer_help.is_some()
        && s.made_whole.is_none()
        && (s.gave_back
            || s.refund_outputs
                .is_some_and(|r| w.notes().iter().any(|n| n.cm == r[0].0)))
}

/// Whether any swap of `w` ended but may still owe something ([`lingering`]).
pub fn lingering_any(w: &Wallet) -> bool {
    load(w).iter().any(|s| lingering(w, s))
}

/// GNR of `w` that is locked in swaps this copy of the wallet has no record of.
pub fn elsewhere(w: &Wallet, swaps: &[Swap]) -> Vec<Elsewhere> {
    w.locks()
        .iter()
        .filter(|l| orphan(l, swaps))
        .map(|l| Elsewhere {
            swap: l.swap,
            value: l.value,
            height: l.height,
            refund_height: l.terms.refund_height,
            refunding: l.pending_spend.is_some(),
        })
        .collect()
}

/// What a swap says while the Bitcoin server does not answer.
fn btc_away(e: &anyhow::Error) -> String {
    let why = match crate::btc::away(e) {
        Some(a) => format!("{} tried", a.0),
        None => e.to_string(),
    };
    let text = format!(
        "Waiting: the Bitcoin server does not answer right now ({why}). Nothing is lost: the swap carries on by itself as soon as it answers. If this lasts, see Swap, Bitcoin connection."
    );
    text
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

fn now() -> u64 {
    krypton_light::clock::now()
}

fn parse_net(s: &str) -> Result<bitcoin::Network> {
    bitcoin::Network::from_core_arg(s)
        .or_else(|_| bitcoin::Network::from_str(s))
        .map_err(|_| anyhow!("unknown Bitcoin network {s}"))
}

fn net_name(n: bitcoin::Network) -> String {
    n.to_core_arg().to_string()
}

pub fn btc_address(s: &str, n: bitcoin::Network) -> Result<Address> {
    let a = Address::from_str(s.trim())
        .map_err(|e| anyhow!("not a Bitcoin address: {e}"))?
        .require_network(n)
        .map_err(|_| {
            anyhow!(
                "this Bitcoin address is for another network than {}",
                net_name(n)
            )
        })?;
    // Witness versions above 1 have no rules yet: anyone could take what is sent there.
    if let Some(p) = a.witness_program() {
        ensure!(
            p.version().to_num() <= 1,
            "this Bitcoin address uses a witness version no wallet can spend yet"
        );
    }
    Ok(a)
}

/// One look at a swap contract for bitcoin to take back, made under the wallet's lock and
/// carried out without it ([`left_jobs`], [`run_left`], [`apply_left`]).
pub struct LeftJob {
    pub id: String,
    htlc: Htlc,
    contract: Address,
    /// The swap's own payment into the contract: never taken back here.
    funding: OutPoint,
    dest: bitcoin::ScriptBuf,
    key: bitcoin::secp256k1::SecretKey,
}

impl Drop for LeftJob {
    fn drop(&mut self) {
        self.key.non_secure_erase();
    }
}

impl LeftJob {
    fn of(w: &Wallet, network: bitcoin::Network, s: &Swap) -> Result<Self> {
        Ok(Self {
            id: s.id.clone(),
            htlc: s.htlc()?,
            contract: s.htlc_address()?,
            funding: s.funding()?.outpoint,
            dest: btc_address(&s.btc_address, network)?.script_pubkey(),
            key: derive_key(w.swap_seed(), s.index),
        })
    }
}

/// What one look at a contract did.
#[derive(Clone, Debug, Default)]
pub struct LeftDone {
    pub id: String,
    /// What was sent back, as the swap says it.
    pub said: Vec<String>,
    pub sent: bool,
    /// A payment into the contract waits for a block.
    pub waiting: bool,
    pub error: Option<String>,
}

/// What "Look and send back" did with the swap contracts: what was sent, and what failed.
#[derive(Clone, Debug, Default)]
pub struct Left {
    pub sent: Vec<String>,
    pub errors: Vec<String>,
}

impl Left {
    pub fn of(done: &[LeftDone]) -> Self {
        Self {
            sent: done.iter().flat_map(|d| d.said.iter().cloned()).collect(),
            errors: done
                .iter()
                .filter_map(|d| d.error.as_ref().map(|e| format!("swap {}: {e}", d.id)))
                .collect(),
        }
    }
}

/// One look at the contract of `job`: every confirmed output in it but the swap's own
/// payment goes back to the swap's refund address by the refund branch.
fn take_back(chain: &dyn BtcChain, job: &LeftJob) -> LeftDone {
    let mut d = LeftDone {
        id: job.id.clone(),
        ..Default::default()
    };
    if let Err(e) = take_back_into(chain, job, &mut d) {
        d.error = Some(e.to_string());
    }
    d
}

fn take_back_into(chain: &dyn BtcChain, job: &LeftJob, d: &mut LeftDone) -> Result<()> {
    // Anyone can pay dust to a contract's address: it is read in a bounded number of
    // requests, and one that cannot be read so is looked at again later.
    let mut budget = crate::btc::STRANGER_LOOKUPS;
    let Some(left) = chain.unspent_within(&job.contract, &mut budget)? else {
        return Ok(());
    };
    let mut rate = None;
    for u in left.iter().filter(|u| u.outpoint != job.funding) {
        if u.height.is_none() {
            d.waiting = true;
            continue;
        }
        let r = match rate {
            Some(r) => r,
            None => *rate.insert(chain.fee_rate()?),
        };
        let f = Funding {
            outpoint: u.outpoint,
            value: u.value,
        };
        match job.htlc.refund(f, &job.dest, r, &job.key) {
            // Sent already and waiting for a block, when the broadcast is refused.
            Ok(tx) => {
                if let Ok(id) = chain.broadcast(&tx) {
                    d.sent = true;
                    d.said.push(format!(
                        "{} BTC more was in the contract; sent back ({id}).",
                        u.value.to_btc()
                    ));
                }
            }
            // Too little to pay its own fee: it stays.
            Err(crate::SwapError::Dust(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// What a look tells the swap, and when it is looked at again: at once after something
/// was sent (to see it go), sooner while a payment waits for a block (10 minutes, then
/// longer each time, up to the hour), and an hour on in every other case, an error or
/// a contract that cannot be read in one go included.
fn after_look(s: &mut Swap, d: &LeftDone, t: u64) {
    for m in &d.said {
        s.say(m.clone());
    }
    if let Some(e) = &d.error {
        s.say(format!("Bitcoin left in the contract: {e}"));
    }
    if d.sent {
        s.extras_at = None;
        s.extras_waits = 0;
    } else if d.waiting && d.error.is_none() {
        let wait = (600u64 << s.extras_waits.min(3)).min(EXTRAS_EVERY_SECS);
        s.extras_at = Some(t.saturating_sub(EXTRAS_EVERY_SECS - wait));
        s.extras_waits = s.extras_waits.saturating_add(1);
    } else {
        s.extras_at = Some(t);
        s.extras_waits = 0;
    }
}

/// The looks "Look and send back" makes: every ended buyer swap of `w` with its own payment
/// in the contract and the bitcoin lock over, also one whose look had ended. Made under the
/// wallet's lock; the swaps whose look cannot be made are returned as done, with why.
pub fn left_jobs(
    w: &Wallet,
    network: bitcoin::Network,
    btc_tip: u32,
) -> (Vec<LeftJob>, Vec<LeftDone>) {
    let (mut jobs, mut failed) = (Vec::new(), Vec::new());
    for s in load(w).iter().filter(|s| {
        s.role == Role::BtcSeller
            && s.gnr_first()
            && matches!(s.stage, Stage::Done | Stage::Refunded)
            && s.deposit.is_some()
            && btc_tip >= s.btc_refund_height.unwrap_or(u32::MAX)
    }) {
        match LeftJob::of(w, network, s) {
            Ok(j) => jobs.push(j),
            Err(e) => failed.push(LeftDone {
                id: s.id.clone(),
                error: Some(e.to_string()),
                ..Default::default()
            }),
        }
    }
    (jobs, failed)
}

/// Carries out `jobs` with the Bitcoin server, without the wallet: one failing does not
/// stop the others.
pub fn run_left(chain: &dyn BtcChain, jobs: &[LeftJob]) -> Vec<LeftDone> {
    jobs.iter().map(|j| take_back(chain, j)).collect()
}

/// Writes what the looks did into the swaps (under the wallet's lock): what was sent is
/// always kept. A swap whose look had ended is looked at again by the background round
/// only if something was sent now.
pub fn apply_left(w: &mut Wallet, done: &[LeftDone]) -> Result<()> {
    if done.is_empty() {
        return Ok(());
    }
    let mut swaps = load(w);
    let t = now();
    for d in done {
        if let Some(s) = swaps.iter_mut().find(|s| s.id == d.id) {
            after_look(s, d, t);
            if d.sent {
                s.extras_done = false;
                s.extras_past = None;
            }
        }
    }
    save(w, &swaps)
}

impl Swap {
    fn say(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if self.status != m {
            self.log.push((now(), m.clone()));
            self.status = m;
        }
    }
    fn timelocks(&self) -> Option<Timelocks> {
        Some(Timelocks {
            btc_refund_height: self.btc_refund_height?,
            gnr_refund_height: self.gnr_refund_height?,
        })
    }
    pub fn terms(&self) -> Option<LockTerms> {
        Some(LockTerms {
            hash: self.hash,
            refund_height: self.gnr_refund_height?,
            claim_outputs: self.claim_outputs,
            refund_outputs: self.refund_outputs?,
        })
    }
    /// The bitcoin contract, once both keys and the refund height are known.
    pub fn htlc(&self) -> Result<Htlc> {
        let claim =
            PublicKey::from_str(self.btc_claim_pub.as_deref().context("no claim key yet")?)?;
        let refund = PublicKey::from_str(&self.btc_refund_pub)?;
        Ok(Htlc::new(
            self.hash,
            claim,
            refund,
            self.btc_refund_height.context("no refund height yet")?,
        )?)
    }
    pub fn htlc_address(&self) -> Result<Address> {
        Ok(self.htlc()?.address(parse_net(&self.btc_network)?))
    }
    fn funding(&self) -> Result<Funding> {
        let d = self.deposit.as_ref().context("no deposit yet")?;
        Ok(Funding {
            outpoint: OutPoint::new(Txid::from_str(&d.txid)?, d.vout),
            value: Amount::from_sat(d.sats),
        })
    }
}

/// One wallet's view of its swaps, with the GNR chain and a Bitcoin backend.
pub struct Engine<'a, G: ChainSource> {
    pub wallet: &'a mut Wallet,
    pub gnr: &'a G,
    pub btc: &'a dyn BtcChain,
    pub btc_network: bitcoin::Network,
    pub timing: Timing,
    /// Transactions of a GNR block (to read a secret from a claim that never passed
    /// through our mempool view).
    pub block_txs: &'a dyn Fn(u64) -> Result<Vec<Transaction>>,
}

impl<G: ChainSource> Engine<'_, G> {
    fn gnr_tip(&self) -> Result<u64> {
        self.wallet.synced_height().context("sync the wallet first")
    }
    fn check_active(&self) -> Result<()> {
        let p = self.wallet.network().params();
        ensure!(
            self.gnr_tip()?.saturating_add(1) >= p.lock_height,
            "atomic swaps are not active on {} yet: they need the network upgrade",
            self.wallet.network().as_str()
        );
        Ok(())
    }
    /// A new swap number. Its secret, keys and outputs all derive from it and the wallet
    /// seed, so it must never repeat, even in a wallet restored from its recovery phrase
    /// (which has no swap records) or the same phrase in a second wallet: a repeated
    /// secret already revealed by an earlier swap would let anyone claim the new lock.
    /// Random numbers from the upper half never meet the counted ones of older versions.
    fn next_index(swaps: &[Swap]) -> u32 {
        new_index(swaps.iter().map(|s| s.index))
    }

    /// A swap that ended but may still owe something: see [`lingering`].
    fn lock_left(&self, s: &Swap) -> bool {
        lingering(self.wallet, s)
    }

    fn lock(&self, s: &Swap) -> Option<LockRecord> {
        let cm = s.lock_cm.as_deref()?;
        self.wallet
            .locks()
            .iter()
            .find(|l| hex::encode(l.cm) == cm)
            .cloned()
    }

    /// Buyer: the refunds of this swap's payment, signed now at rising fees. They are final
    /// only from the bitcoin lock's end and pay only this wallet's refund address.
    fn signed_refunds(&self, s: &Swap) -> Result<Vec<String>> {
        let htlc = s.htlc()?;
        let f = s.funding()?;
        let dest = btc_address(&s.btc_address, self.btc_network)?.script_pubkey();
        let key = derive_key(self.wallet.swap_seed(), s.index);
        let base = self
            .btc
            .fee_rate()
            .map(|r| r.to_sat_per_vb_ceil())
            .unwrap_or(4)
            .max(2);
        let mut out = Vec::new();
        for times in [1u64, 3, 10] {
            let r = (base * times).min(crate::btc::MAX_FEE_RATE as u64);
            let rate = bitcoin::FeeRate::from_sat_per_vb(r).context("fee rate")?;
            // Too high a fee for the amount: that one is left out.
            if let Ok(tx) = htlc.refund(f, &dest, rate, &key) {
                let h = bitcoin::consensus::encode::serialize_hex(&tx);
                if !out.contains(&h) {
                    out.push(h);
                }
            }
        }
        Ok(out)
    }

    /// Buyer: the seller's GNR goes back to the seller when the swap did not happen, also
    /// while the seller's wallet is closed: this wallet sends the refund with the seller's
    /// help, a few blocks after the seller's own wallet could. Never when a secret was
    /// revealed: when the bitcoin was paid, its contract is looked at first, and the seller's
    /// claim there gives this wallet the secret instead.
    fn refund_for_seller(
        &mut self,
        s: &mut Swap,
        lock: Option<&LockRecord>,
        gnr_tip: u64,
        gnr_refund: u64,
    ) -> Result<()> {
        let (Some(help), Some(l)) = (s.peer_help.clone(), lock) else {
            return Ok(());
        };
        if s.learned.is_some()
            || l.spent_height.is_some()
            || l.pending_spend.is_some()
            || l.position.is_none()
            || gnr_tip + 1 < gnr_refund + HELP_REFUND_DELAY
            || s.helped.as_ref().is_some_and(|(_, e)| *e >= gnr_tip)
        {
            return Ok(());
        }
        // Every payment into the contract is looked at, also one this wallet never wrote
        // down (paid from elsewhere): who spent it must be known, and a claim there means
        // the seller was paid. Without an answer from the Bitcoin server nothing is sent.
        if let Ok(htlc) = s.htlc() {
            let mut paid: Vec<(OutPoint, Option<u32>)> = self
                .btc
                .outputs(&s.htlc_address()?)?
                .into_iter()
                .map(|u| (u.outpoint, u.height))
                .collect();
            if let Some(d) = &s.deposit {
                let op = s.funding()?.outpoint;
                if !paid.iter().any(|(o, _)| *o == op) {
                    paid.push((op, d.height));
                }
            }
            let from = s
                .btc_refund_height
                .map(|r| r.saturating_sub(self.timing.btc_lock2_blocks + 10))
                .unwrap_or(0);
            for (op, height) in paid {
                if !self.btc.is_spent(&op)? {
                    continue;
                }
                let Some(tx) = self.btc.spender(&op, height.unwrap_or(from).min(from))? else {
                    return Ok(());
                };
                if let Some(secret) = htlc.find_secret(&tx) {
                    s.learned = Some(hex::encode(secret.as_bytes()));
                    return Ok(());
                }
            }
        }
        let (id, expiry) = self
            .wallet
            .help_spend_lock(self.gnr, &l.cm, LockMode::Refund, &help)?;
        s.helped = Some((hex::encode(id), expiry));
        s.say("The swap did not happen. Your wallet sent the seller's GNR back to the seller, so the seller has it even while their wallet is closed.");
        Ok(())
    }

    /// Seller: the buyer's bitcoin goes back to the buyer when this wallet did not take it,
    /// also while the buyer's wallet is closed: once the bitcoin lock has ended this wallet
    /// sends the buyer's own signed refund, the cheapest first and a dearer one every few
    /// blocks while the payment is still in the contract.
    fn refund_for_buyer(&mut self, s: &mut Swap, btc_tip: u32) {
        if s.btc_spend.is_some()
            || s.btc_refunds.is_empty()
            || s.btc_refunds_done
            || s.deposit.is_none()
            || matches!(s.stage, Stage::Claiming | Stage::Done)
        {
            return;
        }
        let Some(r) = s.btc_refund_height else { return };
        if btc_tip < r {
            return;
        }
        let Ok(f) = s.funding() else { return };
        let spent = match self.btc.is_spent(&f.outpoint) {
            Ok(x) => x,
            Err(_) => return,
        };
        if spent {
            // Over, unless what spends it is one of these refunds still waiting for a block
            // (it is then replaced by a dearer one, while there is one).
            let from = r.saturating_sub(self.timing.btc_lock2_blocks + 10);
            let Ok(Some(tx)) = self.btc.spender(&f.outpoint, from) else {
                return;
            };
            let id = tx.compute_txid();
            let ours = s.btc_refunds.iter().any(|h| {
                bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(h)
                    .is_ok_and(|t| t.compute_txid() == id)
            });
            if !ours || !matches!(self.btc.unconfirmed(&id), Ok(Some(_))) {
                s.btc_refunds_done = true;
                return;
            }
            if usize::from(s.btc_refund_tries) >= s.btc_refunds.len() {
                return;
            }
        }
        if s.btc_refund_sent
            .is_some_and(|h| btc_tip < h.saturating_add(RESEND_BTC_REFUND_BLOCKS))
        {
            return;
        }
        let pick = usize::from(s.btc_refund_tries).min(s.btc_refunds.len() - 1);
        let Ok(tx) = bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(
            &s.btc_refunds[pick],
        ) else {
            s.btc_refunds_done = true;
            return;
        };
        s.btc_refund_sent = Some(btc_tip);
        s.btc_refund_tries = s.btc_refund_tries.saturating_add(1);
        if let Ok(id) = self.btc.broadcast(&tx) {
            s.say(format!(
                "Your wallet did not take the bitcoin in time, so it sent the buyer's own refund ({id}): the bitcoin goes back to the buyer, and your GNR comes back to you."
            ));
        }
    }

    /// Seller: sends the buyer the GNR it paid for, when the lock ended without the claim and
    /// came back to this wallet ([`Swap::gave_back`]). Tried again with every step until it
    /// is sent; a payment already in the wallet's history is not sent a second time.
    fn make_whole(&mut self, s: &mut Swap) {
        let Some(help) = s.peer_help.clone() else {
            return;
        };
        let Ok(to) = krypton_core::address::Address::decode(&help.address) else {
            return;
        };
        let memo = format!("swap {}: GNR you paid for", &s.id[..8.min(s.id.len())]);
        if let Some(h) = self.wallet.history().iter().find(|h| h.memo == memo) {
            s.made_whole = Some(h.txid.clone());
            return;
        }
        let amount = s.gnr.saturating_sub(s.claim_fee);
        match self.wallet.send(self.gnr, &to, amount, DEFAULT_FEE, &memo) {
            Ok(id) => {
                s.made_whole = Some(hex::encode(id));
                s.say(format!(
                    "Sent the buyer the {} GNR they paid for ({}).",
                    krypton_core::emission::format_amount(amount),
                    hex::encode(id)
                ));
            }
            Err(_) => s.say("The buyer's GNR is back in this wallet; it is sent to the buyer as soon as it can be spent."),
        }
    }

    /// What the nodes that watch swaps should be given: of each swap whose lock is in a
    /// block and unspent, the lock and both helps, and once the bitcoin is paid also the
    /// payment and the buyer's signed refunds. Only what is more than they were given
    /// ([`Swap::watched`]): (swap id, level, watch).
    pub fn watches(&self) -> Vec<(String, u8, crate::watch::Watch)> {
        let mut out = vec![];
        for s in load(self.wallet) {
            if !s.gnr_first() {
                continue;
            }
            let Some(l) = self.lock(&s) else { continue };
            let (Some(pos), None) = (l.position, l.spent_height) else {
                continue;
            };
            let (claim, refund) = match s.role {
                Role::GnrSeller => (
                    s.peer_help.clone(),
                    self.wallet
                        .refund_help(s.index, s.gnr, s.refund_fee.unwrap_or(DEFAULT_FEE))
                        .ok(),
                ),
                Role::BtcSeller => (
                    self.wallet.claim_help(s.index, s.gnr, s.claim_fee).ok(),
                    s.peer_help.clone(),
                ),
            };
            if claim.is_none() || refund.is_none() {
                continue;
            }
            let btc = match (&s.deposit, &s.btc_claim_pub, s.btc_refund_height) {
                (Some(d), Some(c), Some(r)) if !s.btc_refunds.is_empty() => {
                    Some(crate::watch::BtcWatch {
                        network: s.btc_network.clone(),
                        claim_pub: c.clone(),
                        refund_pub: s.btc_refund_pub.clone(),
                        refund_height: r,
                        txid: d.txid.clone(),
                        vout: d.vout,
                        sats: d.sats,
                        refunds: s.btc_refunds.clone(),
                    })
                }
                _ => None,
            };
            let level = if btc.is_some() { 2 } else { 1 };
            if level <= s.watched {
                continue;
            }
            out.push((
                s.id.clone(),
                level,
                crate::watch::Watch {
                    network: s.gnr_network,
                    terms: l.terms.clone(),
                    value: l.value,
                    pos,
                    claim,
                    refund,
                    btc,
                },
            ));
        }
        out
    }

    /// The watching nodes have this much of swap `id` ([`Engine::watches`]).
    pub fn mark_watched(&mut self, id: &str, level: u8) -> Result<()> {
        let mut swaps = load(self.wallet);
        if let Some(s) = swaps.iter_mut().find(|s| s.id == id)
            && s.watched < level
        {
            s.watched = level;
            save(self.wallet, &swaps)?;
        }
        Ok(())
    }

    /// BTC seller: starts a swap of `sats` bitcoin for `gnr` GNR (krypton). Refunds go to
    /// `refund_address`. Returns the request code for the GNR seller.
    pub fn request(&mut self, gnr: u64, sats: u64, refund_address: &str) -> Result<Swap> {
        self.request_from(gnr, sats, refund_address, None)
    }

    /// [`Engine::request`] for a buy offer whose bitcoin waits at deposit address number
    /// `fund` of this wallet: the swap pays the contract from there by itself.
    pub fn request_from(
        &mut self,
        gnr: u64,
        sats: u64,
        refund_address: &str,
        fund: Option<u32>,
    ) -> Result<Swap> {
        self.request_with(gnr, sats, refund_address, fund, None)
    }

    /// [`Engine::request_from`] whose payment leaves its change at deposit address
    /// `change_to` of this wallet.
    pub fn request_with(
        &mut self,
        gnr: u64,
        sats: u64,
        refund_address: &str,
        fund: Option<u32>,
        change_to: Option<u32>,
    ) -> Result<Swap> {
        ensure!(
            change_to.is_none() || fund.is_some(),
            "change goes to a deposit only from a deposit"
        );
        self.check_active()?;
        btc_address(refund_address, self.btc_network)?;
        ensure!(sats >= 10_000, "swap at least 10,000 sat");
        ensure!(gnr > 2 * DEFAULT_FEE, "the GNR amount is too small");
        let mut swaps = load(self.wallet);
        let index = Self::next_index(&swaps);
        let seed = zeroize::Zeroizing::new(*self.wallet.swap_seed());
        let refund_pub = public_key(&derive_key(&*seed, index));
        let claim_fee = DEFAULT_FEE;
        let claim_outputs = self.wallet.claim_outputs(index, gnr, claim_fee)?;
        let help = self.wallet.claim_help(index, gnr, claim_fee)?;
        let id = hex::encode(rand::random::<[u8; 16]>());
        let prepaid = fund.map(|d| {
            sign_prepaid(
                prepaid_digest(
                    &id,
                    gnr,
                    sats,
                    &refund_pub.to_string(),
                    &net_name(self.btc_network),
                ),
                &crate::deposit::key(&*seed, d),
            )
        });
        let msg = Msg::Request2 {
            id: id.clone(),
            gnr_network: self.wallet.network(),
            btc_network: net_name(self.btc_network),
            gnr,
            sats,
            claim_fee,
            claim_outputs,
            refund_pub: refund_pub.to_string(),
            v: PROTOCOL,
            prepaid,
            help: Some(help),
        };
        let mut s = Swap {
            id,
            index,
            role: Role::BtcSeller,
            gnr_network: self.wallet.network(),
            btc_network: net_name(self.btc_network),
            gnr,
            sats,
            hash: [0; 32],
            claim_fee,
            claim_outputs,
            btc_refund_pub: refund_pub.to_string(),
            btc_claim_pub: None,
            gnr_refund_height: None,
            refund_outputs: None,
            refund_fee: None,
            btc_refund_height: None,
            deposit: None,
            btc_address: refund_address.trim().to_string(),
            stage: Stage::Requested,
            code: Some(msg.encode()),
            lock_cm: None,
            btc_spend: None,
            status: String::new(),
            log: vec![],
            created: now(),
            flow: FLOW_GNR_FIRST,
            pay_by: None,
            learned: None,
            from_note: None,
            fund,
            paid_tx: None,
            lock_blocks: None,
            prepaid: fund.is_some(),
            change_to,
            extras_done: false,
            extras_at: None,
            extras_waits: 0,
            extras_past: None,
            peer_help: None,
            btc_refunds: vec![],
            helped: None,
            gave_back: false,
            made_whole: None,
            btc_refund_sent: None,
            btc_refund_tries: 0,
            btc_refunds_done: false,
            watched: 0,
            away_since: None,
        };
        s.say("Send the request code to the GNR seller and paste their answer here. You pay nothing until their GNR is locked for you.");
        swaps.push(s.clone());
        save(self.wallet, &swaps)?;
        Ok(s)
    }

    /// GNR seller: accepts a request; the bitcoin will be paid to `payout_address`.
    /// Returns the swap with the accept code for the BTC seller.
    pub fn accept(&mut self, code: &str, payout_address: &str) -> Result<Swap> {
        self.accept_from(code, payout_address, None, false)
    }

    /// Accepts a request only when this wallet sees the buyer's bitcoin itself: the
    /// request must name an address of the buyer's wallet, signed by that address's key
    /// ([`prepaid_address`]), and the Bitcoin chain must show the swap's amount there,
    /// confirmed and unspent. Otherwise nothing is accepted and nothing will be locked.
    /// This is how a wallet sells (1.0.56): there is no lock on a promise to pay later.
    /// The lock spends the note `from`, if one was set aside.
    pub fn accept_seen(
        &mut self,
        code: &str,
        payout_address: &str,
        from: Option<krypton_core::Hash32>,
    ) -> Result<Swap> {
        let sats = match Msg::decode(code)? {
            Msg::Request2 { sats, .. } => sats,
            Msg::Request { .. } => bail!(UPDATE_HINT),
            _ => bail!("this is not a swap request"),
        };
        let at = prepaid_address(code, self.btc_network)?.context(NOT_SHOWN)?;
        // The buyer chose this address: it is read in a bounded number of requests.
        let mut budget = crate::btc::STRANGER_LOOKUPS;
        let have = self
            .btc
            .unspent_within(&at, &mut budget)
            .context("the Bitcoin server did not answer, so the buyer's bitcoin could not be looked up; try again in a moment. Nothing was locked")?
            .context("the buyer's deposit address has more payments than this wallet reads, so its bitcoin could not be looked up. Nothing was locked")?
            .iter()
            .filter(|u| u.height.is_some())
            .fold(0u64, |a, u| a.saturating_add(u.value.to_sat()));
        ensure!(
            have >= sats,
            "the buyer's bitcoin is not there: the address the request names holds {} BTC confirmed and unspent, and the swap is for {} BTC. Nothing was locked",
            Amount::from_sat(have).to_string_in(bitcoin::Denomination::Bitcoin),
            Amount::from_sat(sats).to_string_in(bitcoin::Denomination::Bitcoin)
        );
        self.accept_from(code, payout_address, from, true)
    }

    /// [`Engine::accept`] for an offer whose GNR was set aside: the lock spends the note
    /// `from` and nothing else. `prepaid`: the caller saw the buyer's bitcoin
    /// ([`Engine::accept_seen`] is the way to say so).
    pub fn accept_from(
        &mut self,
        code: &str,
        payout_address: &str,
        from: Option<krypton_core::Hash32>,
        prepaid: bool,
    ) -> Result<Swap> {
        self.check_active()?;
        let (
            id,
            gnr_network,
            btc_network,
            gnr,
            sats,
            claim_fee,
            claim_outputs,
            refund_pub,
            v,
            help,
        ) = match Msg::decode(code)? {
            Msg::Request2 {
                id,
                gnr_network,
                btc_network,
                gnr,
                sats,
                claim_fee,
                claim_outputs,
                refund_pub,
                v,
                help,
                ..
            } => (
                id,
                gnr_network,
                btc_network,
                gnr,
                sats,
                claim_fee,
                claim_outputs,
                refund_pub,
                v,
                help,
            ),
            Msg::Request { .. } => bail!(UPDATE_HINT),
            _ => bail!("this is not a swap request"),
        };
        // The id comes from the other wallet and is shown and acted on by this one: only the
        // form every wallet makes (32 hexadecimal digits) is taken.
        ensure!(
            id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
            "the request has an invalid swap id"
        );
        ensure!(sats >= 10_000, "a swap of at least 10,000 sat");
        ensure!(gnr > 2 * DEFAULT_FEE, "the GNR amount is too small");
        ensure!(
            gnr_network == self.wallet.network(),
            "the request is for GNR {}",
            gnr_network.as_str()
        );
        ensure!(
            parse_net(&btc_network)? == self.btc_network,
            "the request is for Bitcoin {btc_network}, this wallet uses {}",
            net_name(self.btc_network)
        );
        btc_address(payout_address, self.btc_network)?;
        PublicKey::from_str(&refund_pub).context("bad refund key in the request")?;
        ensure!(
            (krypton_wallet_core::MIN_FEE..=krypton_wallet_core::MAX_FEE).contains(&claim_fee),
            "unusual claim fee in the request"
        );
        // A swap is made only with a wallet that hands over its help: its claim can then be
        // finished while it is closed. Checked before anything is locked.
        let help = match help {
            Some(h) if v >= PROTOCOL => h,
            _ => bail!(OLD_BUYER),
        };
        help.check(gnr_network, gnr, &claim_outputs)
            .context("the request's help for its claim is not valid. Nothing was locked")?;
        let mut swaps = load(self.wallet);
        ensure!(
            !swaps.iter().any(|s| s.id == id),
            "this swap is already in the wallet"
        );
        match &from {
            Some(cm) => {
                let n = self
                    .wallet
                    .note(cm)
                    .context("the GNR set aside for this offer is no longer in the wallet")?;
                ensure!(
                    n.pending_spend.is_none() && n.value >= gnr + DEFAULT_FEE,
                    "the GNR set aside for this offer cannot pay for this swap"
                );
            }
            None => {
                let spendable = self.wallet.balance().spendable;
                ensure!(
                    spendable >= gnr + DEFAULT_FEE,
                    "this wallet has {} GNR spendable; the swap needs {}",
                    krypton_core::emission::format_amount(spendable),
                    krypton_core::emission::format_amount(gnr + DEFAULT_FEE)
                );
            }
        }
        let index = Self::next_index(&swaps);
        let seed = zeroize::Zeroizing::new(*self.wallet.swap_seed());
        let claim_pub = public_key(&derive_key(&*seed, index));
        let refund_fee = DEFAULT_FEE;
        let refund_outputs = self.wallet.refund_outputs(index, gnr, refund_fee)?;
        ensure!(
            claim_outputs[0] != claim_outputs[1]
                && !claim_outputs.iter().any(|c| refund_outputs.contains(c)),
            "the request's claim outputs are invalid"
        );
        // We hold the secret and lock first; the lock lasts through the buyer's payment,
        // the bitcoin lock and the buyer's window to claim.
        let hash = derive_secret(&*seed, index).hash();
        // A buyer's wallet from 1.0.43 works with the shorter lock; an older one would
        // refuse to pay into it.
        let lock_blocks = if v >= FAST_LOCKS {
            self.timing.gnr_lock2_fast_blocks
        } else {
            self.timing.gnr_lock2_blocks
        };
        let gnr_refund_height = self.gnr_tip()? + lock_blocks;
        let msg = Msg::Accept2 {
            id: id.clone(),
            hash,
            claim_pub: claim_pub.to_string(),
            gnr_refund_height,
            refund_outputs,
            refund_fee,
            v: PROTOCOL,
            help: Some(self.wallet.refund_help(index, gnr, refund_fee)?),
        };
        let mut s = Swap {
            id,
            index,
            role: Role::GnrSeller,
            gnr_network,
            btc_network,
            gnr,
            sats,
            hash,
            claim_fee,
            claim_outputs,
            btc_refund_pub: refund_pub,
            btc_claim_pub: Some(claim_pub.to_string()),
            gnr_refund_height: Some(gnr_refund_height),
            refund_outputs: Some(refund_outputs),
            refund_fee: Some(refund_fee),
            btc_refund_height: None,
            deposit: None,
            btc_address: payout_address.trim().to_string(),
            stage: Stage::Accepted,
            code: Some(msg.encode()),
            lock_cm: None,
            btc_spend: None,
            status: String::new(),
            log: vec![],
            created: now(),
            flow: FLOW_GNR_FIRST,
            pay_by: None,
            learned: None,
            from_note: from.map(hex::encode),
            fund: None,
            paid_tx: None,
            lock_blocks: Some(lock_blocks),
            prepaid,
            change_to: None,
            extras_done: false,
            extras_at: None,
            extras_waits: 0,
            extras_past: None,
            peer_help: Some(help),
            btc_refunds: vec![],
            helped: None,
            gave_back: false,
            made_whole: None,
            btc_refund_sent: None,
            btc_refund_tries: 0,
            btc_refunds_done: false,
            watched: 0,
            away_since: None,
        };
        s.say("Locking the GNR for the buyer. Send them the accept code; they pay once the lock has confirmed.");
        swaps.push(s.clone());
        save(self.wallet, &swaps)?;
        Ok(s)
    }

    /// Takes the other side's next code (accept or funded).
    pub fn receive(&mut self, code: &str) -> Result<Swap> {
        let msg = Msg::decode(code)?;
        if matches!(msg, Msg::Request { .. } | Msg::Request2 { .. }) {
            bail!("REQUEST: this is a new swap request; accept it to sell GNR");
        }
        let mut swaps = load(self.wallet);
        let i = swaps
            .iter()
            .position(|s| s.id == msg.id())
            .context("no swap in this wallet matches the code")?;
        let mut s = swaps[i].clone();
        match msg {
            Msg::Accept2 {
                hash,
                claim_pub,
                gnr_refund_height,
                refund_outputs,
                refund_fee,
                v,
                help,
                ..
            } => {
                ensure!(
                    s.role == Role::BtcSeller && s.gnr_first() && s.stage == Stage::Requested,
                    "this swap does not expect an accept code"
                );
                PublicKey::from_str(&claim_pub).context("bad claim key")?;
                ensure!(hash != [0; 32], "bad hash lock");
                let gnr_tip = self.gnr_tip()?;
                let t = self.timing;
                ensure!(
                    gnr_refund_height
                        >= gnr_tip + t.gnr_lock2_fast_blocks.min(t.gnr_lock2_blocks) * 9 / 10,
                    "the GNR lock in the accept code expires too soon"
                );
                ensure!(
                    (gnr_refund_height - gnr_tip).saturating_mul(60) <= MAX_SWAP_SECS,
                    "the GNR lock in the accept code lasts longer than a week"
                );
                ensure!(
                    (krypton_wallet_core::MIN_FEE..=krypton_wallet_core::MAX_FEE)
                        .contains(&refund_fee),
                    "unusual refund fee in the accept code"
                );
                ensure!(
                    !refund_outputs.iter().any(|c| s.claim_outputs.contains(c)),
                    "the accept code's refund outputs are invalid"
                );
                // Only a seller that hands over its help: its refund can then be finished
                // while it is closed. Nothing is paid otherwise.
                let help = match help {
                    Some(h) if v >= PROTOCOL => h,
                    _ => {
                        s.stage = Stage::Failed;
                        s.code = None;
                        s.say(format!("Ended: {OLD_SELLER}."));
                        swaps[i] = s;
                        save(self.wallet, &swaps)?;
                        bail!(OLD_SELLER);
                    }
                };
                help.check(s.gnr_network, s.gnr, &refund_outputs)
                    .context("the accept code's help for the refund is not valid")?;
                let terms = LockTerms {
                    hash,
                    refund_height: gnr_refund_height,
                    claim_outputs: s.claim_outputs,
                    refund_outputs,
                };
                // Only a lock with exactly this amount, payable to our outputs, matches.
                let cm = self.wallet.watch_lock(s.index, terms, s.gnr, s.claim_fee)?;
                s.hash = hash;
                s.btc_claim_pub = Some(claim_pub);
                s.gnr_refund_height = Some(gnr_refund_height);
                s.refund_outputs = Some(refund_outputs);
                s.refund_fee = Some(refund_fee);
                s.lock_cm = Some(hex::encode(cm));
                s.peer_help = Some(help);
                s.stage = Stage::Accepted;
                s.code = None;
                s.say("Waiting for the seller to lock the GNR for you. You pay nothing before it is locked on chain.");
            }
            Msg::Accept { .. } if s.gnr_first() => bail!(UPDATE_HINT),
            Msg::Funded {
                btc_refund_height,
                txid,
                vout,
                refunds,
                ..
            } if s.gnr_first() => {
                ensure!(
                    s.role == Role::GnrSeller && matches!(s.stage, Stage::Accepted | Stage::Locked),
                    "this swap does not expect a deposit code"
                );
                let id = Txid::from_str(&txid).context("bad deposit txid")?;
                let btc_tip = self.btc.tip()?;
                ensure!(
                    u64::from(btc_refund_height.saturating_sub(btc_tip)) * 600 <= MAX_SWAP_SECS,
                    "the bitcoin lock lasts longer than a week"
                );
                s.btc_refund_height = Some(btc_refund_height);
                let htlc = s.htlc()?;
                // The buyer's own refunds, sent by this wallet if it does not take the
                // bitcoin in time: each must spend exactly this payment, signed by the
                // buyer. Broken ones are left out; the buyer's wallet still refunds by itself.
                // A payment of more than the price is signed for what it pays.
                let op = OutPoint::new(id, vout);
                let value = self
                    .btc
                    .outputs(&s.htlc_address()?)
                    .ok()
                    .and_then(|v| v.into_iter().find(|u| u.outpoint == op))
                    .map_or(Amount::from_sat(s.sats), |u| u.value);
                let funding = Funding {
                    outpoint: op,
                    value,
                };
                s.btc_refunds = crate::watch::refund_txs(&htlc, funding, &refunds)
                    .map(|_| refunds)
                    .unwrap_or_default();
                s.deposit = Some(Deposit {
                    txid,
                    vout,
                    sats: s.sats,
                    height: None,
                });
                s.stage = Stage::Deposited;
                s.code = None;
                s.say("The buyer paid. Checking the bitcoin deposit.");
            }
            Msg::Accept {
                claim_pub,
                gnr_refund_height,
                refund_outputs,
                refund_fee,
                ..
            } => {
                ensure!(
                    s.role == Role::BtcSeller && s.stage == Stage::Requested,
                    "this swap does not expect an accept code"
                );
                PublicKey::from_str(&claim_pub).context("bad claim key")?;
                let gnr_tip = self.gnr_tip()?;
                let t = self.timing;
                ensure!(
                    gnr_refund_height
                        > gnr_tip + t.gnr_confirmations + t.claim_margin + t.gnr_lock_blocks / 2,
                    "the GNR lock in the accept code expires too soon"
                );
                ensure!(
                    gnr_refund_height <= gnr_tip + t.gnr_lock_blocks * 2,
                    "the GNR lock in the accept code lasts unusually long"
                );
                let terms = LockTerms {
                    hash: s.hash,
                    refund_height: gnr_refund_height,
                    claim_outputs: s.claim_outputs,
                    refund_outputs,
                };
                let cm = self.wallet.watch_lock(s.index, terms, s.gnr, s.claim_fee)?;
                // The bitcoin lock must outlast the GNR lock by the safety window.
                let btc_tip = self.btc.tip()?;
                let gnr_left = (gnr_refund_height - gnr_tip) * t.gnr_slow_secs + t.min_window_secs;
                let need = (gnr_left / t.btc_fast_secs + 1) as u32;
                let btc_refund_height =
                    btc_tip + t.btc_lock_blocks.max(need + t.btc_confirmations + 2);
                s.btc_claim_pub = Some(claim_pub);
                s.gnr_refund_height = Some(gnr_refund_height);
                s.refund_outputs = Some(refund_outputs);
                s.refund_fee = Some(refund_fee);
                s.btc_refund_height = Some(btc_refund_height);
                s.lock_cm = Some(hex::encode(cm));
                t.check(&s.timelocks().expect("set"), btc_tip, gnr_tip)?;
                s.stage = Stage::AwaitDeposit;
                s.code = None;
                let addr = s.htlc_address()?;
                s.say(format!(
                    "Pay exactly {} BTC to {addr} from any Bitcoin wallet.",
                    Amount::from_sat(s.sats).to_btc()
                ));
            }
            Msg::Funded {
                btc_refund_height,
                txid,
                vout,
                ..
            } => {
                ensure!(
                    s.role == Role::GnrSeller && s.stage == Stage::Accepted,
                    "this swap does not expect a deposit code"
                );
                Txid::from_str(&txid).context("bad deposit txid")?;
                s.btc_refund_height = Some(btc_refund_height);
                s.htlc()?;
                s.deposit = Some(Deposit {
                    txid,
                    vout,
                    sats: s.sats,
                    height: None,
                });
                s.stage = Stage::Deposited;
                s.code = None;
                s.say("Checking the bitcoin deposit.");
            }
            Msg::Request { .. } | Msg::Request2 { .. } => unreachable!("handled above"),
        }
        swaps[i] = s.clone();
        save(self.wallet, &swaps)?;
        Ok(s)
    }

    /// Gives up a swap before anything is locked. `why` is shown to the user. A BTC seller
    /// whose deposit has already arrived cannot cancel: that bitcoin refunds at the timelock.
    pub fn cancel(&mut self, id: &str, why: &str) -> Result<Swap> {
        let mut swaps = load(self.wallet);
        let s = swaps
            .iter_mut()
            .find(|s| s.id == id)
            .context("no such swap")?;
        ensure!(
            s.cancellable(),
            "this swap can no longer be cancelled: coins are locked, and the timelocks return them"
        );
        if s.role == Role::BtcSeller
            && s.stage == Stage::AwaitDeposit
            && let Ok(addr) = s.htlc_address()
            && !self.btc.outputs(&addr)?.is_empty()
        {
            bail!(
                "the bitcoin deposit has already arrived; the swap continues, or the bitcoin refunds after block {}",
                s.btc_refund_height.unwrap_or(0)
            );
        }
        s.stage = Stage::Failed;
        s.code = None;
        s.say(why);
        let out = s.clone();
        save(self.wallet, &swaps)?;
        Ok(out)
    }

    /// Advances every swap as far as the chains allow. `mempool` are pending GNR
    /// transactions (claims there reveal secrets early).
    pub fn step(&mut self, mempool: &[Transaction]) -> Result<Vec<Swap>> {
        self.wallet.learn_secrets(mempool);
        let mut swaps = load(self.wallet);
        let t = now();
        if swaps.iter().all(|s| {
            s.stage.finished() && !s.watching() && !self.lock_left(s) && !Self::extras_due(s, t)
        }) {
            return Ok(swaps);
        }
        // The chains may be out of reach (a Bitcoin server that does not answer, a wallet
        // that is not synced). What depends only on the clock still happens: a swap that
        // ran out ends, instead of staying open for as long as the server is away.
        let tips = self.btc.tip().map_err(|e| btc_away(&e)).and_then(|b| {
            Ok((
                b,
                self.gnr_tip().map_err(|e| {
                    let text = format!(
                        "Waiting: {e}. The swap carries on by itself as soon as that works again."
                    );
                    text
                })?,
            ))
        });
        let grace = self.timing.server_grace_secs;
        let mut changed = false;
        for s in swaps.iter_mut() {
            let before = (s.stage, s.status.clone());
            // Any change is kept, also of what no status tells (a refund sent for the other
            // side, the watchers' share).
            let snap = serde_json::to_vec(&*s).unwrap_or_default();
            // Nothing locked and no deposit for hours: give up (the GNR seller's lock window
            // would run out anyway).
            // The GNR seller waits an hour longer, so a deposit made at the last minute still
            // finds it.
            let limit = DEPOSIT_TIMEOUT_SECS + if s.role == Role::GnrSeller { 3600 } else { 0 };
            if s.cancellable() && s.created + limit < t {
                s.stage = Stage::Failed;
                s.code = None;
                s.say(if s.gnr_first() && s.role == Role::BtcSeller {
                    "Expired before you paid: nothing was paid."
                } else {
                    "Expired: no bitcoin deposit within 3 hours. Nothing was locked."
                });
            }
            // GNR first: the buyer pays within the window it was given, or not at all.
            // A payment the wallet sent itself and that the Bitcoin server has not shown
            // yet is waited for well past the window (`PAID_UNSEEN_SECS`).
            if s.gnr_first()
                && s.stage == Stage::AwaitDeposit
                && s.deposit.is_none()
                && s.pay_by.is_some_and(|p| {
                    p + if s.paid_tx.is_some() {
                        PAID_UNSEEN_SECS
                    } else {
                        0
                    } < t
                })
            {
                s.stage = Stage::Failed;
                s.code = None;
                s.say(match (s.paid_tx.is_some(), s.fund.is_some()) {
                    (true, _) => "The payment your wallet sent never appeared on the Bitcoin chain, so the swap ended. If it appears after all, the bitcoin refunds at the contract's time lock.",
                    (false, true) => "Ended unpaid: your wallet's bitcoin did not cover this payment in time. Nothing was paid, and the seller's GNR returns to them.",
                    (false, false) => "Expired: the payment window closed before you paid. Nothing was paid; if you pay now anyway, the bitcoin refunds.",
                });
            }
            // Paid after all, into a given-up swap: refund it at the timelock.
            if let Ok((btc_tip, _)) = tips
                && s.watching()
                && btc_tip < s.btc_refund_height.unwrap_or(0) + 1_000
                && let Ok(addr) = s.htlc_address()
                && let Some(u) = self
                    .btc
                    .outputs(&addr)
                    .ok()
                    .and_then(|v| v.into_iter().find(|u| u.value.to_sat() >= s.sats))
            {
                s.deposit = Some(Deposit {
                    txid: u.outpoint.txid.to_string(),
                    vout: u.outpoint.vout,
                    sats: u.value.to_sat(),
                    height: u.height,
                });
                s.stage = Stage::Deposited;
                // Without the seller's claim this only refunds (the GNR-first buyer also
                // claims the GNR if the seller takes the bitcoin after all).
                s.say(format!(
                    "A deposit arrived after the swap ended; it refunds after block {}.",
                    s.btc_refund_height.unwrap_or(0)
                ));
            }
            if s.stage.finished() && !self.lock_left(s) {
                if Self::extras_due(s, t)
                    && let Ok((btc_tip, _)) = tips
                    && btc_tip >= s.btc_refund_height.unwrap_or(u32::MAX)
                {
                    let ended = before.0;
                    self.refund_extras(s, btc_tip);
                    s.stage = ended;
                    changed = true;
                }
                s.away_since = None;
                changed |= serde_json::to_vec(&*s).unwrap_or_default() != snap;
                continue;
            }
            let (btc_tip, gnr_tip) = match &tips {
                Ok(x) => *x,
                Err(e) => {
                    // A server that misses an answer or two is not told: the status stays
                    // as it was until it has been away for a while.
                    if t.saturating_sub(*s.away_since.get_or_insert(t)) >= grace {
                        s.say(e.clone());
                    }
                    changed |= serde_json::to_vec(&*s).unwrap_or_default() != snap;
                    continue;
                }
            };
            let r = match (s.role, s.gnr_first()) {
                (Role::BtcSeller, true) => self.step2_buyer(s, btc_tip, gnr_tip),
                (Role::GnrSeller, true) => self.step2_seller(s, btc_tip, gnr_tip),
                (Role::BtcSeller, false) => self.step_btc_seller(s, btc_tip, gnr_tip),
                (Role::GnrSeller, false) => self.step_gnr_seller(s, btc_tip, gnr_tip),
            };
            match r {
                // The Bitcoin server went away in the middle of the round: as above.
                Err(e) if crate::btc::away(&e).is_some() => {
                    if t.saturating_sub(*s.away_since.get_or_insert(t)) >= grace {
                        s.say(btc_away(&e));
                    }
                }
                Err(e) => {
                    s.away_since = None;
                    // Said as it is, not as a wait for something that is broken.
                    if e.to_string() == SHORT_NOW {
                        s.say(SHORT_NOW);
                    } else {
                        s.say(format!("Waiting: {e}"));
                    }
                }
                Ok(()) => s.away_since = None,
            }
            changed |= serde_json::to_vec(&*s).unwrap_or_default() != snap;
        }
        if changed {
            save(self.wallet, &swaps)?;
        }
        Ok(swaps)
    }

    /// Whether our claim of the GNR was mined: the first claim output is our note. The
    /// lock being spent is not enough, a refund spends it too.
    fn claim_received(&self, s: &Swap) -> bool {
        self.wallet
            .notes()
            .iter()
            .any(|n| n.cm == s.claim_outputs[0].0)
    }

    fn step_btc_seller(&mut self, s: &mut Swap, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        let t = self.timing;
        let Some(tl) = s.timelocks() else {
            return Ok(());
        };
        let lock = self.lock(s);
        let claimed = self.claim_received(s);
        let refunded = !claimed && lock.as_ref().is_some_and(|l| l.spent_height.is_some());
        match s.stage {
            Stage::AwaitDeposit => {
                let addr = s.htlc_address()?;
                if let Some(u) = self
                    .btc
                    .outputs(&addr)?
                    .into_iter()
                    .find(|u| u.value.to_sat() >= s.sats)
                {
                    s.deposit = Some(Deposit {
                        txid: u.outpoint.txid.to_string(),
                        vout: u.outpoint.vout,
                        sats: u.value.to_sat(),
                        height: u.height,
                    });
                    s.code = Some(
                        Msg::Funded {
                            id: s.id.clone(),
                            btc_refund_height: tl.btc_refund_height,
                            txid: u.outpoint.txid.to_string(),
                            vout: u.outpoint.vout,
                            refunds: vec![],
                        }
                        .encode(),
                    );
                    s.stage = Stage::Deposited;
                    s.say("Deposit seen. Send the deposit code to the GNR seller.");
                }
            }
            Stage::Deposited | Stage::Locked => {
                if let Some(l) = &lock
                    && let Some(h) = l.height
                {
                    if s.stage == Stage::Deposited {
                        s.stage = Stage::Locked;
                        s.say("The GNR seller locked the GNR. Waiting for confirmations.");
                    }
                    let confs = gnr_tip + 1 - h;
                    if refunded {
                        s.say(format!(
                            "The GNR seller took the GNR back; the bitcoin refunds after block {}.",
                            tl.btc_refund_height
                        ));
                    } else if l.spent_height.is_none()
                        && confs >= t.gnr_confirmations
                        && t.may_claim_gnr(&tl, gnr_tip)
                    {
                        let secret = derive_secret(self.wallet.swap_seed(), s.index);
                        let cm = l.cm;
                        self.wallet.claim_lock(self.gnr, &cm, *secret.as_bytes())?;
                        s.stage = Stage::Claiming;
                        s.say("Claiming the GNR (this reveals the secret to the GNR seller).");
                        return Ok(());
                    }
                    if !refunded && !t.may_claim_gnr(&tl, gnr_tip) {
                        s.say(format!(
                            "Too late to claim the GNR safely; the bitcoin refunds after block {}.",
                            tl.btc_refund_height
                        ));
                    }
                }
            }
            Stage::Claiming => {
                if claimed {
                    s.stage = Stage::Done;
                    s.say(format!(
                        "Done: received {} GNR.",
                        krypton_core::emission::format_amount(s.gnr - s.claim_fee)
                    ));
                    return Ok(());
                }
                let pending = lock.as_ref().is_some_and(|l| l.pending_spend.is_some());
                if refunded || (!pending && t.may_claim_gnr(&tl, gnr_tip)) {
                    // Refunded under our claim, or the claim expired unmined: resend it or
                    // fall back to the bitcoin refund below.
                    s.stage = Stage::Locked;
                }
            }
            Stage::Refunding => {
                if s.deposit.is_some() {
                    self.after_refund(s, btc_tip, &tl)?;
                }
                return Ok(());
            }
            _ => {}
        }
        // The bitcoin refund, unless the GNR was claimed (then the seller has the secret).
        // nLockTime = T is final only in blocks above T, so wait until the tip reaches T.
        if matches!(
            s.stage,
            Stage::Deposited | Stage::Locked | Stage::AwaitDeposit
        ) && s.deposit.is_some()
            && !claimed
            && btc_tip >= tl.btc_refund_height
        {
            self.btc_refund(s)?;
        }
        Ok(())
    }

    fn btc_refund(&mut self, s: &mut Swap) -> Result<()> {
        let f = s.funding()?;
        if self.btc.is_spent(&f.outpoint)? {
            // Spent by a refund (ours, or another copy's) or by the seller's claim: what it
            // was is read in the Refunding stage, and a claim gives the GNR its secret.
            s.stage = Stage::Refunding;
            s.say("The bitcoin in the contract is spent already; looking at which way.");
            return Ok(());
        }
        let rate = self.btc.fee_rate()?;
        let id = self.btc_refund_at(s, rate)?;
        s.btc_spend = Some(id.to_string());
        s.stage = Stage::Refunding;
        s.say(format!("Bitcoin refund sent ({id})."));
        Ok(())
    }

    fn btc_refund_at(&mut self, s: &Swap, rate: bitcoin::FeeRate) -> Result<Txid> {
        let dest = btc_address(&s.btc_address, self.btc_network)?.script_pubkey();
        let key = derive_key(self.wallet.swap_seed(), s.index);
        let tx = s.htlc()?.refund(s.funding()?, &dest, rate, &key)?;
        self.btc.broadcast(&tx)
    }

    /// A buyer swap that ended and may still have bitcoin of its own in the contract.
    fn extras_open(s: &Swap) -> bool {
        s.role == Role::BtcSeller
            && s.gnr_first()
            && matches!(s.stage, Stage::Done | Stage::Refunded)
            && !s.extras_done
            && s.deposit.is_some()
    }

    /// [`Self::extras_open`], and not found empty within the last hour.
    fn extras_due(s: &Swap, t: u64) -> bool {
        Self::extras_open(s)
            && s.extras_at
                .is_none_or(|a| a.saturating_add(EXTRAS_EVERY_SECS) <= t)
    }

    /// Whether a Bitcoin tip past the look-back of `s` can be true: on Bitcoin, no more
    /// blocks have been made since the swap began than one a minute (they come every ten);
    /// a test network makes blocks at will.
    fn tip_believable(&self, s: &Swap, btc_tip: u32, t: u64) -> bool {
        if self.btc_network != bitcoin::Network::Bitcoin {
            return true;
        }
        let since = u32::try_from(t.saturating_sub(s.created) / 60).unwrap_or(u32::MAX);
        btc_tip <= s.btc_refund_height.unwrap_or(0).saturating_add(since)
    }

    /// Takes back, once the bitcoin lock has ended, every confirmed output in the contract
    /// but the swap's own payment: a second payment, or one short of the agreed amount, that
    /// the swap did not use, also one paid after the swap's own refund. The swap's own
    /// payment is never taken here: once the swap is done it is the seller's, also while
    /// the seller's claim is not in a block. A contract with nothing taken back is looked at
    /// again an hour later (see [`after_look`]); the look ends once the look-back has passed,
    /// as two looks an hour apart show.
    fn refund_extras(&mut self, s: &mut Swap, btc_tip: u32) {
        let t = now();
        let Some(r) = s.btc_refund_height else {
            s.extras_done = true;
            return;
        };
        if btc_tip > r.saturating_add(EXTRAS_LOOK_BLOCKS) {
            // One server's word is not enough to stop looking for good.
            if self.tip_believable(s, btc_tip, t) {
                match s.extras_past {
                    Some(p) if p.saturating_add(EXTRAS_EVERY_SECS) <= t => {
                        s.extras_done = true;
                        return;
                    }
                    Some(_) => {}
                    None => s.extras_past = Some(t),
                }
            }
        } else {
            s.extras_past = None;
        }
        let d = match LeftJob::of(self.wallet, self.btc_network, s) {
            Ok(job) => take_back(self.btc, &job),
            Err(e) => LeftDone {
                id: s.id.clone(),
                error: Some(e.to_string()),
                ..Default::default()
            },
        };
        after_look(s, &d, t);
    }

    /// Takes back now what is left in the contracts of this wallet's ended swaps whose
    /// bitcoin lock is over ("Look and send back"), as the background round does every hour,
    /// also of swaps it stopped looking at. It pays only each swap's own refund address,
    /// and never a swap's own payment. A swap that fails does not stop the others.
    pub fn refund_left(&mut self) -> Result<Left> {
        let btc_tip = self.btc.tip()?;
        let (jobs, mut done) = left_jobs(self.wallet, self.btc_network, btc_tip);
        done.extend(run_left(self.btc, &jobs));
        apply_left(self.wallet, &done)?;
        Ok(Left::of(&done))
    }

    /// After the bitcoin refund was sent: the swap is refunded only once a refund of the
    /// contract has a confirmation. The seller may still claim the bitcoin with the secret
    /// until then (its branch has no time lock, and it can replace the refund with a higher
    /// fee): the wallet then learns the secret from that claim and claims the GNR with it,
    /// which outlasts the bitcoin lock by hours for exactly this case. A refund that fell out
    /// of the mempool is sent again.
    fn after_refund(&mut self, s: &mut Swap, btc_tip: u32, tl: &Timelocks) -> Result<()> {
        let f = s.funding()?;
        if !self.btc.is_spent(&f.outpoint)? {
            if btc_tip >= tl.btc_refund_height {
                self.btc_refund(s)?;
            }
            return Ok(());
        }
        let from = s
            .deposit
            .as_ref()
            .and_then(|d| d.height)
            .unwrap_or(btc_tip.saturating_sub(self.timing.btc_lock2_blocks + 10));
        let Some(tx) = self.btc.spender(&f.outpoint, from)? else {
            return Ok(());
        };
        if let Some(secret) = s.htlc()?.find_secret(&tx) {
            s.learned = Some(hex::encode(secret.as_bytes()));
            s.btc_spend = None;
            s.stage = Stage::Deposited;
            s.say("The seller took the bitcoin after all; claiming your GNR with the secret it revealed.");
            return Ok(());
        }
        let id = tx.compute_txid();
        let dest = btc_address(&s.btc_address, self.btc_network)?;
        let confirmed = self
            .btc
            .outputs(&dest)?
            .iter()
            .any(|u| u.outpoint.txid == id && u.height.is_some());
        if confirmed {
            s.stage = Stage::Refunded;
            s.say("Refunded: the bitcoin is back.");
        } else {
            s.say(format!(
                "Bitcoin refund sent ({id}); waiting for its confirmation."
            ));
            // More fee the longer it waits: until it is in a block, the seller could still
            // claim the bitcoin, and much later take the GNR back too.
            let waited = btc_tip.saturating_sub(tl.btc_refund_height);
            let times = match waited {
                0..=2 => 1,
                3..=6 => 2,
                7..=12 => 3,
                _ => 4,
            };
            if times > 1 {
                let r = self.btc.fee_rate()?.to_sat_per_vb_ceil();
                let rate = bitcoin::FeeRate::from_sat_per_vb(
                    (r * times).min(crate::btc::MAX_FEE_RATE as u64),
                )
                .context("fee rate")?;
                // A replacement at a fee no higher than the waiting one is refused: that
                // one stands.
                if let Ok(new) = self.btc_refund_at(s, rate) {
                    s.btc_spend = Some(new.to_string());
                }
            }
        }
        Ok(())
    }

    /// [`Self::deposit_coins`] with each amount read from the coin's own transaction where
    /// the Bitcoin server gives it: a signature commits to the amount of the output it spends
    /// only, so the amounts a payment is signed for are never the server's word alone.
    fn checked_coins(&self, n: u32) -> Result<Vec<Utxo>> {
        self.checked(n, self.deposit_coins(n)?)
    }

    /// [`Self::checked_coins`] for the coins `coins` of deposit address `n` only.
    fn checked(&self, n: u32, coins: Vec<Utxo>) -> Result<Vec<Utxo>> {
        let script = self.deposit_address(n).script_pubkey();
        let hex = script.to_hex_string();
        let own = own_list(self.wallet);
        let mut out = Vec::new();
        for c in coins {
            // What this wallet paid to itself it knows from the payment it built.
            let op = c.outpoint.to_string();
            if let Some((_, sats, _, _)) = own.iter().find(|(o, _, s, _)| *o == op && *s == hex) {
                out.push(Utxo {
                    value: Amount::from_sat(*sats),
                    ..c
                });
                continue;
            }
            match self.btc.tx(&c.outpoint.txid)? {
                Some(tx) => {
                    let o = tx
                        .output
                        .get(c.outpoint.vout as usize)
                        .context("the Bitcoin server listed an output that does not exist")?;
                    ensure!(
                        o.script_pubkey == script,
                        "the Bitcoin server listed an output of another address"
                    );
                    out.push(Utxo {
                        value: o.value,
                        ..c
                    });
                }
                None => out.push(c),
            }
        }
        Ok(out)
    }

    /// The address of deposit number `n` of this wallet (`crate::deposit`).
    pub fn deposit_address(&self, n: u32) -> Address {
        crate::deposit::address(self.wallet.swap_seed(), n, self.btc_network)
    }

    /// The bitcoin at deposit address `n` that has not been spent: every payment to it,
    /// confirmed or not, less what this wallet spent itself moments ago, and with the
    /// change of its own payments of moments ago that the Bitcoin server does not list yet.
    pub fn deposit_coins(&self, n: u32) -> Result<Vec<Utxo>> {
        let mut coins = self.all_deposit_coins(n)?;
        // Anyone can pay an address: dust sent to it must not stand in the way. One
        // transaction spends the largest outputs; a later one takes the rest.
        coins.truncate(crate::deposit::MAX_COINS);
        Ok(coins)
    }

    /// [`Self::deposit_coins`], every one of them, the largest first.
    fn all_deposit_coins(&self, n: u32) -> Result<Vec<Utxo>> {
        let spent = spent_coins(self.wallet);
        let mut coins: Vec<Utxo> = self
            .btc
            .unspent(&self.deposit_address(n))?
            .into_iter()
            .filter(|c| !spent.contains(&c.outpoint.to_string()))
            .collect();
        let hex = self.deposit_address(n).script_pubkey().to_hex_string();
        let t = now();
        // A server that lists waiting payments shows change within moments; one that lists
        // only what is in a block is asked about each piece of change.
        let listed = self.btc.lists_unconfirmed();
        let keep = if listed { OWN_TRUST_SECS } else { OWN_ASK_SECS };
        for (name, sats, script, at) in own_list(self.wallet) {
            if script != hex || at + keep <= t || spent.contains(&name) {
                continue;
            }
            let Ok(op) = OutPoint::from_str(&name) else {
                continue;
            };
            if coins.iter().any(|c| c.outpoint == op) {
                continue;
            }
            let there = if listed {
                // Spent since (by this wallet on another computer) is the server's word.
                // A server that does not know the payment yet says nothing.
                !matches!(self.btc.is_spent(&op), Ok(true))
            } else {
                let mut gone = OWN_GONE.lock().unwrap_or_else(|e| e.into_inner());
                if gone.contains(&name) {
                    false
                } else {
                    match self.btc.is_spent(&op) {
                        Ok(false) => true,
                        Ok(true) => {
                            if gone.len() >= 2 * OWN_MAX {
                                gone.clear();
                            }
                            gone.push(name);
                            false
                        }
                        // No answer: the wallet's own word, for as long as it is good.
                        Err(_) => at + OWN_TRUST_SECS > t,
                    }
                }
            };
            if there {
                coins.push(Utxo {
                    outpoint: op,
                    value: Amount::from_sat(sats),
                    height: None,
                });
            }
        }
        coins.sort_by_key(|c| std::cmp::Reverse(c.value));
        Ok(coins)
    }

    /// Whether the waiting coin `c` at deposit address `n` is change of this wallet's own
    /// payment, and not bitcoin someone sent: the wallet sent that payment itself, or
    /// everything the payment spends was at this same address (only this wallet's key
    /// signs for it, so this wallet made it, here or on another computer). Only read, for
    /// what the page says; `false` when it cannot be told.
    pub fn is_change(&self, n: u32, c: &Utxo) -> bool {
        let script = self.deposit_address(n).script_pubkey();
        let hex = script.to_hex_string();
        let op = c.outpoint.to_string();
        if own_list(self.wallet)
            .iter()
            .any(|(o, _, s, _)| *o == op && *s == hex)
        {
            return true;
        }
        let Ok(Some(tx)) = self.btc.tx(&c.outpoint.txid) else {
            return false;
        };
        !tx.input.is_empty()
            && tx.input.len() <= MAX_BUMP_PARENTS
            && tx.input.iter().all(|i| {
                matches!(
                    self.btc.tx(&i.previous_output.txid),
                    Ok(Some(p)) if p
                        .output
                        .get(i.previous_output.vout as usize)
                        .is_some_and(|o| o.script_pubkey == script)
                )
            })
    }

    /// Broadcasts `tx`, which spends outputs of this wallet's deposit addresses, and
    /// remembers them as spent and what it pays as the wallet's own.
    fn broadcast_spend(&mut self, tx: &bitcoin::Transaction) -> Result<Txid> {
        let id = self.btc.broadcast(tx)?;
        note_spent(self.wallet, tx);
        Ok(id)
    }

    /// Sends everything at deposit address `n` to `dest` (the buyer's own address): the
    /// bitcoin of a buy offer that ended unsold goes back. `None` if nothing is there.
    pub fn sweep_deposit(&mut self, n: u32, dest: &str) -> Result<Option<Txid>> {
        Ok(self.sweep_deposit_leaving(n, dest)?.0)
    }

    /// [`Self::sweep_deposit`], with what a later one can still send (sat): coins past the
    /// largest `MAX_COINS` that are worth more than the fee of spending them.
    ///
    /// At an offer's deposit, past the largest coin, a coin worth no more than that fee
    /// stays (anyone can pay dust to an address, and it must not use up a transaction's
    /// room or fee). The wallet's own balances (`deposit::BALANCE` and the numbers after it)
    /// send every coin, as "Max" shows them.
    pub fn sweep_deposit_leaving(&mut self, n: u32, dest: &str) -> Result<(Option<Txid>, u64)> {
        let dest = btc_address(dest, self.btc_network)?.script_pubkey();
        let coins = self.all_deposit_coins(n)?;
        if coins.is_empty() {
            return Ok((None, 0));
        }
        let rate = self.btc.fee_rate()?;
        let spend_fee = rate.fee_vb(INPUT_VSIZE).map_or(u64::MAX, |a| a.to_sat());
        let balance = n >= crate::deposit::BALANCE;
        let (mut send, mut left) = (Vec::new(), 0u64);
        for (i, c) in coins.into_iter().enumerate() {
            let worth = c.value.to_sat() > spend_fee;
            if i < crate::deposit::MAX_COINS && (balance || i == 0 || worth) {
                send.push(c);
            } else if worth {
                left = left.saturating_add(c.value.to_sat());
            }
        }
        let coins = self.checked(n, send)?;
        let key = crate::deposit::key(self.wallet.swap_seed(), n);
        let tx = crate::deposit::spend(&coins, &key, None, &dest, rate)?;
        Ok((Some(self.broadcast_spend(&tx)?), left))
    }

    /// Why the bitcoin at deposit address `n` is not in a block yet: what the slowest of
    /// its payments pays, what blocks take at the moment, and within how many blocks its
    /// fee is enough. `None` when nothing waits there. Only read.
    pub fn waiting(&self, n: u32) -> Result<Option<Waiting>> {
        let coins: Vec<Utxo> = self
            .deposit_coins(n)?
            .into_iter()
            .filter(|c| c.height.is_none())
            .collect();
        if coins.is_empty() {
            return Ok(None);
        }
        let t = now();
        let mut seen = std::collections::HashSet::new();
        let (mut rate, mut known, mut together) = (None::<f64>, true, false);
        let mut since = None::<u64>;
        // The largest coins first: what they wait for is what matters. Small coins of
        // further payments (anyone can send dust to an address) are not asked about.
        for c in &coins {
            if !seen.insert(c.outpoint.txid) || seen.len() > MAX_BUMP_PARENTS {
                continue;
            }
            let u = match self.btc.unconfirmed(&c.outpoint.txid) {
                Ok(Some(u)) => u,
                _ => {
                    known = false;
                    continue;
                }
            };
            // A server's clock is only believed within reason.
            if let Some(s) = u
                .seen
                .filter(|s| *s <= t + 600 && s.saturating_add(30 * 86_400) > t)
            {
                since = Some(since.map_or(s, |o| o.min(s)));
            }
            // A payment that spends waiting ones is judged together with them.
            let r = if u.parents_confirmed {
                Some(u.rate())
            } else {
                together = true;
                self.package_rate(&c.outpoint.txid, &u)
            };
            match r {
                Some(r) => rate = Some(rate.map_or(r, |x| x.min(r))),
                None => known = false,
            }
        }
        let est = self.btc.fee_estimates().unwrap_or_default();
        let rate = rate.filter(|r| known && r.is_finite());
        Ok(Some(Waiting {
            coins: coins.len(),
            sats: coins
                .iter()
                .fold(0u64, |a, c| a.saturating_add(c.value.to_sat())),
            rate,
            together: together && rate.is_some(),
            next: est.first().map(|e| e.1),
            blocks: rate.and_then(|r| est.iter().find(|(_, need)| r >= *need).map(|(b, _)| *b)),
            since,
        }))
    }

    /// What the waiting payment `txid` and the waiting payments it spends pay together
    /// (sat/vB), as a miner counts it: never more than it pays alone. `None` when that
    /// cannot be told (a longer chain of waiting payments, or a server that does not say).
    fn package_rate(&self, txid: &Txid, u: &crate::btc::Unconfirmed) -> Option<f64> {
        let tx = self.btc.tx(txid).ok()??;
        let mut parents = std::collections::HashSet::new();
        let (mut fee, mut vsize) = (u.fee, u.vsize);
        for i in &tx.input {
            let p = i.previous_output.txid;
            if !parents.insert(p) {
                continue;
            }
            if parents.len() > MAX_BUMP_PARENTS {
                return None;
            }
            match self.btc.unconfirmed(&p).ok()? {
                None => {}
                Some(x) if x.parents_confirmed => {
                    fee = fee.saturating_add(x.fee);
                    vsize = vsize.saturating_add(x.vsize);
                }
                Some(_) => return None,
            }
        }
        Some(u.rate().min(fee as f64 / vsize.max(1) as f64))
    }

    /// What speeding up the waiting bitcoin at deposit address `n` would take, or why it
    /// is not offered ([`BUMP_NONE`] and the reasons after it).
    ///
    /// The wallet cannot change a payment someone else made, but it owns what that payment
    /// pays: it can send that on to its own address at a fee high enough that a miner who
    /// wants this fee must take the waiting payment with it (child pays for parent). The
    /// plan covers every waiting coin that came from outside; change of the wallet's own
    /// payments is those payments' business.
    pub fn bump_plan(&self, n: u32) -> Result<std::result::Result<Bump, &'static str>> {
        let own = spent_coins(self.wallet);
        let own_change: std::collections::HashSet<String> = own_list(self.wallet)
            .into_iter()
            .map(|(op, _, _, _)| op)
            .collect();
        let mut coins = Vec::new();
        let (mut fees, mut vsizes, mut slowest) = (0u64, 0u64, f64::MAX);
        // What each waiting payment is good for: `None`, its coins are sent on; else why
        // not. The largest coins come first, and at most `MAX_BUMP_PARENTS` payments are
        // carried: a payment that cannot be sped up (or dust someone sent to stand in the
        // way) is left to wait and does not stop the others.
        let mut verdict: std::collections::HashMap<Txid, Option<&'static str>> =
            std::collections::HashMap::new();
        let (mut taken, mut why_not) = (0usize, None::<&'static str>);
        for c in self.checked_coins(n)? {
            if c.height.is_some() || own_change.contains(&c.outpoint.to_string()) {
                continue;
            }
            let id = c.outpoint.txid;
            let v = match verdict.get(&id) {
                Some(v) => *v,
                None => {
                    if let Some(tx) = self.btc.tx(&id)?
                        && tx
                            .input
                            .iter()
                            .any(|i| own.contains(&i.previous_output.to_string()))
                    {
                        // The wallet's own payment: it carries the fee chosen for it.
                        continue;
                    }
                    let v = if taken >= MAX_BUMP_PARENTS || verdict.len() >= 2 * MAX_BUMP_PARENTS {
                        Some(BUMP_UNKNOWN)
                    } else {
                        match self.btc.unconfirmed(&id)? {
                            None => Some(BUMP_UNKNOWN),
                            Some(u) if !u.parents_confirmed => Some(BUMP_PARENTS),
                            // No payment a node relays is larger than this; a server
                            // that says so is not believed.
                            Some(u) if u.vsize == 0 || u.vsize > 100_000 => Some(BUMP_UNKNOWN),
                            Some(u) => {
                                fees = fees.saturating_add(u.fee);
                                vsizes = vsizes.saturating_add(u.vsize);
                                slowest = slowest.min(u.rate());
                                taken += 1;
                                None
                            }
                        }
                    };
                    verdict.insert(id, v);
                    v
                }
            };
            match v {
                None => coins.push(c),
                Some(why) => {
                    why_not.get_or_insert(why);
                }
            }
        }
        if coins.is_empty() {
            return Ok(Err(why_not.unwrap_or(BUMP_NONE)));
        }
        let next = match self.btc.fee_estimates()?.first() {
            Some(e) => e.1,
            None => self.btc.fee_rate()?.to_sat_per_vb_ceil() as f64,
        };
        if slowest >= next {
            return Ok(Err(BUMP_ENOUGH));
        }
        // A fifth above what the next block takes, and at least 1 sat/vB more than now.
        let together = (next * 1.2)
            .max(slowest + 1.0)
            .ceil()
            .clamp(2.0, crate::btc::MAX_FEE_RATE) as u64;
        let key = crate::deposit::key(self.wallet.swap_seed(), n);
        let own_script = self.deposit_address(n).script_pubkey();
        let at = |r: u64| -> Result<bitcoin::Transaction> {
            let rate = bitcoin::FeeRate::from_sat_per_vb(r).context("fee rate")?;
            crate::deposit::spend(&coins, &key, None, &own_script, rate)
        };
        let value = coins
            .iter()
            .fold(0u64, |a, c| a.saturating_add(c.value.to_sat()));
        let paid = |tx: &bitcoin::Transaction| -> u64 {
            value.saturating_sub(tx.output.iter().map(|o| o.value.to_sat()).sum::<u64>())
        };
        // Signed once at the lowest rate to learn its size as `deposit::spend` counts it.
        let Ok(draft) = at(1) else {
            return Ok(Err(BUMP_COSTLY));
        };
        let vsize = paid(&draft).max(1);
        let need = together
            .saturating_mul(vsizes.saturating_add(vsize))
            .saturating_sub(fees);
        let rate = need
            .div_ceil(vsize)
            .max(together)
            .min(crate::btc::MAX_FEE_RATE as u64);
        let Ok(tx) = at(rate) else {
            return Ok(Err(BUMP_COSTLY));
        };
        let fee = paid(&tx);
        // `deposit::spend` never pays more than a tenth of what moves; this asks for less
        // still, and for a fee that does its job.
        if fee < need || fee > value / BUMP_FEE_SHARE {
            return Ok(Err(BUMP_COSTLY));
        }
        Ok(Ok(Bump {
            coins,
            value,
            rate,
            fee,
            together,
        }))
    }

    /// Carries out `plan` (from [`Self::bump_plan`], moments ago): sends the waiting coins
    /// of deposit address `n` to that same address at the plan's fee. Nothing leaves the
    /// wallet but the fee.
    pub fn bump_deposit(&mut self, n: u32, plan: &Bump) -> Result<Txid> {
        ensure!(
            !plan.coins.is_empty() && plan.coins.iter().all(|c| c.height.is_none()),
            "only bitcoin that is not in a block yet is sped up"
        );
        let key = crate::deposit::key(self.wallet.swap_seed(), n);
        let own = self.deposit_address(n).script_pubkey();
        let rate = bitcoin::FeeRate::from_sat_per_vb(plan.rate).context("fee rate")?;
        let tx = crate::deposit::spend(&plan.coins, &key, None, &own, rate)?;
        ensure!(
            tx.output.len() == 1
                && tx.output[0].script_pubkey == own
                && tx.input.len() == plan.coins.len()
                && plan.value.checked_sub(tx.output[0].value.to_sat()) == Some(plan.fee)
                && plan.fee <= plan.value / BUMP_FEE_SHARE,
            "the payment would not match"
        );
        self.broadcast_spend(&tx)
    }

    /// Pays `to` (address, sat) from deposit address `n`; what is left goes to deposit
    /// address `rest` (the same address when it is `n`). The amounts are exact; the fee
    /// comes out of what is left.
    pub fn pay_from(&mut self, n: u32, to: &[(Address, u64)], rest: u32) -> Result<Txid> {
        ensure!(!to.is_empty(), "nothing to pay");
        let coins = self.checked_coins(n)?;
        let key = crate::deposit::key(self.wallet.swap_seed(), n);
        let scripts: Vec<(bitcoin::ScriptBuf, Amount)> = to
            .iter()
            .map(|(a, s)| (a.script_pubkey(), Amount::from_sat(*s)))
            .collect();
        let pay: Vec<(&bitcoin::Script, Amount)> =
            scripts.iter().map(|(s, a)| (s.as_script(), *a)).collect();
        let tx = crate::deposit::spend_many(
            &coins,
            &key,
            &pay,
            &self.deposit_address(rest).script_pubkey(),
            self.btc.fee_rate()?,
        )?;
        for (i, (s, a)) in scripts.iter().enumerate() {
            ensure!(
                tx.output[i].script_pubkey == *s && tx.output[i].value == *a,
                "the payment would not match"
            );
        }
        self.broadcast_spend(&tx)
    }

    /// The buyer's wallet pays the contract from the bitcoin deposited for the offer. The
    /// swap is at the point where a person would be shown where to pay; what that person
    /// relies on is checked once more at this moment.
    fn pay_from_deposit(
        &mut self,
        s: &mut Swap,
        n: u32,
        contract: &Address,
        lock: Option<&LockRecord>,
        btc_tip: u32,
        gnr_tip: u64,
    ) -> Result<()> {
        if s.paid_tx.is_some() {
            // Sent; the Bitcoin server has not shown it yet.
            return Ok(());
        }
        // Sent, and written down with the payment itself, but not in the swap's record
        // (the program stopped in between): that payment stands, and there is no second.
        let to = contract.script_pubkey().to_hex_string();
        if let Some((op, _, _, _)) = own_list(self.wallet)
            .into_iter()
            .find(|(_, sats, script, _)| *script == to && *sats >= s.sats)
        {
            let id = op.split(':').next().unwrap_or_default().to_string();
            s.say(format!(
                "The seller's GNR is locked for you, and your wallet paid {} BTC into the contract from the bitcoin you deposited ({id}).",
                Amount::from_sat(s.sats).to_btc()
            ));
            s.paid_tx = Some(id);
            return Ok(());
        }
        ensure!(
            s.pay_by.is_some_and(|p| p > now()),
            "the payment window is over"
        );
        let l = lock.context("the GNR lock is not in the wallet")?;
        ensure!(
            l.height.is_some() && l.spent_height.is_none(),
            "the GNR lock is no longer on chain"
        );
        let tl = s.timelocks().context("timelocks")?;
        self.timing
            .check_pay(&tl, btc_tip, gnr_tip)
            .map_err(|e| anyhow!("not paying: {e}"))?;
        let coins = self.checked_coins(n)?;
        let have: u64 = coins.iter().map(|c| c.value.to_sat()).sum();
        ensure!(have > s.sats, SHORT_NOW);
        let back = match s.change_to {
            Some(d) => self.deposit_address(d).script_pubkey(),
            None => btc_address(&s.btc_address, self.btc_network)?.script_pubkey(),
        };
        let key = crate::deposit::key(self.wallet.swap_seed(), n);
        let tx = crate::deposit::spend(
            &coins,
            &key,
            Some((&contract.script_pubkey(), Amount::from_sat(s.sats))),
            &back,
            self.btc.fee_rate()?,
        )?;
        // Exactly the agreed amount, to exactly this swap's contract.
        ensure!(
            tx.output[0].script_pubkey == s.htlc()?.script_pubkey()
                && tx.output[0].value.to_sat() == s.sats,
            "the payment would not match the contract"
        );
        let id = self.broadcast_spend(&tx)?;
        s.paid_tx = Some(id.to_string());
        s.say(format!(
            "The seller's GNR is locked for you, and your wallet paid {} BTC into the contract from the bitcoin you deposited ({id}).",
            Amount::from_sat(s.sats).to_btc()
        ));
        Ok(())
    }

    /// GNR of this wallet that is locked in swaps this copy has no record of.
    pub fn elsewhere(&self) -> Vec<Elsewhere> {
        let swaps = load(self.wallet);
        elsewhere(self.wallet, &swaps)
    }

    /// Takes back GNR locked in a swap this copy has no record of, once its lock has run
    /// out and the copy that runs the swap has had its chance. Returns how many refunds
    /// were sent.
    pub fn refund_elsewhere(&mut self) -> usize {
        let Ok(tip) = self.gnr_tip() else { return 0 };
        let swaps = load(self.wallet);
        let due: Vec<krypton_core::Hash32> = self
            .wallet
            .locks()
            .iter()
            .filter(|l| orphan(l, &swaps))
            .filter(|l| {
                l.position.is_some()
                    && l.pending_spend.is_none()
                    && tip + 1 >= l.terms.refund_height.saturating_add(ELSEWHERE_REFUND_DELAY)
            })
            .map(|l| l.cm)
            .collect();
        due.iter()
            .filter(|cm| self.wallet.refund_lock(self.gnr, cm).is_ok())
            .count()
    }

    /// GNR first, the buyer: waits for the GNR lock, only then shows where to pay, reads
    /// the secret from the seller's bitcoin claim and claims the GNR with it.
    fn step2_buyer(&mut self, s: &mut Swap, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        let t = self.timing;
        let lock = self.lock(s);
        let claimed = self.claim_received(s);
        let Some(gnr_refund) = s.gnr_refund_height else {
            return Ok(()); // Requested: waiting for the accept code.
        };
        // Retried with every step; the rest of the step goes on regardless.
        let _ = self.refund_for_seller(s, lock.as_ref(), gnr_tip, gnr_refund);
        match s.stage {
            Stage::Accepted => {
                let Some(l) = &lock else { return Ok(()) };
                if l.spent_height.is_some() {
                    s.stage = Stage::Failed;
                    s.say("The seller took the GNR back before you paid. Nothing was paid.");
                    return Ok(());
                }
                let Some(h) = l.height else {
                    s.say("Waiting for the seller to lock the GNR for you. You pay nothing before it is locked on chain.");
                    return Ok(());
                };
                let confs = gnr_tip + 1 - h;
                if confs < t.gnr_confs_for(s.sats) {
                    s.say(format!(
                        "The seller locked {} GNR for you at block {h}: {confs} of {} confirmations before you pay.",
                        krypton_core::emission::format_amount(s.gnr - s.claim_fee),
                        t.gnr_confs_for(s.sats)
                    ));
                    return Ok(());
                }
                let tl = Timelocks {
                    btc_refund_height: btc_tip + t.btc_lock2_blocks,
                    gnr_refund_height: gnr_refund,
                };
                if let Err(e) = t.check_pay(&tl, btc_tip, gnr_tip) {
                    s.stage = Stage::Failed;
                    s.say(format!(
                        "Not paying: {e}. Nothing was paid; the seller's GNR returns to them."
                    ));
                    return Ok(());
                }
                s.btc_refund_height = Some(tl.btc_refund_height);
                s.pay_by = Some(now() + t.pay_window_secs);
                s.stage = Stage::AwaitDeposit;
                let addr = s.htlc_address()?;
                if s.fund.is_some() {
                    // Paid from the wallet's own bitcoin in the next step: nobody is asked
                    // to send anything.
                    s.say(format!(
                        "{} GNR are locked for you (block {h}, {confs} confirmations). Your wallet pays {} BTC into the swap's contract by itself.",
                        krypton_core::emission::format_amount(s.gnr - s.claim_fee),
                        Amount::from_sat(s.sats).to_btc()
                    ));
                } else {
                    s.say(format!(
                        "{} GNR are locked for you (block {h}, {confs} confirmations). Pay exactly {} BTC to {addr} within {} minutes.",
                        krypton_core::emission::format_amount(s.gnr - s.claim_fee),
                        Amount::from_sat(s.sats).to_btc(),
                        t.pay_window_secs / 60
                    ));
                }
            }
            Stage::AwaitDeposit => {
                let addr = s.htlc_address()?;
                if let Some(u) = self
                    .btc
                    .outputs(&addr)?
                    .into_iter()
                    .find(|u| u.value.to_sat() >= s.sats)
                {
                    let tl = s.timelocks().context("timelocks")?;
                    s.deposit = Some(Deposit {
                        txid: u.outpoint.txid.to_string(),
                        vout: u.outpoint.vout,
                        sats: u.value.to_sat(),
                        height: u.height,
                    });
                    // Signed now, final only at the bitcoin lock's end, and paying only
                    // this wallet: the seller's wallet and the watching nodes send one if
                    // the bitcoin is not taken in time and this wallet is closed.
                    s.btc_refunds = self.signed_refunds(s).unwrap_or_default();
                    s.code = Some(
                        Msg::Funded {
                            id: s.id.clone(),
                            btc_refund_height: tl.btc_refund_height,
                            txid: u.outpoint.txid.to_string(),
                            vout: u.outpoint.vout,
                            refunds: s.btc_refunds.clone(),
                        }
                        .encode(),
                    );
                    s.stage = Stage::Deposited;
                    s.say("Paid. The seller takes the bitcoin with the secret, and your wallet then claims the GNR with it.");
                } else if let Some(n) = s.fund {
                    // The bitcoin of this swap's offer waits at an address of this wallet:
                    // the wallet pays the contract itself, now.
                    self.pay_from_deposit(s, n, &addr, lock.as_ref(), btc_tip, gnr_tip)?;
                }
            }
            Stage::Deposited | Stage::Claiming => {
                if claimed {
                    s.stage = Stage::Done;
                    s.say(format!(
                        "Done: received {} GNR.",
                        krypton_core::emission::format_amount(s.gnr - s.claim_fee)
                    ));
                    return Ok(());
                }
                let tl = s.timelocks().context("timelocks")?;
                let f = s.funding()?;
                if s.deposit.as_ref().is_some_and(|d| d.height.is_none())
                    && let Some(u) = self
                        .btc
                        .outputs(&s.htlc_address()?)?
                        .into_iter()
                        .find(|u| u.outpoint == f.outpoint)
                    && let Some(d) = s.deposit.as_mut()
                {
                    d.height = u.height;
                }
                if s.learned.is_none() && self.btc.is_spent(&f.outpoint)? {
                    let from = s
                        .deposit
                        .as_ref()
                        .and_then(|d| d.height)
                        .unwrap_or(btc_tip.saturating_sub(t.btc_lock2_blocks + 10));
                    if let Some(tx) = self.btc.spender(&f.outpoint, from)? {
                        match s.htlc()?.find_secret(&tx) {
                            Some(secret) => s.learned = Some(hex::encode(secret.as_bytes())),
                            None if s.btc_spend.is_some() => {
                                s.stage = Stage::Refunding;
                                return Ok(());
                            }
                            // One of the refunds this wallet signed, sent by the seller's
                            // wallet (or a watching node) while this one was closed.
                            None if s.btc_refunds.iter().any(|h| {
                                bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(
                                    h,
                                )
                                .is_ok_and(|t| t.compute_txid() == tx.compute_txid())
                            }) =>
                            {
                                s.btc_spend = Some(tx.compute_txid().to_string());
                                s.stage = Stage::Refunding;
                                s.say("Your bitcoin is on its way back: the refund your wallet signed was sent while it was closed.");
                                return Ok(());
                            }
                            None => {}
                        }
                    }
                }
                if let Some(secret) = s.learned.clone() {
                    let secret: [u8; 32] = hex::decode(secret)?
                        .try_into()
                        .map_err(|_| anyhow!("bad secret"))?;
                    let Some(l) = &lock else {
                        bail!("the GNR lock is not in the wallet");
                    };
                    if l.spent_height.is_some() {
                        s.say("The GNR lock was spent by someone else (refunded?).");
                        return Ok(());
                    }
                    if l.pending_spend.is_some() {
                        return Ok(());
                    }
                    if !t.may_claim_gnr(&tl, gnr_tip) {
                        s.say("Too late to claim the GNR: its lock has expired.");
                        return Ok(());
                    }
                    let cm = l.cm;
                    self.wallet.claim_lock(self.gnr, &cm, secret)?;
                    s.stage = Stage::Claiming;
                    s.say("The seller took the bitcoin; claiming your GNR with the secret it revealed.");
                    return Ok(());
                }
                // The seller never took the bitcoin: it comes back at the timelock.
                if !self.btc.is_spent(&f.outpoint)? && btc_tip >= tl.btc_refund_height {
                    self.btc_refund(s)?;
                }
            }
            Stage::Refunding if s.deposit.is_some() => {
                let tl = s.timelocks().context("timelocks")?;
                self.after_refund(s, btc_tip, &tl)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// GNR first, the seller: locks the GNR at once, takes the bitcoin with its secret once
    /// the payment has confirmed, and refunds the GNR if nobody paid in time.
    fn step2_seller(&mut self, s: &mut Swap, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        let t = self.timing;
        let gnr_refund = s.gnr_refund_height.context("no GNR refund height")?;
        // The buyer's deposit code may come before the lock was written down (the wallet
        // stopped right after sending it): the lock this swap's number has is taken on in
        // any stage, so it is never left without the swap that refunds it.
        if s.lock_cm.is_none()
            && s.stage != Stage::Accepted
            && let Some(terms) = s.terms()
            && let Some(cm) = self
                .wallet
                .locks()
                .iter()
                .find(|l| {
                    l.swap == s.index
                        && l.role == LockRole::Refunder
                        && l.terms == terms
                        && l.value == s.gnr
                })
                .map(|l| l.cm)
        {
            s.lock_cm = Some(hex::encode(cm));
        }
        if s.stage == Stage::Accepted && s.lock_cm.is_none() {
            let terms = s.terms().context("terms")?;
            // The lock may have been sent already: the wallet stopped after sending it
            // and before this swap was written down. The swap carries on with that lock;
            // a second one is never sent, and the first is never left without its swap
            // (which is what refunds it).
            if let Some(l) = self
                .wallet
                .locks()
                .iter()
                .find(|l| l.swap == s.index && l.role == LockRole::Refunder)
            {
                ensure!(
                    l.terms == terms && l.value == s.gnr,
                    "this swap's number already has a lock with other terms"
                );
                s.lock_cm = Some(hex::encode(l.cm));
                s.stage = Stage::Locked;
                s.say("GNR locked for the buyer. They pay once the lock has confirmed; if they do not, the GNR comes back to you.");
                return Ok(());
            }
            if gnr_tip + s.lock_blocks.unwrap_or(t.gnr_lock2_blocks) * 9 / 10 > gnr_refund {
                s.stage = Stage::Failed;
                s.say("Too late to lock the GNR for this swap; nothing was locked.");
                return Ok(());
            }
            // The terms are checked before anything is sent: a mismatch must not lock coins.
            ensure!(
                Some(self.wallet.refund_outputs(
                    s.index,
                    s.gnr,
                    s.refund_fee.unwrap_or(DEFAULT_FEE)
                )?) == s.refund_outputs,
                "the lock would not match the agreed terms"
            );
            let from = match &s.from_note {
                Some(h) => Some(
                    hex::decode(h)
                        .ok()
                        .and_then(|b| <[u8; 32]>::try_from(b).ok())
                        .context("bad offer note")?,
                ),
                None => None,
            };
            let (_, got) = self.wallet.lock_funds(
                self.gnr,
                s.index,
                s.hash,
                gnr_refund,
                s.claim_outputs,
                s.gnr,
                s.refund_fee.unwrap_or(DEFAULT_FEE),
                DEFAULT_FEE,
                from,
            )?;
            ensure!(got == terms, "lock terms differ from the accepted ones");
            s.lock_cm = Some(hex::encode(got.commitment(s.gnr)));
            s.stage = Stage::Locked;
            s.say("GNR locked for the buyer. They pay once the lock has confirmed; if they do not, the GNR comes back to you.");
            return Ok(());
        }
        let lock = self.lock(s);
        self.refund_for_buyer(s, btc_tip);
        // The buyer never paid (or we could not take the bitcoin in time): refund the GNR.
        let refund_due = |l: &LockRecord| {
            l.spent_height.is_none() && l.pending_spend.is_none() && gnr_tip + 1 >= gnr_refund
        };
        match s.stage {
            Stage::Locked | Stage::Accepted => {
                if let Some(l) = &lock
                    && l.spent_height.is_some()
                    && l.secret.is_none()
                {
                    // Spent without the secret: refunded, by another copy of this wallet
                    // (a second computer, or restored from the phrase). The GNR is back.
                    s.stage = Stage::Refunded;
                    s.say("Refunded: the GNR is back.");
                } else if let Some(l) = &lock
                    && refund_due(l)
                {
                    let cm = l.cm;
                    self.wallet.refund_lock(self.gnr, &cm)?;
                    s.stage = Stage::Refunding;
                    s.say("Nobody paid in time: refunding the GNR.");
                } else if s.stage == Stage::Locked
                    && let Some(l) = &lock
                {
                    let left = gnr_refund.saturating_sub(gnr_tip + 1);
                    match l.height {
                        None => s.say("The GNR lock is sent; waiting for it to be in a block."),
                        Some(h) => {
                            let (confs, need) =
                                ((gnr_tip + 1).saturating_sub(h), t.gnr_confs_for(s.sats));
                            if confs < need {
                                s.say(format!(
                                    "GNR locked for the buyer at block {h}: {confs} of {need} confirmations, then they pay."
                                ));
                            } else if s.created + DEPOSIT_TIMEOUT_SECS + 3600 >= now() {
                                s.say("GNR locked and confirmed. Waiting for the buyer's bitcoin; if it does not come, the GNR returns to you.");
                            } else if left == 0 {
                                s.say("No bitcoin was paid in time. Your GNR is safe: its refund is on its way and confirms within a few blocks. Nothing needs doing; keep the wallet running.");
                            } else {
                                s.say(format!(
                                    "No bitcoin was paid in time. Your GNR is safe: it comes back to you by itself at block {gnr_refund}, in about {left} blocks (roughly {} hours). Nothing needs doing; keep the wallet running then.",
                                    left / 60 + 1
                                ));
                            }
                        }
                    }
                }
            }
            Stage::Deposited => {
                let tl = s.timelocks().context("timelocks")?;
                let f = s.funding()?;
                let found = self
                    .btc
                    .outputs(&s.htlc_address()?)?
                    .into_iter()
                    .find(|u| u.outpoint == f.outpoint);
                let paid = match found {
                    None => {
                        s.say("Waiting for the buyer's bitcoin payment to appear.");
                        false
                    }
                    Some(u) if u.value.to_sat() < s.sats => {
                        s.say("The payment is smaller than agreed; not taking it. The GNR refunds at its timelock.");
                        false
                    }
                    Some(u) => {
                        // The claim signs for the amount in the contract, which may be more
                        // than agreed: a claim signed for less would be invalid.
                        // The payment's own transaction, where the server can show it
                        // (Bitcoin Core without -txindex cannot), must pay this contract.
                        let spk = s.htlc()?.script_pubkey();
                        let paid_sats = match self.btc.tx(&u.outpoint.txid)? {
                            Some(tx) => tx
                                .output
                                .get(u.outpoint.vout as usize)
                                .filter(|o| o.script_pubkey == spk)
                                .map(|o| o.value.to_sat()),
                            None => Some(u.value.to_sat()),
                        };
                        if let (Some(d), Some(p)) = (s.deposit.as_mut(), paid_sats) {
                            d.sats = p.max(s.sats);
                        }
                        // A server whose block height is ahead of its tip counts none.
                        let confs = u
                            .height
                            .map(|h| (btc_tip + 1).saturating_sub(h))
                            .unwrap_or(0);
                        if paid_sats.is_none_or(|p| p < s.sats) {
                            s.say("The bitcoin server does not show the payment's transaction paying this swap; waiting.");
                            false
                        } else if confs < t.btc_confs_for(s.sats) {
                            s.say(format!(
                                "Bitcoin payment seen, {confs} of {} confirmations.",
                                t.btc_confs_for(s.sats)
                            ));
                            false
                        } else if !t.may_claim_btc(&tl, btc_tip) {
                            s.say(if s.btc_refund_sent.is_some() {
                                format!(
                                    "Too late to take the bitcoin safely: your wallet sent the buyer's own refund, so the bitcoin goes back to the buyer. Your GNR refunds after block {gnr_refund}."
                                )
                            } else {
                                format!(
                                    "Too late to take the bitcoin safely; the GNR refunds after block {gnr_refund}."
                                )
                            });
                            false
                        } else {
                            true
                        }
                    }
                };
                if paid {
                    // Sent before the wallet stopped (the stage was not written down yet):
                    // the claim stage finds whose spend it is.
                    if !self.btc.is_spent(&f.outpoint)? {
                        self.btc_claim(s)?;
                    }
                    s.stage = Stage::Claiming;
                } else if let Some(l) = &lock
                    && refund_due(l)
                {
                    let cm = l.cm;
                    self.wallet.refund_lock(self.gnr, &cm)?;
                    s.stage = Stage::Refunding;
                    s.say("The bitcoin was not taken in time: refunding the GNR.");
                }
            }
            Stage::Claiming => {
                let tl = s.timelocks().context("timelocks")?;
                let f = s.funding()?;
                if self.btc.is_spent(&f.outpoint)? {
                    // Ours if it reveals the secret (any of our fee bumps); a refund does not.
                    let from = btc_tip.saturating_sub(t.btc_lock2_blocks + 10);
                    let htlc = s.htlc()?;
                    let spender = self.btc.spender(&f.outpoint, from)?;
                    if let Some(tx) = spender.filter(|tx| htlc.find_secret(tx).is_some()) {
                        // Ours (or a fee bump of it). Done once it has a confirmation: until
                        // then the buyer could still replace it with its refund after the
                        // bitcoin lock, and the claim is sent again with more fee near it.
                        let id = tx.compute_txid();
                        let dest = btc_address(&s.btc_address, self.btc_network)?;
                        let confirmed = self
                            .btc
                            .outputs(&dest)?
                            .iter()
                            .any(|u| u.outpoint.txid == id && u.height.is_some());
                        if confirmed {
                            s.stage = Stage::Done;
                            s.say(format!(
                                "Done: received {} BTC.",
                                Amount::from_sat(s.sats).to_btc()
                            ));
                        } else {
                            s.say("Taking the bitcoin: the claim is sent and waits for its first confirmation.");
                            // More fee as the bitcoin lock nears, signed again every block:
                            // the buyer can refund once it ends.
                            let left = tl.btc_refund_height.saturating_sub(btc_tip);
                            let times = match left {
                                0..=3 => 4,
                                4..=6 => 3,
                                7..=10 => 2,
                                _ => 1,
                            };
                            if times > 1 {
                                let _ = self.btc_claim_bumped(s, times);
                            }
                        }
                    } else if let Some(l) = &lock
                        && refund_due(l)
                    {
                        // The buyer took the bitcoin back before our claim confirmed. If
                        // they have not claimed the GNR by its refund height, it is ours.
                        let cm = l.cm;
                        self.wallet.refund_lock(self.gnr, &cm)?;
                        s.stage = Stage::Refunding;
                        s.say("The bitcoin went back to the buyer before it could be taken: refunding the GNR.");
                    } else {
                        s.say(format!(
                            "The bitcoin went back to the buyer before it could be taken. If the buyer does not claim the GNR, it returns to you from block {gnr_refund}."
                        ));
                    }
                    return Ok(());
                }
                // The claim is not on the Bitcoin chain or in its mempool (dropped): send it
                // again. Once the secret is out the claim may go at any time; before, only
                // while the buyer cannot refund yet.
                if s.btc_spend.is_some() || t.may_claim_btc(&tl, btc_tip) {
                    let _ = self.btc_claim(s);
                } else if let Some(l) = &lock
                    && refund_due(l)
                {
                    let cm = l.cm;
                    self.wallet.refund_lock(self.gnr, &cm)?;
                    s.stage = Stage::Refunding;
                    s.say("The bitcoin could not be taken in time: refunding the GNR.");
                }
            }
            Stage::Done => {
                let Some(l) = &lock else { return Ok(()) };
                if l.spent_height.is_none() {
                    // This wallet took the bitcoin: the buyer's GNR is the buyer's now. Its
                    // claim is sent from here too, so it arrives also while the buyer's
                    // wallet is closed (the buyer's own claim, or a watcher's, is the same).
                    if let Some(help) = s.peer_help.clone()
                        && l.pending_spend.is_none()
                        && gnr_tip + 3 < gnr_refund
                    {
                        if !s.helped.as_ref().is_some_and(|(_, e)| *e >= gnr_tip) {
                            let secret =
                                *derive_secret(self.wallet.swap_seed(), s.index).as_bytes();
                            if let Ok((id, expiry)) = self.wallet.help_spend_lock(
                                self.gnr,
                                &l.cm,
                                LockMode::Claim { secret },
                                &help,
                            ) {
                                s.helped = Some((hex::encode(id), expiry));
                                s.say(format!(
                                    "Done: received {} BTC. Your wallet also sent the buyer's GNR to the buyer, so it arrives even if their wallet is closed.",
                                    Amount::from_sat(s.sats).to_btc()
                                ));
                            }
                        }
                    } else if refund_due(l) {
                        // The lock ended unclaimed (the GNR chain did not take any claim in
                        // time): only a refund can move it. It is the buyer's, paid for: it
                        // is sent on to the buyer once it is back.
                        let cm = l.cm;
                        self.wallet.refund_lock(self.gnr, &cm)?;
                        s.gave_back = s.peer_help.is_some();
                        s.say(if s.gave_back {
                            "The buyer's GNR could not be claimed before its lock ended. It comes back here first and your wallet then sends it to the buyer, who paid for it."
                        } else {
                            "The buyer did not claim the GNR before its lock ended; refunded it to you."
                        });
                    }
                } else if owes_gnr(self.wallet, s) {
                    s.gave_back = true;
                    self.make_whole(s);
                }
            }
            Stage::Refunding => {
                if let Some(l) = &lock
                    && l.spent_height.is_some()
                {
                    s.stage = Stage::Refunded;
                    s.say("Refunded: the GNR is back.");
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// GNR first, the seller takes the bitcoin with its secret.
    fn btc_claim(&mut self, s: &mut Swap) -> Result<()> {
        let rate = self.btc.fee_rate()?;
        self.btc_claim_at(s, rate)
    }

    /// The claim again with `times` today's fee rate (at most the highest rate taken from
    /// a server), when the bitcoin lock is near and the claim still waits for a block.
    fn btc_claim_bumped(&mut self, s: &mut Swap, times: u64) -> Result<()> {
        let r = self.btc.fee_rate()?.to_sat_per_vb_ceil();
        let rate =
            bitcoin::FeeRate::from_sat_per_vb((r * times).min(crate::btc::MAX_FEE_RATE as u64))
                .context("fee rate")?;
        self.btc_claim_at(s, rate)
    }

    fn btc_claim_at(&mut self, s: &mut Swap, rate: bitcoin::FeeRate) -> Result<()> {
        let f = s.funding()?;
        let dest = btc_address(&s.btc_address, self.btc_network)?.script_pubkey();
        let key = derive_key(self.wallet.swap_seed(), s.index);
        let secret = derive_secret(self.wallet.swap_seed(), s.index);
        let tx = s.htlc()?.claim(f, &dest, rate, &key, &secret)?;
        let id = tx.compute_txid();
        match self.btc.broadcast(&tx) {
            Ok(_) => {}
            // Resent unchanged, or a replacement at the same fee: the first one stands.
            Err(e) if s.btc_spend.is_some() => {
                let _ = e;
                return Ok(());
            }
            Err(e) => return Err(e),
        }
        s.btc_spend = Some(id.to_string());
        s.say(format!("Taking the bitcoin ({id}); this reveals the secret, and the buyer's wallet claims the GNR with it."));
        Ok(())
    }

    fn step_gnr_seller(&mut self, s: &mut Swap, btc_tip: u32, gnr_tip: u64) -> Result<()> {
        let t = self.timing;
        let Some(tl) = s.timelocks() else {
            // Accepted: no deposit code yet. Give up once the lock could not start in time.
            if gnr_tip + t.gnr_confirmations + t.claim_margin + t.gnr_lock_blocks / 4
                >= s.gnr_refund_height.unwrap_or(0)
            {
                s.stage = Stage::Failed;
                s.say("No deposit arrived in time; nothing was locked.");
            }
            return Ok(());
        };
        match s.stage {
            Stage::Deposited => {
                let f = s.funding()?;
                let addr = s.htlc_address()?;
                let found = self
                    .btc
                    .outputs(&addr)?
                    .into_iter()
                    .find(|u| u.outpoint == f.outpoint);
                let Some(u) = found else {
                    s.say("Waiting for the bitcoin deposit to appear.");
                    return Ok(());
                };
                ensure!(
                    u.value.to_sat() >= s.sats,
                    "the deposit is smaller than agreed"
                );
                let confs = u
                    .height
                    .map(|h| (btc_tip + 1).saturating_sub(h))
                    .unwrap_or(0);
                if confs < t.btc_confirmations {
                    s.say(format!(
                        "Bitcoin deposit seen, {confs} of {} confirmations.",
                        t.btc_confirmations
                    ));
                    return Ok(());
                }
                if let Err(e) = t.check(&tl, btc_tip, gnr_tip) {
                    s.stage = Stage::Failed;
                    s.say(format!(
                        "Not locking GNR: {e}. The BTC seller gets the bitcoin back."
                    ));
                    return Ok(());
                }
                let terms = s.terms().context("terms")?;
                // The terms are checked before anything is sent: a mismatch must not lock coins.
                ensure!(
                    Some(self.wallet.refund_outputs(
                        s.index,
                        s.gnr,
                        s.refund_fee.unwrap_or(DEFAULT_FEE)
                    )?) == s.refund_outputs,
                    "the lock would not match the agreed terms"
                );
                let (_, got) = self.wallet.lock_funds(
                    self.gnr,
                    s.index,
                    s.hash,
                    tl.gnr_refund_height,
                    s.claim_outputs,
                    s.gnr,
                    s.refund_fee.unwrap_or(DEFAULT_FEE),
                    DEFAULT_FEE,
                    None,
                )?;
                ensure!(got == terms, "lock terms differ from the accepted ones");
                s.lock_cm = Some(hex::encode(got.commitment(s.gnr)));
                s.stage = Stage::Locked;
                s.say("GNR locked. Waiting for the BTC seller to claim it.");
            }
            Stage::Locked | Stage::Claiming => {
                let Some(l) = self.lock(s) else { return Ok(()) };
                if l.secret.is_none()
                    && let Some(h) = l.spent_height
                {
                    let txs = (self.block_txs)(h)?;
                    self.wallet.learn_secrets(&txs);
                }
                let l = self.lock(s).expect("lock");
                if let Some(secret) = l.secret {
                    let f = s.funding()?;
                    if self.btc.is_spent(&f.outpoint)? {
                        if s.btc_spend.is_some() {
                            s.stage = Stage::Done;
                            s.say(format!(
                                "Done: received {} BTC.",
                                Amount::from_sat(s.sats).to_btc()
                            ));
                        } else {
                            s.say("The deposit was spent by someone else (refunded?).");
                        }
                        return Ok(());
                    }
                    let dest = btc_address(&s.btc_address, self.btc_network)?.script_pubkey();
                    let key = derive_key(self.wallet.swap_seed(), s.index);
                    let tx = s.htlc()?.claim(
                        f,
                        &dest,
                        self.btc.fee_rate()?,
                        &key,
                        &Secret::from_bytes(secret),
                    )?;
                    let id = self.btc.broadcast(&tx)?;
                    s.btc_spend = Some(id.to_string());
                    s.stage = Stage::Claiming;
                    s.say(format!("Claiming the bitcoin ({id})."));
                    return Ok(());
                }
                if l.spent_height.is_none()
                    && l.pending_spend.is_none()
                    && gnr_tip + 1 >= tl.gnr_refund_height
                {
                    self.wallet.refund_lock(self.gnr, &l.cm)?;
                    s.stage = Stage::Refunding;
                    s.say("Nobody claimed the GNR in time: refunding it.");
                }
            }
            Stage::Refunding => {
                if let Some(l) = self.lock(s)
                    && l.spent_height.is_some()
                {
                    if l.secret.is_some() {
                        // Claimed after all: take the bitcoin.
                        s.stage = Stage::Locked;
                    } else {
                        s.stage = Stage::Refunded;
                        s.say("Refunded: the GNR is back.");
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn new_index(used: impl Iterator<Item = u32> + Clone) -> u32 {
    loop {
        let i = rand::random::<u32>() | (1 << 31);
        if !used.clone().any(|u| u == i) {
            return i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_numbers_never_repeat_after_a_restore() {
        // Older versions counted 1, 2, 3, ...; new numbers come from the upper half.
        let mut used: Vec<u32> = (1..=3).collect();
        for _ in 0..1_000 {
            let i = new_index(used.iter().copied());
            assert!(i >= 1 << 31 && !used.contains(&i));
            used.push(i);
        }
        // Two wallets from the same recovery phrase, without each other's records: their
        // first swaps get different numbers, hence different secrets.
        let seed = [7u8; 64];
        let a = derive_secret(&seed, new_index(std::iter::empty()));
        let b = derive_secret(&seed, new_index(std::iter::empty()));
        assert_ne!(a.hash(), b.hash());
    }

    #[test]
    fn a_promise_names_the_deposit_that_signed_its_request() {
        let seed = [3u8; 64];
        let refund = public_key(&derive_key(&seed, 9)).to_string();
        let digest = prepaid_digest("req1", 5_000_000, 40_000, &refund, "regtest");
        let p = sign_prepaid(digest, &crate::deposit::key(&seed, crate::deposit::BALANCE));
        let code = Msg::Request2 {
            id: "req1".into(),
            gnr_network: Network::Devnet,
            btc_network: "regtest".into(),
            gnr: 5_000_000,
            sats: 40_000,
            claim_fee: DEFAULT_FEE,
            claim_outputs: [HexCm([1; 32]), HexCm([2; 32])],
            refund_pub: refund,
            v: PROTOCOL,
            prepaid: Some(p),
            help: None,
        }
        .encode();
        let promise = promise_of(&code, "ab".repeat(32)).unwrap().unwrap();
        let address = promise_address(&promise).unwrap();
        assert_eq!(
            address,
            crate::deposit::address(&seed, crate::deposit::BALANCE, bitcoin::Network::Regtest)
        );
        // Any other amount, request or key is not what the deposit signed.
        for change in [
            |p: &mut crate::board::Promise| p.sats += 1,
            |p: &mut crate::board::Promise| p.gnr -= 1,
            |p: &mut crate::board::Promise| p.id = "req2".into(),
            |p: &mut crate::board::Promise| {
                let flip = if p.key.starts_with("02") { "03" } else { "02" };
                p.key = format!("{flip}{}", &p.key[2..])
            },
        ] {
            let mut q = promise.clone();
            change(&mut q);
            assert!(promise_address(&q).is_err());
        }
        // A request without a deposit makes no promise.
        let bare = Msg::Request2 {
            id: "req3".into(),
            gnr_network: Network::Devnet,
            btc_network: "regtest".into(),
            gnr: 5_000_000,
            sats: 40_000,
            claim_fee: DEFAULT_FEE,
            claim_outputs: [HexCm([1; 32]), HexCm([2; 32])],
            refund_pub: public_key(&derive_key(&seed, 9)).to_string(),
            v: PROTOCOL,
            prepaid: None,
            help: None,
        }
        .encode();
        assert!(promise_of(&bare, String::new()).unwrap().is_none());
    }
}
