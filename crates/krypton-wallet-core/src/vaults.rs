//! Vaults (`docs/spec/vaults.md`): GNR put away in lock notes, the notes of atomic swaps,
//! with no change to the chain.
//!
//! A vault is a lock note this wallet funds. Consensus fixes where its two spends pay: the
//! claim (with the secret, only before the refund height) and the refund (from the refund
//! height on). The kinds differ in who knows the secret and whom each spend pays:
//!
//! * **time vault**: the claim's hash has no known preimage, so nothing moves before the
//!   refund height; the refund pays this wallet, or its vault wallet (below);
//! * **early withdrawal** (a time vault with a vault word): the claim's secret derives from
//!   the word, so the vault opens early only with it;
//! * **scheduled transfer** and **inheritance**: the refund pays a recipient from the refund
//!   height on; until then this wallet can cancel, claiming back to itself. An inheritance
//!   is renewed by cancelling and locking again.
//!
//! A vault word moves every spend of the owner's into the **vault wallet** of that word: a
//! spending key derived from the seed and the word stretched by Argon2id. Whoever has the
//! 24 words (or the wallet file and its password) but not the word cannot spend there.
//!
//! Every key, secret and output derives from the wallet seed and the vault's number (and
//! the word), and the change note of the transaction that locks carries the terms, so a
//! wallet restored from its 24 words finds every vault again.

use super::*;
use crate::swap::{SpendHelp, build_lock_spend};
use krypton_core::address::{COIN_AT, base32_decode, base32_encode, encrypt_note_for};
use krypton_core::lock::{HexCm, LockMode, LockTerms, sha256};
use krypton_core::types::MEMO_LEN;
use krypton_crypto::hash::{tagged, tagged_parts};
use krypton_crypto::kdf::{Argon2Params, argon2id, derive};
use krypton_crypto::rescue::SpendKeys;
use krypton_crypto::{aead, kem};

/// A vault step that failed for a reason of the moment, not of the step (the chain moved
/// on under it): the wallet's background round tries it again without waiting longer.
#[derive(Debug)]
pub struct Retry(pub &'static str);
impl std::fmt::Display for Retry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Retry {}
pub const ROOT_MOVED: &str = "the node's tree root differs from our verified chain; sync and retry";
pub const SPENT_MEANWHILE: &str = "this vault was spent meanwhile";
/// Memo of the change note of a vault's lock (the owner's copy of the terms).
const OWNER_TAG: &[u8; 4] = b"GKV1";
/// Memo of the lock note of a transfer or inheritance (the recipient's copy).
const SHARE_TAG: &[u8; 4] = b"GKVR";
const CODE_PREFIX: &str = "gkv1";
// Both memos keep the byte at `COIN_AT` zero, so they never read as a coin note.
const _: () = assert!(COIN_AT == 110 && MEMO_LEN == 128);

/// The longest a vault may last: about ten years of blocks.
pub const MAX_BLOCKS: u64 = 10 * 525_600;
/// Fee of a vault's own claim or refund, fixed when it is locked and paid out of it: fifty
/// times today's usual fee (0.00128 GNR), so a spend years later still finds a block.
pub const SPEND_FEE: u64 = 50 * DEFAULT_FEE;
/// The least a vault holds (0.01 GNR).
pub const MIN_VALUE: u64 = 1_000_000;
const WORD_MAX_CHARS: usize = 200;
/// Open vaults for this wallet from others that are followed at most.
#[cfg(not(test))]
const MAX_INCOMING: usize = 512;
#[cfg(test)]
const MAX_INCOMING: usize = 4;
/// [`MAX_INCOMING`]; a debug build (never a release) takes a smaller one from
/// `KRYPTON_VAULT_MAX_INCOMING`, to try a flood on a live devnet.
fn max_incoming() -> usize {
    #[cfg(all(debug_assertions, not(test)))]
    if let Some(n) = std::env::var("KRYPTON_VAULT_MAX_INCOMING")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
    {
        return n.clamp(1, MAX_INCOMING);
    }
    MAX_INCOMING
}
/// Vaults for this wallet pushed out of the open list that are kept, dormant; past this
/// many a newcomer is refused (and recorded, [`MAX_REFUSED`]), never an open one dropped.
#[cfg(not(test))]
const MAX_DORMANT: usize = 2_048;
#[cfg(test)]
const MAX_DORMANT: usize = 3;
/// Refused lock notes for this wallet that are recorded, to be taken in later.
#[cfg(not(test))]
const MAX_REFUSED: usize = 4_096;
#[cfg(test)]
const MAX_REFUSED: usize = 2;
/// Refused lock notes looked at again in one sync (each is a block from a node).
const REEXAMINE_A_SYNC: usize = 32;
/// Closed vaults that are not this wallet's own that are kept (the newest).
const MAX_CLOSED: usize = 256;
/// Removed vaults kept to be restored (the newest).
const MAX_REMOVED: usize = 256;
/// Blocks after it closed that a vault for this wallet that its owner cancelled is kept
/// (nothing of it was for this wallet); a deeper reorganisation finds it again only in a
/// rescan.
const DROP_CANCELLED_AFTER: u64 = 30;

#[cfg(test)]
thread_local! {
    /// The number the next vault of this thread draws (tests of two devices that drew
    /// the same one).
    static FORCE_INDEX: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}
const LABEL_MAX: usize = 60;

/// The shortest a vault may last: an hour (ten blocks on devnet, for tests).
pub fn min_blocks(n: Network) -> u64 {
    if n == Network::Devnet { 10 } else { 60 }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VaultKind {
    Time,
    Transfer,
    Inheritance,
}

impl VaultKind {
    fn byte(self) -> u8 {
        match self {
            Self::Time => 1,
            Self::Transfer => 2,
            Self::Inheritance => 3,
        }
    }
    fn from_byte(b: u8) -> Option<Self> {
        match b {
            1 => Some(Self::Time),
            2 => Some(Self::Transfer),
            3 => Some(Self::Inheritance),
            _ => None,
        }
    }
    fn text(self) -> &'static str {
        match self {
            Self::Time => "time vault",
            Self::Transfer => "scheduled transfer",
            Self::Inheritance => "inheritance",
        }
    }
}

const FLAG_WORD: u8 = 0x10;
const FLAG_EARLY: u8 = 0x20;

fn kind_byte(kind: VaultKind, word: bool, early: bool) -> u8 {
    kind.byte() | if word { FLAG_WORD } else { 0 } | if early { FLAG_EARLY } else { 0 }
}

fn read_kind(b: u8) -> Option<(VaultKind, bool, bool)> {
    let kind = VaultKind::from_byte(b & 0x0f)?;
    if b & 0xf0 & !(FLAG_WORD | FLAG_EARLY) != 0 {
        return None;
    }
    let (word, early) = (b & FLAG_WORD != 0, b & FLAG_EARLY != 0);
    (!early || (word && kind == VaultKind::Time)).then_some((kind, word, early))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VaultRole {
    /// This wallet locked it.
    Owner,
    /// It pays this wallet at its date (a transfer or an inheritance).
    Recipient,
    /// Someone else's, from a code: this wallet can send its refund for the recipient.
    Helper,
}

/// Which spend took a vault, as its outputs showed.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VaultPath {
    Claim,
    Refund,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Vault {
    pub role: VaultRole,
    pub kind: VaultKind,
    /// A vault word protects it: the owner's spends pay the vault wallet of that word.
    #[serde(default)]
    pub word: bool,
    /// A time vault that the word opens before its date.
    #[serde(default)]
    pub early: bool,
    pub index: u32,
    /// The first vault of an inheritance and its renewals (its own index otherwise).
    pub plan: u32,
    pub terms: LockTerms,
    pub value: u64,
    /// Fee of the vault's claim or refund, out of `value`.
    pub fee: u64,
    #[serde(with = "hex::serde")]
    pub cm: Hash32,
    /// Owner tags the claim and the refund pay (the claim's is unknown to a recipient).
    #[serde(with = "hex::serde")]
    pub claim_to: Hash32,
    #[serde(with = "hex::serde")]
    pub refund_to: Hash32,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub position: Option<u64>,
    #[serde(default)]
    pub spent_height: Option<u64>,
    #[serde(default)]
    pub pending_spend: Option<String>,
    #[serde(default)]
    pub pending_expiry: Option<u64>,
    #[serde(default)]
    pub path: Option<VaultPath>,
    /// The recipient's full address. A wallet restored from its phrase has only its owner
    /// tag (`refund_to`) until the address is given again.
    #[serde(default)]
    pub recipient: Option<String>,
    /// What sends the refund for a recipient or a helper.
    #[serde(default)]
    pub help: Option<SpendHelp>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub created: u64,
    /// The block the locking transaction expires after, while it is not in one.
    #[serde(default)]
    pub expiry: Option<u64>,
    /// Blocks an inheritance locks for when it is renewed.
    #[serde(default)]
    pub period: Option<u64>,
    /// Cancelled to be renewed: locked again once the cancel is in a block.
    #[serde(default)]
    pub renew: bool,
    /// The vault that renewed this one.
    #[serde(default)]
    pub next: Option<String>,
    /// Handed to a node that sends its refund at the date.
    #[serde(default)]
    pub watched: bool,
    /// Never handed to nodes (they would learn the recipient's address and the amount).
    #[serde(default)]
    pub keep_private: bool,
    /// Known from a code, not from the chain: its position is the code's.
    #[serde(default)]
    pub imported: bool,
    /// The lock note's nullifier (hex), once its position is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nf: Option<String>,
    /// How its secrets and outputs derive ([`DERIVATION`]; 0 for vaults made before).
    #[serde(default)]
    pub derivation: u8,
    /// The last block the locking transaction could be mined in (kept through a reorg).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_expiry: Option<u64>,
    /// A vault for this wallet kept but not followed now: more valuable ones fill the list
    /// of open ones ([`MAX_INCOMING`]). It is followed again when one of them closes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dormant: bool,
}

impl Vault {
    pub fn id(&self) -> String {
        hex::encode(self.cm)
    }
    pub fn is_open(&self) -> bool {
        self.spent_height.is_none()
    }
    pub(crate) fn seq(&self) -> Seq {
        Seq {
            index: self.index,
            refund_height: self.terms.refund_height,
            value: self.value,
            derivation: self.derivation,
        }
    }
    /// The lock note's nullifier, if its position is known.
    pub fn lock_nf(&self) -> Option<Hash32> {
        let p = self.position?;
        match self.nf.as_deref().and_then(|s| hex::decode(s).ok()) {
            Some(b) => b.try_into().ok(),
            None => Some(self.terms.nullifier(p)),
        }
    }
}

/// A note in a vault wallet: what a word vault's claim or refund paid.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultCoin {
    #[serde(with = "hex::serde")]
    pub cm: Hash32,
    #[serde(with = "hex::serde")]
    pub owner: Hash32,
    pub value: u64,
    #[serde(with = "hex::serde")]
    pub rcm: [u8; 32],
    pub height: u64,
    #[serde(default)]
    pub position: Option<u64>,
    #[serde(default)]
    pub spent_height: Option<u64>,
    #[serde(default)]
    pub pending_spend: Option<String>,
    #[serde(default)]
    pub pending_expiry: Option<u64>,
    /// Its nullifier, once the word was given (only then can it be told spent).
    #[serde(default)]
    pub nf: Option<String>,
    /// The vault it came from.
    pub from: String,
}

/// A vault wallet whose word was given once: its owner tag and nullifier key, which show
/// when its notes are spent and cannot spend them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WordSeen {
    #[serde(with = "hex::serde")]
    pub owner: Hash32,
    #[serde(with = "hex::serde")]
    pub nk: [u8; 32],
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultState {
    #[serde(default)]
    pub list: Vec<Vault>,
    #[serde(default)]
    pub coins: Vec<VaultCoin>,
    #[serde(default)]
    pub words: Vec<WordSeen>,
    /// Lock notes of vaults for this wallet that the user removed (hex commitments).
    #[serde(default)]
    pub ignored: Vec<String>,
    /// The vaults the user removed, to be restored ([`MAX_REMOVED`], the oldest go first).
    #[serde(default)]
    pub removed: Vec<Vault>,
    /// Lock notes for this wallet refused while the open and the dormant lists were full
    /// ([`MAX_REFUSED`]): taken in from their blocks once there is room.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<Refused>,
    /// The lowest block with a lock note for this wallet that was refused and could not
    /// even be recorded: every block from there is looked at again once there is room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed_from: Option<u64>,
    /// Changes of the list that the index does not see by its length (positions known).
    #[serde(skip)]
    edits: u64,
    #[serde(skip)]
    index: Option<VaultIndex>,
}

/// A lock note for this wallet that was refused: where it is, and whether it was spent
/// since (its nullifier is followed like a vault's).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Refused {
    #[serde(with = "hex::serde")]
    pub cm: Hash32,
    pub height: u64,
    pub pos: u64,
    #[serde(with = "hex::serde")]
    pub nf: Hash32,
    pub value: u64,
    pub refund_height: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent_height: Option<u64>,
}

/// Where each vault is in the list, by its lock note's commitment and by its nullifier
/// (and each refused lock note by its nullifier): what each output and nullifier of a
/// block is checked against, so that a block costs the same however many there are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct VaultIndex {
    len: usize,
    refused: usize,
    edits: u64,
    by_cm: std::collections::HashMap<Hash32, usize>,
    by_nf: std::collections::HashMap<Hash32, usize>,
    refused_nf: std::collections::HashMap<Hash32, usize>,
}

impl VaultState {
    /// The index, rebuilt when the list changed.
    fn index(&mut self) -> &VaultIndex {
        let fresh = self.index.as_ref().is_some_and(|i| {
            i.len == self.list.len() && i.refused == self.refused.len() && i.edits == self.edits
        });
        if !fresh {
            let mut i = VaultIndex {
                len: self.list.len(),
                refused: self.refused.len(),
                edits: self.edits,
                ..Default::default()
            };
            for (k, v) in self.list.iter().enumerate() {
                i.by_cm.insert(v.cm, k);
                if let Some(nf) = v.lock_nf() {
                    i.by_nf.insert(nf, k);
                }
            }
            for (k, r) in self.refused.iter().enumerate() {
                i.refused_nf.insert(r.nf, k);
            }
            self.index = Some(i);
        }
        self.index.as_ref().expect("built")
    }

    /// The list changed in a way its length does not show.
    fn touch(&mut self) {
        self.edits = self.edits.wrapping_add(1);
    }

    fn by_cm(&mut self, cm: &Hash32) -> Option<usize> {
        let k = *self.index().by_cm.get(cm)?;
        (self.list.get(k)?.cm == *cm).then_some(k)
    }

    fn by_nf(&mut self, nf: &Hash32) -> Option<usize> {
        let k = *self.index().by_nf.get(nf)?;
        (self.list.get(k)?.lock_nf() == Some(*nf)).then_some(k)
    }

    fn refused_by_nf(&mut self, nf: &Hash32) -> Option<usize> {
        let k = *self.index().refused_nf.get(nf)?;
        (self.refused.get(k)?.nf == *nf).then_some(k)
    }

    /// Open vaults for this wallet that are followed (not dormant, not from a code).
    fn followed(&self) -> usize {
        self.list
            .iter()
            .filter(|v| v.role == VaultRole::Recipient && v.is_open() && !v.imported && !v.dormant)
            .count()
    }

    fn dormant(&self) -> usize {
        self.list
            .iter()
            .filter(|v| v.dormant && v.is_open())
            .count()
    }

    /// Whether one more vault for this wallet would be taken in.
    fn has_room(&self) -> bool {
        self.followed() < max_incoming() || self.dormant() < MAX_DORMANT
    }

    /// Records a refused lock note; when [`MAX_REFUSED`] are recorded, one of them that was
    /// spent makes room, or else every block from this one is looked at again later.
    fn refuse(&mut self, r: Refused) {
        if self.refused.iter().any(|x| x.cm == r.cm) {
            return;
        }
        if self.refused.len() >= MAX_REFUSED {
            let spent = (0..self.refused.len())
                .filter(|&k| self.refused[k].spent_height.is_some())
                .min_by_key(|&k| self.refused[k].height);
            match spent {
                Some(k) => {
                    self.refused.remove(k);
                }
                None => {
                    self.missed_from = Some(self.missed_from.map_or(r.height, |m| m.min(r.height)));
                    return;
                }
            }
        }
        self.refused.push(r);
        self.touch();
    }

    /// Dormant vaults whose lock is still unspent are followed again, the most valuable
    /// first, while there is room among the open ones.
    fn wake(&mut self) {
        let mut room = max_incoming().saturating_sub(self.followed());
        while room > 0 {
            let Some(k) = (0..self.list.len())
                .filter(|&k| self.list[k].dormant && self.list[k].is_open())
                .max_by_key(|&k| self.list[k].value)
            else {
                break;
            };
            self.list[k].dormant = false;
            room -= 1;
        }
    }
}

/// The keys of a vault word: the word stretched with Argon2id (salted with the wallet
/// seed) and the bytes the vault wallet's spending key is made from. Never stored, and
/// wiped when dropped; the spending key itself is rebuilt only for the moment a proof
/// needs it.
#[derive(zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct WordKey {
    k: [u8; 32],
    sk: [u8; 32],
    owner: Hash32,
    nk: [u8; 32],
}

impl WordKey {
    /// Owner tag of the vault wallet of this word.
    pub fn owner(&self) -> Hash32 {
        self.owner
    }
    fn spend(&self) -> SpendKeys {
        SpendKeys::from_sk(digest_from_uniform(&self.sk))
    }
    fn secret(&self, s: &Seq) -> [u8; 32] {
        tagged_parts("Genoryn/vault/early", &[&self.k[..], &s.bytes()])
    }
}

/// What a vault word must be, said whenever one is not.
const WORD_RULE: &str = "use six or more different words from the word list, like the suggestion";

/// A vault word has at least this many words of the BIP-39 English list.
pub const WORD_MIN_WORDS: usize = 6;

/// A vault word as it is used: ASCII letters in lower case, words separated by single
/// spaces. Anything else (digits, symbols, letters outside ASCII) is refused, so the same
/// word typed anywhere gives the same key. No other copy of it is made.
pub fn normalize_word(word: &str) -> Result<Zeroizing<String>> {
    let mut w = Zeroizing::new(String::with_capacity(word.len()));
    for t in word.split_ascii_whitespace() {
        if !w.is_empty() {
            w.push(' ');
        }
        for c in t.chars() {
            ensure!(c.is_ascii_alphabetic(), WORD_RULE);
            w.push(c.to_ascii_lowercase());
        }
    }
    ensure!(!w.is_empty(), "enter the vault word");
    ensure!(
        w.len() <= WORD_MAX_CHARS,
        "a vault word has at most {WORD_MAX_CHARS} characters"
    );
    Ok(w)
}

/// Why a new vault word may not be used, or `None`. A vault word is at least
/// [`WORD_MIN_WORDS`] words of the BIP-39 English list, all different, and never three
/// neighbours of the list in a row (either way): six such words chosen at random, as the
/// wallet suggests, are 66 bits; a sentence or a run of the list is far less. This looks
/// at the word alone (the public strength check runs on it).
pub fn word_problem(word: &str) -> Option<&'static str> {
    let w = match normalize_word(word) {
        Ok(w) => w,
        Err(_) if word.trim().is_empty() => return Some("enter the vault word"),
        Err(_) => return Some(WORD_RULE),
    };
    let mut at: Zeroizing<Vec<i64>> = Zeroizing::new(Vec::with_capacity(WORD_MIN_WORDS));
    for t in w.split(' ') {
        match bip39::Language::English.find_word(t) {
            Some(i) => at.push(i as i64),
            None => return Some(WORD_RULE),
        }
    }
    let mut distinct: Zeroizing<Vec<i64>> = Zeroizing::new(at.to_vec());
    distinct.sort_unstable();
    distinct.dedup();
    // Words read off the list in order: three neighbours in a row, all of them in list
    // order (forwards or backwards, which any progression is), or all close together.
    let run = at
        .windows(3)
        .any(|x| (x[1] - x[0]).abs() == 1 && x[2] - x[1] == x[1] - x[0]);
    let sorted = at.windows(2).all(|x| x[0] < x[1]) || at.windows(2).all(|x| x[0] > x[1]);
    let close = distinct
        .last()
        .zip(distinct.first())
        .is_some_and(|(h, l)| h - l < 64);
    if at.len() < WORD_MIN_WORDS || distinct.len() != at.len() || run || sorted || close {
        return Some(WORD_RULE);
    }
    None
}
/// Whether a new vault word may be used by this wallet: strong enough, and not made of
/// the recovery phrase's own words (whoever has them would try them first). The second
/// is said only as "choose another", and only where the password was given.
pub fn word_allowed(word: &str, phrase: &str) -> Result<()> {
    if let Some(p) = word_problem(word) {
        bail!("{p}");
    }
    let w = normalize_word(word)?;
    let used = phrase
        .split_whitespace()
        .map(|t| t.split('-').next().unwrap_or(t))
        .filter(|t| w.split(' ').any(|x| x.eq_ignore_ascii_case(t)))
        .count();
    ensure!(used < 2, "choose another vault word");
    Ok(())
}

/// A vault word of six random words of the BIP-39 list (66 bits).
pub fn suggest_word() -> Zeroizing<String> {
    let list = bip39::Language::English.word_list();
    loop {
        let w: Vec<&str> = (0..6)
            .map(|_| list[(rand_core::OsRng.next_u32() % 2048) as usize])
            .collect();
        let w = Zeroizing::new(w.join(" "));
        if word_problem(&w).is_none() {
            return w;
        }
    }
}
/// The two outputs a vault spend makes: the value less the fee, and a zero-value note.
fn pair(owner: Digest, value: u64, fee: u64, r: [Digest; 2]) -> [OutputWitness; 2] {
    [
        OutputWitness {
            owner,
            value: value - fee,
            rcm: r[0],
        },
        OutputWitness {
            owner,
            value: 0,
            rcm: r[1],
        },
    ]
}

fn cms(o: &[OutputWitness; 2]) -> [HexCm; 2] {
    [0, 1].map(|i| HexCm(digest_to_bytes(&o[i].commitment())))
}

/// The fee a vault for this wallet (or from a code) may fix for its spend: today's relay
/// floor and the wallet's fee limit, written here as numbers so that a later release that
/// changes those limits still follows the vaults made under these.
pub const VAULT_FEE_FLOOR: u64 = 1_280;
pub const VAULT_FEE_CEIL: u64 = 10_000_000;

/// Whether a vault someone else made can be paid as it says: a fee within the pinned
/// bounds, at least the smallest vault, and two distinct claim outputs.
fn sane_foreign(value: u64, fee: u64, claim: &[HexCm; 2]) -> bool {
    (VAULT_FEE_FLOOR..=VAULT_FEE_CEIL).contains(&fee)
        && value >= MIN_VALUE
        && value > fee
        && claim[0] != claim[1]
}

/// The derivation new vaults use: 1 from the second review on (0 before).
pub const DERIVATION: u8 = 1;

/// What a vault's secrets and outputs derive from, next to the seed: its number, and from
/// derivation 1 on also its refund height and value. Two copies of a wallet (two
/// computers, a restore) that draw the same number then still make other outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seq {
    pub index: u32,
    pub refund_height: u64,
    pub value: u64,
    pub derivation: u8,
}

impl Seq {
    fn bytes(&self) -> Vec<u8> {
        let mut b = self.index.to_le_bytes().to_vec();
        if self.derivation >= 1 {
            b.extend_from_slice(&self.refund_height.to_le_bytes());
            b.extend_from_slice(&self.value.to_le_bytes());
        }
        b
    }
}

fn share_rcm(tk: &Digest, s: &Seq, j: u8) -> Digest {
    digest_from_uniform(&tagged_parts(
        "Genoryn/vault/share-rcm",
        &[&digest_to_bytes(tk), &s.bytes(), &[j]],
    ))
}

/// Encrypts a note to `kem` under the commitment `cm`. A transfer's lock note carries the
/// key of the recipient's outputs where a note carries its randomness, so it cannot use
/// [`encrypt_note_for`] (which commits to that field).
fn seal_note(kem: &kem::PublicKey, cm: &Hash32, plain: &NotePlain) -> Result<Vec<u8>> {
    let (mut ct, ss) =
        kem::encapsulate(kem).map_err(|_| anyhow::anyhow!("encapsulation failed"))?;
    let nonce: [u8; 24] = tagged("Krypton/note-nonce", cm)[..24]
        .try_into()
        .expect("24");
    ct.extend_from_slice(&aead::seal(&ss, &nonce, cm, &plain.to_bytes()));
    ensure!(ct.len() == NOTE_CIPHERTEXT_LEN, "note ciphertext length");
    Ok(ct)
}

fn u32_at(m: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(m[i..i + 4].try_into().expect("4"))
}
fn u64_at(m: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(m[i..i + 8].try_into().expect("8"))
}
fn h32_at(m: &[u8], i: usize) -> [u8; 32] {
    m[i..i + 32].try_into().expect("32")
}

/// The terms as the owner keeps them, in the change note of the lock's transaction:
///
/// `tag 0..4 | hash 4..36 | claim_to 36..68 | refund_to 68..100 | kind 100 | index 101..105 |
/// fee 105..109 | derivation 109 | 0 110 | refund height 111..115 | value 115..123 |
/// plan 123..127 | nodes 127`
///
/// `nodes`: 1 if the vault may be handed to nodes, 2 if it is kept from them, 0 in memos
/// before that flag (read as kept from them).
#[derive(Clone, Debug, PartialEq, Eq)]
struct OwnerMemo {
    kind: VaultKind,
    word: bool,
    early: bool,
    index: u32,
    plan: u32,
    fee: u32,
    refund_height: u32,
    value: u64,
    hash: [u8; 32],
    claim_to: Hash32,
    refund_to: Hash32,
    /// Whether nodes may be given it; `None` when the memo does not say.
    share: Option<bool>,
    derivation: u8,
}

fn owner_memo(o: &OwnerMemo) -> [u8; MEMO_LEN] {
    let mut m = [0u8; MEMO_LEN];
    m[..4].copy_from_slice(OWNER_TAG);
    m[4..36].copy_from_slice(&o.hash);
    m[36..68].copy_from_slice(&o.claim_to);
    m[68..100].copy_from_slice(&o.refund_to);
    m[100] = kind_byte(o.kind, o.word, o.early);
    m[101..105].copy_from_slice(&o.index.to_le_bytes());
    m[105..109].copy_from_slice(&o.fee.to_le_bytes());
    m[109] = o.derivation;
    m[111..115].copy_from_slice(&o.refund_height.to_le_bytes());
    m[115..123].copy_from_slice(&o.value.to_le_bytes());
    m[123..127].copy_from_slice(&o.plan.to_le_bytes());
    m[127] = match o.share {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    m
}

fn read_owner_memo(m: &[u8; MEMO_LEN]) -> Option<OwnerMemo> {
    if &m[..4] != OWNER_TAG || m[109] > DERIVATION || m[110] != 0 || m[127] > 2 {
        return None;
    }
    let (kind, word, early) = read_kind(m[100])?;
    Some(OwnerMemo {
        kind,
        word,
        early,
        index: u32_at(m, 101),
        plan: u32_at(m, 123),
        fee: u32_at(m, 105),
        refund_height: u32_at(m, 111),
        value: u64_at(m, 115),
        hash: h32_at(m, 4),
        claim_to: h32_at(m, 36),
        refund_to: h32_at(m, 68),
        share: match m[127] {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
        derivation: m[109],
    })
}

/// The first 12 bytes of a hash of a full address (owner tag and encryption key), which a
/// transfer's lock note carries: its recipient checks the lock was made for its own address.
fn address_tag(a: &Address) -> [u8; 12] {
    tagged("Genoryn/vault/recipient", &a.payload())[..12]
        .try_into()
        .expect("12")
}

/// The terms as the recipient learns them, in the lock note (the key of its own outputs
/// travels where a note's randomness does):
///
/// `tag 0..4 | hash 4..36 | claim outputs 36..100 | kind 100 | index 101..105 | fee 105..109 |
/// derivation 109 | 0 110 | refund height 111..115 | recipient's address tag 115..127 | 0`
///
/// Memos before the address tag have zeros there.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShareMemo {
    kind: VaultKind,
    index: u32,
    fee: u32,
    refund_height: u32,
    hash: [u8; 32],
    claim_outputs: [HexCm; 2],
    derivation: u8,
    to: Option<[u8; 12]>,
}

fn share_memo(s: &ShareMemo) -> [u8; MEMO_LEN] {
    let mut m = [0u8; MEMO_LEN];
    m[..4].copy_from_slice(SHARE_TAG);
    m[4..36].copy_from_slice(&s.hash);
    m[36..68].copy_from_slice(&s.claim_outputs[0].0);
    m[68..100].copy_from_slice(&s.claim_outputs[1].0);
    m[100] = kind_byte(s.kind, false, false);
    m[101..105].copy_from_slice(&s.index.to_le_bytes());
    m[105..109].copy_from_slice(&s.fee.to_le_bytes());
    m[109] = s.derivation;
    m[111..115].copy_from_slice(&s.refund_height.to_le_bytes());
    if let Some(t) = &s.to {
        m[115..127].copy_from_slice(t);
    }
    m
}

fn read_share_memo(m: &[u8; MEMO_LEN]) -> Option<ShareMemo> {
    if &m[..4] != SHARE_TAG || m[109] > DERIVATION || m[110] != 0 || m[127] != 0 {
        return None;
    }
    let (kind, _, _) = read_kind(m[100]).filter(|k| k.0 != VaultKind::Time && !k.1)?;
    let to: [u8; 12] = m[115..127].try_into().expect("12");
    Some(ShareMemo {
        kind,
        index: u32_at(m, 101),
        fee: u32_at(m, 105),
        refund_height: u32_at(m, 111),
        hash: h32_at(m, 4),
        claim_outputs: [HexCm(h32_at(m, 36)), HexCm(h32_at(m, 68))],
        derivation: m[109],
        to: (to != [0; 12]).then_some(to),
    })
}
/// What anyone needs to send a transfer's or an inheritance's refund once it is due: the
/// lock, and the help that opens the recipient's outputs. Its fields are those of a
/// swap watch (`krypton_swap::watch::Watch`), so a node that watches swaps takes it as one.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultCode {
    pub network: Network,
    pub terms: LockTerms,
    pub value: u64,
    pub pos: u64,
    pub refund: SpendHelp,
    #[serde(default)]
    pub kind: Option<VaultKind>,
}

impl VaultCode {
    pub fn encode(&self) -> String {
        format!(
            "{CODE_PREFIX}{}",
            base32_encode(&serde_json::to_vec(self).expect("json"))
        )
    }
    pub fn decode(s: &str) -> Result<Self> {
        let s: String = s.split_whitespace().collect();
        ensure!(s.len() <= 12_000, "this code is too long");
        let body = s
            .to_ascii_lowercase()
            .strip_prefix(CODE_PREFIX)
            .map(str::to_string)
            .context("this is not a vault code (they begin with gkv1)")?;
        let b = base32_decode(&body).context("this vault code is damaged")?;
        serde_json::from_slice(&b).context("this vault code is damaged")
    }
}

/// A vault to lock ([`Wallet::create_vault`]).
#[derive(Clone, Debug)]
pub struct VaultSpec {
    pub kind: VaultKind,
    pub early: bool,
    pub value: u64,
    pub refund_height: u64,
    /// Fee of the transaction that locks.
    pub fee: u64,
    /// Fee of the vault's own spend, out of `value` ([`SPEND_FEE`]).
    pub spend_fee: u64,
    pub recipient: Option<Address>,
    pub label: String,
    pub period: Option<u64>,
    pub keep_private: bool,
}

/// A vault's claim or refund with everything its proof needs, taken from the wallet.
#[derive(Clone, Debug)]
pub struct SpendJob {
    pub id: String,
    terms: LockTerms,
    value: u64,
    fee: u64,
    pos: u64,
    path: Vec<Digest>,
    root: Digest,
    mode: LockMode,
    help: SpendHelp,
    tip: u64,
    label: String,
    ours: bool,
}

impl SpendJob {
    /// The proven transaction (seconds of work; needs nothing of the wallet).
    pub fn prove(&self) -> Result<Transaction> {
        build_lock_spend(
            &self.terms,
            self.value,
            self.pos,
            self.path.clone(),
            self.root,
            self.mode.clone(),
            &self.help,
            self.tip,
            &self.label,
        )
    }
}

/// What pays for a new vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Funding {
    /// Free notes of this wallet.
    Notes,
    /// This note of this wallet (a cancelled inheritance being renewed).
    Note(Hash32),
    /// This note of a vault wallet, all of it (needs its word).
    Coin(Hash32),
}

const NEED_RECIPIENT: &str = "the recipient's full address is needed: this wallet was restored from its 24 words, which keep only a fingerprint of it. Give the address under the vault";

impl Wallet {
    pub fn vaults(&self) -> &VaultState {
        &self.state.vaults
    }

    pub fn vault(&self, id: &str) -> Option<&Vault> {
        self.state.vaults.list.iter().find(|v| v.id() == id)
    }

    fn vault_mut(&mut self, id: &str) -> Result<&mut Vault> {
        self.state
            .vaults
            .list
            .iter_mut()
            .find(|v| v.id() == id)
            .context("no such vault in this wallet")
    }

    fn vault_tag(&self, tag: &str, id: &[u8], n: &[u8]) -> [u8; 32] {
        tagged_parts(tag, &[&self.keys.swap_seed[..], id, n])
    }

    /// The keys of a vault word (Argon2id: about a second with [`Argon2Params::STRONG`]).
    pub fn vault_word(&self, word: &str, kdf: Argon2Params) -> Result<WordKey> {
        let w = normalize_word(word)?;
        let salt = tagged_parts("Genoryn/vault/word-salt", &[&self.keys.swap_seed[..]]);
        let k = argon2id(w.as_bytes(), &salt, kdf).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut m = Zeroizing::new(Vec::with_capacity(96));
        m.extend_from_slice(&k[..]);
        m.extend_from_slice(&self.keys.swap_seed[..]);
        let sk = derive::<32>(&m, "Genoryn/vault/spend");
        let spend = SpendKeys::from_sk(digest_from_uniform(&sk));
        Ok(WordKey {
            k: *k,
            sk: *sk,
            owner: digest_to_bytes(&spend.owner),
            nk: digest_to_bytes(&spend.nk),
        })
    }

    fn cancel_secret(&self, s: &Seq) -> [u8; 32] {
        self.vault_tag("Genoryn/vault/cancel", &s.bytes(), &[])
    }

    fn dead_hash(&self, s: &Seq) -> [u8; 32] {
        self.vault_tag("Genoryn/vault/no-claim", &s.bytes(), &[])
    }

    fn own_rcm(&self, s: &Seq, n: u8) -> Digest {
        digest_from_uniform(&self.vault_tag("Genoryn/vault/rcm", &s.bytes(), &[n]))
    }

    /// Key of the outputs a transfer or inheritance pays its recipient: the same for an
    /// inheritance and all its renewals.
    fn share_key(&self, plan: u32) -> Digest {
        digest_from_uniform(&self.vault_tag("Genoryn/vault/share", &plan.to_le_bytes(), &[]))
    }

    /// The outputs a spend of this wallet's vault pays.
    #[allow(clippy::too_many_arguments)]
    fn owner_outputs(
        &self,
        kind: VaultKind,
        s: &Seq,
        plan: u32,
        fee: u64,
        path: VaultPath,
        to: Digest,
    ) -> [OutputWitness; 2] {
        let r = match (path, kind) {
            (VaultPath::Claim, _) => [self.own_rcm(s, 0), self.own_rcm(s, 1)],
            (VaultPath::Refund, VaultKind::Time) => [self.own_rcm(s, 2), self.own_rcm(s, 3)],
            (VaultPath::Refund, _) => {
                let tk = self.share_key(plan);
                [share_rcm(&tk, s, 0), share_rcm(&tk, s, 1)]
            }
        };
        pair(to, s.value, fee, r)
    }

    /// The openings of what a spend of `v` pays, if this wallet knows them and they are
    /// exactly the outputs the terms fix.
    fn vault_outputs(&self, v: &Vault, path: VaultPath) -> Option<[OutputWitness; 2]> {
        let outs = match (v.role, path) {
            (VaultRole::Owner, _) => {
                let to = digest_from_bytes(match path {
                    VaultPath::Claim => &v.claim_to,
                    VaultPath::Refund => &v.refund_to,
                })
                .ok()?;
                self.owner_outputs(v.kind, &v.seq(), v.plan, v.fee, path, to)
            }
            (_, VaultPath::Refund) => self.help_of(v)?.open(v.value).ok()?,
            (_, VaultPath::Claim) => return None,
        };
        let pinned = match path {
            VaultPath::Claim => &v.terms.claim_outputs,
            VaultPath::Refund => &v.terms.refund_outputs,
        };
        (cms(&outs) == *pinned).then_some(outs)
    }

    /// The help a recipient's or helper's vault refunds with. A vault for this wallet pays
    /// this wallet's own full address (its record keeps only the randomness): whoever is
    /// handed that help encrypts the GNR to a key this wallet reads.
    fn help_of(&self, v: &Vault) -> Option<SpendHelp> {
        let mut h = v.help.clone()?;
        if v.role == VaultRole::Recipient {
            h.address = self.address().encode();
        }
        Some(h)
    }

    fn vault_help(&self, v: &Vault, path: VaultPath) -> Result<SpendHelp> {
        if v.role != VaultRole::Owner {
            ensure!(
                path == VaultPath::Refund,
                "only its owner can cancel a vault"
            );
            return self
                .help_of(v)
                .context("this vault has no help to send its refund");
        }
        let outs = self
            .vault_outputs(v, path)
            .context("this vault pays other outputs than this wallet's")?;
        let to = if path == VaultPath::Refund && v.kind != VaultKind::Time {
            let a = Address::decode(v.recipient.as_deref().context(NEED_RECIPIENT)?)?;
            ensure!(
                a.owner_bytes() == v.refund_to,
                "this address is not the vault's recipient"
            );
            a
        } else {
            // This wallet, or its vault wallet: notes of both are encrypted to this wallet.
            Address {
                network: self.network(),
                owner: outs[0].owner,
                kem: self.keys.kem.public().clone(),
            }
        };
        Ok(SpendHelp {
            address: to.encode(),
            rcm0: digest_to_bytes(&outs[0].rcm),
            rcm1: digest_to_bytes(&outs[1].rcm),
            fee: v.fee,
        })
    }

    fn vault_tip(&self) -> Result<u64> {
        let tip = self.synced_height().context("sync the wallet first")?;
        let at = self.network().params().lock_height;
        ensure!(
            tip.saturating_add(1) >= at,
            "vaults use lock notes, which are not active on {} yet",
            self.network().as_str()
        );
        Ok(tip)
    }

    /// Locks a new vault and returns its transaction and id. `word` is the vault word of a
    /// word vault (and of a [`Funding::Coin`]); `plan` keeps an inheritance's recipient key
    /// when it is renewed.
    pub fn create_vault(
        &mut self,
        src: &impl ChainSource,
        spec: &VaultSpec,
        word: Option<&WordKey>,
        plan: Option<u32>,
        funding: Funding,
    ) -> Result<(Hash32, String)> {
        let tip = self.vault_tip()?;
        let net = self.network();
        let min = min_blocks(net);
        ensure!(
            spec.refund_height >= tip + min,
            "a vault lasts at least {min} blocks"
        );
        ensure!(
            spec.refund_height <= tip + MAX_BLOCKS && spec.refund_height <= u32::MAX as u64,
            "a vault lasts at most about ten years"
        );
        ensure!(
            spec.value >= MIN_VALUE,
            "a vault holds at least {} GNR",
            emission::format_amount(MIN_VALUE)
        );
        for f in [spec.fee, spec.spend_fee] {
            ensure!(
                (MIN_FEE..=MAX_FEE).contains(&f),
                "the fee must be between {} and {} GNR",
                emission::format_amount(MIN_FEE),
                emission::format_amount(MAX_FEE)
            );
        }
        ensure!(
            spec.label.chars().count() <= LABEL_MAX,
            "the name is too long"
        );
        let me = self.keys.spend.owner;
        match spec.kind {
            VaultKind::Time => {
                ensure!(
                    spec.recipient.is_none(),
                    "a time vault pays this wallet only"
                );
                ensure!(
                    !spec.early || word.is_some(),
                    "an early withdrawal needs a vault word"
                );
            }
            _ => {
                let r = spec.recipient.as_ref().context("a recipient is needed")?;
                ensure!(
                    r.network == net,
                    "the recipient's address is for {}",
                    r.network.as_str()
                );
                ensure!(
                    r.owner != me && word.is_none_or(|w| w.owner() != r.owner_bytes()),
                    "the recipient is this wallet: use a time vault"
                );
                ensure!(!spec.early, "only a time vault opens early");
            }
        }
        if spec.kind == VaultKind::Inheritance {
            ensure!(
                spec.period.is_some_and(|p| p >= min && p <= MAX_BLOCKS),
                "an inheritance needs the time it runs for"
            );
        }
        let index = loop {
            #[cfg(test)]
            if let Some(i) = FORCE_INDEX.with(|f| f.take()) {
                break i;
            }
            let i = rand_core::OsRng.next_u32();
            if i != 0 && !self.state.vaults.list.iter().any(|v| v.index == i) {
                break i;
            }
        };
        let plan = plan.unwrap_or(index);
        let seq = Seq {
            index,
            refund_height: spec.refund_height,
            value: spec.value,
            derivation: DERIVATION,
        };
        let claim_to = word.map_or(me, |w| w.spend().owner);
        let refund_to = spec.recipient.as_ref().map_or(claim_to, |r| r.owner);
        let hash = match (spec.kind, spec.early, word) {
            // No one knows a preimage of this: nothing claims a time vault.
            (VaultKind::Time, false, _) => self.dead_hash(&seq),
            (_, _, Some(w)) => sha256(&w.secret(&seq)),
            (_, _, None) => sha256(&self.cancel_secret(&seq)),
        };
        let (value, fee) = (spec.value, spec.spend_fee);
        ensure!(value > fee, "the amount must be larger than the fee");
        let claim = self.owner_outputs(spec.kind, &seq, plan, fee, VaultPath::Claim, claim_to);
        let refund = self.owner_outputs(spec.kind, &seq, plan, fee, VaultPath::Refund, refund_to);
        let terms = LockTerms {
            hash,
            refund_height: spec.refund_height,
            claim_outputs: cms(&claim),
            refund_outputs: cms(&refund),
        };
        let need = value.checked_add(spec.fee).context("amount overflow")?;
        let (inputs, root, notes, coin) = match funding {
            Funding::Notes => {
                let chosen = self.select_notes(need)?;
                let (i, r) = self.input_witnesses(src, &chosen)?;
                (i, r, chosen.iter().map(|n| n.cm).collect(), None)
            }
            Funding::Note(cm) => {
                let n = self
                    .note(&cm)
                    .cloned()
                    .context("the note for this vault is no longer in the wallet")?;
                ensure!(
                    n.position.is_some() && n.pending_spend.is_none() && n.value >= need,
                    "the note for this vault is not ready"
                );
                let (i, r) = self.input_witnesses(src, std::slice::from_ref(&n))?;
                (i, r, vec![cm], None)
            }
            Funding::Coin(cm) => {
                let w = word.context("the vault word is needed")?;
                let c = self
                    .state
                    .vaults
                    .coins
                    .iter()
                    .find(|c| c.cm == cm && c.spent_height.is_none())
                    .cloned()
                    .context("this note is not in the vault wallet")?;
                ensure!(c.owner == w.owner(), "wrong vault word");
                ensure!(
                    c.pending_spend.is_none() && c.value == need,
                    "the vault wallet's note is not ready"
                );
                let pos = c
                    .position
                    .context("the vault wallet's note is not in a block yet")?;
                let (path, r) = src.witness(pos)?;
                ensure!(
                    digest_to_bytes(&r) == self.verifier.as_ref().expect("synced").last.note_root,
                    Retry(ROOT_MOVED)
                );
                let input = InputWitness {
                    sk: w.spend().sk,
                    value: c.value,
                    rcm: digest_from_bytes(&c.rcm)?,
                    pos,
                    path,
                    dummy: false,
                    lock: false,
                };
                ensure!(
                    digest_to_bytes(&input.commitment()) == c.cm,
                    "wrong vault word"
                );
                (vec![input, InputWitness::dummy()], r, vec![], Some(cm))
            }
        };
        let change = inputs.iter().map(|i| i.value).sum::<u64>() - need;
        let me_addr = self.address();
        let lock_owner = terms.owner();
        let lock_cm = terms.commitment(value);
        let ct0 = match &spec.recipient {
            Some(r) => seal_note(
                &r.kem,
                &lock_cm,
                &NotePlain {
                    value,
                    rcm: self.share_key(plan),
                    memo: share_memo(&ShareMemo {
                        kind: spec.kind,
                        index,
                        fee: fee as u32,
                        refund_height: spec.refund_height as u32,
                        hash,
                        claim_outputs: terms.claim_outputs,
                        derivation: DERIVATION,
                        to: Some(address_tag(r)),
                    }),
                },
            )?,
            None => {
                let plain = NotePlain {
                    value,
                    rcm: terms.rcm(),
                    memo: memo_from_str("vault"),
                };
                let (cm, ct, _) = encrypt_note_for(self.keys.kem.public(), &lock_owner, &plain)?;
                ensure!(cm == lock_cm, "lock commitment mismatch");
                ct
            }
        };
        let mut b = [0u8; 32];
        rand_core::OsRng.fill_bytes(&mut b);
        let chg = NotePlain {
            value: change,
            rcm: digest_from_uniform(&b),
            memo: owner_memo(&OwnerMemo {
                kind: spec.kind,
                word: word.is_some(),
                early: spec.early,
                index,
                plan,
                fee: fee as u32,
                refund_height: spec.refund_height as u32,
                value,
                hash,
                claim_to: digest_to_bytes(&claim_to),
                refund_to: digest_to_bytes(&refund_to),
                share: Some(!spec.keep_private),
                derivation: DERIVATION,
            }),
        };
        let (cm1, ct1) = encrypt_note(&me_addr, &chg)?;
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
                    cm: lock_cm,
                    ciphertext: ct0,
                },
                Output {
                    cm: cm1,
                    ciphertext: ct1,
                },
            ],
            fee: spec.fee,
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
                    owner: lock_owner,
                    value,
                    rcm: terms.rcm(),
                },
                OutputWitness {
                    owner: me,
                    value: change,
                    rcm: chg.rcm,
                },
            ],
            root,
            fee: spec.fee,
            mint: 0,
            sighash: tx.sighash(),
            asset: None,
        };
        tx.proof = krypton_zk::prove(&w).map_err(|e| anyhow::anyhow!("{e}"))?.1;
        let txid = src.submit(&tx)?;
        let id = hex::encode(txid);
        let expiry = tx.expiry_height;
        for n in self.state.notes.iter_mut() {
            if notes.contains(&n.cm) {
                n.pending_spend = Some(id.clone());
            }
        }
        if let Some(cm) = coin
            && let Some(c) = self.state.vaults.coins.iter_mut().find(|c| c.cm == cm)
        {
            c.pending_spend = Some(id.clone());
            c.pending_expiry = Some(expiry);
        }
        self.state.history.push(HistoryEntry {
            txid: id,
            height: None,
            amount: if coin.is_some() { 0 } else { -(need as i128) },
            fee: if coin.is_some() { 0 } else { spec.fee },
            memo: format!("{} locked", spec.kind.text()),
            to: spec.recipient.as_ref().map(|r| r.short()),
            to_full: spec.recipient.as_ref().map(|r| r.encode()),
            time: krypton_core::now(),
            change_cm: Some(hex::encode(cm1)),
            disclosure: None,
            expiry: Some(expiry),
            coin: None,
        });
        let v = Vault {
            role: VaultRole::Owner,
            kind: spec.kind,
            word: word.is_some(),
            early: spec.early,
            index,
            plan,
            terms,
            value,
            fee,
            cm: lock_cm,
            claim_to: digest_to_bytes(&claim_to),
            refund_to: digest_to_bytes(&refund_to),
            height: None,
            position: None,
            spent_height: None,
            pending_spend: None,
            pending_expiry: None,
            path: None,
            recipient: spec.recipient.as_ref().map(|r| r.encode()),
            help: None,
            label: spec.label.clone(),
            created: krypton_core::now(),
            expiry: Some(expiry),
            period: spec.period,
            renew: false,
            next: None,
            watched: false,
            keep_private: spec.keep_private,
            imported: false,
            nf: None,
            derivation: DERIVATION,
            lock_expiry: Some(expiry),
            dormant: false,
        };
        let vid = v.id();
        self.state.vaults.list.push(v);
        self.save()?;
        Ok((txid, vid))
    }

    /// Claims a vault before its date: an owner's cancel of a transfer or inheritance, or
    /// an early withdrawal with the vault word. The secret becomes public; the GNR goes only
    /// to this wallet (or its vault wallet).
    pub fn vault_cancel(
        &mut self,
        src: &impl ChainSource,
        id: &str,
        word: Option<&WordKey>,
    ) -> Result<Hash32> {
        let tip = self.vault_tip()?;
        let v = self
            .vault(id)
            .cloned()
            .context("no such vault in this wallet")?;
        ensure!(
            v.role == VaultRole::Owner,
            "only the wallet that locked a vault can cancel it"
        );
        let secret = match (v.kind, v.early, v.word) {
            (VaultKind::Time, false, _) => bail!(
                "a time vault opens only at its date (block {})",
                v.terms.refund_height
            ),
            (_, _, true) => {
                let w = word.context("this vault needs its vault word")?;
                ensure!(w.owner() == v.claim_to, "wrong vault word");
                w.secret(&v.seq())
            }
            _ => self.cancel_secret(&v.seq()),
        };
        ensure!(
            sha256(&secret) == v.terms.hash,
            "this secret does not open the vault"
        );
        self.vault_spend(src, &v, LockMode::Claim { secret }, tip)
    }

    /// Sends a vault's refund, from its date on: to this wallet, its vault wallet or the
    /// recipient, as the terms fix. Owner, recipient and helper alike.
    pub fn vault_refund(&mut self, src: &impl ChainSource, id: &str) -> Result<Hash32> {
        let tip = self.vault_tip()?;
        let v = self
            .vault(id)
            .cloned()
            .context("no such vault in this wallet")?;
        ensure!(
            tip + 1 >= v.terms.refund_height,
            "the vault opens at block {} (now {tip})",
            v.terms.refund_height
        );
        self.vault_spend(src, &v, LockMode::Refund, tip)
    }

    fn vault_spend(
        &mut self,
        src: &impl ChainSource,
        v: &Vault,
        mode: LockMode,
        tip: u64,
    ) -> Result<Hash32> {
        let job = self.vault_spend_job(src, v, mode, tip)?;
        let tx = job.prove()?;
        self.vault_spend_finish(src, &job, &tx)
    }

    /// The refund of vault `id`, ready to be proven by [`SpendJob::prove`] without the
    /// wallet (a proof takes long; the wallet need not stay locked for it).
    pub fn vault_refund_job(&self, src: &impl ChainSource, id: &str) -> Result<SpendJob> {
        let tip = self.vault_tip()?;
        let v = self.vault(id).context("no such vault in this wallet")?;
        ensure!(
            tip + 1 >= v.terms.refund_height,
            "the vault opens at block {} (now {tip})",
            v.terms.refund_height
        );
        self.vault_spend_job(src, v, LockMode::Refund, tip)
    }

    fn vault_spend_job(
        &self,
        src: &impl ChainSource,
        v: &Vault,
        mode: LockMode,
        tip: u64,
    ) -> Result<SpendJob> {
        ensure!(v.is_open(), "this vault has already been spent");
        ensure!(
            v.pending_spend.is_none(),
            "a spend of this vault is already on its way"
        );
        let path = match mode {
            LockMode::Claim { .. } => VaultPath::Claim,
            LockMode::Refund => VaultPath::Refund,
        };
        let pos = v.position.context("the vault is not in a block yet")?;
        let help = self.vault_help(v, path)?;
        let (wpath, root) = src.witness(pos)?;
        ensure!(
            digest_to_bytes(&root) == self.verifier.as_ref().expect("synced").last.note_root,
            Retry(ROOT_MOVED)
        );
        let label = match (path, v.kind) {
            (VaultPath::Claim, VaultKind::Time) => "vault opened early".to_string(),
            (VaultPath::Claim, _) => format!("{} cancelled", v.kind.text()),
            (VaultPath::Refund, VaultKind::Time) => "vault opened".to_string(),
            (VaultPath::Refund, k) => k.text().to_string(),
        };
        let ours = Address::decode(&help.address)?.owner == self.keys.spend.owner;
        Ok(SpendJob {
            id: v.id(),
            terms: v.terms.clone(),
            value: v.value,
            fee: v.fee,
            pos,
            path: wpath,
            root,
            mode,
            help,
            tip,
            label,
            ours,
        })
    }

    /// Sends a proven [`SpendJob`], if its vault is still as it was: open, and with no
    /// other spend on its way.
    pub fn vault_spend_finish(
        &mut self,
        src: &impl ChainSource,
        job: &SpendJob,
        tx: &Transaction,
    ) -> Result<Hash32> {
        let v = self
            .vault(&job.id)
            .context("no such vault in this wallet")?;
        ensure!(
            v.is_open() && v.pending_spend.is_none(),
            Retry(SPENT_MEANWHILE)
        );
        let expiry = tx.expiry_height;
        let cm0 = tx.outputs[0].cm;
        let txid = src.submit(tx)?;
        let id = hex::encode(txid);
        if let Ok(r) = self.vault_mut(&job.id) {
            r.pending_spend = Some(id.clone());
            r.pending_expiry = Some(expiry);
        }
        if job.ours {
            self.state.history.push(HistoryEntry {
                txid: id,
                height: None,
                amount: (job.value - job.fee) as i128,
                fee: job.fee,
                memo: job.label.clone(),
                to: None,
                to_full: None,
                time: krypton_core::now(),
                change_cm: Some(hex::encode(cm0)),
                disclosure: None,
                expiry: Some(expiry),
                coin: None,
            });
        }
        self.save()?;
        Ok(txid)
    }
    /// Gives the recipient's full address to a vault restored from the phrase.
    pub fn vault_set_recipient(&mut self, id: &str, to: &Address) -> Result<()> {
        let net = self.network();
        let v = self.vault_mut(id)?;
        ensure!(
            v.role == VaultRole::Owner && v.kind != VaultKind::Time,
            "this vault has no recipient"
        );
        // Only what a restore lost is given back: the owner tag the terms keep does not
        // fix the address's encryption key, so a known address is never replaced.
        ensure!(
            v.recipient.is_none(),
            "this vault's recipient is known already"
        );
        ensure!(
            to.network == net && to.owner_bytes() == v.refund_to,
            "this address is not the vault's recipient"
        );
        v.recipient = Some(to.encode());
        self.save()
    }

    /// Remembers that `word` was given: its vault wallet's notes can be told spent from now
    /// on. Returns how many vaults of this wallet it opens.
    pub fn vault_learn_word(&mut self, word: &WordKey) -> usize {
        let owner = word.owner();
        let nk = word.spend().nk;
        if !self.state.vaults.words.iter().any(|w| w.owner == owner) {
            self.state.vaults.words.push(WordSeen {
                owner,
                nk: digest_to_bytes(&nk),
            });
        }
        for c in self
            .state
            .vaults
            .coins
            .iter_mut()
            .filter(|c| c.owner == owner)
        {
            if let (Some(p), None) = (c.position, &c.nf) {
                c.nf = Some(hex::encode(digest_to_bytes(&rescue::nullifier(&nk, p))));
            }
        }
        self.state
            .vaults
            .list
            .iter()
            .filter(|v| v.role == VaultRole::Owner && v.word && v.claim_to == owner)
            .count()
    }

    /// Notes of the vault wallet of `owner` that look unspent, with their nullifiers (known
    /// once its word was given), to ask a node about.
    pub fn vault_coins_to_check(&self, owner: &Hash32) -> Vec<(Hash32, Hash32)> {
        self.state
            .vaults
            .coins
            .iter()
            .filter(|c| c.owner == *owner && c.spent_height.is_none())
            .filter_map(|c| {
                let nf: Hash32 = hex::decode(c.nf.as_deref()?).ok()?.try_into().ok()?;
                Some((c.cm, nf))
            })
            .collect()
    }

    /// Block `height` of this wallet's verified chain, its outputs and nullifiers checked
    /// against its header: what a node says of an old block is taken only so.
    fn verified_block(
        &mut self,
        src: &impl ChainSource,
        height: u64,
    ) -> Result<krypton_light::CompactBlock> {
        let synced = self.synced_height().context("sync the wallet first")?;
        ensure!(
            height <= synced,
            "block {height} is not in this wallet's chain yet"
        );
        let b = src
            .compact_blocks(height, 1)?
            .into_iter()
            .next()
            .filter(|b| b.header.height == height)
            .context("the node did not send the block")?;
        let on = match self.verify_tip(src)? {
            Some(t) => src.header_in(&b.header, &t)?,
            // A source this wallet trusts as its own (its own full node).
            None => src.header(height)?.hash() == b.header.hash(),
        };
        ensure!(
            on && output_digest_raw(&b.outputs) == b.header.output_digest
                && nullifier_digest_raw(&b.nullifiers) == b.header.nullifier_digest,
            "the node's block {height} is not the one this wallet's verified chain has"
        );
        Ok(b)
    }

    /// Blocks `from`.. (at most `count`) of this wallet's verified chain: linked to one
    /// another, the first and the last in the proven chain, each with its outputs and
    /// nullifiers checked against its header.
    fn verified_blocks(
        &mut self,
        src: &impl ChainSource,
        from: u64,
        count: u32,
    ) -> Result<Vec<krypton_light::CompactBlock>> {
        let synced = self.synced_height().context("sync the wallet first")?;
        ensure!(
            from <= synced,
            "block {from} is not in this wallet's chain yet"
        );
        let count = count.min((synced - from + 1).min(u32::MAX as u64) as u32);
        let mut bs = src.compact_blocks(from, count)?;
        bs.retain(|b| b.header.height <= synced);
        ensure!(
            bs.first().is_some_and(|b| b.header.height == from),
            "the node did not send the block"
        );
        let linked = bs.windows(2).all(|w| {
            w[1].header.prev == w[0].hash() && w[1].header.height == w[0].header.height + 1
        });
        let first = bs[0].header.clone();
        let last = bs.last().expect("non-empty").header.clone();
        let on = match self.verify_tip(src)? {
            Some(t) => src.header_in(&first, &t)? && src.header_in(&last, &t)?,
            None => {
                src.header(first.height)?.hash() == first.hash()
                    && src.header(last.height)?.hash() == last.hash()
            }
        };
        let digests = bs.iter().all(|b| {
            output_digest_raw(&b.outputs) == b.header.output_digest
                && nullifier_digest_raw(&b.nullifiers) == b.header.nullifier_digest
        });
        ensure!(
            linked && on && digests,
            "the node's blocks from {from} are not the ones this wallet's verified chain has"
        );
        Ok(bs)
    }

    /// Takes in, while there is room, vaults for this wallet refused while the open and
    /// the dormant lists were full: the recorded ones (the most valuable first) from their
    /// own blocks, then, if some could not even be recorded, every block from the lowest
    /// of those. Nothing is asked of a node when nothing was refused.
    pub(crate) fn vault_reexamine(&mut self, src: &impl ChainSource) -> Result<()> {
        for _ in 0..REEXAMINE_A_SYNC {
            let s = &mut self.state.vaults;
            if !s.has_room() {
                return Ok(());
            }
            let Some(k) = (0..s.refused.len())
                .filter(|&k| s.refused[k].spent_height.is_none())
                .max_by_key(|&k| s.refused[k].value)
            else {
                break;
            };
            let r = s.refused[k].clone();
            let b = self.verified_blocks(src, r.height, 1)?;
            let s = &mut self.state.vaults;
            s.refused.retain(|x| x.cm != r.cm);
            s.touch();
            self.vault_replay(&b[0], Some(&r.cm));
        }
        let Some(from) = self.state.vaults.missed_from else {
            return Ok(());
        };
        if !self.state.vaults.has_room() {
            return Ok(());
        }
        let synced = self.synced_height().context("sync the wallet first")?;
        for b in self.verified_blocks(src, from, 50)? {
            if !self.state.vaults.has_room() {
                return Ok(());
            }
            let h = b.header.height;
            self.state.vaults.missed_from = None;
            self.vault_replay(&b, None);
            self.vault_spent(&b, h);
            let s = &mut self.state.vaults;
            // Refused again in this block: looked at again from here.
            let again = s.missed_from.is_some();
            s.missed_from = if again {
                Some(h)
            } else {
                (h < synced).then_some(h + 1)
            };
            if again {
                break;
            }
        }
        Ok(())
    }

    /// The lock notes for this wallet in block `b` (only `only`, if given) that are not
    /// followed yet: taken in as when the block came, with where they stand.
    fn vault_replay(&mut self, b: &krypton_light::CompactBlock, only: Option<&Hash32>) {
        let owner = self.keys.spend.owner;
        let Ok(appended) = b.appended() else { return };
        for o in &b.outputs {
            if only.is_some_and(|c| *c != o.cm) || self.state.vaults.by_cm(&o.cm).is_some() {
                continue;
            }
            let Some(note) = decrypt_note_unchecked(&self.keys.kem, &o.cm, &o.ciphertext) else {
                continue;
            };
            if note_cm(&owner, &note) == o.cm {
                continue;
            }
            self.vault_incoming(&note, &o.cm, b.header.height, b);
            if let Some(i) = appended.iter().position(|c| *c == o.cm) {
                self.vault_position(&o.cm, b.leaf_start + i as u64);
            }
        }
    }

    /// Marks the note of this wallet or of a vault wallet whose nullifier is `nf` spent at
    /// `height`, if the verified block at that height has that nullifier: a node's word
    /// alone is not taken. Returns whether a note was marked.
    pub fn vault_mark_spent(
        &mut self,
        src: &impl ChainSource,
        nf: &Hash32,
        height: u64,
    ) -> Result<bool> {
        let b = self.verified_block(src, height)?;
        if !b.nullifiers.contains(nf) {
            return Ok(false);
        }
        let hx = hex::encode(nf);
        let mut marked = false;
        if let Some(k) = self.state.vaults.by_nf(nf)
            && self.state.vaults.list[k].spent_height.is_none()
        {
            let i = b.nullifiers.iter().position(|x| x == nf).expect("contains");
            let v = &mut self.state.vaults.list[k];
            v.spent_height = Some(height);
            v.pending_spend = None;
            if b.nullifiers.len() == b.outputs.len() && i % 2 == 0 && i + 1 < b.outputs.len() {
                let pair = [b.outputs[i].cm, b.outputs[i + 1].cm];
                let is = |p: &[HexCm; 2]| p[0].0 == pair[0] && p[1].0 == pair[1];
                if is(&v.terms.claim_outputs) {
                    v.path = Some(VaultPath::Claim);
                } else if is(&v.terms.refund_outputs) {
                    v.path = Some(VaultPath::Refund);
                }
            }
            marked = true;
        }
        for c in self.state.vaults.coins.iter_mut() {
            if c.spent_height.is_none() && c.nf.as_deref() == Some(hx.as_str()) {
                c.spent_height = Some(height);
                c.pending_spend = None;
                marked = true;
            }
        }
        let nk = self.keys.spend.nk;
        for n in self.state.notes.iter_mut() {
            if n.spent_height.is_none()
                && n.position
                    .is_some_and(|p| digest_to_bytes(&rescue::nullifier(&nk, p)) == *nf)
            {
                n.spent_height = Some(height);
                n.pending_spend = None;
                marked = true;
            }
        }
        if marked {
            self.save()?;
        }
        Ok(marked)
    }

    /// The nullifier this wallet's note at `pos` is spent with.
    pub fn note_nullifier(&self, pos: u64) -> Hash32 {
        digest_to_bytes(&rescue::nullifier(&self.keys.spend.nk, pos))
    }

    /// Moves everything in the vault wallet of `word` to `to`, one transaction a note.
    /// Vault wallet notes that inheritances being renewed wait for, to be locked again:
    /// a sweep of their vault wallet leaves them.
    pub fn vault_renewal_coins(&self) -> Vec<Hash32> {
        self.state
            .vaults
            .list
            .iter()
            .filter(|v| {
                v.role == VaultRole::Owner
                    && v.word
                    && v.renew
                    && v.next.is_none()
                    && v.path == Some(VaultPath::Claim)
            })
            .map(|v| v.terms.claim_outputs[0].0)
            .collect()
    }

    pub fn vault_sweep(
        &mut self,
        src: &impl ChainSource,
        word: &WordKey,
        to: &Address,
        fee: u64,
    ) -> Result<Vec<Hash32>> {
        let tip = self.synced_height().context("sync the wallet first")?;
        ensure!(
            to.network == self.network(),
            "the address is for {}",
            to.network.as_str()
        );
        ensure!(
            (MIN_FEE..=MAX_FEE).contains(&fee),
            "the fee must be between {} and {} GNR",
            emission::format_amount(MIN_FEE),
            emission::format_amount(MAX_FEE)
        );
        self.vault_learn_word(word);
        let owner = word.owner();
        let renewing = self.vault_renewal_coins();
        let coins: Vec<VaultCoin> = self
            .state
            .vaults
            .coins
            .iter()
            .filter(|c| {
                c.owner == owner
                    && !renewing.contains(&c.cm)
                    && c.spent_height.is_none()
                    && c.pending_spend.is_none()
                    && c.position.is_some()
                    && c.value > fee
            })
            .cloned()
            .collect();
        ensure!(
            !coins.is_empty(),
            "nothing in this vault wallet can be moved now"
        );
        let me = self.keys.spend.owner;
        let mut out = Vec::new();
        for c in coins {
            let pos = c.position.expect("filtered");
            let (path, root) = src.witness(pos)?;
            ensure!(
                digest_to_bytes(&root) == self.verifier.as_ref().expect("synced").last.note_root,
                Retry(ROOT_MOVED)
            );
            let input = InputWitness {
                sk: word.spend().sk,
                value: c.value,
                rcm: digest_from_bytes(&c.rcm)?,
                pos,
                path,
                dummy: false,
                lock: false,
            };
            ensure!(
                digest_to_bytes(&input.commitment()) == c.cm,
                "wrong vault word"
            );
            let dummy = InputWitness::dummy();
            let mut b = [0u8; 32];
            rand_core::OsRng.fill_bytes(&mut b);
            let pay = NotePlain {
                value: c.value - fee,
                rcm: digest_from_uniform(&b),
                memo: memo_from_str("from the vault wallet"),
            };
            let (cm0, ct0) = encrypt_note(to, &pay)?;
            let rest = OutputWitness::dummy();
            let mut tx = Transaction {
                version: TX_VERSION,
                kind: TxKind::Transfer,
                anchor: digest_to_bytes(&root),
                nullifiers: [
                    HexHash(digest_to_bytes(&input.nullifier())),
                    HexHash(digest_to_bytes(&dummy.nullifier())),
                ],
                outputs: [
                    Output {
                        cm: cm0,
                        ciphertext: ct0,
                    },
                    Output {
                        cm: digest_to_bytes(&rest.commitment()),
                        ciphertext: krypton_core::address::dummy_ciphertext(),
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
                inputs: [input, dummy],
                outputs: [
                    OutputWitness {
                        owner: to.owner,
                        value: pay.value,
                        rcm: pay.rcm,
                    },
                    rest,
                ],
                root,
                fee,
                mint: 0,
                sighash: tx.sighash(),
                asset: None,
            };
            tx.proof = krypton_zk::prove(&w).map_err(|e| anyhow::anyhow!("{e}"))?.1;
            let txid = src.submit(&tx)?;
            let id = hex::encode(txid);
            if let Some(x) = self.state.vaults.coins.iter_mut().find(|x| x.cm == c.cm) {
                x.pending_spend = Some(id.clone());
                x.pending_expiry = Some(tx.expiry_height);
            }
            self.state.history.push(HistoryEntry {
                txid: id,
                height: None,
                amount: if to.owner == me { pay.value as i128 } else { 0 },
                fee,
                memo: "from the vault wallet".into(),
                to: (to.owner != me).then(|| to.short()),
                to_full: (to.owner != me).then(|| to.encode()),
                time: krypton_core::now(),
                change_cm: Some(hex::encode(cm0)),
                disclosure: None,
                expiry: Some(tx.expiry_height),
                coin: None,
            });
            out.push(txid);
        }
        self.save()?;
        Ok(out)
    }

    /// Cancels an inheritance to lock it again for its period (once the cancel is in a
    /// block, [`Wallet::vault_renew_next`]). `fee` is the fee the new lock will pay: twice
    /// it must leave a vault, or nothing is cancelled (fees may rise in between).
    pub fn vault_renew(
        &mut self,
        src: &impl ChainSource,
        id: &str,
        word: Option<&WordKey>,
        fee: u64,
    ) -> Result<Hash32> {
        let v = self
            .vault(id)
            .cloned()
            .context("no such vault in this wallet")?;
        ensure!(
            v.role == VaultRole::Owner && v.kind == VaultKind::Inheritance,
            "only an inheritance of this wallet is renewed"
        );
        ensure!(v.recipient.is_some(), NEED_RECIPIENT);
        ensure!(
            (MIN_FEE..=MAX_FEE).contains(&fee)
                && (v.value - v.fee).saturating_sub(2 * fee) >= MIN_VALUE,
            "too little is left in this inheritance to renew it at today's fee; cancel it instead"
        );
        let txid = self.vault_cancel(src, id, word)?;
        self.vault_mut(id)?.renew = true;
        self.save()?;
        Ok(txid)
    }

    /// The renewal of a cancelled inheritance, once its cancel is in a block: everything it
    /// paid back is locked again, for the same recipient and period. `None` while the
    /// cancel is not in a block yet.
    pub fn vault_renew_next(
        &mut self,
        src: &impl ChainSource,
        id: &str,
        word: Option<&WordKey>,
        fee: u64,
    ) -> Result<Option<String>> {
        let v = self
            .vault(id)
            .cloned()
            .context("no such vault in this wallet")?;
        if !v.renew || v.path != Some(VaultPath::Claim) {
            return Ok(None);
        }
        let back = v.terms.claim_outputs[0].0;
        let ready = if v.word {
            self.state
                .vaults
                .coins
                .iter()
                .any(|c| c.cm == back && c.position.is_some() && c.spent_height.is_none())
        } else {
            self.note(&back).is_some_and(|n| n.position.is_some())
        };
        if !ready {
            return Ok(None);
        }
        let tip = self.vault_tip()?;
        let period = v.period.unwrap_or(
            v.terms
                .refund_height
                .saturating_sub(v.height.unwrap_or(tip)),
        );
        let recipient = Address::decode(v.recipient.as_deref().context(NEED_RECIPIENT)?)?;
        let spec = VaultSpec {
            kind: VaultKind::Inheritance,
            early: false,
            value: (v.value - v.fee)
                .checked_sub(fee)
                .context("too little to renew")?,
            refund_height: tip + period.max(min_blocks(self.network())),
            fee,
            spend_fee: v.fee.clamp(MIN_FEE, MAX_FEE),
            recipient: Some(recipient),
            label: v.label.clone(),
            period: Some(period),
            keep_private: v.keep_private,
        };
        let funding = if v.word {
            Funding::Coin(back)
        } else {
            Funding::Note(back)
        };
        let (_, next) = self.create_vault(src, &spec, word, Some(v.plan), funding)?;
        let r = self.vault_mut(id)?;
        r.renew = false;
        r.next = Some(next.clone());
        self.state.holds.retain(|h| h.cm != back);
        self.save()?;
        Ok(Some(next))
    }

    /// Gives up a renewal that waits: what the cancel paid back stays in the wallet.
    pub fn vault_renew_stop(&mut self, id: &str) -> Result<()> {
        let back = {
            let v = self.vault_mut(id)?;
            v.renew = false;
            v.terms.claim_outputs[0].0
        };
        self.state.holds.retain(|h| h.cm != back);
        self.save()
    }

    /// The code that lets anyone send a transfer's or inheritance's refund once it is due.
    pub fn vault_code(&self, id: &str) -> Result<VaultCode> {
        let v = self.vault(id).context("no such vault in this wallet")?;
        ensure!(
            v.kind != VaultKind::Time,
            "a time vault pays only this wallet"
        );
        ensure!(v.is_open(), "this vault has been spent");
        let pos = v.position.context("the vault is not in a block yet")?;
        Ok(VaultCode {
            network: self.network(),
            terms: v.terms.clone(),
            value: v.value,
            pos,
            refund: self.vault_help(v, VaultPath::Refund)?,
            kind: Some(v.kind),
        })
    }

    /// Whether `cm` is the leaf at `pos` of this wallet's verified note tree.
    fn in_tree(&self, src: &impl ChainSource, cm: &Hash32, pos: u64) -> Result<bool> {
        let root = self
            .verifier
            .as_ref()
            .context("sync the wallet first")?
            .last
            .note_root;
        let (path, at) = src.witness(pos)?;
        ensure!(digest_to_bytes(&at) == root, Retry(ROOT_MOVED));
        let mut node = digest_from_bytes(cm)?;
        for (k, sib) in path.iter().enumerate() {
            node = if (pos >> k) & 1 == 0 {
                rescue::merkle_node(&node, sib)
            } else {
                rescue::merkle_node(sib, &node)
            };
        }
        Ok(digest_to_bytes(&node) == root)
    }

    /// Takes in a vault code: this wallet sends the refund at the date (it is paid only to
    /// the recipient). The lock must be in this wallet's verified note tree where the code
    /// says, the code's help must open exactly the refund outputs the terms fix (with
    /// whatever fee they fixed), and the vault must be one someone can pay.
    ///
    /// `spent` is the height a node says the vault was spent at. If the verified block
    /// there spends it into its refund outputs and they are this wallet's, they are taken
    /// in where the verified tree has them, whatever their ciphertext says: the GNR of a
    /// delivery this wallet could not read (someone with the help encrypted it to another
    /// key) is found so. Returns the vault's id.
    pub fn vault_import(
        &mut self,
        src: &impl ChainSource,
        code: &VaultCode,
        spent: Option<u64>,
    ) -> Result<String> {
        ensure!(
            code.network == self.network(),
            "this code is for {}",
            code.network.as_str()
        );
        let tip = self.synced_height().context("sync the wallet first")?;
        let t = &code.terms;
        ensure!(
            t.refund_height <= u32::MAX as u64
                && t.refund_height <= tip + MAX_BLOCKS
                && sane_foreign(code.value, code.refund.fee, &t.claim_outputs)
                && !t.claim_outputs.iter().any(|c| t.refund_outputs.contains(c)),
            "this vault code names a vault nobody can pay as it says"
        );
        let to = Address::decode(&code.refund.address)?;
        let outs = code.refund.open(code.value)?;
        ensure!(
            to.network == code.network && cms(&outs) == t.refund_outputs,
            "this vault code's help does not open the outputs its vault pays"
        );
        let me = self.address();
        let ours = to.owner == me.owner;
        let cm = t.commitment(code.value);
        ensure!(
            self.in_tree(src, &cm, code.pos)?,
            "no such vault on the chain: the code names a lock that is not where it says"
        );
        let label = code.kind.unwrap_or(VaultKind::Transfer).text().to_string();
        if let Some(h) = spent {
            let b = self.verified_block(src, h)?;
            let nf = t.nullifier(code.pos);
            let i = b
                .nullifiers
                .iter()
                .position(|x| *x == nf)
                .context("the block the node names does not spend this vault")?;
            ensure!(
                b.nullifiers.len() == b.outputs.len() && i % 2 == 0 && i + 1 < b.outputs.len(),
                "the block the node names does not spend this vault"
            );
            ensure!(
                [b.outputs[i].cm, b.outputs[i + 1].cm]
                    == [t.refund_outputs[0].0, t.refund_outputs[1].0],
                "this vault was cancelled by its owner: nothing of it is for its recipient"
            );
            ensure!(ours, "this vault was sent to its recipient already");
            let first = b.leaf_start + b.matured_cms()?.len() as u64 + i as u64;
            for (j, o) in outs.iter().enumerate() {
                let (ocm, pos) = (t.refund_outputs[j].0, first + j as u64);
                ensure!(
                    self.in_tree(src, &ocm, pos)?,
                    "the node's block {h} does not match this wallet's verified note tree"
                );
                if self.state.notes.iter().any(|n| n.cm == ocm) {
                    continue;
                }
                self.state.notes.push(OwnedNote {
                    cm: ocm,
                    value: o.value,
                    rcm: digest_to_bytes(&o.rcm),
                    memo: label.clone(),
                    height: h,
                    coinbase: false,
                    position: Some(pos),
                    spent_height: None,
                    pending_spend: None,
                    coin: None,
                });
                if o.value > 0 {
                    self.state.history.push(HistoryEntry {
                        txid: format!("note:{}", hex::encode(ocm)),
                        height: Some(h),
                        amount: o.value as i128,
                        fee: 0,
                        memo: label.clone(),
                        to: None,
                        to_full: None,
                        time: b.header.timestamp,
                        change_cm: None,
                        disclosure: None,
                        expiry: None,
                        coin: None,
                    });
                }
            }
        }
        self.state.vaults.ignored.retain(|x| *x != hex::encode(cm));
        if let Some(v) = self.state.vaults.list.iter_mut().find(|v| v.cm == cm) {
            if v.help.is_none() && v.role != VaultRole::Owner {
                v.help = Some(code.refund.clone());
            }
            if let Some(h) = spent.filter(|_| v.spent_height.is_none()) {
                v.spent_height = Some(h);
                v.path = Some(VaultPath::Refund);
            }
            let id = v.id();
            self.save()?;
            return Ok(id);
        }
        let role = if ours {
            VaultRole::Recipient
        } else {
            VaultRole::Helper
        };
        let mut help = code.refund.clone();
        if ours {
            // Its own outputs are paid to its own full address (`help_of`), whatever key
            // the code put next to its owner tag.
            help.address = String::new();
        }
        let v = Vault {
            role,
            kind: code.kind.unwrap_or(VaultKind::Transfer),
            word: false,
            early: false,
            index: 0,
            plan: 0,
            terms: t.clone(),
            value: code.value,
            fee: code.refund.fee,
            cm,
            claim_to: [0; 32],
            refund_to: to.owner_bytes(),
            height: None,
            position: Some(code.pos),
            spent_height: spent,
            pending_spend: None,
            pending_expiry: None,
            path: spent.map(|_| VaultPath::Refund),
            recipient: (!ours).then(|| to.encode()),
            help: Some(help),
            label: String::new(),
            created: krypton_core::now(),
            expiry: None,
            period: None,
            renew: false,
            next: None,
            watched: false,
            keep_private: true,
            imported: true,
            nf: Some(hex::encode(t.nullifier(code.pos))),
            derivation: 0,
            lock_expiry: None,
            dormant: false,
        };
        let id = v.id();
        self.state.vaults.list.push(v);
        self.save()?;
        Ok(id)
    }
    /// Marks a vault handed to a node that watches it.
    pub fn vault_watched(&mut self, id: &str) -> Result<()> {
        self.vault_mut(id)?.watched = true;
        self.save()
    }

    /// The vault whose spend made the output `cm` of `b`, by which path, and which of its
    /// two outputs it is. Every transaction lists as many nullifiers as outputs, in the
    /// same order (two for each proof), so a lock spend's outputs stand where its
    /// nullifiers stand, the lock note's first. A recipient or a helper has no claim of a
    /// vault to take in: its claim outputs are never looked at.
    fn vault_spend_output(
        &mut self,
        cm: &Hash32,
        b: &krypton_light::CompactBlock,
    ) -> Option<(usize, VaultPath, usize)> {
        if b.nullifiers.len() != b.outputs.len() {
            return None;
        }
        let at = b.outputs.iter().position(|o| o.cm == *cm)?;
        let first = at - at % 2;
        let pair = [b.outputs[first].cm, b.outputs.get(first + 1)?.cm];
        let k = self.state.vaults.by_nf(&b.nullifiers[first])?;
        let v = &self.state.vaults.list[k];
        let is = |p: &[HexCm; 2]| p[0].0 == pair[0] && p[1].0 == pair[1];
        if is(&v.terms.refund_outputs) {
            Some((k, VaultPath::Refund, at - first))
        } else if v.role == VaultRole::Owner && is(&v.terms.claim_outputs) {
            Some((k, VaultPath::Claim, at - first))
        } else {
            None
        }
    }

    /// An output of a block: a vault's lock note mined, or one of the two outputs of the
    /// transaction that spends a vault, which this wallet can open. Returns true only for
    /// such an output, once it is taken in; every other output goes on to the ordinary
    /// paths, whatever a vault's terms say (anyone can make terms that name other notes).
    pub(crate) fn vault_output(
        &mut self,
        cm: &Hash32,
        height: u64,
        b: &krypton_light::CompactBlock,
        report: &mut SyncReport,
    ) -> bool {
        if let Some(k) = self.state.vaults.by_cm(cm) {
            let v = &mut self.state.vaults.list[k];
            if v.height.is_none() {
                v.height = Some(height);
                v.expiry = None;
            }
        }
        let Some((k, path, j)) = self.vault_spend_output(cm, b) else {
            return false;
        };
        let v = self.state.vaults.list[k].clone();
        let Some(outs) = self.vault_outputs(&v, path) else {
            return false;
        };
        let o = &outs[j];
        if digest_to_bytes(&o.commitment()) != *cm {
            return false;
        }
        let time = b.header.timestamp;
        let me = self.keys.spend.owner;
        if o.owner == me {
            if self.state.notes.iter().any(|n| n.cm == *cm) {
                return true;
            }
            let label = match (path, v.role) {
                (VaultPath::Claim, _) => format!("{} cancelled", v.kind.text()),
                (VaultPath::Refund, VaultRole::Owner) => "vault opened".to_string(),
                (VaultPath::Refund, _) => v.kind.text().to_string(),
            };
            let cm_hex = hex::encode(cm);
            let is_change = self
                .state
                .history
                .iter()
                .any(|h| h.change_cm.as_deref() == Some(cm_hex.as_str()));
            self.state.notes.push(OwnedNote {
                cm: *cm,
                value: o.value,
                rcm: digest_to_bytes(&o.rcm),
                memo: label.clone(),
                height,
                coinbase: false,
                position: None,
                spent_height: None,
                pending_spend: None,
                coin: None,
            });
            if o.value > 0 {
                report.new_notes += 1;
                if !is_change {
                    self.state.history.push(HistoryEntry {
                        txid: format!("note:{cm_hex}"),
                        height: Some(height),
                        amount: o.value as i128,
                        fee: 0,
                        memo: label,
                        to: None,
                        to_full: None,
                        time,
                        change_cm: None,
                        disclosure: None,
                        expiry: None,
                        coin: None,
                    });
                }
            }
            // Kept out of payments until it is locked again.
            if v.renew && path == VaultPath::Claim && j == 0 {
                self.state.holds.push(Hold {
                    cm: *cm,
                    tag: "vault renewal".into(),
                    until: None,
                    keep: None,
                });
            }
            true
        } else if v.role == VaultRole::Owner && v.word && digest_to_bytes(&o.owner) == v.claim_to {
            if o.value > 0 && !self.state.vaults.coins.iter().any(|c| c.cm == *cm) {
                self.state.vaults.coins.push(VaultCoin {
                    cm: *cm,
                    owner: v.claim_to,
                    value: o.value,
                    rcm: digest_to_bytes(&o.rcm),
                    height,
                    position: None,
                    spent_height: None,
                    pending_spend: None,
                    pending_expiry: None,
                    nf: None,
                    from: v.id(),
                });
            }
            true
        } else {
            false
        }
    }

    /// A note of this wallet: if it is the change of a vault's lock, the terms in its memo
    /// make the vault known again (a wallet restored from its 24 words finds its vaults
    /// this way), and the note is shown as the change it is.
    pub(crate) fn vault_change(
        &mut self,
        note: &NotePlain,
        cm: &Hash32,
        height: u64,
        b: &krypton_light::CompactBlock,
    ) {
        let Some(m) = read_owner_memo(&note.memo) else {
            return;
        };
        let (Ok(claim_to), Ok(refund_to)) = (
            digest_from_bytes(&m.claim_to),
            digest_from_bytes(&m.refund_to),
        ) else {
            return;
        };
        let me = self.keys.spend.owner;
        let (value, fee) = (m.value, m.fee as u64);
        if value <= fee
            || (m.word == (claim_to == me))
            || (m.kind == VaultKind::Time) != (refund_to == claim_to)
        {
            return;
        }
        let seq = Seq {
            index: m.index,
            refund_height: m.refund_height as u64,
            value,
            derivation: m.derivation,
        };
        let claim = self.owner_outputs(m.kind, &seq, m.plan, fee, VaultPath::Claim, claim_to);
        let refund = self.owner_outputs(m.kind, &seq, m.plan, fee, VaultPath::Refund, refund_to);
        let terms = LockTerms {
            hash: m.hash,
            refund_height: m.refund_height as u64,
            claim_outputs: cms(&claim),
            refund_outputs: cms(&refund),
        };
        let lock_cm = terms.commitment(value);
        let known = self.state.vaults.by_cm(&lock_cm).is_some();
        if !known {
            if !b.outputs.iter().any(|o| o.cm == lock_cm) {
                return;
            }
            // A renewal: the inheritance it renewed was cancelled just before.
            if m.plan != m.index
                && let Some(prev) = self.state.vaults.list.iter_mut().find(|v| {
                    v.role == VaultRole::Owner
                        && v.plan == m.plan
                        && v.next.is_none()
                        && v.path == Some(VaultPath::Claim)
                })
            {
                prev.next = Some(hex::encode(lock_cm));
            }
            self.state.vaults.list.push(Vault {
                role: VaultRole::Owner,
                kind: m.kind,
                word: m.word,
                early: m.early,
                index: m.index,
                plan: m.plan,
                terms,
                value,
                fee,
                cm: lock_cm,
                claim_to: m.claim_to,
                refund_to: m.refund_to,
                height: Some(height),
                position: None,
                spent_height: None,
                pending_spend: None,
                pending_expiry: None,
                path: None,
                recipient: None,
                help: None,
                label: String::new(),
                created: b.header.timestamp,
                expiry: None,
                // Locked a block before it was mined, as a rule.
                period: (m.kind == VaultKind::Inheritance)
                    .then(|| (m.refund_height as u64 + 1).saturating_sub(height)),
                renew: false,
                next: None,
                watched: false,
                // Handed to nodes only if its owner allowed it when it was made.
                keep_private: m.share != Some(true),
                imported: false,
                nf: None,
                derivation: m.derivation,
                // At most this: it was made at most a block before it was mined.
                lock_expiry: Some(height + 120),
                dormant: false,
            });
        }
        let note_id = format!("note:{}", hex::encode(cm));
        for n in self.state.notes.iter_mut().filter(|n| n.cm == *cm) {
            n.memo = "vault change".into();
        }
        for h in self.state.history.iter_mut().filter(|h| h.txid == note_id) {
            h.memo = "vault change".into();
        }
    }

    /// A note encrypted to this wallet under another owner: a transfer's or inheritance's
    /// lock note that pays this wallet at its date, if its memo and the key it carries
    /// rebuild exactly this commitment, and if it is a vault someone can actually pay
    /// (`sane_foreign`). Anyone with this wallet's address can send such notes, so they are
    /// followed only up to [`MAX_INCOMING`] open ones; when that many wait, the least
    /// valuable makes room for a more valuable one, and one the user removed stays out.
    /// `b` is the block that carries it.
    pub(crate) fn vault_incoming(
        &mut self,
        note: &NotePlain,
        cm: &Hash32,
        height: u64,
        b: &krypton_light::CompactBlock,
    ) {
        let Some(m) = read_share_memo(&note.memo) else {
            return;
        };
        let me = self.address();
        if self.state.vaults.by_cm(cm).is_some()
            || self
                .state
                .vaults
                .ignored
                .iter()
                .any(|x| *x == hex::encode(cm))
        {
            return;
        }
        // Made for this address, encryption key included (memos before the tag have none).
        if m.to.is_some_and(|t| t != address_tag(&me)) {
            return;
        }
        let fee = m.fee as u64;
        let tk = note.rcm;
        let seq = Seq {
            index: m.index,
            refund_height: m.refund_height as u64,
            value: note.value,
            derivation: m.derivation,
        };
        let r = [share_rcm(&tk, &seq, 0), share_rcm(&tk, &seq, 1)];
        if !sane_foreign(note.value, fee, &m.claim_outputs) {
            return;
        }
        let outs = pair(me.owner, note.value, fee, r);
        let terms = LockTerms {
            hash: m.hash,
            refund_height: m.refund_height as u64,
            claim_outputs: m.claim_outputs,
            refund_outputs: cms(&outs),
        };
        if terms.commitment(note.value) != *cm
            || !(height < terms.refund_height && terms.refund_height <= height + MAX_BLOCKS)
            || terms
                .claim_outputs
                .iter()
                .any(|c| terms.refund_outputs.contains(c))
        {
            return;
        }
        // When the open list is full, the least valuable one (of those the one due last),
        // this one included, is kept dormant: followed again once one of the open ones
        // closes. With MAX_DORMANT dormant too this one is refused, never an open one
        // dropped, and recorded to be taken in once there is room.
        let s = &mut self.state.vaults;
        let mut dormant = false;
        if s.followed() >= max_incoming() {
            let room = s.dormant() < MAX_DORMANT;
            let least = (0..s.list.len())
                .filter(|&k| {
                    let v = &s.list[k];
                    v.role == VaultRole::Recipient && v.is_open() && !v.imported && !v.dormant
                })
                .min_by_key(|&k| {
                    let v = &s.list[k];
                    (v.value, std::cmp::Reverse(v.terms.refund_height))
                });
            match least {
                Some(k) if room && s.list[k].value < note.value => {
                    s.list[k].dormant = true;
                    s.touch();
                }
                _ if room => dormant = true,
                _ => {
                    let pos = b
                        .appended()
                        .ok()
                        .and_then(|a| a.iter().position(|c| c == cm))
                        .map(|i| b.leaf_start + i as u64);
                    match pos {
                        Some(pos) => s.refuse(Refused {
                            cm: *cm,
                            height,
                            pos,
                            nf: terms.nullifier(pos),
                            value: note.value,
                            refund_height: terms.refund_height,
                            spent_height: None,
                        }),
                        None => {
                            s.missed_from = Some(s.missed_from.map_or(height, |m| m.min(height)))
                        }
                    }
                    return;
                }
            }
        }
        self.state.vaults.list.push(Vault {
            role: VaultRole::Recipient,
            kind: m.kind,
            word: false,
            early: false,
            index: m.index,
            plan: 0,
            terms,
            value: note.value,
            fee,
            cm: *cm,
            claim_to: [0; 32],
            refund_to: me.owner_bytes(),
            height: Some(height),
            position: None,
            spent_height: None,
            pending_spend: None,
            pending_expiry: None,
            path: None,
            recipient: None,
            // The address is this wallet's own: filled in where it is used (`help_of`).
            help: Some(SpendHelp {
                address: String::new(),
                rcm0: digest_to_bytes(&r[0]),
                rcm1: digest_to_bytes(&r[1]),
                fee,
            }),
            label: String::new(),
            created: krypton_core::now(),
            expiry: None,
            period: None,
            renew: false,
            next: None,
            watched: false,
            keep_private: true,
            imported: false,
            nf: None,
            derivation: m.derivation,
            lock_expiry: None,
            dormant,
        });
    }

    /// Removes a vault that is not this wallet's own (a transfer or inheritance for it, or
    /// someone else's from a code) from the list: it is not taken in again by itself, and
    /// it is kept among the removed ones ([`Wallet::vault_restore`]).
    pub fn vault_forget(&mut self, id: &str) -> Result<()> {
        let v = self
            .vault(id)
            .cloned()
            .context("no such vault in this wallet")?;
        ensure!(
            v.role != VaultRole::Owner,
            "a vault of this wallet's own is not removed"
        );
        let cm = hex::encode(v.cm);
        let s = &mut self.state.vaults;
        s.list.retain(|x| x.id() != id);
        if !s.ignored.contains(&cm) {
            s.ignored.push(cm);
        }
        s.removed.retain(|x| x.id() != id);
        s.removed.push(v);
        if s.removed.len() > MAX_REMOVED {
            let gone = s.removed.remove(0);
            s.ignored.retain(|x| *x != gone.id());
        }
        s.touch();
        s.wake();
        self.save()
    }

    /// Brings back a removed vault: it is followed again as before (its spends seen from
    /// now on; one spent meanwhile is found when its refund is sent or by a rescan).
    pub fn vault_restore(&mut self, id: &str) -> Result<()> {
        let s = &mut self.state.vaults;
        let k = s
            .removed
            .iter()
            .position(|v| v.id() == id)
            .context("no such removed vault")?;
        let mut v = s.removed.remove(k);
        s.ignored.retain(|x| *x != id);
        if !s.list.iter().any(|x| x.cm == v.cm) {
            v.dormant =
                v.role == VaultRole::Recipient && !v.imported && s.followed() >= max_incoming();
            s.list.push(v);
        }
        s.touch();
        self.save()
    }

    pub(crate) fn vault_position(&mut self, cm: &Hash32, pos: u64) {
        if let Some(k) = self.state.vaults.by_cm(cm) {
            let v = &mut self.state.vaults.list[k];
            if v.position.is_none() {
                v.position = Some(pos);
                v.nf = Some(hex::encode(v.terms.nullifier(pos)));
                self.state.vaults.touch();
            }
        }
        let words = &self.state.vaults.words;
        for c in self.state.vaults.coins.iter_mut() {
            if c.cm == *cm && c.position.is_none() {
                c.position = Some(pos);
                if let Some(w) = words.iter().find(|w| w.owner == c.owner)
                    && let Ok(nk) = digest_from_bytes(&w.nk)
                {
                    c.nf = Some(hex::encode(digest_to_bytes(&rescue::nullifier(&nk, pos))));
                }
            }
        }
    }

    /// Marks vaults and vault wallet notes spent in block `b`; returns how many. Which way
    /// a vault went is read from the outputs of its own spend (see `vault_spend_output`).
    /// A dormant vault for this wallet is followed again when an open one closes.
    pub(crate) fn vault_spent(&mut self, b: &krypton_light::CompactBlock, height: u64) -> usize {
        let aligned = b.nullifiers.len() == b.outputs.len();
        let mut n = 0;
        let mut closed_for_us = false;
        for (i, nf) in b.nullifiers.iter().enumerate() {
            if let Some(k) = self.state.vaults.refused_by_nf(nf) {
                let r = &mut self.state.vaults.refused[k];
                r.spent_height = r.spent_height.or(Some(height));
            }
            let Some(k) = self.state.vaults.by_nf(nf) else {
                continue;
            };
            let v = &mut self.state.vaults.list[k];
            if v.spent_height.is_some() {
                continue;
            }
            v.spent_height = Some(height);
            v.pending_spend = None;
            if aligned && i % 2 == 0 && i + 1 < b.outputs.len() {
                let pair = [b.outputs[i].cm, b.outputs[i + 1].cm];
                let is = |p: &[HexCm; 2]| p[0].0 == pair[0] && p[1].0 == pair[1];
                if is(&v.terms.claim_outputs) {
                    v.path = Some(VaultPath::Claim);
                } else if is(&v.terms.refund_outputs) {
                    v.path = Some(VaultPath::Refund);
                }
            }
            closed_for_us |= v.role == VaultRole::Recipient;
            n += 1;
        }
        if closed_for_us {
            self.state.vaults.wake();
        }
        for c in self
            .state
            .vaults
            .coins
            .iter_mut()
            .filter(|c| c.spent_height.is_none())
        {
            if let Some(nf) = c.nf.as_deref().and_then(|s| hex::decode(s).ok())
                && b.nullifiers.iter().any(|x| x.as_slice() == nf.as_slice())
            {
                c.spent_height = Some(height);
                c.pending_spend = None;
                n += 1;
            }
        }
        n
    }

    /// Forgets chain facts about vaults above `fork`. With `all` (the chain state is reset
    /// and rescanned) only where each vault and vault wallet note stands is forgotten: the
    /// records stay, with what only this wallet knows of them (name, recipient, choices),
    /// until the rescan finds them again.
    pub(crate) fn vault_rollback(&mut self, fork: u64, tree_size: u64, all: bool) {
        let s = &mut self.state.vaults;
        s.touch();
        // A removed vault forgets the same, so that one restored later carries nothing
        // stale; refused lock notes above the fork are seen again if mined again.
        let vaults = s.list.iter_mut().chain(s.removed.iter_mut());
        if all {
            for v in vaults {
                v.height = None;
                if !v.imported {
                    v.position = None;
                    v.nf = None;
                }
                v.spent_height = None;
                v.path = None;
                v.pending_spend = None;
                v.pending_expiry = None;
            }
            for c in s.coins.iter_mut() {
                c.position = None;
                c.nf = None;
                c.spent_height = None;
                c.pending_spend = None;
                c.pending_expiry = None;
            }
            s.refused.clear();
            s.missed_from = None;
            return;
        }
        for v in vaults {
            if let Some(h) = v.height.filter(|h| *h > fork) {
                if v.expiry.is_none() && !v.imported {
                    // Found again if its transaction is mined again, which it can be until
                    // its own expiry; dropped after that.
                    v.expiry = Some(v.lock_expiry.unwrap_or(h + 120));
                }
                v.height = None;
            }
            if !v.imported && v.position.is_some_and(|p| p >= tree_size) {
                v.position = None;
                v.nf = None;
            }
            if v.spent_height.is_some_and(|h| h > fork) {
                v.spent_height = None;
                v.path = None;
            }
        }
        s.refused.retain(|r| r.height <= fork && r.pos < tree_size);
        s.missed_from = s.missed_from.filter(|h| *h <= fork);
        for r in s.refused.iter_mut() {
            if r.spent_height.is_some_and(|h| h > fork) {
                r.spent_height = None;
            }
        }
        s.coins.retain(|c| c.height <= fork);
        for c in s.coins.iter_mut() {
            if c.position.is_some_and(|p| p >= tree_size) {
                c.position = None;
                c.nf = None;
            }
            if c.spent_height.is_some_and(|h| h > fork) {
                c.spent_height = None;
            }
        }
    }
    /// Drops vaults whose locking transaction can no longer be mined, and spends that
    /// expired without a block. Of the vaults that are not this wallet's own, those their
    /// owner cancelled go [`DROP_CANCELLED_AFTER`] blocks after (nothing of them was for this
    /// wallet), and of the other closed ones the newest [`MAX_CLOSED`] are kept: whoever
    /// locks and claims back, block after block, does not make the wallet grow.
    pub(crate) fn vault_expire(&mut self, synced: u64) {
        let s = &mut self.state.vaults;
        let gone = |v: &Vault| v.height.is_none() && v.expiry.is_some_and(|e| e < synced);
        s.list.retain(|v| !gone(v));
        s.removed.retain(|v| !gone(v));
        s.refused.retain(|r| {
            !r.spent_height
                .is_some_and(|h| h + DROP_CANCELLED_AFTER < synced)
        });
        let theirs_closed = |v: &Vault| v.role != VaultRole::Owner && !v.is_open();
        s.list.retain(|v| {
            !(theirs_closed(v)
                && !v.imported
                && v.path != Some(VaultPath::Refund)
                && v.spent_height
                    .is_some_and(|h| h + DROP_CANCELLED_AFTER < synced))
        });
        let closed = s.list.iter().filter(|v| theirs_closed(v)).count();
        if closed > MAX_CLOSED {
            let mut by_age: Vec<u64> = s
                .list
                .iter()
                .filter(|v| theirs_closed(v))
                .map(|v| v.spent_height.unwrap_or(0))
                .collect();
            by_age.sort_unstable();
            let cut = by_age[closed - MAX_CLOSED];
            let mut over = closed - MAX_CLOSED;
            s.list.retain(|v| {
                let drop = over > 0 && theirs_closed(v) && v.spent_height.unwrap_or(0) <= cut;
                over -= drop as usize;
                !drop
            });
        }
        for v in s.list.iter_mut() {
            if v.pending_expiry.is_some_and(|e| e < synced) && v.spent_height.is_none() {
                v.pending_spend = None;
                v.pending_expiry = None;
            }
        }
        for c in s.coins.iter_mut() {
            if c.pending_expiry.is_some_and(|e| e < synced) && c.spent_height.is_none() {
                c.pending_spend = None;
                c.pending_expiry = None;
            }
        }
        s.touch();
        s.wake();
    }
}
#[cfg(test)]
mod tests;
