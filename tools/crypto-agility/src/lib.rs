//! Offline descriptions of the existing protocol. Nothing here decides chain validity.
//! Rules are chosen from the canonical network parameters at the object's own height.
//! A host must still run full consensus checks on headers, shares and transactions.
#![forbid(unsafe_code)]

use krypton_core::{Network, types};
use krypton_crypto::AlgorithmId;

pub const GENESIS_LABEL: &str = "KryptoHash-v1|StarkSpend-v1|X25519-MLKEM1024|LWMA-90|Shares-v1";
pub const MAINNET_GENESIS: &str =
    "3c10136cd72a74d673257249752522e0102b6268f5b8c348ba34ae36740ca3b3";

/// The original numeric space is deliberately closed. Do not transmute integers
/// or use Serde's enum representation as an unsigned wire code.
pub const REGISTERED: [AlgorithmId; 7] = [
    AlgorithmId::Rp64_256,
    AlgorithmId::Sha3_256,
    AlgorithmId::Blake3,
    AlgorithmId::HybridKemX25519MlKem1024,
    AlgorithmId::HybridSigMlDsa87SlhDsa256s,
    AlgorithmId::MlDsa87,
    AlgorithmId::StarkSpendV1,
];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    UnknownId,
    WrongPurpose,
    UnsupportedRevision,
    UnsupportedHeader,
    UnsupportedTransaction,
    InactiveTransaction,
    WrongGenesis,
}

pub fn registered(code: u16) -> Result<AlgorithmId, Error> {
    REGISTERED
        .iter()
        .copied()
        .find(|x| *x as u16 == code)
        .ok_or(Error::UnknownId)
}

/// One purpose can depend on several primitives. Descriptive names for suites
/// without a numeric ID are local labels only. Revision is the profile revision,
/// not the version of a crate, the protocol header or a new on-chain identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    HeaderAndTransactionIds,
    Work,
    Difficulty,
    ShareAccounting,
    SpendProof,
    NotesAndNullifiers,
    NoteTree,
    HistoryTree,
    LightProof,
    NoteEncryption,
    PeerSession,
    WalletFile,
    AccountKeys,
    Address,
    PaymentProof,
    AssetIssuer,
    Release,
    SwapLock,
    BitcoinLeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    purpose: Purpose,
    revision: u16,
    suite: &'static str,
    ids: &'static [AlgorithmId],
}

impl Binding {
    pub fn purpose(&self) -> Purpose {
        self.purpose
    }
    pub fn revision(&self) -> u16 {
        self.revision
    }
    pub fn suite(&self) -> &'static str {
        self.suite
    }
    /// Primary registered identifiers for this purpose, not the transitive
    /// dependencies of a construction (e.g. SHA3 for the PoW epoch seed).
    pub fn ids(&self) -> &'static [AlgorithmId] {
        self.ids
    }

    /// Exact comparison, including all components and order. Never negotiate
    /// down to a single algorithm when the profile calls for a hybrid.
    pub fn check(&self, revision: u16, ids: &[u16]) -> Result<(), Error> {
        if self.revision != revision {
            return Err(Error::UnsupportedRevision);
        }
        if ids.len() != self.ids.len() {
            return Err(Error::WrongPurpose);
        }
        for (&code, &expected) in ids.iter().zip(self.ids) {
            if registered(code)? != expected {
                return Err(Error::WrongPurpose);
            }
        }
        Ok(())
    }
}

use AlgorithmId::*;
use Purpose::*;

pub const PURPOSES: [Purpose; 19] = [
    HeaderAndTransactionIds,
    Work,
    Difficulty,
    ShareAccounting,
    SpendProof,
    NotesAndNullifiers,
    NoteTree,
    HistoryTree,
    LightProof,
    NoteEncryption,
    PeerSession,
    WalletFile,
    AccountKeys,
    Address,
    PaymentProof,
    AssetIssuer,
    Release,
    SwapLock,
    BitcoinLeg,
];

/// The match is exhaustive. Adding a use requires a deliberate binding.
/// The catalogue describes a suite, not permission to invoke it.
pub fn binding(purpose: Purpose) -> Binding {
    let (revision, suite, ids): (u16, _, &'static [AlgorithmId]) = match purpose {
        HeaderAndTransactionIds => (1, "Tagged SHA3-256", &[Sha3_256]),
        Work => (
            1,
            "KryptoHash-v1 / CPU, CUDA, OpenCL and light verification",
            &[Blake3],
        ),
        Difficulty => (1, "LWMA-90", &[]),
        ShareAccounting => (1, "Shares-v1 / KryptoHash-v1", &[Blake3]),
        SpendProof => (
            1,
            "StarkSpend-v1 / Winterfell, cubic extension",
            &[StarkSpendV1, Rp64_256, Sha3_256],
        ),
        NotesAndNullifiers => (
            1,
            "Rescue-Prime / distinct note and nullifier domains",
            &[Rp64_256],
        ),
        NoteTree => (1, "Rescue-Prime / binary commitment tree", &[Rp64_256]),
        HistoryTree => (1, "Work-committing MMR / SHA3-256", &[Sha3_256]),
        LightProof => (
            1,
            "FlyClient / MMR, sampled work and recent headers",
            &[Sha3_256, Blake3],
        ),
        NoteEncryption => (
            1,
            "X25519 + ML-KEM-1024 / XChaCha20-Poly1305",
            &[HybridKemX25519MlKem1024],
        ),
        PeerSession => (1, "X25519 + ML-KEM-768 / ChaCha20-Poly1305", &[]),
        WalletFile => (1, "Argon2id / XChaCha20-Poly1305", &[]),
        AccountKeys => (
            1,
            "Legacy BIP39 or phrase v2 / domain-separated SHAKE256",
            &[],
        ),
        Address => (
            2,
            "Address v2 / network-bound hybrid public key",
            &[HybridKemX25519MlKem1024],
        ),
        PaymentProof => (
            1,
            "Output disclosure / commitment and tagged SHA3-256 checksum",
            &[Rp64_256, Sha3_256],
        ),
        AssetIssuer => (1, "ML-DSA-87 / only where assets are active", &[MlDsa87]),
        Release => (
            1,
            "ML-DSA-87 AND SLH-DSA-SHAKE-256s",
            &[HybridSigMlDsa87SlhDsa256s],
        ),
        SwapLock => (1, "SHA-256 / GNR lock and refund", &[]),
        BitcoinLeg => (1, "Bitcoin SHA-256, secp256k1 and CLTV", &[]),
    };
    Binding {
        purpose,
        revision,
        suite,
        ids,
    }
}

/// A read-only projection. No mutable schedule, remote configuration or
/// caller-supplied ChainParams. Historical results never depend on the tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    network: Network,
    height: u64,
    locks: bool,
    assets: bool,
}

impl Profile {
    pub fn at(network: Network, height: u64) -> Self {
        let p = network.params();
        Self {
            network,
            height,
            // MAX is the project's unscheduled sentinel, not a proposed activation.
            locks: p.lock_height != u64::MAX && height >= p.lock_height,
            assets: p.assets_height != u64::MAX && height >= p.assets_height,
        }
    }

    pub fn network(&self) -> Network {
        self.network
    }
    pub fn height(&self) -> u64 {
        self.height
    }
    pub fn locks(&self) -> bool {
        self.locks
    }
    pub fn assets(&self) -> bool {
        self.assets
    }

    /// Project the catalogue onto this network and height. Only native
    /// transaction features have height gates. Off-chain purposes (including
    /// the Bitcoin leg) describe software capabilities, never eligibility to spend.
    pub fn binding_for(&self, purpose: Purpose) -> Result<Binding, Error> {
        match purpose {
            SwapLock if !self.locks => Err(Error::InactiveTransaction),
            AssetIssuer if !self.assets => Err(Error::InactiveTransaction),
            _ => Ok(binding(purpose)),
        }
    }

    pub fn check_header_version(&self, version: u32) -> Result<(), Error> {
        match version {
            types::HEADER_VERSION => Ok(()),
            _ => Err(Error::UnsupportedHeader),
        }
    }

    /// Format availability only. Structure, proofs, locks, state, fees,
    /// nullifiers and contextual checks remain the validator's responsibility.
    pub fn check_transaction_version(&self, version: u16) -> Result<(), Error> {
        match version {
            types::TX_VERSION => Ok(()),
            types::TX_VERSION_LOCK if self.locks => Ok(()),
            types::TX_VERSION_ASSET if self.assets => Ok(()),
            types::TX_VERSION_LOCK | types::TX_VERSION_ASSET => Err(Error::InactiveTransaction),
            _ => Err(Error::UnsupportedTransaction),
        }
    }
}

pub fn check_mainnet_genesis() -> Result<(), Error> {
    let p = Network::Mainnet.params();
    let hash = krypton_core::consensus::genesis_block(&p).hash();
    if hex::encode(hash) != MAINNET_GENESIS {
        return Err(Error::WrongGenesis);
    }
    Ok(())
}

/// Check the version envelope before comparing historical fixtures. Each
/// share is evaluated at its mining height, independently of inclusion.
/// This does not validate bodies, work, authorship, state or proof bytes.
pub fn inspect_block(network: Network, block: &krypton_core::Block) -> Result<(), Error> {
    let h = &block.header;
    let profile = Profile::at(network, h.height);
    profile.check_header_version(h.version)?;
    if h.height == 0 && *block != krypton_core::consensus::genesis_block(&network.params()) {
        return Err(Error::WrongGenesis);
    }
    for share in &block.shares {
        Profile::at(network, share.height).check_header_version(share.version)?;
    }
    for tx in &block.txs {
        profile.check_transaction_version(tx.version)?;
    }
    Ok(())
}

/// Inventory tip, recent and sampled header formats, including samples
/// before the activation boundary. A successful inventory is not a proof.
pub fn inspect_light_headers(
    network: Network,
    proof: &krypton_light::FlyProof,
) -> Result<(), Error> {
    let headers = std::iter::once(&proof.tip)
        .chain(&proof.recent)
        .chain(proof.samples.iter().map(|s| &s.header));
    for h in headers {
        Profile::at(network, h.height).check_header_version(h.version)?;
        if h.height == 0 && h != &krypton_core::consensus::genesis_block(&network.params()).header {
            return Err(Error::WrongGenesis);
        }
    }
    Ok(())
}
