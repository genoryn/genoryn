//! Wallet engine: one code path for light mode (remote nodes, everything verified
//! locally) and full-node mode (your own node as the source).

#![forbid(unsafe_code)]

pub mod coin_swap;
mod coins;
pub mod file;
pub mod keys;
pub mod password;
pub mod proof;
pub mod swap;
pub mod vaults;
pub use coins::{CoinBalance, two_proof_fee};

use anyhow::{Context, Result, bail, ensure};
use keys::Keys;
use krypton_core::address::{
    Address, NotePlain, decrypt_note_unchecked, encrypt_note, memo_from_str, note_cm,
    try_decrypt_note,
};
use krypton_core::asset::AssetId;
use krypton_core::reward;
use krypton_core::tree::Frontier;
use krypton_core::types::*;
use krypton_core::{Hash32, Network, emission};
use krypton_crypto::field::{Digest, digest_from_bytes, digest_from_uniform, digest_to_bytes};
use krypton_crypto::rescue;
use krypton_light::{CompactBlock, CompactVerifier};
use krypton_zk::{InputWitness, OutputWitness, SpendWitness};
use rand_core::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Where chain data comes from. Implemented by the HTTP node client; tests use a local store.
pub trait ChainSource {
    fn tip_height(&self) -> Result<u64>;
    fn header(&self, height: u64) -> Result<BlockHeader>;
    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>>;
    fn frontier(&self, height: u64) -> Result<Frontier>;
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)>;
    fn submit(&self, tx: &Transaction) -> Result<Hash32>;
    /// The tip proven by proof of work (FlyClient). `None` only for sources that are
    /// themselves trusted (a local full node's own store). `known` short-cuts an
    /// unchanged tip.
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>>;
    /// Whether `h` belongs to the chain committed by `tip`.
    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool>;
    /// The total proof of work of the chain ending at the verified `tip`, as committed by
    /// its MMR. `None` where it is not known (trusted local sources).
    fn tip_work(&self, _tip: &BlockHeader) -> Result<Option<u128>> {
        Ok(None)
    }
    /// The ids of every transaction waiting in the source's mempool (the whole pool, so
    /// the source does not learn which ones are this wallet's). `None` where it cannot
    /// tell: the wallet then never sends a transaction again on its own.
    fn mempool_ids(&self) -> Result<Option<Vec<Hash32>>> {
        Ok(None)
    }
    /// How private the way to the source is now: 0 straight out, higher more private (the
    /// app's own scale). A kept transaction is sent again on its own only through a source
    /// at least as private as the one it was first sent through.
    fn privacy(&self) -> u8 {
        0
    }
}

#[cfg(feature = "net")]
impl ChainSource for krypton_light::client::NodeClient {
    fn mempool_ids(&self) -> Result<Option<Vec<Hash32>>> {
        let v = self.mempool()?;
        let ids: Vec<Hash32> = v["txs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| hex::decode(t["txid"].as_str()?).ok()?.try_into().ok())
                    .collect()
            })
            .unwrap_or_default();
        // A node lists only part of a long pool, which says nothing about the rest.
        Ok((v["count"].as_u64() == Some(ids.len() as u64)).then_some(ids))
    }
    fn verified_tip(
        &self,
        params: &krypton_core::ChainParams,
        pow: &krypton_pow::Verifier,
        known: Option<&BlockHeader>,
    ) -> Result<Option<BlockHeader>> {
        krypton_light::client::NodeClient::verified_tip(self, params, pow, known).map(Some)
    }
    fn header_in(&self, h: &BlockHeader, tip: &BlockHeader) -> Result<bool> {
        krypton_light::client::NodeClient::header_in(self, h, tip)
    }
    fn tip_work(&self, tip: &BlockHeader) -> Result<Option<u128>> {
        krypton_light::client::NodeClient::tip_work(self, tip).map(Some)
    }
    fn tip_height(&self) -> Result<u64> {
        Ok(self.info()?.height)
    }
    fn header(&self, height: u64) -> Result<BlockHeader> {
        krypton_light::client::NodeClient::header(self, height)
    }
    fn compact_blocks(&self, from: u64, count: u32) -> Result<Vec<CompactBlock>> {
        krypton_light::client::NodeClient::compact_blocks(self, from, count)
    }
    fn frontier(&self, height: u64) -> Result<Frontier> {
        krypton_light::client::NodeClient::frontier(self, height)
    }
    fn witness(&self, pos: u64) -> Result<(Vec<Digest>, Digest)> {
        self.subtree_witness(pos)
    }
    fn submit(&self, tx: &Transaction) -> Result<Hash32> {
        krypton_light::client::NodeClient::submit(self, tx)
    }
}

/// Unix seconds: the system clock, or on WebAssembly the time the embedding set
/// ([`krypton_light::clock`]).
pub(crate) fn now() -> u64 {
    krypton_light::clock::now()
}

/// Nodes keep note-tree frontier checkpoints every this many blocks.
const CHECKPOINT: u64 = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnedNote {
    #[serde(with = "hex::serde")]
    pub cm: Hash32,
    pub value: u64,
    #[serde(with = "hex::serde")]
    pub rcm: [u8; 32],
    pub memo: String,
    pub height: u64,
    pub coinbase: bool,
    pub position: Option<u64>,
    pub spent_height: Option<u64>,
    /// Transaction id of a pending spend (unconfirmed).
    pub pending_spend: Option<String>,
    /// The Krypton coin this note holds; `None` is GNR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coin: Option<AssetId>,
    /// The last height at which the pending spend may be mined: past it the note is free
    /// again. Files before 1.0.69 have none: it is filled in when the wallet is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_expiry: Option<u64>,
}

/// A transaction of this wallet that spends its notes and is not in a block yet, kept
/// signed so that it can be sent again if the nodes lose it (a node restarted, or the
/// wallet was closed as it sent). Dropped once it is in a block or can no longer be.
#[derive(Clone, Serialize, Deserialize)]
struct Unconfirmed {
    txid: String,
    #[serde(with = "hex::serde")]
    tx: Vec<u8>,
    expiry: u64,
    /// The wallet's height when it was sent.
    sent: u64,
    /// The height at which it was last sent again, how many times that worked, and why
    /// the last try failed.
    #[serde(default)]
    tried: Option<u64>,
    #[serde(default)]
    resent: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// [`ChainSource::privacy`] of the source it was sent through.
    #[serde(default, skip_serializing_if = "is_zero")]
    privacy: u8,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// The last time notes of a send that never got into a block were freed.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Released {
    height: u64,
    time: u64,
    /// GNR in the freed notes.
    value: u64,
}

/// A note kept out of ordinary spending. While `until` is `None` it backs an open sell
/// offer (`tag` is the offer's id); otherwise it is free again at `until` (unix seconds).
/// A hold is a mark in this wallet's own file, never a rule of the chain: it can only
/// keep coins in the wallet, not lose them, and a wallet restored from its recovery
/// phrase has none.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hold {
    #[serde(with = "hex::serde")]
    pub cm: Hash32,
    pub tag: String,
    #[serde(default)]
    pub until: Option<u64>,
    /// The hold lasts at least until then, whatever releases it: a note that was still
    /// committed by an earlier offer when it went into a new one stays committed.
    #[serde(default)]
    pub keep: Option<u64>,
}

/// What a transfer of this wallet created.
struct Sent {
    txid: Hash32,
    /// Commitment of the payment output.
    pay: Hash32,
    /// Commitment of the change output.
    change: Hash32,
}

/// What [`Wallet::set_aside`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aside {
    /// A note of exactly the amount was there already: it is held now.
    Ready(Hash32),
    /// A transfer to this wallet itself creates the note (`cm`); it can be used once
    /// that transaction (`txid`) is in a block.
    Pending { cm: Hash32, txid: Hash32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub txid: String,
    pub height: Option<u64>,
    pub amount: i128,
    pub fee: u64,
    pub memo: String,
    pub to: Option<String>,
    /// For our own payments: the recipient's full address as it was paid (`to` is its
    /// short form). Payments made before 1.0.67 have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_full: Option<String>,
    pub time: u64,
    /// For our own sends: the change commitment that confirms the transaction.
    #[serde(default)]
    pub change_cm: Option<String>,
    /// For our own payments: what a payment proof discloses (never shared unless asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disclosure: Option<Disclosure>,
    /// For our own sends: the last height at which the transaction may be mined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<u64>,
    /// The Krypton coin `amount` is counted in; `None` is GNR (fees are always GNR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coin: Option<AssetId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Disclosure {
    pub output: u8,
    #[serde(with = "hex::serde")]
    pub key: Vec<u8>,
    #[serde(with = "hex::serde")]
    pub owner: Vec<u8>,
    #[serde(with = "hex::serde")]
    pub recipient: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Checkpoint {
    #[serde(with = "hex::serde")]
    header: Vec<u8>,
    #[serde(with = "hex::serde")]
    frontier: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct State {
    mnemonic: String,
    passphrase: String,
    network: Network,
    birthday: u64,
    notes: Vec<OwnedNote>,
    history: Vec<HistoryEntry>,
    /// Verified chain position (header + frontier) for recent blocks, newest last.
    checkpoints: Vec<Checkpoint>,
    /// Genesis hash (hex) of the chain the notes and checkpoints belong to.
    #[serde(default)]
    genesis: Option<String>,
    /// Lock notes of atomic swaps this wallet funds or may claim.
    #[serde(default)]
    locks: Vec<swap::LockRecord>,
    /// Application records stored (encrypted) with the wallet, e.g. swaps in progress.
    #[serde(default)]
    app: std::collections::BTreeMap<String, serde_json::Value>,
    /// The most proof of work this wallet has verified for its chain (decimal), that tip's
    /// hash and height: a node showing a chain with less work is refused, so a lighter
    /// fork cannot replace the chain the wallet already knows (see `BEST_WORK_HORIZON`).
    #[serde(default)]
    best_work: Option<String>,
    #[serde(default)]
    best_tip: Option<String>,
    /// Set from 1.0.53 on; a file without it has its `best_work` forgotten once.
    #[serde(default)]
    best_height: Option<u64>,
    /// Notes set aside (for open sell offers, or for a while after one was cancelled).
    #[serde(default)]
    holds: Vec<Hold>,
    /// Vaults this wallet locked, or that pay it (`vaults.rs`).
    #[serde(default)]
    vaults: vaults::VaultState,
    /// Own transactions not in a block yet, signed (at most `KEEP_UNCONFIRMED_BYTES`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unconfirmed: Vec<Unconfirmed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    released: Option<Released>,
}

/// The most transaction bytes the wallet file keeps to send again; a send beyond it is
/// not kept (its notes are still freed at its expiry).
const KEEP_UNCONFIRMED_BYTES: usize = 4 << 20;
/// A transaction the nodes lost is sent again at most once in this many blocks.
const RESEND_EVERY: u64 = 3;
/// Every transaction this wallet makes expires at most 120 blocks above the wallet's
/// height when it was made. A spend whose expiry the file does not say (before 1.0.69,
/// its history entry gone) is taken to expire this far above the highest block the wallet
/// knows: twice that bound, so a reorganization of up to 120 blocks is covered as well.
const ORPHAN_EXPIRY: u64 = 240;
/// How long the balance says that a send did not go through (seconds).
const RELEASED_SHOW_SECS: u64 = 86_400;

/// Blocks (about 12 hours) above the heaviest tip a wallet verified after which a chain is
/// followed even if it claims less work. An honest chain that has grown this far past a
/// tip carries more work than it did; a lighter fork does not get this far ahead of a
/// heavier one (both find a block a minute once their difficulty has adjusted).
#[cfg(not(test))]
const BEST_WORK_HORIZON: u64 = 720;
#[cfg(test)]
const BEST_WORK_HORIZON: u64 = 3;

/// The recovery phrase leaves memory with the wallet (a locked wallet is dropped).
impl Drop for Wallet {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.state.mnemonic.zeroize();
        self.state.passphrase.zeroize();
    }
}

pub struct Wallet {
    pub keys: Keys,
    state: State,
    path: PathBuf,
    file_key: file::FileKey,
    verifier: Option<CompactVerifier>,
    /// Proof-of-work verifier for light-client checks (epoch caches built on demand).
    pow: std::sync::OnceLock<krypton_pow::Verifier>,
    /// Last tip verified by proof of work.
    verified_tip: Option<BlockHeader>,
    /// Payments to us seen in the mempool, not in a block yet (not saved: they are
    /// shown as "incoming, pending" and become ordinary notes once mined).
    incoming: Vec<Incoming>,
    /// Coin swaps this wallet started as the buyer and has not finished.
    open_halves: Vec<coin_swap::OpenHalf>,
    /// Whether a sync since the file was opened looked for own transactions the nodes
    /// lost (the first one does at once, see [`Wallet::resend_pending`]).
    resend_checked: bool,
}

/// A payment to this wallet waiting in the mempool.
#[derive(Debug, Clone, Serialize)]
pub struct Incoming {
    pub txid: String,
    #[serde(skip)]
    pub cm: Hash32,
    pub value: u64,
    pub memo: String,
    /// When this wallet first saw it (unix seconds).
    pub seen: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coin: Option<AssetId>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Balance {
    pub spendable: u64,
    /// Notes that transactions of this wallet are spending, not in a block yet: what those
    /// transactions send away (`sending`) and the change that comes back with their block.
    pub pending: u64,
    pub immature: u64,
    /// What the wallet holds: its notes, less what is being sent (1.0.58). A payment
    /// leaves the total when it is sent, not a block later; if it never gets into a
    /// block, the amount is back ([`Wallet::returned_sends`]).
    pub total: u64,
    /// What this wallet's transactions that are not in a block yet send away, fees
    /// included: payments on their way, coins going into a swap's lock, fees of merges.
    pub sending: u64,
    /// Set aside (see [`Hold`]): part of `total`, not of `spendable`.
    pub held: u64,
    /// Of `pending`: notes of transactions the nodes had lost, which this wallet sent
    /// again (they still wait for a block).
    pub resent: u64,
    /// The block at which notes of a send that never got into a block were last freed
    /// (shown for a day, until the next send), and what they hold.
    pub released_at: Option<u64>,
    pub released: u64,
}

/// A payment that never got into a block ([`Wallet::returned_sends`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReturnedSend {
    pub txid: String,
    /// What it would have taken from the wallet: the amount and the fee.
    pub amount: u64,
    pub fee: u64,
    pub memo: String,
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_full: Option<String>,
    /// When it was sent, and when the wallet saw that its time had run out (unix seconds).
    pub time: u64,
    pub returned: u64,
}

const RETURNED_KEY: &str = "sends_returned";
const RETURNED_KEEP_SECS: u64 = 30 * 86_400;
const RETURNED_MAX: usize = 20;

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncReport {
    pub from: u64,
    pub to: u64,
    pub new_notes: usize,
    pub spent_notes: usize,
    pub reorged: u64,
    /// The source follows a different chain (a relaunch): chain-derived state was
    /// discarded and rebuilt from the birthday. Keys are unaffected.
    pub reset: bool,
    /// Own transactions the nodes had lost, sent again; notes of sends that can no longer
    /// get into a block, freed.
    pub resent: usize,
    pub released: usize,
}

const KEEP_CHECKPOINTS: usize = 120;

impl Wallet {
    /// Creates a new wallet file. `birthday` is the first height to scan from.
    pub fn create(
        path: &Path,
        password: &str,
        mnemonic: &str,
        passphrase: &str,
        network: Network,
        birthday: u64,
        kdf: krypton_crypto::kdf::Argon2Params,
    ) -> Result<Self> {
        ensure!(
            !path.exists(),
            "wallet file already exists: {}",
            path.display()
        );
        Self::create_into(
            path, None, password, mnemonic, passphrase, network, birthday, kdf,
        )
    }

    /// [`Wallet::create`] without a file on disk: the wallet file is kept in the returned
    /// [`file::MemFile`], in the same format.
    pub fn create_in_memory(
        password: &str,
        mnemonic: &str,
        passphrase: &str,
        network: Network,
        birthday: u64,
        kdf: krypton_crypto::kdf::Argon2Params,
    ) -> Result<(Self, file::MemFile)> {
        let mem = file::MemFile::default();
        let w = Self::create_into(
            Path::new(""),
            Some(mem.clone()),
            password,
            mnemonic,
            passphrase,
            network,
            birthday,
            kdf,
        )?;
        Ok((w, mem))
    }

    #[allow(clippy::too_many_arguments)]
    fn create_into(
        path: &Path,
        mem: Option<file::MemFile>,
        password: &str,
        mnemonic: &str,
        passphrase: &str,
        network: Network,
        birthday: u64,
        kdf: krypton_crypto::kdf::Argon2Params,
    ) -> Result<Self> {
        ensure!(
            password.chars().count() >= 8,
            "use a password of at least 8 characters"
        );
        let keys = Keys::from_mnemonic(mnemonic, passphrase, network, 0)?;
        let state = State {
            mnemonic: keys::normalize(mnemonic)?.to_string(),
            passphrase: passphrase.to_string(),
            network,
            birthday,
            notes: vec![],
            history: vec![],
            checkpoints: vec![],
            genesis: None,
            locks: vec![],
            app: Default::default(),
            best_work: None,
            best_tip: None,
            best_height: None,
            holds: vec![],
            vaults: Default::default(),
            unconfirmed: vec![],
            released: None,
        };
        let w = Self {
            keys,
            state,
            path: path.to_path_buf(),
            file_key: file::FileKey::new(password, kdf)?.with_memory(mem),
            verifier: None,
            pow: std::sync::OnceLock::new(),
            verified_tip: None,
            incoming: Vec::new(),
            open_halves: Vec::new(),
            resend_checked: false,
        };
        w.save()?;
        Ok(w)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self> {
        let (file_key, pt) = file::FileKey::open(path, password)?;
        Self::from_plain(path, file_key, &pt)
    }

    /// [`Wallet::open`] for the contents of a wallet file; saves go to the returned
    /// [`file::MemFile`] (which starts with `file`), never to disk.
    pub fn open_bytes(file: &[u8], password: &str) -> Result<(Self, file::MemFile)> {
        let (file_key, pt) = file::FileKey::open_bytes(file, password)?;
        let mem = file::MemFile::new(file.to_vec());
        let w = Self::from_plain(Path::new(""), file_key.with_memory(Some(mem.clone())), &pt)?;
        Ok((w, mem))
    }

    fn from_plain(path: &Path, file_key: file::FileKey, pt: &[u8]) -> Result<Self> {
        let state: State = serde_json::from_slice(pt)?;
        let keys = Keys::from_mnemonic(&state.mnemonic, &state.passphrase, state.network, 0)?;
        let mut w = Self {
            keys,
            state,
            path: path.to_path_buf(),
            file_key,
            verifier: None,
            pow: std::sync::OnceLock::new(),
            verified_tip: None,
            incoming: Vec::new(),
            open_halves: Vec::new(),
            resend_checked: false,
        };
        // The work a wallet before 1.0.53 remembered may have been overstated by a node (it
        // could not be outgrown): it is forgotten, and set again by the next sync.
        if w.state.best_height.is_none() {
            w.state.best_work = None;
            w.state.best_tip = None;
        }
        // Checkpoints written by an older format or for an abandoned chain cannot be
        // trusted: drop the chain-derived state and rescan (keys are unaffected).
        match w.restore_verifier() {
            Ok(v) => w.verifier = v,
            Err(_) => w.reset_chain_state(),
        }
        if let Some(h) = w.synced_height() {
            w.fill_pending_expiry(h);
        }
        Ok(w)
    }

    fn reset_chain_state(&mut self) {
        self.state.notes.clear();
        self.state.history.clear();
        self.state.unconfirmed.clear();
        self.state.released = None;
        self.state.checkpoints.clear();
        self.state.genesis = None;
        self.state.best_work = None;
        self.state.best_tip = None;
        self.state.best_height = None;
        self.verifier = None;
        self.lock_rollback(0, 0, true);
        self.vault_rollback(0, 0, true);
    }

    /// Re-encrypts the wallet file under a new password (fresh salt). The caller has
    /// checked the old password.
    pub fn change_password(
        &mut self,
        new: &str,
        kdf: krypton_crypto::kdf::Argon2Params,
    ) -> Result<()> {
        ensure!(
            new.chars().count() >= 8,
            "use a password of at least 8 characters"
        );
        self.file_key = file::FileKey::new(new, kdf)?.with_memory(self.file_key.memory());
        self.save()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn save(&self) -> Result<()> {
        // Measured first, then written into a buffer of that size: a growing buffer would
        // leave copies of the recovery phrase behind in the memory it gives back.
        struct Count(usize);
        impl std::io::Write for Count {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0 += b.len();
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut n = Count(0);
        serde_json::to_writer(&mut n, &self.state)?;
        let mut pt = Zeroizing::new(Vec::with_capacity(n.0));
        serde_json::to_writer(&mut *pt, &self.state)?;
        self.file_key.save(&self.path, &pt)
    }

    /// Payment proof for one of our sends (see [`proof`]).
    /// Looks for payments to us among pending transactions. Wallets fetch the whole pool,
    /// so the node learns nothing about which transactions are theirs. `live` are the
    /// ids still in the pool: entries that left it or were mined are dropped.
    /// Returns how many incoming payments are new.
    pub fn scan_mempool(&mut self, txs: &[Transaction], live: &[Hash32]) -> usize {
        self.learn_secrets(txs);
        let owner = self.keys.spend.owner;
        let live: std::collections::HashSet<String> = live.iter().map(hex::encode).collect();
        let mut kept: Vec<Incoming> = std::mem::take(&mut self.incoming)
            .into_iter()
            .filter(|i| live.contains(&i.txid) && !self.state.notes.iter().any(|n| n.cm == i.cm))
            .collect();
        let mut new = 0;
        for tx in txs {
            let id = hex::encode(tx.txid());
            // Our own sends (and their change) are already in the history.
            if !live.contains(&id) || self.state.history.iter().any(|h| h.txid == id) {
                continue;
            }
            // A pending payment is only the node's word: shown once it is at least a
            // well-formed transaction whose zk-STARK proof verifies (checked only for
            // transactions with an output to us).
            let mut valid: Option<bool> = None;
            for o in tx.all_outputs() {
                if kept.iter().any(|i| i.cm == o.cm)
                    || self.state.notes.iter().any(|n| n.cm == o.cm)
                {
                    continue;
                }
                if let Some(note) = try_decrypt_note(&self.keys.kem, &owner, &o.cm, &o.ciphertext)
                    && note.value > 0
                    && *valid.get_or_insert_with(|| {
                        krypton_core::consensus::check_tx_structure(tx)
                            .and_then(|st| krypton_core::consensus::verify_proof(tx, &st))
                            .is_ok()
                    })
                {
                    kept.push(Incoming {
                        txid: id.clone(),
                        cm: o.cm,
                        value: note.value,
                        memo: note.memo_text(),
                        seen: crate::now(),
                        coin: note.coin(),
                    });
                    new += 1;
                }
            }
        }
        self.incoming = kept;
        new
    }

    /// Payments to us waiting in the mempool (see [`Wallet::scan_mempool`]).
    pub fn incoming(&self) -> &[Incoming] {
        &self.incoming
    }

    pub fn payment_proof(&self, txid: &str) -> Result<String> {
        let h = self
            .state
            .history
            .iter()
            .find(|h| h.txid == txid)
            .context("no such transaction in this wallet")?;
        let d = h
            .disclosure
            .as_ref()
            .context("no payment proof for this entry (receipts and self-transfers have none)")?;
        let arr = |v: &[u8]| -> Result<Hash32> { v.try_into().context("corrupt disclosure") };
        Ok(proof::PaymentProof {
            network: self.network(),
            txid: arr(&hex::decode(txid)?)?,
            output: d.output,
            key: arr(&d.key)?,
            owner: arr(&d.owner)?,
            recipient: arr(&d.recipient)?,
        }
        .encode())
    }

    /// Checks a payment proof against the chain; confirms whether it paid this wallet.
    pub fn verify_payment(
        &self,
        src: &impl proof::ProofSource,
        proof_text: &str,
    ) -> Result<proof::PaymentReport> {
        let p = proof::PaymentProof::decode(proof_text)?;
        ensure!(
            p.network == self.network(),
            "proof is for {}",
            p.network.as_str()
        );
        proof::verify_for(&p, src, Some(&self.address()), self.pow())
    }

    /// A record the application keeps in the (encrypted) wallet file.
    pub fn app_data(&self, key: &str) -> Option<&serde_json::Value> {
        self.state.app.get(key)
    }

    pub fn set_app_data(&mut self, key: &str, v: serde_json::Value) -> Result<()> {
        self.state.app.insert(key.to_string(), v);
        self.save()
    }

    pub fn mnemonic(&self) -> Zeroizing<String> {
        Zeroizing::new(self.state.mnemonic.clone())
    }
    pub fn network(&self) -> Network {
        self.state.network
    }
    pub fn address(&self) -> Address {
        self.keys.address()
    }
    pub fn notes(&self) -> &[OwnedNote] {
        &self.state.notes
    }
    pub fn history(&self) -> &[HistoryEntry] {
        &self.state.history
    }
    pub fn synced_height(&self) -> Option<u64> {
        self.verifier.as_ref().map(|v| v.last.height)
    }

    /// The last block this wallet actually verified, never an advertised height.
    pub fn verified_anchor(&self) -> Option<(u64, Hash32)> {
        self.verifier
            .as_ref()
            .map(|v| (v.last.height, v.last.hash()))
    }

    fn restore_verifier(&self) -> Result<Option<CompactVerifier>> {
        let Some(c) = self.state.checkpoints.last() else {
            return Ok(None);
        };
        let header = BlockHeader::from_bytes(&c.header)?;
        let frontier = Frontier::from_bytes(&c.frontier).context("corrupt checkpoint")?;
        Ok(Some(CompactVerifier::new(header, frontier)?))
    }

    fn push_checkpoint(&mut self) {
        if let Some(v) = &self.verifier {
            self.state.checkpoints.push(Checkpoint {
                header: v.last.to_bytes(),
                frontier: v.frontier.to_bytes(),
            });
            let n = self.state.checkpoints.len();
            if n > KEEP_CHECKPOINTS {
                self.state.checkpoints.drain(..n - KEEP_CHECKPOINTS);
            }
        }
    }

    pub fn balance(&self) -> Balance {
        let now = crate::now();
        let mut b = Balance::default();
        for n in self
            .state
            .notes
            .iter()
            .filter(|n| n.spent_height.is_none() && n.coin.is_none())
        {
            b.total += n.value;
            if n.position.is_none() {
                b.immature += n.value;
            } else if let Some(id) = &n.pending_spend {
                b.pending += n.value;
                if self
                    .state
                    .unconfirmed
                    .iter()
                    .any(|u| u.txid == *id && u.resent > 0)
                {
                    b.resent += n.value;
                }
            } else if self.held_at(&n.cm, now) {
                b.held += n.value;
            } else {
                b.spendable += n.value;
            }
        }
        // (A coin's entry counts in the coin; only its fee is GNR.)
        let sending = self
            .state
            .history
            .iter()
            .filter(|h| h.height.is_none())
            .map(|h| match h.coin {
                Some(_) => h.fee,
                None => u64::try_from(-h.amount).unwrap_or(0),
            })
            .fold(0u64, u64::saturating_add);
        // Never more than the notes being spent hold.
        b.sending = sending.min(b.pending);
        b.total -= b.sending;
        if let Some(r) = self.state.released
            && r.time + RELEASED_SHOW_SECS > now
        {
            b.released_at = Some(r.height);
            b.released = r.value;
        }
        b
    }

    /// Payments of this wallet that never got into a block, newest first: their time ran
    /// out, the notes they would have spent are spendable again, and the amount is back in
    /// the total. Kept for a month, so the wallet can say what became of them.
    pub fn returned_sends(&self) -> Vec<ReturnedSend> {
        let mut v: Vec<ReturnedSend> = self
            .state
            .app
            .get(RETURNED_KEY)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        v.sort_by_key(|r| std::cmp::Reverse(r.returned));
        v
    }

    /// Notes set aside, with holds that have run out or whose note is spent left out.
    pub fn holds(&self) -> Vec<Hold> {
        let now = crate::now();
        self.state
            .holds
            .iter()
            .filter(|h| h.until.is_none_or(|t| t > now))
            .filter(|h| {
                self.state
                    .notes
                    .iter()
                    .find(|n| n.cm == h.cm)
                    .is_none_or(|n| n.spent_height.is_none())
            })
            .cloned()
            .collect()
    }

    /// The hold on a note, if one is in force at `now`.
    fn hold_of(&self, cm: &Hash32, now: u64) -> Option<&Hold> {
        self.state
            .holds
            .iter()
            .find(|h| h.cm == *cm && h.until.is_none_or(|t| t > now))
    }

    fn held_at(&self, cm: &Hash32, now: u64) -> bool {
        self.hold_of(cm, now).is_some()
    }

    /// The unspent GNR note with this commitment, if this wallet has it.
    pub fn note(&self, cm: &Hash32) -> Option<&OwnedNote> {
        self.state
            .notes
            .iter()
            .find(|n| n.cm == *cm && n.coin.is_none() && n.spent_height.is_none())
    }

    /// Sets a note aside for `tag` until it is released.
    pub fn hold(&mut self, cm: Hash32, tag: &str) -> Result<()> {
        let keep = self
            .state
            .holds
            .iter()
            .filter(|h| h.cm == cm)
            .map(|h| h.until.max(h.keep))
            .max()
            .flatten();
        self.state.holds.retain(|h| h.cm != cm);
        self.state.holds.push(Hold {
            cm,
            tag: tag.to_string(),
            until: None,
            keep,
        });
        self.tidy_holds();
        self.save()
    }

    /// Ends the hold on a note: at once (`None`), or from `until` on. Never sooner than
    /// an earlier release of the same note said ([`Hold::keep`]).
    pub fn release(&mut self, cm: &Hash32, until: Option<u64>) -> Result<()> {
        let now = crate::now();
        self.state.holds.retain_mut(|h| {
            if h.cm != *cm {
                return true;
            }
            // Never sooner than it was already set to end, either.
            match until.max(h.keep).max(h.until) {
                Some(t) if t > now => {
                    h.until = Some(t);
                    true
                }
                _ => false,
            }
        });
        self.tidy_holds();
        self.save()
    }

    /// Drops holds that no longer hold anything: run out, or their note is spent.
    fn tidy_holds(&mut self) {
        let now = crate::now();
        let spent: Vec<Hash32> = self
            .state
            .notes
            .iter()
            .filter(|n| n.spent_height.is_some())
            .map(|n| n.cm)
            .collect();
        self.state
            .holds
            .retain(|h| h.until.is_none_or(|t| t > now) && !spent.contains(&h.cm));
    }

    /// Proof-of-work verifier for this wallet's network.
    pub fn pow(&self) -> &krypton_pow::Verifier {
        self.pow.get_or_init(|| {
            let p = self.network().params();
            krypton_pow::Verifier::new(p.pow, krypton_core::consensus::genesis_block(&p).hash())
        })
    }

    /// The source's tip, proven by proof of work (None for a trusted local store).
    pub fn verify_tip(&mut self, src: &impl ChainSource) -> Result<Option<BlockHeader>> {
        let params = self.network().params();
        let known = self.verified_tip.clone();
        let t = src.verified_tip(&params, self.pow(), known.as_ref())?;
        self.verified_tip = t.clone();
        Ok(t)
    }

    /// Refuses a proven tip with less total work than the best this wallet has verified
    /// (an honest chain only gains work). Whether it is strictly heavier than the best
    /// before, and its work, remembered by [`Wallet::remember_work`] only once the wallet
    /// has checked every block up to it: a tip whose blocks fail the checks leaves nothing.
    ///
    /// The work is what the node's proofs claim, and a node can overstate it: a chain
    /// `BEST_WORK_HORIZON` blocks above the remembered tip is followed whatever it claims,
    /// so an overstated claim cannot keep the wallet from the honest chain for long.
    fn check_work(&self, src: &impl ChainSource, t: &BlockHeader) -> Result<(bool, Option<u128>)> {
        let hash = hex::encode(t.hash());
        if self.state.best_tip.as_deref() == Some(hash.as_str()) {
            return Ok((false, None));
        }
        let Some(work) = src.tip_work(t)? else {
            return Ok((false, None));
        };
        let best = self
            .state
            .best_work
            .as_deref()
            .and_then(|s| s.parse::<u128>().ok());
        let outgrown = self
            .state
            .best_height
            .is_some_and(|h| t.height >= h.saturating_add(BEST_WORK_HORIZON));
        if best.is_some_and(|b| work < b) && !outgrown {
            bail!(
                "this node shows a chain with less proof of work than one this wallet has already verified (it may be behind, or dishonest); try again later or use another node"
            );
        }
        Ok((best.is_none_or(|b| work > b), Some(work)))
    }

    fn remember_work(&mut self, t: &BlockHeader, work: u128) {
        self.state.best_work = Some(work.to_string());
        self.state.best_tip = Some(hex::encode(t.hash()));
        self.state.best_height = Some(t.height);
    }

    /// The headers just before the wallet's last block, which the checks of the next one
    /// look back over: from the node, accepted only if they link up to that block.
    fn seed_history(&mut self, src: &impl ChainSource) -> Result<()> {
        let last = self.verifier.as_ref().expect("verifier").last.clone();
        let n = (krypton_light::HEADER_HISTORY as u64 - 1).min(last.height);
        let mut before: Vec<BlockHeader> = Vec::with_capacity(n as usize);
        let mut h = last.height - n;
        if h == 0 && n > 0 {
            before.push(src.header(0)?);
            h = 1;
        }
        while h < last.height {
            let count = (last.height - h).min(50) as u32;
            let got = src.compact_blocks(h, count)?;
            let mut advanced = false;
            for b in got {
                if b.header.height == h && h < last.height {
                    before.push(b.header);
                    h += 1;
                    advanced = true;
                }
            }
            ensure!(
                advanced,
                "the node did not send the blocks before the wallet's last one"
            );
        }
        self.verifier
            .as_mut()
            .expect("verifier")
            .seed_history(&before)
    }

    /// Synchronizes with `src`. The tip is proven by proof of work (FlyClient); every
    /// batch of compact blocks must hash-link to it and is checked against its headers
    /// before any of it is applied.
    pub fn sync(
        &mut self,
        src: &impl ChainSource,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<SyncReport> {
        let params = self.network().params();
        let expected_genesis = krypton_core::consensus::genesis_block(&params).hash();
        ensure!(
            src.header(0)?.hash() == expected_genesis,
            "the node follows another chain than this wallet's network"
        );
        let vtip = self.verify_tip(src)?;
        let tip = match &vtip {
            Some(t) => t.height,
            None => src.tip_height()?,
        };
        let mut report = SyncReport::default();
        let genesis = hex::encode(expected_genesis);
        let foreign = match &self.state.genesis {
            Some(g) => *g != genesis,
            None => match self.state.checkpoints.first() {
                Some(c) => {
                    let h = BlockHeader::from_bytes(&c.header)?;
                    match &vtip {
                        // Only a proven chain may tell us ours is foreign.
                        Some(t) => h.height <= t.height && !src.header_in(&h, t)?,
                        None => h.height > tip || src.header(h.height)?.hash() != h.hash(),
                    }
                }
                None => false,
            },
        };
        if foreign {
            self.reset_chain_state();
            report.reset = true;
        }
        self.state.genesis = Some(genesis);
        let mut tip_work = None;
        if let Some(t) = &vtip {
            let (heavier, work) = self.check_work(src, t)?;
            tip_work = work;
            // We followed a fork: the proven chain (at least as heavy) has another block at
            // our height, itself proven by the tip's MMR, or is strictly heavier and shorter.
            // A node that merely sends bad proofs proves nothing and changes nothing. Go
            // back to where the chains meet, or rescan if that is deeper than we keep.
            let fork = match self.verifier.as_ref().map(|v| v.last.clone()) {
                Some(last) if last.height > t.height => heavier,
                Some(last) if last.height == t.height => last.hash() != t.hash(),
                Some(last) => {
                    let theirs = src.header(last.height)?;
                    theirs.hash() != last.hash() && src.header_in(&theirs, t)?
                }
                None => false,
            };
            if fork {
                match self.rollback(src, vtip.as_ref()) {
                    Ok(n) => report.reorged += n,
                    Err(_) => {
                        self.reset_chain_state();
                        tip_work = self.check_work(src, t)?.1;
                        report.reset = true;
                    }
                }
            }
        }
        // Every header above the release checkpoint (all of them on networks without one)
        // is checked as a full node checks it, and the chain must pass through the
        // checkpoint itself: a node cannot show the wallet blocks nobody worked for.
        let anchor = params.checkpoint.map_or(0, |c| c.height);
        let now = crate::now();
        if self.verifier.is_none() {
            let start = (self.state.birthday / CHECKPOINT) * CHECKPOINT;
            let start = start.min(tip / CHECKPOINT * CHECKPOINT);
            // A wallet made after the checkpoint still starts there, so it has the honest
            // headers its own checks begin from.
            let start = params
                .checkpoint
                .map_or(start, |c| start.min(c.height / CHECKPOINT * CHECKPOINT));
            let header = src.header(start)?;
            if let Some(t) = &vtip {
                ensure!(
                    src.header_in(&header, t)?,
                    "starting header is not part of the proven chain"
                );
            }
            if let Some(c) = params.checkpoint
                && header.height == c.height
            {
                ensure!(
                    hex::encode(header.hash()) == c.hash,
                    "the node's chain does not contain this release's checkpoint"
                );
            }
            let frontier = src.frontier(start)?;
            self.verifier = Some(CompactVerifier::new(header, frontier)?);
            self.push_checkpoint();
        }
        report.from = self.verifier.as_ref().map(|v| v.last.height).unwrap_or(0);
        loop {
            let next = self.verifier.as_ref().expect("verifier").last.height + 1;
            if next > tip {
                break;
            }
            let count = (tip - next + 1).min(50) as u32;
            let mut blocks = src.compact_blocks(next, count)?;
            if blocks.is_empty() {
                break;
            }
            blocks.retain(|b| b.header.height <= tip);
            if blocks.is_empty() {
                break;
            }
            let last = self.verifier.as_ref().expect("verifier").last.hash();
            if let Some(t) = &vtip
                && blocks.first().is_some_and(|b| b.header.prev == last)
            {
                let linked = blocks.windows(2).all(|w| {
                    w[1].header.prev == w[0].hash() && w[1].header.height == w[0].header.height + 1
                });
                let end = &blocks.last().expect("non-empty").header;
                ensure!(
                    linked && src.header_in(end, t)?,
                    "blocks from the node are not part of the proven chain"
                );
            }
            for b in &blocks {
                let ok = self.verifier.as_ref().expect("verifier").last.hash() == b.header.prev;
                if !ok {
                    // Roll back only if the proven chain no longer contains our last block;
                    // a node sending blocks that merely fail to link must not undo history.
                    if let Some(t) = &vtip {
                        let last = self.verifier.as_ref().expect("verifier").last.clone();
                        ensure!(
                            last.height > t.height || !src.header_in(&last, t)?,
                            "the node sent blocks that do not extend the proven chain"
                        );
                    }
                    report.reorged += self.rollback(src, vtip.as_ref())?;
                    break;
                }
                if let Some(c) = params.checkpoint
                    && b.header.height == c.height
                {
                    ensure!(
                        hex::encode(b.hash()) == c.hash,
                        "the node's chain does not contain this release's checkpoint"
                    );
                }
                if b.header.height > anchor {
                    if !self.verifier.as_ref().expect("verifier").history_complete() {
                        self.seed_history(src)?;
                    }
                    self.verifier.as_ref().expect("verifier").check_header(
                        &params,
                        self.pow(),
                        &b.header,
                        now,
                    )?;
                }
                self.verifier.as_mut().expect("verifier").verify(b)?;
                self.process_block(b, &mut report)?;
                self.push_checkpoint();
                progress(b.header.height, tip);
            }
        }
        report.to = self.verifier.as_ref().map(|v| v.last.height).unwrap_or(0);
        // Tried again next sync if a node fails it.
        let _ = self.vault_reexamine(src);
        if let (Some(t), Some(w)) = (&vtip, tip_work)
            && report.to == t.height
        {
            self.remember_work(t, w);
        }
        // The pool is asked for only when an answer can change something.
        let pool = if self.pool_needed(report.to) {
            src.mempool_ids().ok().flatten()
        } else {
            None
        };
        report.released = self.expire_pending(report.to, pool.as_deref());
        report.resent = self.resend_pending(src, report.to, pool.as_deref());
        self.save()?;
        Ok(report)
    }

    /// Gives every note being spent the height after which its spend can no longer be
    /// mined. Files before 1.0.69 have none: the expiry of the send in the history (or of
    /// the kept transaction), else [`ORPHAN_EXPIRY`] above the highest block known.
    fn fill_pending_expiry(&mut self, synced: u64) {
        let seen = synced.max(self.state.best_height.unwrap_or(0));
        let (history, kept) = (&self.state.history, &self.state.unconfirmed);
        for n in self.state.notes.iter_mut().filter(|n| {
            n.spent_height.is_none() && n.pending_expiry.is_none() && n.pending_spend.is_some()
        }) {
            let id = n.pending_spend.as_deref().unwrap_or_default();
            n.pending_expiry = Some(
                history
                    .iter()
                    .find(|h| h.txid == id)
                    .and_then(|h| h.expiry)
                    .or_else(|| kept.iter().find(|u| u.txid == id).map(|u| u.expiry))
                    .unwrap_or(seen + ORPHAN_EXPIRY),
            );
        }
    }

    /// Whether the expiry of the spend `id` comes from the transaction itself (kept, or
    /// written in its history entry) rather than from [`ORPHAN_EXPIRY`].
    fn expiry_known(&self, id: &str) -> bool {
        self.state.unconfirmed.iter().any(|u| u.txid == id)
            || self
                .state
                .history
                .iter()
                .any(|h| h.txid == id && h.expiry.is_some())
    }

    /// Whether the next block may still include the kept transaction `u`, and some note or
    /// send of this wallet still waits for it.
    fn still_waiting(&self, u: &Unconfirmed, synced: u64) -> bool {
        u.expiry >= synced
            && (self
                .state
                .history
                .iter()
                .any(|h| h.txid == u.txid && h.height.is_none())
                || self.state.notes.iter().any(|n| {
                    n.spent_height.is_none() && n.pending_spend.as_deref() == Some(&u.txid)
                }))
    }

    /// Whether a kept transaction is due to be looked for in the pool: at once in the
    /// first sync after the file was opened, then every [`RESEND_EVERY`] blocks.
    fn resend_due(&self, u: &Unconfirmed, synced: u64) -> bool {
        u.expiry > synced
            && match u.tried {
                Some(t) => synced >= t + RESEND_EVERY,
                None => !self.resend_checked || synced >= u.sent + RESEND_EVERY,
            }
    }

    fn pool_needed(&self, synced: u64) -> bool {
        self.state
            .unconfirmed
            .iter()
            .any(|u| self.resend_due(u, synced))
            || self.state.notes.iter().any(|n| {
                n.spent_height.is_none()
                    && n.pending_expiry.is_some_and(|e| e < synced)
                    && n.pending_spend
                        .as_deref()
                        .is_some_and(|id| !self.expiry_known(id))
            })
    }

    /// Sends again the kept transactions that the pool no longer has while the next block
    /// may still include them, each at most once every [`RESEND_EVERY`] blocks. It is the
    /// same signed transaction (the same nullifiers): it can pay only once. Nothing is
    /// sent when the pool cannot be seen.
    fn resend_pending(
        &mut self,
        src: &impl ChainSource,
        synced: u64,
        pool: Option<&[Hash32]>,
    ) -> usize {
        let Some(pool) = pool else {
            if self.state.unconfirmed.is_empty() {
                self.resend_checked = true;
            }
            return 0;
        };
        let (mut sent, mut held) = (0, false);
        for i in 0..self.state.unconfirmed.len() {
            let u = &self.state.unconfirmed[i];
            if !self.resend_due(u, synced) {
                continue;
            }
            let r = match Transaction::from_bytes(&u.tx) {
                Ok(tx) if pool.contains(&tx.txid()) => None,
                // Sent again from a less private place, it would tie this computer's address
                // to it. Looked at again at the next sync, which may be private enough.
                Ok(_) if u.privacy > src.privacy() => {
                    self.state.unconfirmed[i].error = Some(
                        "not sent again: the wallet is less private now than when it sent it"
                            .into(),
                    );
                    held = true;
                    continue;
                }
                Ok(tx) => Some(src.submit(&tx)),
                Err(e) => Some(Err(e.into())),
            };
            let u = &mut self.state.unconfirmed[i];
            u.tried = Some(synced);
            match r {
                None => u.error = None,
                Some(Ok(_)) => {
                    u.resent += 1;
                    u.error = None;
                    sent += 1;
                }
                Some(Err(e)) => u.error = Some(e.to_string().chars().take(200).collect()),
            }
        }
        self.resend_checked = !held;
        sent
    }

    /// Marks `spent` as being spent by `tx`, keeps the signed transaction and writes
    /// `entries` in the history, saves, and only then submits: a wallet closed while it
    /// sends finds the send again when it is opened (and sends it again if the nodes do
    /// not have it). Only if every node refuses it ([`krypton_light::Refused`]) is all of
    /// that undone. After any other failure (a timeout, a dropped connection, an answer
    /// that cannot be read) a node may have taken and relayed it: the send stays as sent,
    /// is looked for in the pool at the next sync and sent again if it is not there, and
    /// [`Wallet::unacknowledged`] says so. Undoing it then could pay twice.
    pub(crate) fn submit_kept(
        &mut self,
        src: &impl ChainSource,
        tx: &Transaction,
        spent: &[Hash32],
        entries: Vec<HistoryEntry>,
    ) -> Result<Hash32> {
        let txid = tx.txid();
        let id = hex::encode(txid);
        let sent = self.synced_height().unwrap_or(0);
        let before: Vec<(Hash32, Option<String>, Option<u64>)> = self
            .state
            .notes
            .iter()
            .filter(|n| spent.contains(&n.cm))
            .map(|n| (n.cm, n.pending_spend.clone(), n.pending_expiry))
            .collect();
        let (history_len, released) = (self.state.history.len(), self.state.released);
        for n in self.state.notes.iter_mut() {
            if spent.contains(&n.cm) {
                n.pending_spend = Some(id.clone());
                n.pending_expiry = Some(tx.expiry_height);
            }
        }
        let bytes = tx.to_bytes();
        let kept: usize = self.state.unconfirmed.iter().map(|u| u.tx.len()).sum();
        let keep = kept + bytes.len() <= KEEP_UNCONFIRMED_BYTES;
        if keep {
            self.state.unconfirmed.push(Unconfirmed {
                txid: id.clone(),
                tx: bytes,
                expiry: tx.expiry_height,
                sent,
                tried: None,
                resent: 0,
                error: None,
                privacy: src.privacy(),
            });
        }
        self.state.history.extend(entries);
        self.state.released = None;
        let failed = match self.save() {
            Err(e) => e,
            Ok(()) => match src.submit(tx) {
                Ok(_) => return Ok(txid),
                Err(e) if krypton_light::refused(&e) => e,
                Err(e) => {
                    let why: String = e.to_string().chars().take(200).collect();
                    match self.state.unconfirmed.iter_mut().find(|u| u.txid == id) {
                        Some(u) => u.error = Some(why),
                        // Kept beyond the bound: the only way to learn what became of it.
                        None => self.state.unconfirmed.push(Unconfirmed {
                            txid: id.clone(),
                            tx: tx.to_bytes(),
                            expiry: tx.expiry_height,
                            sent,
                            tried: None,
                            resent: 0,
                            error: Some(why),
                            privacy: src.privacy(),
                        }),
                    }
                    self.resend_checked = false;
                    // Unsaved, it is found again from the notes the file marks.
                    let _ = self.save();
                    return Ok(txid);
                }
            },
        };
        for n in self.state.notes.iter_mut() {
            if let Some((_, p, x)) = before.iter().find(|b| b.0 == n.cm) {
                n.pending_spend = p.clone();
                n.pending_expiry = *x;
            }
        }
        if keep {
            self.state.unconfirmed.retain(|u| u.txid != id);
        }
        self.state.history.truncate(history_len);
        self.state.released = released;
        // Should this fail too, the file still marks the notes: they are freed at the
        // expiry of a transaction the nodes refused.
        let _ = self.save();
        Err(failed)
    }

    /// Why no node has confirmed taking this wallet's transaction `txid` yet (it was sent,
    /// but the answer was a timeout, a dropped connection or unreadable). It is kept as
    /// sent and sent again while it is not in the pool; `None` once a node took it, or for
    /// a transaction this wallet does not wait for.
    pub fn unacknowledged(&self, txid: &Hash32) -> Option<String> {
        let id = hex::encode(txid);
        self.state
            .unconfirmed
            .iter()
            .find(|u| u.txid == id && u.resent == 0)
            .and_then(|u| u.error.clone())
    }

    /// Forgets our sends that can no longer be mined (past their expiry height without
    /// confirming) and makes the notes they would have spent spendable again. A note whose
    /// expiry is only [`ORPHAN_EXPIRY`]'s bound is freed once the pool shows its spend is
    /// not there either. Returns how many notes were freed.
    fn expire_pending(&mut self, synced: u64, pool: Option<&[Hash32]>) -> usize {
        self.vault_expire(synced);
        self.fill_pending_expiry(synced);
        let in_pool = |id: &str| {
            pool.is_none_or(|p| {
                hex::decode(id)
                    .ok()
                    .and_then(|b| Hash32::try_from(b).ok())
                    .is_some_and(|h| p.contains(&h))
            })
        };
        let mut freed: Vec<String> = Vec::new();
        for n in self.state.notes.iter().filter(|n| n.spent_height.is_none()) {
            if let (Some(id), Some(e)) = (&n.pending_spend, n.pending_expiry)
                && e < synced
                && (self.expiry_known(id) || !in_pool(id))
                && !freed.contains(id)
            {
                freed.push(id.clone());
            }
        }
        let dead = |h: &HistoryEntry| {
            h.height.is_none() && (h.expiry.is_some_and(|e| e < synced) || freed.contains(&h.txid))
        };
        let expired: Vec<String> = self
            .state
            .history
            .iter()
            .filter(|h| dead(h))
            .map(|h| h.txid.clone())
            .chain(freed.iter().cloned())
            .collect();
        let kept = std::mem::take(&mut self.state.unconfirmed);
        let kept: Vec<Unconfirmed> = kept
            .into_iter()
            .filter(|u| !expired.contains(&u.txid) && self.still_waiting(u, synced))
            .collect();
        self.state.unconfirmed = kept;
        if expired.is_empty() {
            return 0;
        }
        // What a person sent is written down as it comes back (merges of notes and
        // transfers to oneself are the wallet's own business).
        let now = crate::now();
        let mut back = self.returned_sends();
        back.retain(|r| r.returned + RETURNED_KEEP_SECS > now);
        for h in self.state.history.iter().filter(|h| dead(h)) {
            if h.amount < 0 && h.coin.is_none() && h.memo != "consolidate" && h.disclosure.is_some()
            {
                back.push(ReturnedSend {
                    txid: h.txid.clone(),
                    amount: u64::try_from(-h.amount).unwrap_or(0),
                    fee: h.fee,
                    memo: h.memo.clone(),
                    to: h.to.clone(),
                    to_full: h.to_full.clone(),
                    time: h.time,
                    returned: now,
                });
            }
        }
        back.sort_by_key(|r| std::cmp::Reverse(r.returned));
        back.truncate(RETURNED_MAX);
        if let Ok(v) = serde_json::to_value(&back) {
            self.state.app.insert(RETURNED_KEY.into(), v);
        }
        self.state.history.retain(|h| !dead(h));
        let (mut count, mut value) = (0, 0u64);
        for n in self.state.notes.iter_mut() {
            if n.spent_height.is_none()
                && n.pending_spend
                    .as_ref()
                    .is_some_and(|t| expired.contains(t))
            {
                n.pending_spend = None;
                n.pending_expiry = None;
                count += 1;
                if n.coin.is_none() {
                    value = value.saturating_add(n.value);
                }
            }
        }
        for l in self.state.locks.iter_mut() {
            if l.pending_spend
                .as_ref()
                .is_some_and(|t| expired.contains(t))
            {
                l.pending_spend = None;
            }
        }
        if count > 0 {
            self.state.released = Some(Released {
                height: synced,
                time: now,
                value,
            });
        }
        count
    }

    /// Steps back until our checkpoint matches the source's chain.
    fn rollback(&mut self, src: &impl ChainSource, vtip: Option<&BlockHeader>) -> Result<u64> {
        let mut dropped = 0u64;
        loop {
            let Some(c) = self.state.checkpoints.last() else {
                bail!(
                    "reorganization deeper than the kept history; restore from the recovery phrase"
                )
            };
            let h = BlockHeader::from_bytes(&c.header)?;
            // The fork point is found against the proven chain, not the node's word.
            let still_in = match vtip {
                Some(t) => h.height <= t.height && src.header_in(&h, t)?,
                None => src.header(h.height)?.hash() == h.hash(),
            };
            if still_in {
                break;
            }
            self.state.checkpoints.pop();
            dropped += 1;
        }
        let cp = self.state.checkpoints.last().expect("checkpoint");
        let fork = BlockHeader::from_bytes(&cp.header)?.height;
        let tree_size = Frontier::from_bytes(&cp.frontier)
            .context("corrupt checkpoint")?
            .size;
        self.state.notes.retain(|n| n.height <= fork);
        for n in &mut self.state.notes {
            if n.spent_height.is_some_and(|s| s > fork) {
                n.spent_height = None;
            }
            // Positions assigned after the fork are recomputed while rescanning.
            if n.position.is_some_and(|p| p >= tree_size) {
                n.position = None;
            }
        }
        self.lock_rollback(fork, tree_size, false);
        self.vault_rollback(fork, tree_size, false);
        // Receipts after the fork are found again while rescanning; own sends become pending.
        self.state.history.retain(|h| {
            let receipt = h.txid.starts_with("payout:") || h.txid.starts_with("note:");
            !(receipt && h.height.is_some_and(|x| x > fork))
        });
        for h in &mut self.state.history {
            if h.height.is_some_and(|x| x > fork) {
                h.height = None;
            }
        }
        self.verifier = self.restore_verifier()?;
        Ok(dropped)
    }

    fn process_block(&mut self, b: &CompactBlock, report: &mut SyncReport) -> Result<()> {
        let height = b.header.height;
        let owner = self.keys.spend.owner;
        let owner_bytes = digest_to_bytes(&owner);
        for (i, p) in b.payouts.iter().enumerate() {
            if p.owner != owner_bytes || p.value == 0 {
                continue;
            }
            let cm = reward::payout_cm(height, i as u32, p)?;
            if self.state.notes.iter().any(|n| n.cm == cm) {
                continue;
            }
            self.state.notes.push(OwnedNote {
                cm,
                value: p.value,
                rcm: digest_to_bytes(&reward::payout_rcm(height, i as u32, &p.owner)),
                memo: "mining reward".into(),
                height,
                coinbase: true,
                position: None,
                spent_height: None,
                pending_spend: None,
                coin: None,
                pending_expiry: None,
            });
            report.new_notes += 1;
            self.state.history.push(HistoryEntry {
                txid: format!("payout:{}", hex::encode(cm)),
                height: Some(height),
                amount: p.value as i128,
                fee: 0,
                memo: "mining reward".into(),
                to: None,
                to_full: None,
                time: b.header.timestamp,
                change_cm: None,
                disclosure: None,
                expiry: None,
                coin: None,
            });
        }
        for o in b.outputs.iter() {
            self.lock_mined(&o.cm, height);
            if self.state.notes.iter().any(|n| n.cm == o.cm) {
                continue;
            }
            // A claim or refund of one of our swaps pays us by its commitment: the note is
            // ours whoever sent the spend (the other side's wallet, a watching node) and
            // whatever its ciphertext says.
            if let Some((value, rcm, label)) = self.swap_output(&o.cm) {
                let cm_hex = hex::encode(o.cm);
                let is_change = self
                    .state
                    .history
                    .iter()
                    .any(|h| h.change_cm.as_deref() == Some(cm_hex.as_str()));
                self.state.notes.push(OwnedNote {
                    cm: o.cm,
                    value,
                    rcm,
                    memo: label.clone(),
                    height,
                    coinbase: false,
                    position: None,
                    spent_height: None,
                    pending_spend: None,
                    coin: None,
                    pending_expiry: None,
                });
                if value > 0 {
                    report.new_notes += 1;
                }
                if value > 0 && !is_change {
                    self.state.history.push(HistoryEntry {
                        txid: format!("note:{cm_hex}"),
                        height: Some(height),
                        amount: value as i128,
                        fee: 0,
                        memo: label,
                        to: None,
                        to_full: None,
                        time: b.header.timestamp,
                        change_cm: None,
                        disclosure: None,
                        expiry: None,
                        coin: None,
                    });
                }
                continue;
            }
            if self.vault_output(&o.cm, height, b, report) {
                continue;
            }
            let Some(mut note) = decrypt_note_unchecked(&self.keys.kem, &o.cm, &o.ciphertext)
            else {
                continue;
            };
            // The memo as sent: clearing a coin marker below rewrites its last bytes, where
            // a lock memo may have data.
            let sent = note.clone();
            if note.coin().is_some() && note_cm(&owner, &note) != o.cm {
                // Marked as a coin but committed as GNR: it is GNR.
                note.set_coin(None);
            }
            if note_cm(&owner, &note) != o.cm {
                // Not our note, but possibly a lock note we funded (recovery from the phrase).
                self.recover_lock(&sent, &o.cm, height);
                self.vault_incoming(&sent, &o.cm, height, b);
                continue;
            }
            {
                self.state.notes.push(OwnedNote {
                    cm: o.cm,
                    value: note.value,
                    rcm: digest_to_bytes(&note.rcm),
                    memo: note.memo_text(),
                    height,
                    coinbase: false,
                    position: None,
                    spent_height: None,
                    pending_spend: None,
                    coin: note.coin(),
                    pending_expiry: None,
                });
                let cm_hex = hex::encode(o.cm);
                let is_change = self
                    .state
                    .history
                    .iter()
                    .any(|h| h.change_cm.as_deref() == Some(cm_hex.as_str()));
                if note.value > 0 {
                    report.new_notes += 1;
                }
                if note.value > 0 && !is_change {
                    self.state.history.push(HistoryEntry {
                        txid: format!("note:{cm_hex}"),
                        height: Some(height),
                        amount: note.value as i128,
                        fee: 0,
                        memo: note.memo_text(),
                        to: None,
                        to_full: None,
                        time: b.header.timestamp,
                        change_cm: None,
                        disclosure: None,
                        expiry: None,
                        coin: note.coin(),
                    });
                }
            }
            self.vault_change(&note, &o.cm, height, b);
        }
        for (i, cm) in b.appended()?.iter().enumerate() {
            if let Some(n) = self
                .state
                .notes
                .iter_mut()
                .find(|n| n.cm == *cm && n.position.is_none())
            {
                n.position = Some(b.leaf_start + i as u64);
            }
            self.lock_position(cm, b.leaf_start + i as u64);
            self.vault_position(cm, b.leaf_start + i as u64);
        }
        report.spent_notes += self.lock_spent(&b.nullifiers, height);
        report.spent_notes += self.vault_spent(b, height);
        let nk = self.keys.spend.nk;
        for n in self
            .state
            .notes
            .iter_mut()
            .filter(|n| n.spent_height.is_none())
        {
            if let Some(p) = n.position {
                let nf = digest_to_bytes(&rescue::nullifier(&nk, p));
                if b.nullifiers.contains(&nf) {
                    n.spent_height = Some(height);
                    n.pending_spend = None;
                    n.pending_expiry = None;
                    report.spent_notes += 1;
                }
            }
        }
        for h in self.state.history.iter_mut().filter(|h| h.height.is_none()) {
            // Our own sends confirm when their change output appears.
            if b.outputs
                .iter()
                .any(|o| Some(hex::encode(o.cm)) == h.change_cm)
            {
                h.height = Some(height);
            }
        }
        Ok(())
    }

    /// Builds, proves and submits a shielded payment.
    pub fn send(
        &mut self,
        src: &impl ChainSource,
        to: &Address,
        amount: u64,
        fee: u64,
        memo: &str,
    ) -> Result<Hash32> {
        ensure!(
            to.network == self.network(),
            "recipient address is for {}",
            to.network.as_str()
        );
        ensure!(amount > 0, "amount must be positive");
        ensure!(
            (MIN_FEE..=MAX_FEE).contains(&fee),
            "the fee must be between {} and {} GNR",
            krypton_core::emission::format_amount(MIN_FEE),
            krypton_core::emission::format_amount(MAX_FEE)
        );
        ensure!(self.verifier.is_some(), "sync the wallet first");
        let need = amount.checked_add(fee).context("amount overflow")?;
        let chosen = self.select_notes(need)?;
        Ok(self.spend_notes(src, &chosen, to, amount, fee, memo)?.txid)
    }

    /// One or two spendable GNR notes covering `need`.
    fn select_notes(&self, need: u64) -> Result<Vec<OwnedNote>> {
        self.select_notes_of(None, need)
    }

    /// One or two spendable notes of `coin` (`None`: GNR) covering `need`. Notes set
    /// aside are never chosen.
    fn select_notes_of(&self, coin: Option<AssetId>, need: u64) -> Result<Vec<OwnedNote>> {
        let now = crate::now();
        let spendable: Vec<&OwnedNote> = self
            .state
            .notes
            .iter()
            .filter(|n| {
                n.position.is_some()
                    && n.spent_height.is_none()
                    && n.pending_spend.is_none()
                    && n.value > 0
                    && n.coin == coin
                    && !self.held_at(&n.cm, now)
            })
            .collect();
        Self::pick(spendable, need)
    }

    /// The smallest single note covering `need`, else the two largest.
    fn pick(mut notes: Vec<&OwnedNote>, need: u64) -> Result<Vec<OwnedNote>> {
        notes.sort_by_key(|n| std::cmp::Reverse(n.value));
        Ok(
            if let Some(one) = notes.iter().rev().find(|n| n.value >= need) {
                vec![(*one).clone()]
            } else if notes.len() >= 2 && notes[0].value.saturating_add(notes[1].value) >= need {
                vec![notes[0].clone(), notes[1].clone()]
            } else {
                let total: u64 = notes.iter().map(|n| n.value).sum();
                if total >= need {
                    bail!(
                        "NEEDS_CONSOLIDATION: funds are split across many notes; a transaction spends at most two, so merge them first"
                    );
                }
                bail!(
                    "insufficient spendable funds: have {}, need {}",
                    emission::format_amount(total),
                    emission::format_amount(need)
                );
            },
        )
    }

    /// Only a new sell offer can reuse a note whose hold is ending. Check the note
    /// itself: a hold can outlive a spend or refer to change still on its way.
    fn offer_notes(&self, now: u64) -> impl Iterator<Item = &OwnedNote> {
        self.state.notes.iter().filter(move |n| {
            n.position.is_some()
                && n.spent_height.is_none()
                && n.pending_spend.is_none()
                && n.value > 0
                && n.coin.is_none()
                && self.hold_of(&n.cm, now).is_none_or(|h| h.until.is_some())
        })
    }

    /// Check the budget for a group of sell lots before setting aside the first.
    /// `reserved` covers older offers without a hold of their own. This is only a
    /// preflight: each lot still has to secure its own note via [`Wallet::set_aside`].
    pub fn check_sell_lots(
        &self,
        lots: impl IntoIterator<Item = u64>,
        reserve_fee: u64,
        transfer_fee: u64,
        reserved: u64,
    ) -> Result<()> {
        let mut need = 0u64;
        let mut targets = Vec::new();
        for lot in lots {
            let amount = lot.checked_add(reserve_fee).context("amount overflow")?;
            need = need.checked_add(amount).context("amount overflow")?;
            targets.push(Some(amount));
        }
        let mut have = 0u64;
        for n in self.offer_notes(crate::now()) {
            have = have.checked_add(n.value).context("amount overflow")?;
            if let Some(slot) = targets.iter_mut().find(|t| **t == Some(n.value)) {
                *slot = None;
            }
        }
        have = have.saturating_sub(reserved);
        // An exact note costs no transfer fee. After the first split, budget for
        // every remaining transfer: the split may use a later lot's exact note.
        for _ in targets.into_iter().skip_while(Option::is_none) {
            need = need.checked_add(transfer_fee).context("amount overflow")?;
        }
        ensure!(
            have >= need,
            "this wallet can use {} GNR for this offer, including GNR committed by ended offers. The offer needs {} GNR including fees. GNR in open offers, in swaps or still maturing does not count",
            emission::format_amount(have),
            emission::format_amount(need)
        );
        Ok(())
    }

    /// Puts `amount` into a note of its own and holds it for `tag` (a sell offer), so
    /// that exactly these coins back the offer and nothing else can spend them.
    ///
    /// A free note of exactly `amount`, or one being released after an earlier offer, is
    /// held as it is. Otherwise one transfer to this wallet itself makes the note; notes
    /// being released may pay for it, and their change stays held as they were.
    pub fn set_aside(
        &mut self,
        src: &impl ChainSource,
        amount: u64,
        fee: u64,
        tag: &str,
    ) -> Result<Aside> {
        ensure!(amount > 0, "amount must be positive");
        ensure!(
            (MIN_FEE..=MAX_FEE).contains(&fee),
            "the fee must be between {} and {} GNR",
            krypton_core::emission::format_amount(MIN_FEE),
            krypton_core::emission::format_amount(MAX_FEE)
        );
        ensure!(self.verifier.is_some(), "sync the wallet first");
        let now = crate::now();
        // For an exact match, prefer the first note already being released.
        let exact = self
            .offer_notes(now)
            .filter(|n| n.value == amount)
            .min_by_key(|n| !self.held_at(&n.cm, now))
            .map(|n| n.cm);
        if let Some(cm) = exact {
            self.hold(cm, tag)?;
            return Ok(Aside::Ready(cm));
        }
        let need = amount.checked_add(fee).context("amount overflow")?;
        // Free notes first: then nothing that is being released is touched.
        let free = self.offer_notes(now).filter(|n| !self.held_at(&n.cm, now));
        let chosen = match Self::pick(free.collect(), need) {
            Ok(c) => c,
            Err(first) => Self::pick(self.offer_notes(now).collect(), need).map_err(|_| first)?,
        };
        // Change of a note that was being released stays held as that note was.
        let carried = chosen
            .iter()
            .filter_map(|n| self.hold_of(&n.cm, now).cloned())
            .max_by_key(|h| h.until);
        let me = self.address();
        let sent =
            self.spend_notes(src, &chosen, &me, amount, fee, "set aside for a sell offer")?;
        self.state
            .holds
            .retain(|h| h.cm != sent.pay && h.cm != sent.change);
        self.state.holds.push(Hold {
            cm: sent.pay,
            tag: tag.to_string(),
            until: None,
            // Made from coins that were still committed: so is the new note.
            keep: carried.as_ref().and_then(|h| h.until.max(h.keep)),
        });
        if let Some(h) = carried {
            self.state.holds.push(Hold {
                cm: sent.change,
                tag: h.tag,
                until: h.until,
                keep: h.keep,
            });
        }
        self.save()?;
        Ok(Aside::Pending {
            cm: sent.pay,
            txid: sent.txid,
        })
    }

    /// Proves that this wallet can spend the note `cm` and that it holds at least
    /// `value + fee`, without spending it: a transfer of `value` to the note
    /// (`owner`, `rcm`) that no block can ever include, because it is expired from the
    /// start (`expiry`). It is not sent anywhere and changes nothing in the wallet.
    ///
    /// Whoever checks it learns the note's nullifier (and so sees when it is spent) and
    /// that amount; not this wallet's address, its balance or its other notes.
    #[allow(clippy::too_many_arguments)]
    pub fn prove_reserve(
        &self,
        src: &impl ChainSource,
        cm: &Hash32,
        owner: Digest,
        value: u64,
        rcm: Digest,
        fee: u64,
        expiry: u64,
    ) -> Result<Transaction> {
        // The proof is a real transfer of this note; only its expiry keeps it out of
        // every block. That holds once the chain is past height `expiry`: each block
        // still to come then finds it expired. (An expiry of 0 would never expire.)
        ensure!(
            expiry != 0 && self.synced_height().is_some_and(|h| h >= expiry),
            "the chain is too young for a proof of funds"
        );
        let n = self
            .note(cm)
            .cloned()
            .context("the note set aside for this offer is not in the wallet")?;
        ensure!(
            n.position.is_some() && n.pending_spend.is_none(),
            "the note set aside for this offer is not confirmed yet"
        );
        let need = value.checked_add(fee).context("amount overflow")?;
        ensure!(
            n.value >= need,
            "the note set aside holds less than the offer needs"
        );
        let (inputs, root) = self.input_witnesses(src, std::slice::from_ref(&n))?;
        let pay = OutputWitness { owner, value, rcm };
        let mut rest = OutputWitness::dummy();
        rest.value = n.value - need;
        // Nothing is ever delivered, so there is nothing to encrypt.
        let blank = || vec![0u8; krypton_core::types::NOTE_CIPHERTEXT_LEN];
        let mut tx = Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: digest_to_bytes(&root),
            nullifiers: [
                HexHash(digest_to_bytes(&inputs[0].nullifier())),
                HexHash(digest_to_bytes(&inputs[1].nullifier())),
            ],
            outputs: [
                Output {
                    cm: digest_to_bytes(&pay.commitment()),
                    ciphertext: blank(),
                },
                Output {
                    cm: digest_to_bytes(&rest.commitment()),
                    ciphertext: blank(),
                },
            ],
            fee,
            mint: 0,
            expiry_height: expiry,
            lock: None,
            proof: vec![],
            asset: None,
        };
        let w = SpendWitness {
            inputs: [inputs[0].clone(), inputs[1].clone()],
            outputs: [pay, rest],
            root,
            fee,
            mint: 0,
            sighash: tx.sighash(),
            asset: None,
        };
        tx.proof = krypton_zk::prove(&w).map_err(|e| anyhow::anyhow!("{e}"))?.1;
        Ok(tx)
    }

    /// Input witnesses for `chosen` at one common root, which must be the note root of
    /// our verified tip; padded with a dummy input to two.
    fn input_witnesses(
        &self,
        src: &impl ChainSource,
        chosen: &[OwnedNote],
    ) -> Result<(Vec<InputWitness>, Digest)> {
        let verifier = self.verifier.as_ref().context("sync the wallet first")?;
        ensure!(
            !chosen.is_empty() && chosen.len() <= 2,
            "a transaction spends one or two notes"
        );
        let mut inputs = Vec::new();
        let mut root = None;
        for n in chosen {
            let pos = n.position.context("note not in the tree yet")?;
            let (path, r) = src.witness(pos)?;
            if let Some(prev) = root {
                ensure!(
                    prev == r,
                    "the chain advanced while fetching witnesses; try again"
                );
            }
            root = Some(r);
            inputs.push(InputWitness {
                sk: self.keys.spend.sk,
                value: n.value,
                rcm: digest_from_bytes(&n.rcm)?,
                pos,
                path,
                dummy: false,
                lock: false,
            });
        }
        let root = root.expect("root");
        ensure!(
            digest_to_bytes(&root) == verifier.last.note_root,
            vaults::Retry(vaults::ROOT_MOVED)
        );
        if inputs.len() == 1 {
            inputs.push(InputWitness::dummy());
        }
        Ok((inputs, root))
    }

    fn spend_notes(
        &mut self,
        src: &impl ChainSource,
        chosen: &[OwnedNote],
        to: &Address,
        amount: u64,
        fee: u64,
        memo: &str,
    ) -> Result<Sent> {
        let tip = self
            .verifier
            .as_ref()
            .context("sync the wallet first")?
            .last
            .height;
        let need = amount.checked_add(fee).context("amount overflow")?;
        let (inputs, root) = self.input_witnesses(src, chosen)?;
        let in_sum: u64 = chosen.iter().map(|n| n.value).sum();
        let change = in_sum - need;
        let me = self.address();
        let mk_rcm = || {
            let mut b = [0u8; 32];
            rand_core::OsRng.fill_bytes(&mut b);
            digest_from_uniform(&b)
        };
        let pay = NotePlain {
            value: amount,
            rcm: mk_rcm(),
            memo: memo_from_str(memo),
        };
        let chg = NotePlain {
            value: change,
            rcm: mk_rcm(),
            memo: memo_from_str("change"),
        };
        let (cm0, ct0, pay_key) = krypton_core::address::encrypt_note_disclosable(to, &pay)?;
        let (cm1, ct1) = encrypt_note(&me, &chg)?;
        let mut tx = Transaction {
            version: TX_VERSION,
            kind: TxKind::Transfer,
            anchor: digest_to_bytes(&root),
            nullifiers: [
                HexHash(digest_to_bytes(&inputs[0].nullifier())),
                HexHash(digest_to_bytes(&inputs[1].nullifier())),
            ],
            outputs: [
                Output {
                    cm: cm0,
                    ciphertext: ct0,
                },
                Output {
                    cm: cm1,
                    ciphertext: ct1,
                },
            ],
            fee,
            mint: 0,
            expiry_height: tip + 120,
            lock: None,
            proof: vec![],
            asset: None,
        };
        let w = SpendWitness {
            inputs: [inputs[0].clone(), inputs[1].clone()],
            outputs: [
                OutputWitness {
                    owner: to.owner,
                    value: amount,
                    rcm: pay.rcm,
                },
                OutputWitness {
                    owner: me.owner,
                    value: change,
                    rcm: chg.rcm,
                },
            ],
            root,
            fee,
            mint: 0,
            sighash: tx.sighash(),
            asset: None,
        };
        let (_, proof) = krypton_zk::prove(&w).map_err(|e| anyhow::anyhow!("{e}"))?;
        tx.proof = proof;
        let id = hex::encode(tx.txid());
        let to_self = to.owner == me.owner;
        let mut entries = vec![HistoryEntry {
            txid: id,
            height: None,
            amount: if to_self {
                -(fee as i128)
            } else {
                -(amount as i128) - fee as i128
            },
            fee,
            memo: memo.to_string(),
            to: Some(to.short()),
            to_full: Some(to.encode()),
            time: crate::now(),
            change_cm: Some(hex::encode(cm1)),
            disclosure: (!to_self).then(|| Disclosure {
                output: 0,
                key: pay_key.to_vec(),
                owner: digest_to_bytes(&to.owner).to_vec(),
                recipient: to.short_id().to_vec(),
            }),
            expiry: Some(tx.expiry_height),
            coin: None,
        }];
        if to_self {
            // The payment output is ours too: do not report it as income.
            entries.push(HistoryEntry {
                txid: format!("self:{}", hex::encode(cm0)),
                height: None,
                amount: 0,
                fee: 0,
                memo: "internal".into(),
                to: None,
                to_full: None,
                time: crate::now(),
                change_cm: Some(hex::encode(cm0)),
                disclosure: None,
                expiry: Some(tx.expiry_height),
                coin: None,
            });
        }
        let spent: Vec<Hash32> = chosen.iter().map(|n| n.cm).collect();
        let txid = self.submit_kept(src, &tx, &spent, entries)?;
        Ok(Sent {
            txid,
            pay: cm0,
            change: cm1,
        })
    }

    /// One consolidation round: pairs spendable notes (largest first) and merges each
    /// pair in its own transaction, all in parallel. Returns the submitted txids.
    pub fn consolidate(
        &mut self,
        src: &impl ChainSource,
        fee: u64,
        max_txs: usize,
    ) -> Result<Vec<Hash32>> {
        self.consolidate_each(src, fee, max_txs, |_, _| {})
    }

    /// [`Self::consolidate`], telling `each(sent, of)` after every transaction it sends.
    fn consolidate_each(
        &mut self,
        src: &impl ChainSource,
        fee: u64,
        max_txs: usize,
        mut each: impl FnMut(usize, usize),
    ) -> Result<Vec<Hash32>> {
        let now = crate::now();
        let mut notes: Vec<OwnedNote> = self
            .state
            .notes
            .iter()
            .filter(|n| {
                n.position.is_some()
                    && n.spent_height.is_none()
                    && n.pending_spend.is_none()
                    && n.value > fee
                    && n.coin.is_none()
                    && !self.held_at(&n.cm, now)
            })
            .cloned()
            .collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.value));
        ensure!(notes.len() >= 2, "nothing to consolidate");
        let me = self.address();
        let of = (notes.len() / 2).min(max_txs);
        let mut ids = Vec::new();
        each(0, of);
        for pair in notes.chunks(2).take(max_txs) {
            if pair.len() < 2 {
                break;
            }
            ids.push(
                self.spend_notes(
                    src,
                    pair,
                    &me,
                    pair[0].value + pair[1].value - fee,
                    fee,
                    "consolidate",
                )?
                .txid,
            );
            each(ids.len(), of);
        }
        Ok(ids)
    }

    /// The merging a payment of `amount` at `fee` takes before it can be sent, by the
    /// notes of now: how many transactions each round makes. The same steps as
    /// [`Self::send_auto`] takes (the largest notes first, [`MERGE_TXS`] a round); empty
    /// when the payment can be sent at once, or cannot be made at all.
    pub fn merge_plan(&self, amount: u64, fee: u64) -> Vec<usize> {
        let now = crate::now();
        let mut v: Vec<u64> = self
            .state
            .notes
            .iter()
            .filter(|n| {
                n.position.is_some()
                    && n.spent_height.is_none()
                    && n.pending_spend.is_none()
                    && n.coin.is_none()
                    && !self.held_at(&n.cm, now)
            })
            .map(|n| n.value)
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        let need = amount.saturating_add(fee);
        let mut plan = Vec::new();
        for _ in 1..MERGE_ROUNDS {
            let total = v.iter().fold(0u64, |a, x| a.saturating_add(*x));
            let two = v.iter().take(2).fold(0u64, |a, x| a.saturating_add(*x));
            if total < need || two >= need {
                break;
            }
            // Notes not worth a fee are left where they are (`consolidate`).
            let worth = v.iter().take_while(|x| **x > fee).count();
            let pairs = (worth / 2).min(MERGE_TXS);
            if pairs == 0 {
                break;
            }
            let mut next: Vec<u64> = v[..2 * pairs]
                .chunks(2)
                .map(|p| p[0].saturating_add(p[1]).saturating_sub(fee))
                .collect();
            next.extend_from_slice(&v[2 * pairs..]);
            next.sort_unstable_by(|a, b| b.cmp(a));
            v = next;
            plan.push(pairs);
        }
        plan
    }

    /// Sends, first merging notes in parallel rounds when the payment needs more than
    /// two notes. Waits for each round to confirm (one block per round).
    /// [`Self::max_send`] says how much such a payment can carry.
    pub fn send_auto(
        &mut self,
        src: &impl ChainSource,
        to: &Address,
        amount: u64,
        fee: u64,
        memo: &str,
        status: impl FnMut(&SendProgress),
    ) -> Result<Hash32> {
        self.send_auto_limited(src, to, amount, (fee, usize::MAX), memo, status)
    }

    /// A confirmed per-transaction fee and an upper bound on paid merges.
    /// A changed source or a different set of spendable notes must never
    /// silently increase the cost the user reviewed.
    pub fn send_auto_limited(
        &mut self,
        src: &impl ChainSource,
        to: &Address,
        amount: u64,
        (fee, max_merges): (u64, usize),
        memo: &str,
        mut status: impl FnMut(&SendProgress),
    ) -> Result<Hash32> {
        // Merge transactions of earlier rounds, all in blocks by now.
        let mut done = 0usize;
        for round in 1..=MERGE_ROUNDS {
            self.sync(src, |_, _| {})?;
            if !self.needs_consolidation(amount, fee) {
                if round > 1 {
                    status(&SendProgress {
                        stage: SendProgress::SENDING,
                        round: round - 1,
                        rounds: round - 1,
                        total: done,
                        done,
                        ..Default::default()
                    });
                }
                return self.send(src, to, amount, fee, memo);
            }
            // What is still to come, by the notes as they are now (this round included).
            let plan = self.merge_plan(amount, fee);
            let ahead: usize = plan.iter().sum();
            let mut p = SendProgress {
                stage: SendProgress::MERGING,
                round,
                rounds: (round - 1 + plan.len()).max(round),
                total: done + ahead,
                done,
                round_txs: plan.first().copied().unwrap_or(0),
                ..Default::default()
            };
            let remaining = max_merges.saturating_sub(done);
            ensure!(
                remaining > 0 && ahead <= remaining,
                "fee plan changed, review the payment again"
            );
            let ids = self.consolidate_each(src, fee, MERGE_TXS.min(remaining), |sent, of| {
                p.round_txs = of;
                p.total = p.total.max(done + of);
                p.round_sent = sent;
                status(&p);
            })?;
            p.stage = SendProgress::WAITING;
            p.round_txs = ids.len();
            p.round_sent = ids.len();
            p.total = p.total.max(done + ids.len());
            status(&p);
            let sent: Vec<String> = ids.iter().map(hex::encode).collect();
            let start = std::time::Instant::now();
            loop {
                std::thread::sleep(MERGE_POLL);
                self.sync(src, |_, _| {})?;
                let in_blocks = self
                    .state
                    .history
                    .iter()
                    .filter(|h| h.height.is_some() && sent.contains(&h.txid))
                    .count();
                if in_blocks != p.round_done {
                    p.round_done = in_blocks;
                    p.done = done + in_blocks;
                    status(&p);
                }
                if self.balance().pending == 0 {
                    break;
                }
                if start.elapsed() > std::time::Duration::from_secs(1800) {
                    bail!("consolidation did not confirm within 30 minutes");
                }
            }
            done += ids.len();
        }
        bail!("too many consolidation rounds")
    }

    /// The most GNR that [`Self::send_auto`] can send in one payment at `fee` a
    /// transaction. A transfer spends two notes, so many notes are first merged, two at a
    /// time, and every merge pays the fee: this follows the rounds `send_auto` makes (the
    /// largest notes first, [`MERGE_TXS`] merges a round) and returns what the two largest
    /// notes hold when it would stop, less the fee of the payment itself. Notes not worth
    /// a fee are left where they are, as [`Self::consolidate`] leaves them; notes set
    /// aside or already being spent do not count. 0 when nothing can be sent.
    pub fn max_send(&self, fee: u64) -> u64 {
        let now = crate::now();
        let mut v: Vec<u64> = self
            .state
            .notes
            .iter()
            .filter(|n| {
                n.position.is_some()
                    && n.spent_height.is_none()
                    && n.pending_spend.is_none()
                    && n.value > fee
                    && n.coin.is_none()
                    && !self.held_at(&n.cm, now)
            })
            .map(|n| n.value)
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        // The payment is tried at the start of each round, so the last round merges nothing.
        for _ in 1..MERGE_ROUNDS {
            if v.len() <= 2 {
                break;
            }
            let pairs = (v.len() / 2).min(MERGE_TXS);
            let mut next: Vec<u64> = v[..2 * pairs]
                .chunks(2)
                .map(|p| p[0].saturating_add(p[1]).saturating_sub(fee))
                .collect();
            next.extend_from_slice(&v[2 * pairs..]);
            next.sort_unstable_by(|a, b| b.cmp(a));
            v = next;
        }
        v.iter()
            .take(2)
            .fold(0u64, |a, x| a.saturating_add(*x))
            .saturating_sub(fee)
    }

    /// Whether a payment of `amount + fee` needs consolidation first.
    pub fn needs_consolidation(&self, amount: u64, fee: u64) -> bool {
        let now = crate::now();
        let mut v: Vec<u64> = self
            .state
            .notes
            .iter()
            .filter(|n| {
                n.position.is_some()
                    && n.spent_height.is_none()
                    && n.pending_spend.is_none()
                    && n.coin.is_none()
                    && !self.held_at(&n.cm, now)
            })
            .map(|n| n.value)
            .collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        let need = amount.saturating_add(fee);
        let total: u64 = v.iter().sum();
        total >= need && v.iter().take(2).sum::<u64>() < need
    }

    /// Clears pending spends that never confirmed (expired or dropped).
    pub fn reset_pending(&mut self) -> Result<()> {
        for n in self.state.notes.iter_mut() {
            n.pending_spend = None;
            n.pending_expiry = None;
        }
        for l in self.state.locks.iter_mut() {
            l.pending_spend = None;
        }
        self.state.unconfirmed.clear();
        self.save()
    }

    /// Undoes a transaction of this wallet that every node refused after the wallet had
    /// recorded it as sent (a source that submits later, as the browser extension's does):
    /// what [`Wallet::submit_kept`] undoes for a refusal it sees at once. The notes, lock
    /// notes and vault coins it would have spent are free again; its kept copy, its history
    /// entries, and the vaults, swap locks and holds of the notes it would have created
    /// (none of them in a block) are gone. Nothing else in the wallet changes.
    pub fn undo_refused(&mut self, tx: &Transaction) -> Result<()> {
        let id = hex::encode(tx.txid());
        let outs: Vec<Hash32> = tx.all_outputs().iter().map(|o| o.cm).collect();
        let out_hex: Vec<String> = outs.iter().map(hex::encode).collect();
        for n in self.state.notes.iter_mut() {
            if n.spent_height.is_none() && n.pending_spend.as_deref() == Some(id.as_str()) {
                n.pending_spend = None;
                n.pending_expiry = None;
            }
        }
        for l in self.state.locks.iter_mut() {
            if l.pending_spend.as_deref() == Some(id.as_str()) {
                l.pending_spend = None;
            }
        }
        self.state
            .locks
            .retain(|l| !(l.height.is_none() && outs.contains(&l.cm)));
        for c in self.state.vaults.coins.iter_mut() {
            if c.pending_spend.as_deref() == Some(id.as_str()) {
                c.pending_spend = None;
                c.pending_expiry = None;
            }
        }
        for v in self.state.vaults.list.iter_mut() {
            if v.pending_spend.as_deref() == Some(id.as_str()) {
                v.pending_spend = None;
                v.pending_expiry = None;
            }
        }
        self.state
            .vaults
            .list
            .retain(|v| !(v.height.is_none() && outs.contains(&v.cm)));
        self.state.holds.retain(|h| !outs.contains(&h.cm));
        self.state.unconfirmed.retain(|u| u.txid != id);
        self.state.history.retain(|h| {
            h.txid != id
                && !(h.height.is_none()
                    && h.txid
                        .strip_prefix("self:")
                        .is_some_and(|cm| out_hex.iter().any(|o| o == cm)))
        });
        self.save()
    }
}

/// Fee for one transfer at `per_kb` krypton per KB of transaction (never below the relay
/// floor). Fees are a market: wallets take `per_kb` from the node's estimate.
pub fn transfer_fee(per_kb: u64) -> u64 {
    use krypton_core::params::{FEE_ESTIMATE_KB, MIN_FEE_PER_KB};
    per_kb.max(MIN_FEE_PER_KB).saturating_mul(FEE_ESTIMATE_KB)
}

/// The lowest fee a transfer can carry and still be relayed.
pub const MIN_FEE: u64 =
    krypton_core::params::MIN_FEE_PER_KB * krypton_core::params::FEE_ESTIMATE_KB;

/// Fee when no estimate is available: twice the floor (about 0.000026 GNR).
pub const DEFAULT_FEE: u64 = 2 * MIN_FEE;

/// A fee above this (0.1 GNR) is refused as a likely typo.
pub const MAX_FEE: u64 = 10_000_000;

/// How far a payment that merges notes first has come ([`Wallet::send_auto`] tells as it
/// goes). A transfer spends two notes, so a payment from many small notes (every mining
/// payout is one) first merges them, two at a time, round after round.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SendProgress {
    /// What happens now: [`Self::MERGING`], [`Self::WAITING`] or [`Self::SENDING`].
    pub stage: &'static str,
    /// The round of merging (from 1), and how many rounds the payment takes by the notes
    /// of now.
    pub round: usize,
    pub rounds: usize,
    /// Merge transactions of the whole payment: how many it takes, and how many are in a
    /// block.
    pub total: usize,
    pub done: usize,
    /// This round: its transactions, how many were sent, how many are in a block.
    pub round_txs: usize,
    pub round_sent: usize,
    pub round_done: usize,
}

impl SendProgress {
    /// Merge transactions are proven and sent, one after another.
    pub const MERGING: &'static str = "merging";
    /// They are sent and wait for their block.
    pub const WAITING: &'static str = "waiting";
    /// Everything is merged: the payment itself is proven and sent.
    pub const SENDING: &'static str = "sending";

    /// Merge transactions that are not in a block yet.
    pub fn left(&self) -> usize {
        self.total.saturating_sub(self.done)
    }

    /// The same in one sentence (the command-line wallet prints it).
    pub fn text(&self) -> String {
        match self.stage {
            Self::MERGING => format!(
                "Preparing the payment, step {} of {}: the coins are in many small notes, so they are merged first ({} of {} transactions sent). The payment follows by itself; keep the wallet open.",
                self.round, self.rounds, self.round_sent, self.round_txs
            ),
            Self::WAITING => format!(
                "Preparing the payment, step {} of {}: {} merge transactions wait for the next block ({} of them are in a block). The payment follows by itself; keep the wallet open.",
                self.round, self.rounds, self.round_txs, self.round_done
            ),
            _ => "The coins are merged: proving and sending the payment itself.".into(),
        }
    }
}

/// How often [`Wallet::send_auto`] looks whether its merges are in a block.
#[cfg(not(test))]
const MERGE_POLL: std::time::Duration = std::time::Duration::from_secs(3);
#[cfg(test)]
const MERGE_POLL: std::time::Duration = std::time::Duration::from_millis(20);

/// Merges one round of [`Wallet::send_auto`] makes at most (each its own transaction).
const MERGE_TXS: usize = 64;
/// Rounds [`Wallet::send_auto`] goes through before it gives up.
const MERGE_ROUNDS: usize = 16;

#[cfg(test)]
mod memory_tests;
#[cfg(test)]
mod tests;
