//! The SDK's database (redb). Every change is one ACID transaction written to disk before
//! it returns, so a crash leaves either the state before it or the state after it.
//!
//! Deposits are keyed by `<txid>:<output>`: the same payment can never be recorded, or
//! credited, twice. Every status change gets the next sequence number, which is what
//! `GET /deposits?since=` pages through.

use anyhow::{Context, Result, bail, ensure};
use redb::{Database, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use std::path::Path;

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
const DEPOSITS: TableDefinition<&str, &[u8]> = TableDefinition::new("deposits");
const DEPOSIT_SEQ: TableDefinition<u64, &str> = TableDefinition::new("deposit_seq");
const NOTE_INDEX: TableDefinition<&str, &str> = TableDefinition::new("note_index");
const REFERENCES: TableDefinition<&str, &str> = TableDefinition::new("references");
const ACCOUNTS: TableDefinition<&str, &str> = TableDefinition::new("accounts");
const WITHDRAWALS: TableDefinition<&str, &[u8]> = TableDefinition::new("withdrawals");
const CHALLENGES: TableDefinition<&str, &[u8]> = TableDefinition::new("challenges");
const CHALLENGE_PAYMENTS: TableDefinition<&str, &str> = TableDefinition::new("challenge_payments");
const STATUS_COUNTS: TableDefinition<&str, u64> = TableDefinition::new("status_counts");
/// Wallet sends an operator declared not to be the payment of any withdrawal.
const ACK_SENDS: TableDefinition<&str, &str> = TableDefinition::new("ack_sends");

const SCHEMA: &[u8] = b"1";

/// What the wallet remembers of this database (in its encrypted file), to notice a
/// database that was replaced, deleted or restored from an older backup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub db_id: String,
    /// The last deposit sequence number.
    pub seq: u64,
    /// Withdrawal changes so far.
    pub wseq: u64,
    pub withdrawals: u64,
}

impl Mark {
    /// Why `self` (the database now) cannot be the database `wallet` remembers, if so.
    pub fn behind(&self, wallet: &Mark) -> Option<String> {
        if self.db_id != wallet.db_id {
            return Some(format!(
                "the database (id {}) is not the one this wallet last worked with (id {}): it was replaced or deleted",
                self.db_id, wallet.db_id
            ));
        }
        if self.seq < wallet.seq || self.wseq < wallet.wseq || self.withdrawals < wallet.withdrawals
        {
            return Some(format!(
                "the database is older than this wallet's record of it (deposit seq {} < {}, withdrawal changes {} < {}, or withdrawals {} < {}): restored from a backup?",
                self.seq, wallet.seq, self.wseq, wallet.wseq, self.withdrawals, wallet.withdrawals
            ));
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepositStatus {
    /// Its memo names an account; waiting for confirmations.
    Pending,
    /// Credited to its account (final unless reversed by a reorganisation).
    Credited,
    /// The memo names no reference of this exchange: manual queue, never credited by itself.
    Unknown,
    /// Not credited yet, and its block left the chain; back if the payment is mined again.
    Orphaned,
    /// It was credited and its block left the chain: the operator must act.
    Reversed,
    /// A payment for a sender check (`/challenges`), not a deposit.
    Challenge,
    /// Below `deposits.min_amount`.
    Dust,
    /// A Krypton coin, not GNR: manual queue.
    NotGnr,
    /// An output of a transaction that spends this wallet's own notes (change, a merge):
    /// the exchange's own money, never a deposit and never assignable.
    Own,
}

impl DepositStatus {
    const ALL: [DepositStatus; 9] = [
        Self::Pending,
        Self::Credited,
        Self::Unknown,
        Self::Orphaned,
        Self::Reversed,
        Self::Challenge,
        Self::Dust,
        Self::NotGnr,
        Self::Own,
    ];
    fn name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }
}

impl DepositStatus {
    pub fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deposit {
    pub key: String,
    pub txid: String,
    pub output: u8,
    /// Note commitment (hex).
    pub cm: String,
    /// krypton (1 GNR = 100,000,000).
    pub amount: u64,
    /// The memo as received, control and invisible formatting characters removed.
    pub memo: String,
    /// Characters were removed from the memo (it may have been made to look different).
    #[serde(default)]
    pub memo_flagged: bool,
    pub reference: Option<String>,
    pub account: Option<String>,
    pub height: u64,
    pub block_hash: String,
    pub confirmations: u64,
    pub status: DepositStatus,
    /// For an orphaned deposit: the status it goes back to if mined again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_status: Option<DepositStatus>,
    pub first_seen: u64,
    pub updated: u64,
    #[serde(default)]
    pub credited_at: Option<u64>,
    #[serde(default)]
    pub reversed_at: Option<u64>,
    /// Set when an operator assigned an unknown deposit to an account.
    #[serde(default)]
    pub assigned_by: Option<String>,
    /// For a reversed deposit: the height at which the same payment was seen again.
    #[serde(default)]
    pub seen_again_height: Option<u64>,
    pub seq: u64,
}

impl Deposit {
    pub fn key_of(txid: &str, output: u8) -> String {
        format!("{txid}:{output}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawalStatus {
    Queued,
    /// The wallet merges notes first; the payment follows once the merges are in a block.
    Merging,
    /// Being proven and submitted. Found in this state after a restart, it becomes
    /// `submitted` (if the wallet has the transaction) or `needs_review`; never sent again.
    Sending,
    Submitted,
    Confirmed,
    /// Never mined before its expiry height; the wallet freed the coins. Not retried: the
    /// exchange makes a new withdrawal (new id) if it still wants to pay.
    Expired,
    Cancelled,
    /// It is unknown whether the payment went out, or the wallet already shows a payment
    /// with the same details that no withdrawal claims: an operator resolves it.
    NeedsReview,
    /// The node refused it repeatedly (`last_error` says why): nothing was paid, it is not
    /// tried again. The exchange makes a new withdrawal (new id) if it still wants to pay.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withdrawal {
    pub id: String,
    pub address: String,
    pub amount: u64,
    pub memo: String,
    pub status: WithdrawalStatus,
    #[serde(default)]
    pub fee: Option<u64>,
    #[serde(default)]
    pub txid: Option<String>,
    /// The payment proof (`gnrpay1...`) for the exchange's own records.
    #[serde(default)]
    pub proof: Option<String>,
    #[serde(default)]
    pub expiry: Option<u64>,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub confirmations: u64,
    pub created: u64,
    pub updated: u64,
    #[serde(default)]
    pub started_at: Option<u64>,
    /// The wallet's height when sending started.
    #[serde(default)]
    pub started_height: Option<u64>,
    /// Wallet payments with the same details that no withdrawal claims (for review).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
    #[serde(default)]
    pub rebroadcasts: u32,
    /// How often the node explicitly refused it.
    #[serde(default)]
    pub refusals: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    /// The signed transaction (hex), kept to rebroadcast it until its expiry.
    #[serde(default)]
    pub raw_tx: Option<String>,
}

impl Withdrawal {
    /// What the API shows: everything but the raw transaction.
    pub fn view(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.remove("raw_tx");
        }
        v
    }
    fn same_request(&self, o: &Withdrawal) -> bool {
        self.address == o.address && self.amount == o.amount && self.memo == o.memo
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeRecord {
    pub nonce: String,
    pub text: String,
    pub issued: u64,
    pub expires_at: u64,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub used_by: Option<String>,
    #[serde(default)]
    pub used_at: Option<u64>,
}

/// What [`Store::check`] found and repaired at start.
#[derive(Debug, Default, Clone, Serialize)]
pub struct CheckReport {
    pub deposits: usize,
    pub withdrawals: usize,
    pub challenges: usize,
    pub references: usize,
    pub repaired_index_entries: usize,
}

pub struct Store {
    db: Database,
}

fn json<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(v)?)
}

fn parse<T: serde::de::DeserializeOwned>(b: &[u8], what: &str) -> Result<T> {
    serde_json::from_slice(b).with_context(|| format!("corrupt {what} record"))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Database::create(path)
            .with_context(|| format!("cannot open the database {}", path.display()))?;
        let tx = db.begin_write()?;
        {
            tx.open_table(META)?;
            tx.open_table(DEPOSITS)?;
            tx.open_table(DEPOSIT_SEQ)?;
            tx.open_table(NOTE_INDEX)?;
            tx.open_table(REFERENCES)?;
            tx.open_table(ACCOUNTS)?;
            tx.open_table(WITHDRAWALS)?;
            tx.open_table(CHALLENGES)?;
            tx.open_table(CHALLENGE_PAYMENTS)?;
            tx.open_table(STATUS_COUNTS)?;
            tx.open_table(ACK_SENDS)?;
            let mut meta = tx.open_table(META)?;
            if meta.get("db_id")?.is_none() {
                let mut id = [0u8; 16];
                rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut id);
                meta.insert("db_id", hex::encode(id).as_bytes())?;
            }
        }
        tx.commit()?;
        Ok(Self { db })
    }

    fn meta_u64(t: &impl ReadableTable<&'static str, &'static [u8]>, k: &str) -> Result<u64> {
        Ok(t.get(k)?
            .and_then(|g| g.value().try_into().ok().map(u64::from_le_bytes))
            .unwrap_or(0))
    }

    /// A random id made when the database was created: a new id means a new database.
    pub fn db_id(&self) -> Result<String> {
        let r = self.db.begin_read()?;
        let t = r.open_table(META)?;
        Ok(t.get("db_id")?
            .map(|g| String::from_utf8_lossy(g.value()).into_owned())
            .unwrap_or_default())
    }

    /// The database's high-water mark (see [`Mark`]).
    pub fn mark(&self) -> Result<Mark> {
        let r = self.db.begin_read()?;
        let t = r.open_table(META)?;
        Ok(Mark {
            db_id: t
                .get("db_id")?
                .map(|g| String::from_utf8_lossy(g.value()).into_owned())
                .unwrap_or_default(),
            seq: Self::meta_u64(&t, "seq")?,
            wseq: Self::meta_u64(&t, "wseq")?,
            withdrawals: r.open_table(WITHDRAWALS)?.len()?,
        })
    }

    fn bump_wseq(tx: &redb::WriteTransaction) -> Result<()> {
        let mut t = tx.open_table(META)?;
        let n = Self::meta_u64(&t, "wseq")? + 1;
        t.insert("wseq", n.to_le_bytes().as_slice())?;
        Ok(())
    }

    /// Wallet sends an operator declared not to belong to any withdrawal.
    pub fn acknowledged(&self, txid: &str) -> Result<bool> {
        let r = self.db.begin_read()?;
        Ok(r.open_table(ACK_SENDS)?.get(txid)?.is_some())
    }

    /// Every txid any withdrawal claims.
    pub fn withdrawal_txids(&self) -> Result<std::collections::HashSet<String>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(WITHDRAWALS)?;
        let mut out = std::collections::HashSet::new();
        for e in t.iter()? {
            let (_, v) = e?;
            let w: Withdrawal = parse(v.value(), "withdrawal")?;
            out.extend(w.txid);
        }
        Ok(out)
    }

    /// Binds the database to one network, wallet and exchange id at first use, and refuses
    /// it afterwards for any other: deposits of one wallet are never mixed with another's.
    pub fn bind(&self, network: &str, wallet_fingerprint: &str, exchange_id: &str) -> Result<()> {
        let tx = self.db.begin_write()?;
        {
            let mut t = tx.open_table(META)?;
            for (k, v) in [
                ("schema", SCHEMA),
                ("network", network.as_bytes()),
                ("wallet", wallet_fingerprint.as_bytes()),
                ("exchange_id", exchange_id.as_bytes()),
            ] {
                let have = t.get(k)?.map(|g| g.value().to_vec());
                match have {
                    Some(h) if h != v => bail!(
                        "this database belongs to another {} ({}); use another data_dir",
                        if k == "schema" { "SDK version" } else { k },
                        String::from_utf8_lossy(&h)
                    ),
                    Some(_) => {}
                    None => {
                        t.insert(k, v)?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Reads every record and checks the indexes; with `repair`, rebuilds an index that
    /// does not match its records (in one transaction), else only counts what it would
    /// repair. A record that cannot be read is an error.
    pub fn check(&self, repair: bool) -> Result<CheckReport> {
        let mut rep = CheckReport::default();
        let tx = self.db.begin_write()?;
        {
            let deps = tx.open_table(DEPOSITS)?;
            let mut want_seq = std::collections::BTreeMap::new();
            let mut want_cm = std::collections::BTreeMap::new();
            let mut want_counts: std::collections::BTreeMap<String, u64> =
                DepositStatus::ALL.iter().map(|s| (s.name(), 0)).collect();
            let mut max_seq = 0u64;
            for e in deps.iter()? {
                let (k, v) = e?;
                let d: Deposit = parse(v.value(), "deposit")?;
                ensure!(d.key == k.value(), "corrupt deposit record {}", k.value());
                ensure!(
                    want_seq.insert(d.seq, d.key.clone()).is_none(),
                    "two deposits share sequence number {}",
                    d.seq
                );
                *want_counts.entry(d.status.name()).or_default() += 1;
                want_cm.insert(d.cm.clone(), d.key.clone());
                max_seq = max_seq.max(d.seq);
                rep.deposits += 1;
            }
            drop(deps);
            let mut seq = tx.open_table(DEPOSIT_SEQ)?;
            let have: Vec<(u64, String)> = seq
                .iter()?
                .map(|e| e.map(|(k, v)| (k.value(), v.value().to_string())))
                .collect::<Result<_, _>>()?;
            let have_map: std::collections::BTreeMap<u64, String> = have.into_iter().collect();
            if have_map != want_seq {
                rep.repaired_index_entries += have_map.len().abs_diff(want_seq.len()).max(1);
                seq.retain(|_, _| false)?;
                for (s, k) in &want_seq {
                    seq.insert(*s, k.as_str())?;
                }
            }
            drop(seq);
            let mut cm = tx.open_table(NOTE_INDEX)?;
            let have: std::collections::BTreeMap<String, String> = cm
                .iter()?
                .map(|e| e.map(|(k, v)| (k.value().to_string(), v.value().to_string())))
                .collect::<Result<_, _>>()?;
            if have != want_cm {
                rep.repaired_index_entries += have.len().abs_diff(want_cm.len()).max(1);
                cm.retain(|_, _| false)?;
                for (c, k) in &want_cm {
                    cm.insert(c.as_str(), k.as_str())?;
                }
            }
            drop(cm);
            let mut counts = tx.open_table(STATUS_COUNTS)?;
            let have: std::collections::BTreeMap<String, u64> = counts
                .iter()?
                .map(|e| e.map(|(k, v)| (k.value().to_string(), v.value())))
                .collect::<Result<_, _>>()?;
            let have_full: std::collections::BTreeMap<String, u64> = want_counts
                .keys()
                .map(|k| (k.clone(), have.get(k).copied().unwrap_or(0)))
                .collect();
            if have_full != want_counts {
                rep.repaired_index_entries += 1;
                counts.retain(|_, _| false)?;
                for (k, n) in &want_counts {
                    counts.insert(k.as_str(), *n)?;
                }
            }
            drop(counts);
            let mut meta = tx.open_table(META)?;
            let next = meta
                .get("seq")?
                .and_then(|g| g.value().try_into().ok().map(u64::from_le_bytes))
                .unwrap_or(0);
            if next < max_seq {
                meta.insert("seq", max_seq.to_le_bytes().as_slice())?;
                rep.repaired_index_entries += 1;
            }
            drop(meta);
            for e in tx.open_table(WITHDRAWALS)?.iter()? {
                let (_, v) = e?;
                parse::<Withdrawal>(v.value(), "withdrawal")?;
                rep.withdrawals += 1;
            }
            for e in tx.open_table(CHALLENGES)?.iter()? {
                let (_, v) = e?;
                parse::<ChallengeRecord>(v.value(), "challenge")?;
                rep.challenges += 1;
            }
            let refs = tx.open_table(REFERENCES)?;
            let accts = tx.open_table(ACCOUNTS)?;
            for e in refs.iter()? {
                let (r, a) = e?;
                let back = accts.get(a.value())?.map(|g| g.value().to_string());
                ensure!(
                    back.as_deref() == Some(r.value()),
                    "reference {} and its account do not match",
                    r.value()
                );
                rep.references += 1;
            }
            ensure!(
                accts.len()? as usize == rep.references,
                "references and accounts do not match"
            );
        }
        if repair {
            tx.commit()?;
        } else {
            tx.abort()?;
        }
        Ok(rep)
    }

    // ---- deposits ----

    pub fn deposit(&self, key: &str) -> Result<Option<Deposit>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(DEPOSITS)?;
        t.get(key)?.map(|v| parse(v.value(), "deposit")).transpose()
    }

    pub fn deposit_key_by_cm(&self, cm: &str) -> Result<Option<String>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(NOTE_INDEX)?;
        Ok(t.get(cm)?.map(|v| v.value().to_string()))
    }

    /// Writes deposits in one transaction. A deposit whose status (or account) changed, or
    /// that is new, gets the next sequence number; confirmation counts alone do not.
    pub fn save_deposits(&self, list: &mut [Deposit]) -> Result<()> {
        if list.is_empty() {
            return Ok(());
        }
        let tx = self.db.begin_write()?;
        Self::put_deposits(&tx, list)?;
        tx.commit()?;
        Ok(())
    }

    fn put_deposits(tx: &redb::WriteTransaction, list: &mut [Deposit]) -> Result<()> {
        {
            let mut deps = tx.open_table(DEPOSITS)?;
            let mut seq = tx.open_table(DEPOSIT_SEQ)?;
            let mut cm = tx.open_table(NOTE_INDEX)?;
            let mut meta = tx.open_table(META)?;
            let mut counts = tx.open_table(STATUS_COUNTS)?;
            let mut next = meta
                .get("seq")?
                .and_then(|g| g.value().try_into().ok().map(u64::from_le_bytes))
                .unwrap_or(0);
            for d in list.iter_mut() {
                let old: Option<Deposit> = deps
                    .get(d.key.as_str())?
                    .map(|v| parse(v.value(), "deposit"))
                    .transpose()?;
                if old.as_ref().is_none_or(|o| o.status != d.status) {
                    if let Some(o) = &old {
                        let k = o.status.name();
                        let n = counts.get(k.as_str())?.map_or(0, |g| g.value());
                        counts.insert(k.as_str(), n.saturating_sub(1))?;
                    }
                    let k = d.status.name();
                    let n = counts.get(k.as_str())?.map_or(0, |g| g.value());
                    counts.insert(k.as_str(), n + 1)?;
                }
                let changed = old.as_ref().is_none_or(|o| {
                    o.status != d.status
                        || o.account != d.account
                        || o.height != d.height
                        || o.block_hash != d.block_hash
                });
                if changed {
                    if let Some(o) = &old {
                        seq.remove(o.seq)?;
                    }
                    next += 1;
                    d.seq = next;
                    seq.insert(d.seq, d.key.as_str())?;
                } else if let Some(o) = &old {
                    d.seq = o.seq;
                }
                if old.is_none() {
                    if let Some(k) = cm.get(d.cm.as_str())?
                        && k.value() != d.key
                    {
                        bail!("note {} is recorded under another payment", d.cm);
                    }
                    cm.insert(d.cm.as_str(), d.key.as_str())?;
                }
                deps.insert(d.key.as_str(), json(d)?.as_slice())?;
            }
            meta.insert("seq", next.to_le_bytes().as_slice())?;
        }
        Ok(())
    }

    /// Deposits whose last change has a sequence number above `since`, oldest change first.
    pub fn deposits_since(
        &self,
        since: u64,
        limit: usize,
        status: Option<DepositStatus>,
    ) -> Result<Vec<Deposit>> {
        let r = self.db.begin_read()?;
        let seq = r.open_table(DEPOSIT_SEQ)?;
        let deps = r.open_table(DEPOSITS)?;
        let mut out = Vec::new();
        for e in seq.range(since.saturating_add(1)..)? {
            let (_, k) = e?;
            if let Some(v) = deps.get(k.value())? {
                let d: Deposit = parse(v.value(), "deposit")?;
                if status.is_none_or(|s| s == d.status) {
                    out.push(d);
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Deposits that are still watched for reorganisations or confirmations.
    pub fn open_deposits(&self) -> Result<Vec<Deposit>> {
        let r = self.db.begin_read()?;
        let deps = r.open_table(DEPOSITS)?;
        let mut out = Vec::new();
        for e in deps.iter()? {
            let (_, v) = e?;
            let d: Deposit = parse(v.value(), "deposit")?;
            if d.status != DepositStatus::Reversed {
                out.push(d);
            }
        }
        Ok(out)
    }

    pub fn count_deposits(&self, status: DepositStatus) -> Result<usize> {
        let r = self.db.begin_read()?;
        let t = r.open_table(STATUS_COUNTS)?;
        Ok(t.get(status.name().as_str())?.map_or(0, |g| g.value()) as usize)
    }

    /// The operator's explicit decision: an unknown GNR deposit goes to `account`.
    /// It is then credited like any other once it has its confirmations.
    pub fn assign_deposit(
        &self,
        key: &str,
        account: &str,
        operator: &str,
        now: u64,
    ) -> Result<Deposit> {
        let tx = self.db.begin_write()?;
        let d = {
            let deps = tx.open_table(DEPOSITS)?;
            let mut d: Deposit = deps
                .get(key)?
                .map(|v| parse(v.value(), "deposit"))
                .transpose()?
                .context(
                    "NOT_FOUND: no such deposit in this exchange's records (is the wallet synced?)",
                )?;
            ensure!(
                d.status == DepositStatus::Unknown,
                "CONFLICT: only a GNR deposit in the manual queue can be assigned (this one is {:?})",
                d.status
            );
            d.account = Some(account.to_string());
            d.assigned_by = Some(operator.to_string());
            d.status = DepositStatus::Pending;
            d.updated = now;
            d
        };
        let mut v = [d];
        Self::put_deposits(&tx, &mut v)?;
        tx.commit()?;
        let [d] = v;
        Ok(d)
    }

    // ---- references ----

    /// The account's reference, made at first use.
    pub fn reference_for(&self, account: &str, prefix: &str) -> Result<(String, bool)> {
        let tx = self.db.begin_write()?;
        let out = {
            let mut accts = tx.open_table(ACCOUNTS)?;
            let mut refs = tx.open_table(REFERENCES)?;
            if let Some(r) = accts.get(account)? {
                (r.value().to_string(), false)
            } else {
                let mut r = crate::reference::generate(prefix);
                while refs.get(r.as_str())?.is_some() {
                    r = crate::reference::generate(prefix);
                }
                refs.insert(r.as_str(), account)?;
                accts.insert(account, r.as_str())?;
                (r, true)
            }
        };
        tx.commit()?;
        Ok(out)
    }

    pub fn account_of(&self, reference: &str) -> Result<Option<String>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(REFERENCES)?;
        Ok(t.get(reference)?.map(|v| v.value().to_string()))
    }

    // ---- withdrawals ----

    pub fn withdrawal(&self, id: &str) -> Result<Option<Withdrawal>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(WITHDRAWALS)?;
        t.get(id)?
            .map(|v| parse(v.value(), "withdrawal"))
            .transpose()
    }

    /// Records a new withdrawal, or returns the existing one with the same id (`false`).
    /// The same id with other details is refused: an id is never paid twice.
    pub fn insert_withdrawal(
        &self,
        w: &Withdrawal,
        max_queue: usize,
    ) -> Result<(Withdrawal, bool)> {
        let tx = self.db.begin_write()?;
        let out = {
            let mut t = tx.open_table(WITHDRAWALS)?;
            let old: Option<Withdrawal> = t
                .get(w.id.as_str())?
                .map(|v| parse(v.value(), "withdrawal"))
                .transpose()?;
            if let Some(o) = old {
                if !o.same_request(w) {
                    bail!(
                        "CONFLICT: withdrawal {} exists with other details; an id is used once",
                        w.id
                    );
                }
                (o, false)
            } else {
                let mut queued = 0usize;
                for e in t.iter()? {
                    let (_, v) = e?;
                    let x: Withdrawal = parse(v.value(), "withdrawal")?;
                    if matches!(
                        x.status,
                        WithdrawalStatus::Queued | WithdrawalStatus::Merging
                    ) {
                        queued += 1;
                    }
                }
                ensure!(queued < max_queue, "BUSY: the withdrawal queue is full");
                t.insert(w.id.as_str(), json(w)?.as_slice())?;
                (w.clone(), true)
            }
        };
        if out.1 {
            Self::bump_wseq(&tx)?;
        }
        tx.commit()?;
        Ok(out)
    }

    pub fn save_withdrawal(&self, w: &Withdrawal) -> Result<()> {
        let tx = self.db.begin_write()?;
        tx.open_table(WITHDRAWALS)?
            .insert(w.id.as_str(), json(w)?.as_slice())?;
        Self::bump_wseq(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Records that the operator declared these wallet sends not to be any withdrawal's.
    pub fn acknowledge_sends(&self, txids: &[String], operator: &str) -> Result<()> {
        let tx = self.db.begin_write()?;
        {
            let mut t = tx.open_table(ACK_SENDS)?;
            for id in txids {
                t.insert(id.as_str(), operator)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Changes a withdrawal only if it is still in one of `from` (checked in the same
    /// transaction), so two actions on one withdrawal cannot both succeed.
    pub fn transition_withdrawal(
        &self,
        id: &str,
        from: &[WithdrawalStatus],
        f: impl FnOnce(&mut Withdrawal),
    ) -> Result<Withdrawal> {
        let tx = self.db.begin_write()?;
        let w = {
            let mut t = tx.open_table(WITHDRAWALS)?;
            let mut w: Withdrawal = t
                .get(id)?
                .map(|v| parse(v.value(), "withdrawal"))
                .transpose()?
                .context("NOT_FOUND: no such withdrawal")?;
            ensure!(
                from.contains(&w.status),
                "CONFLICT: withdrawal {id} is {:?}",
                w.status
            );
            f(&mut w);
            t.insert(id, json(&w)?.as_slice())?;
            w
        };
        Self::bump_wseq(&tx)?;
        tx.commit()?;
        Ok(w)
    }

    pub fn withdrawals_in(&self, statuses: &[WithdrawalStatus]) -> Result<Vec<Withdrawal>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(WITHDRAWALS)?;
        let mut out = Vec::new();
        for e in t.iter()? {
            let (_, v) = e?;
            let w: Withdrawal = parse(v.value(), "withdrawal")?;
            if statuses.contains(&w.status) {
                out.push(w);
            }
        }
        out.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        Ok(out)
    }

    // ---- challenges ----

    /// Stores a new challenge; challenges expired for a week are dropped first.
    pub fn insert_challenge(&self, c: &ChallengeRecord, max_open: usize, now: u64) -> Result<()> {
        let tx = self.db.begin_write()?;
        {
            let mut t = tx.open_table(CHALLENGES)?;
            let mut open = 0usize;
            let mut stale = Vec::new();
            for e in t.iter()? {
                let (k, v) = e?;
                let x: ChallengeRecord = parse(v.value(), "challenge")?;
                if x.expires_at + 7 * 86_400 < now {
                    stale.push(k.value().to_string());
                } else if x.used_by.is_none() && x.expires_at >= now {
                    open += 1;
                }
            }
            for k in stale {
                t.remove(k.as_str())?;
            }
            ensure!(open < max_open, "BUSY: too many open challenges");
            ensure!(
                t.get(c.nonce.as_str())?.is_none(),
                "challenge nonce collision"
            );
            t.insert(c.nonce.as_str(), json(c)?.as_slice())?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn challenge(&self, nonce: &str) -> Result<Option<ChallengeRecord>> {
        let r = self.db.begin_read()?;
        let t = r.open_table(CHALLENGES)?;
        t.get(nonce)?
            .map(|v| parse(v.value(), "challenge"))
            .transpose()
    }

    /// Marks a challenge used by one payment, atomically: a challenge is used once, and a
    /// payment answers one challenge.
    pub fn use_challenge(&self, nonce: &str, payment: &str, now: u64) -> Result<ChallengeRecord> {
        let tx = self.db.begin_write()?;
        let c = {
            let mut t = tx.open_table(CHALLENGES)?;
            let mut p = tx.open_table(CHALLENGE_PAYMENTS)?;
            let mut c: ChallengeRecord = t
                .get(nonce)?
                .map(|v| parse(v.value(), "challenge"))
                .transpose()?
                .context("REJECTED: unknown challenge")?;
            ensure!(
                c.used_by.is_none(),
                "REPLAY: this challenge was already used"
            );
            ensure!(
                p.get(payment)?.is_none(),
                "REPLAY: this payment already answered another challenge"
            );
            c.used_by = Some(payment.to_string());
            c.used_at = Some(now);
            t.insert(nonce, json(&c)?.as_slice())?;
            p.insert(payment, nonce)?;
            c
        };
        tx.commit()?;
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn dep(txid: &str, out: u8, status: DepositStatus) -> Deposit {
        Deposit {
            key: Deposit::key_of(txid, out),
            txid: txid.into(),
            output: out,
            cm: format!("cm-{txid}-{out}"),
            amount: 100,
            memo: "m".into(),
            memo_flagged: false,
            reference: None,
            account: None,
            height: 5,
            block_hash: "h5".into(),
            confirmations: 1,
            status,
            prev_status: None,
            first_seen: 1,
            updated: 1,
            credited_at: None,
            reversed_at: None,
            assigned_by: None,
            seen_again_height: None,
            seq: 0,
        }
    }

    fn wd(id: &str, amount: u64) -> Withdrawal {
        Withdrawal {
            id: id.into(),
            address: "addr".into(),
            amount,
            memo: "x".into(),
            status: WithdrawalStatus::Queued,
            fee: None,
            txid: None,
            proof: None,
            expiry: None,
            height: None,
            confirmations: 0,
            created: 1,
            updated: 1,
            started_at: None,
            started_height: None,
            candidates: vec![],
            rebroadcasts: 0,
            refusals: 0,
            last_error: None,
            raw_tx: Some("00".into()),
        }
    }

    #[test]
    fn deposits_are_idempotent_and_sequenced() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let mut a = vec![
            dep("aa", 0, DepositStatus::Pending),
            dep("bb", 1, DepositStatus::Unknown),
        ];
        s.save_deposits(&mut a).unwrap();
        assert_eq!((a[0].seq, a[1].seq), (1, 2));
        // Saving the same deposit again changes nothing; confirmations alone keep the seq.
        let mut again = vec![dep("aa", 0, DepositStatus::Pending)];
        again[0].confirmations = 7;
        s.save_deposits(&mut again).unwrap();
        assert_eq!(again[0].seq, 1);
        assert_eq!(s.deposit("aa:0").unwrap().unwrap().confirmations, 7);
        // A status change moves it to the end of the feed.
        let mut c = vec![dep("aa", 0, DepositStatus::Credited)];
        s.save_deposits(&mut c).unwrap();
        assert_eq!(c[0].seq, 3);
        let feed: Vec<_> = s.deposits_since(0, 100, None).unwrap();
        assert_eq!(
            feed.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(),
            ["bb:1", "aa:0"]
        );
        assert_eq!(s.deposits_since(2, 100, None).unwrap().len(), 1);
        assert_eq!(
            s.deposits_since(0, 100, Some(DepositStatus::Unknown))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            s.deposit_key_by_cm("cm-aa-0").unwrap().as_deref(),
            Some("aa:0")
        );
        assert_eq!(s.count_deposits(DepositStatus::Credited).unwrap(), 1);
    }

    #[test]
    fn reopen_check_and_index_repair() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.redb");
        {
            let s = Store::open(&p).unwrap();
            s.bind("devnet", "w1", "ex").unwrap();
            let mut a = vec![
                dep("aa", 0, DepositStatus::Pending),
                dep("bb", 0, DepositStatus::Pending),
            ];
            s.save_deposits(&mut a).unwrap();
            s.reference_for("alice", "GX").unwrap();
            // Simulate a damaged index.
            let tx = s.db.begin_write().unwrap();
            tx.open_table(DEPOSIT_SEQ).unwrap().remove(1).unwrap();
            tx.open_table(NOTE_INDEX)
                .unwrap()
                .insert("junk", "zz:0")
                .unwrap();
            tx.commit().unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert!(
            s.bind("devnet", "w2", "ex")
                .unwrap_err()
                .to_string()
                .contains("wallet")
        );
        assert!(s.bind("mainnet", "w1", "ex").is_err());
        s.bind("devnet", "w1", "ex").unwrap();
        // A read-only check finds the damage and leaves it.
        let r = s.check(false).unwrap();
        assert!(r.repaired_index_entries >= 2, "{r:?}");
        assert_eq!(
            s.check(false).unwrap().repaired_index_entries,
            r.repaired_index_entries
        );
        let r = s.check(true).unwrap();
        assert_eq!((r.deposits, r.references), (2, 1));
        assert!(r.repaired_index_entries >= 2, "{r:?}");
        assert_eq!(s.check(true).unwrap().repaired_index_entries, 0);
        assert_eq!(s.deposits_since(0, 10, None).unwrap().len(), 2);
        assert_eq!(s.deposit_key_by_cm("junk").unwrap(), None);
        assert_eq!(s.count_deposits(DepositStatus::Pending).unwrap(), 2);
    }

    #[test]
    fn a_replaced_or_older_database_is_noticed() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let id = s.db_id().unwrap();
        assert_eq!(id.len(), 32);
        let backup = s.mark().unwrap();
        s.save_deposits(&mut [dep("aa", 0, DepositStatus::Pending)])
            .unwrap();
        s.insert_withdrawal(&wd("w1", 5), 10).unwrap();
        let now = s.mark().unwrap();
        assert_eq!((now.seq, now.wseq, now.withdrawals), (1, 1, 1));
        assert_eq!(now.behind(&now), None);
        assert!(backup.behind(&now).unwrap().contains("older"));
        let other = Store::open(&d.path().join("y.redb")).unwrap();
        assert_ne!(other.db_id().unwrap(), id);
        assert!(
            other
                .mark()
                .unwrap()
                .behind(&now)
                .unwrap()
                .contains("replaced")
        );
        // A withdrawal state change alone moves the mark too.
        s.transition_withdrawal("w1", &[WithdrawalStatus::Queued], |w| {
            w.status = WithdrawalStatus::Sending
        })
        .unwrap();
        assert!(s.mark().unwrap().behind(&now).is_none());
        assert!(now.behind(&s.mark().unwrap()).is_some());
        s.acknowledge_sends(&["t1".into()], "op").unwrap();
        assert!(s.acknowledged("t1").unwrap() && !s.acknowledged("t2").unwrap());
    }

    #[test]
    fn references_are_stable_per_account() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let (r1, new1) = s.reference_for("alice", "GX").unwrap();
        let (r2, new2) = s.reference_for("alice", "GX").unwrap();
        let (r3, _) = s.reference_for("bob", "GX").unwrap();
        assert!(new1 && !new2);
        assert_eq!(r1, r2);
        assert_ne!(r1, r3);
        assert_eq!(s.account_of(&r1).unwrap().as_deref(), Some("alice"));
        assert_eq!(s.account_of("GX000000000000").unwrap(), None);
    }

    #[test]
    fn withdrawal_ids_are_used_once() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let (w, created) = s.insert_withdrawal(&wd("w1", 5), 10).unwrap();
        assert!(created);
        let (w2, created2) = s.insert_withdrawal(&wd("w1", 5), 10).unwrap();
        assert!(!created2);
        assert_eq!(w, w2);
        assert!(
            s.insert_withdrawal(&wd("w1", 6), 10)
                .unwrap_err()
                .to_string()
                .starts_with("CONFLICT")
        );
        assert!(!w.view().as_object().unwrap().contains_key("raw_tx"));
        s.insert_withdrawal(&wd("w2", 1), 2).unwrap();
        assert!(
            s.insert_withdrawal(&wd("w3", 1), 2)
                .unwrap_err()
                .to_string()
                .starts_with("BUSY")
        );
        let c = s
            .transition_withdrawal("w1", &[WithdrawalStatus::Queued], |w| {
                w.status = WithdrawalStatus::Cancelled
            })
            .unwrap();
        assert_eq!(c.status, WithdrawalStatus::Cancelled);
        assert!(
            s.transition_withdrawal("w1", &[WithdrawalStatus::Queued], |_| {})
                .is_err()
        );
        assert_eq!(
            s.withdrawals_in(&[WithdrawalStatus::Queued]).unwrap().len(),
            1
        );
    }

    #[test]
    fn challenges_are_used_once() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let rec = |n: &str, exp: u64| ChallengeRecord {
            nonce: n.into(),
            text: format!("t{n}"),
            issued: 1,
            expires_at: exp,
            label: None,
            used_by: None,
            used_at: None,
        };
        s.insert_challenge(&rec("n1", 1000), 2, 10).unwrap();
        s.insert_challenge(&rec("n2", 1000), 2, 10).unwrap();
        assert!(
            s.insert_challenge(&rec("n3", 1000), 2, 10).is_err(),
            "max open"
        );
        // Long expired challenges are dropped to make room.
        s.insert_challenge(&rec("n4", 1000), 2, 1000 + 8 * 86_400)
            .unwrap();
        assert!(s.challenge("n1").unwrap().is_none());
        let s2 = Store::open(&d.path().join("y.redb")).unwrap();
        s2.insert_challenge(&rec("a", 1000), 9, 10).unwrap();
        s2.insert_challenge(&rec("b", 1000), 9, 10).unwrap();
        s2.use_challenge("a", "tx:0", 11).unwrap();
        assert!(
            s2.use_challenge("a", "tx:1", 12)
                .unwrap_err()
                .to_string()
                .starts_with("REPLAY")
        );
        assert!(
            s2.use_challenge("b", "tx:0", 12)
                .unwrap_err()
                .to_string()
                .starts_with("REPLAY")
        );
        assert!(s2.use_challenge("zz", "tx:9", 12).is_err());
        assert_eq!(
            s2.challenge("a").unwrap().unwrap().used_by.as_deref(),
            Some("tx:0")
        );
        assert!(s2.challenge("b").unwrap().unwrap().used_by.is_none());
    }

    #[test]
    fn assign_only_from_the_manual_queue() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("x.redb")).unwrap();
        let mut a = vec![
            dep("aa", 0, DepositStatus::Unknown),
            dep("bb", 0, DepositStatus::Credited),
        ];
        s.save_deposits(&mut a).unwrap();
        let x = s.assign_deposit("aa:0", "alice", "op1", 9).unwrap();
        assert_eq!(x.status, DepositStatus::Pending);
        assert_eq!(x.account.as_deref(), Some("alice"));
        assert!(x.seq > a[1].seq);
        assert!(
            s.assign_deposit("aa:0", "bob", "op1", 9).is_err(),
            "assigned once"
        );
        assert!(
            s.assign_deposit("bb:0", "bob", "op1", 9).is_err(),
            "never a credited one"
        );
        assert!(s.assign_deposit("cc:0", "bob", "op1", 9).is_err());
    }
}
