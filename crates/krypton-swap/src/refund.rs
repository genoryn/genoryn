//! Proofs of where bitcoin went (1.0.68): a plain-text account of one output on the
//! Bitcoin chain that anyone can check, on mempool.space by hand or in a wallet.
//!
//! A proof names a transaction, the output it is about, the address that output pays, the
//! address the bitcoin came from and the block. For bitcoin still in a swap's contract it
//! also carries the contract's script and the block after which it refunds: the script is
//! public (the chain shows it when the contract is spent), and its hash is the contract's
//! address. Nothing in a proof can spend anything: no key, no recovery words, no secret.
//!
//! Checking a proof reads the chain only. A proof that names a transaction that is not
//! there, an output that pays another address or amount, a source the transaction does
//! not spend from, another block, or a script that is not the contract's, does not match.

use crate::btc::BtcChain;
use anyhow::{Context, Result, bail, ensure};
use bitcoin::script::Instruction;
use bitcoin::{
    Address, CompressedPublicKey, Network, OutPoint, PublicKey, Script, Transaction, Txid,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::str::FromStr;

/// The first line of every proof.
pub const HEADER: &str = "Genoryn Krypton · Bitcoin refund proof";
/// What every proof says it includes, as its last line.
pub const INCLUDED: &str = "Included: public Bitcoin data only (transaction ids, addresses, amounts, blocks, and a contract's script). No keys, no recovery words, no passwords, nothing that can spend.";
const VERSION: u32 = 2;
/// What a proof can say it is about that the chain can show: bitcoin taken back out of a
/// swap contract by its refund branch, and bitcoin still in one.
const REFUND_KINDS: [&str; 3] = ["swap-refund", "late-refund", "extra-refund"];
const CONTRACT_KINDS: [&str; 2] = ["contract-waiting", "extra-waiting"];
/// Of those, the ones about the swap's own payment (the others: any other payment).
const OWN_PAYMENT_KINDS: [&str; 3] = ["swap-refund", "late-refund", "contract-waiting"];
/// The most inputs whose earlier transaction is looked up to find where they spend from.
const MAX_PREV_LOOKUPS: usize = 4;
/// The most outputs of one transaction (or one address) asked whether they are spent.
const MAX_SPENT_LOOKUPS: usize = 12;
/// The most outputs of one transaction or address shown.
const MAX_SHOWN: usize = 40;

/// One output on the Bitcoin chain and where it stands, as a proof tells it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Proof {
    /// The Bitcoin network (`main`, `signet`, `regtest`...).
    pub network: String,
    /// What it was (`offer-ended`, `swap-refund`, `contract-waiting`...).
    pub kind: String,
    /// The same in one sentence.
    pub about: String,
    pub sats: u64,
    /// The transaction that paid the output.
    pub txid: String,
    pub vout: Option<u32>,
    /// The address the output pays, and what it is.
    pub to: String,
    pub to_note: String,
    /// An address the transaction spends from, and what it is.
    pub from: String,
    pub from_note: String,
    /// The output (`txid:vout`) of that address the transaction spends, and its block.
    pub spends: String,
    pub spends_block: Option<u32>,
    /// A swap contract: the swap's own payment into it (`txid:vout`), and its block.
    pub funding: String,
    pub funding_block: Option<u32>,
    pub block: Option<u32>,
    pub time: Option<u64>,
    /// Bitcoin in a swap's contract: the block after which it refunds, and the script.
    pub refund_after: Option<u32>,
    pub script: String,
    /// Where it is now, in one sentence.
    pub state: String,
    /// When the proof was made (Unix time) and by what.
    pub made: u64,
    pub by: String,
}

/// The public explorer of a Bitcoin network, if it has one.
pub fn explorer(n: Network) -> Option<&'static str> {
    match n {
        Network::Bitcoin => Some("https://mempool.space"),
        Network::Testnet => Some("https://mempool.space/testnet"),
        Network::Testnet4 => Some("https://mempool.space/testnet4"),
        Network::Signet => Some("https://mempool.space/signet"),
        _ => None,
    }
}

/// `sats` in BTC with all eight decimals.
pub fn btc(sats: u64) -> String {
    format!("{}.{:08}", sats / 100_000_000, sats % 100_000_000)
}

/// A Unix time as `YYYY-MM-DD HH:MM UTC`.
pub fn utc(t: u64) -> String {
    let days = (t / 86_400) as i64;
    let secs = t % 86_400;
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        secs / 3600,
        (secs % 3600) / 60
    )
}

fn with_note(label: &str, addr: &str, note: &str) -> String {
    if note.is_empty() {
        format!("{label}: {addr}")
    } else {
        format!("{label}: {addr} ({note})")
    }
}

fn with_block(label: &str, op: &str, block: Option<u32>) -> String {
    match block {
        Some(h) => format!("{label}: {op} (block {h})"),
        None => format!("{label}: {op}"),
    }
}

/// `txid:vout (block N)`: the output, and the block where given.
fn parse_at(v: &str, what: &str) -> Result<(String, Option<u32>)> {
    let op = v.split_whitespace().next().unwrap_or("");
    let op = OutPoint::from_str(op).with_context(|| format!("bad {what} line"))?;
    let block = v
        .split_once("(block ")
        .and_then(|(_, r)| r.trim_end_matches(')').trim().parse().ok());
    Ok((op.to_string(), block))
}

impl Proof {
    /// The proof as plain text, one fact a line.
    pub fn text(&self) -> String {
        let n = Network::from_core_arg(&self.network).ok();
        let mut l = vec![
            HEADER.to_string(),
            format!("Version: {VERSION}"),
            format!("Bitcoin network: {}", self.network),
            format!("What: {}", self.kind),
        ];
        if !self.about.is_empty() {
            l.push(format!("About: {}", self.about));
        }
        l.push(format!(
            "Amount: {} BTC ({} sat)",
            btc(self.sats),
            self.sats
        ));
        l.push(format!("Transaction: {}", self.txid));
        if let Some(v) = self.vout {
            l.push(format!("Output: {}:{v}", self.txid));
        }
        l.push(with_note("Paid to", &self.to, &self.to_note));
        if !self.from.is_empty() {
            l.push(with_note("Paid from", &self.from, &self.from_note));
        }
        if !self.spends.is_empty() {
            l.push(with_block("Spends", &self.spends, self.spends_block));
        }
        if !self.funding.is_empty() {
            l.push(with_block(
                "Swap payment",
                &self.funding,
                self.funding_block,
            ));
        }
        l.push(match (self.block, self.time) {
            (Some(h), Some(t)) => format!("Block: {h} ({})", utc(t)),
            (Some(h), None) => format!("Block: {h}"),
            _ => "Block: none yet (waiting in the mempool)".into(),
        });
        if let Some(r) = self.refund_after {
            l.push(format!("Refund after block: {r}"));
        }
        if !self.script.is_empty() {
            l.push(format!("Contract script: {}", self.script));
        }
        if !self.state.is_empty() {
            l.push(format!("State: {}", self.state));
        }
        match n.and_then(explorer) {
            Some(u) => {
                l.push(format!("Check it: {u}/tx/{}", self.txid));
                l.push(format!("Address: {u}/address/{}", self.to));
            }
            None => l.push(format!(
                "Check it: {} has no public explorer; a node of that network shows it",
                self.network
            )),
        }
        l.push(format!("Made: {} by {}", utc(self.made), self.by));
        l.push(INCLUDED.into());
        l.join("\n")
    }

    /// Reads a proof from its text, whatever surrounds it (a chat message, an issue): only
    /// the lines from its first line to its last ("Included: …"), each fact once.
    pub fn parse(text: &str) -> Result<Proof> {
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|l| l.contains("Bitcoin refund proof"))
            .context("this is not a refund proof")?;
        let end = lines[start..]
            .iter()
            .position(|l| l.trim_start().starts_with("Included:"))
            .map(|i| start + i)
            .context("the proof is cut off: its last line (Included: …) is missing")?;
        let mut p = Proof::default();
        let mut seen = std::collections::HashSet::new();
        let first = |v: &str| v.split_whitespace().next().unwrap_or("").to_string();
        let addr_note = |v: &str| -> (String, String) {
            let a = first(v);
            let rest = v[a.len()..].trim();
            let note = rest
                .strip_prefix('(')
                .and_then(|r| r.strip_suffix(')'))
                .unwrap_or(rest);
            (a, note.to_string())
        };
        for line in &lines[start + 1..end] {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let v = v.trim();
            let key = k.trim().to_ascii_lowercase();
            ensure!(
                seen.insert(key.clone()),
                "the proof names \"{}\" twice",
                k.trim()
            );
            match key.as_str() {
                "bitcoin network" => p.network = first(v),
                "what" => p.kind = first(v),
                "about" => p.about = v.to_string(),
                "amount" => p.sats = parse_sats(v)?,
                "transaction" => p.txid = first(v).to_ascii_lowercase(),
                "output" => {
                    let o = OutPoint::from_str(&first(v)).context("bad Output line")?;
                    if p.txid.is_empty() {
                        p.txid = o.txid.to_string();
                    }
                    ensure!(
                        p.txid == o.txid.to_string(),
                        "the Output line names another transaction than the Transaction line"
                    );
                    p.vout = Some(o.vout);
                }
                "paid to" => (p.to, p.to_note) = addr_note(v),
                "paid from" => (p.from, p.from_note) = addr_note(v),
                "spends" => (p.spends, p.spends_block) = parse_at(v, "Spends")?,
                "swap payment" => (p.funding, p.funding_block) = parse_at(v, "Swap payment")?,
                "block" => p.block = first(v).parse().ok(),
                "refund after block" => p.refund_after = first(v).parse().ok(),
                "contract script" => p.script = first(v).to_ascii_lowercase(),
                "state" => p.state = v.to_string(),
                _ => {}
            }
        }
        Txid::from_str(&p.txid).context("the proof names no valid Bitcoin transaction")?;
        ensure!(!p.to.is_empty(), "the proof names no address (Paid to)");
        Ok(p)
    }
}

/// `0.001 BTC (100000 sat)`: the BTC and the sat in brackets, which must agree; either
/// alone does too.
fn parse_sats(v: &str) -> Result<u64> {
    let sat = v.find('(').and_then(|i| {
        let n = v[i + 1..].trim_end_matches(')').split_whitespace().next()?;
        n.replace(',', "").parse::<u64>().ok()
    });
    let b = v.split_whitespace().next().unwrap_or("");
    let btc = bitcoin::Amount::from_str_in(b, bitcoin::Denomination::Bitcoin)
        .ok()
        .map(|a| a.to_sat());
    match (btc, sat) {
        (Some(a), Some(s)) => {
            ensure!(a == s, "the Amount line's BTC and sat disagree");
            Ok(a)
        }
        (Some(a), None) | (None, Some(a)) => Ok(a),
        (None, None) => bail!("bad Amount line"),
    }
}

/// The swap contract a script is, if it is exactly one: rebuilt from what it pushes, the
/// same script comes out.
pub fn parse_htlc(script: &Script) -> Option<crate::Htlc> {
    let ins: Vec<Instruction> = script.instructions().collect::<Result<_, _>>().ok()?;
    if ins.len() != 15 {
        return None;
    }
    let push = |i: &Instruction| match i {
        Instruction::PushBytes(b) => Some(b.as_bytes().to_vec()),
        _ => None,
    };
    let hash: [u8; 32] = push(&ins[5])?.try_into().ok()?;
    let claim = PublicKey::from_slice(&push(&ins[7])?).ok()?;
    let height = u32::try_from(ins[9].script_num()?).ok()?;
    let refund = PublicKey::from_slice(&push(&ins[12])?).ok()?;
    let h = crate::Htlc::new(hash, claim, refund, height).ok()?;
    (h.script().as_script() == script).then_some(h)
}

/// The address each input of `tx` spends from, where its witness shows it: a key-hash
/// input shows its key, a script-hash input its script.
pub fn input_addresses(tx: &Transaction, n: Network) -> Vec<Option<Address>> {
    tx.input
        .iter()
        .map(|i| {
            let w = &i.witness;
            let key = (w.len() == 2)
                .then(|| w.nth(1))
                .flatten()
                .filter(|k| k.len() == 33)
                .and_then(|k| CompressedPublicKey::from_slice(k).ok());
            match key {
                Some(k) => Some(Address::p2wpkh(&k, n)),
                None if w.len() >= 2 => w.last().map(|s| Address::p2wsh(Script::from_bytes(s), n)),
                None => None,
            }
        })
        .collect()
}

fn addr_of(script: &Script, n: Network) -> Option<String> {
    Address::from_script(script, n).ok().map(|a| a.to_string())
}

/// One finding of a check: `ok`, `bad` (the proof says what the chain does not), `info`
/// (where things stand now) or `unknown` (the Bitcoin server could not say).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    pub level: &'static str,
    pub code: &'static str,
    pub vals: Value,
}

fn ck(level: &'static str, code: &'static str, vals: Value) -> Check {
    Check { level, code, vals }
}

/// What checking a proof found: `matches`, `mismatch` (forged or mistaken), `partial` (what
/// could be checked matches, the rest the server could not say) or `network` (made for
/// another Bitcoin network).
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub verdict: &'static str,
    pub checks: Vec<Check>,
    pub tip: Option<u32>,
}

fn verdict(checks: &[Check]) -> &'static str {
    if checks.iter().any(|c| c.level == "bad") {
        "mismatch"
    } else if checks.iter().any(|c| c.level == "unknown") {
        "partial"
    } else {
        "matches"
    }
}

/// The most blocks a server that reads blocks to find a spender (Bitcoin Core) is asked to
/// read for one check.
const SCAN_BLOCKS: u32 = 300;

/// What spent `op`, where the server can say without reading many blocks.
fn spender_near(chain: &dyn BtcChain, op: &OutPoint, from: u32) -> Option<Transaction> {
    if !chain.spender_direct()
        && (from == 0 || chain.tip().ok()? > from.saturating_add(SCAN_BLOCKS))
    {
        return None;
    }
    chain.spender(op, from).ok()?
}

/// Where the bitcoin of `op` went, if it was spent: the spending transaction and the
/// addresses it pays (sat each), as far as the server shows it.
fn spent_to(chain: &dyn BtcChain, op: &OutPoint, from: u32, n: Network) -> Option<Value> {
    let tx = spender_near(chain, op, from)?;
    let outs: Vec<Value> = tx
        .output
        .iter()
        .take(8)
        .map(|o| json!({"address": addr_of(&o.script_pubkey, n), "sats": o.value.to_sat()}))
        .collect();
    Some(json!({"txid": tx.compute_txid().to_string(), "outputs": outs}))
}

/// Checks `p` against the Bitcoin chain that `chain` reads.
pub fn check(chain: &dyn BtcChain, n: Network, p: &Proof) -> Report {
    let mut c = Vec::new();
    let tip = chain.tip().ok();
    let here = n.to_core_arg();
    if !p.network.is_empty() && p.network != here {
        c.push(ck(
            "unknown",
            "network",
            json!({"proof": p.network, "wallet": here}),
        ));
        return Report {
            verdict: "network",
            checks: c,
            tip,
        };
    }
    let Ok(txid) = Txid::from_str(&p.txid) else {
        c.push(ck("bad", "bad_txid", json!({"txid": p.txid})));
        return Report {
            verdict: "mismatch",
            checks: c,
            tip,
        };
    };
    let found = match chain.find_tx(&txid, p.block) {
        Ok(Some(f)) => f,
        Ok(None) => {
            c.push(ck(
                "bad",
                "tx_missing",
                json!({"txid": p.txid, "block": p.block}),
            ));
            return Report {
                verdict: "mismatch",
                checks: c,
                tip,
            };
        }
        Err(e) => {
            c.push(ck("unknown", "server", json!({"error": e.to_string()})));
            return Report {
                verdict: "partial",
                checks: c,
                tip,
            };
        }
    };
    c.push(ck("ok", "tx_found", json!({"txid": p.txid})));
    let tx = &found.tx;
    // The output: there, to that address, of that amount.
    let out = p
        .vout
        .and_then(|v| tx.output.get(v as usize).map(|o| (v, o)));
    match (p.vout, out) {
        (Some(v), None) => c.push(ck(
            "bad",
            "output_missing",
            json!({"vout": v, "outputs": tx.output.len()}),
        )),
        (None, _) => {
            let hit = tx
                .output
                .iter()
                .position(|o| addr_of(&o.script_pubkey, n).as_deref() == Some(p.to.as_str()));
            match hit {
                Some(i) if tx.output[i].value.to_sat() == p.sats => c.push(ck(
                    "ok",
                    "output",
                    json!({"vout": i, "address": p.to, "sats": p.sats}),
                )),
                Some(i) => c.push(ck(
                    "bad",
                    "output_amount",
                    json!({"vout": i, "claimed": p.sats, "actual": tx.output[i].value.to_sat()}),
                )),
                None => c.push(ck(
                    "bad",
                    "output_address",
                    json!({"claimed": p.to, "actual": Value::Null}),
                )),
            }
        }
        (Some(v), Some((_, o))) => {
            let actual = addr_of(&o.script_pubkey, n);
            if actual.as_deref() != Some(p.to.as_str()) {
                c.push(ck(
                    "bad",
                    "output_address",
                    json!({"vout": v, "claimed": p.to, "actual": actual}),
                ));
            } else if o.value.to_sat() != p.sats {
                c.push(ck(
                    "bad",
                    "output_amount",
                    json!({"vout": v, "claimed": p.sats, "actual": o.value.to_sat()}),
                ));
            } else {
                c.push(ck(
                    "ok",
                    "output",
                    json!({"vout": v, "address": p.to, "sats": p.sats}),
                ));
            }
        }
    }
    if !p.from.is_empty() {
        check_from(chain, n, p, tx, &mut c);
    }
    // The block.
    match (found.block, p.block) {
        (Some(h), Some(b)) if h == b => {
            c.push(ck("ok", "block", json!({"block": h, "time": found.time})))
        }
        (Some(h), Some(b)) => c.push(ck("bad", "block_wrong", json!({"claimed": b, "actual": h}))),
        (Some(h), None) => c.push(ck(
            "info",
            "block_now",
            json!({"block": h, "time": found.time}),
        )),
        (None, Some(b)) if found.confirmed == Some(false) => {
            c.push(ck("bad", "not_in_block", json!({"claimed": b})))
        }
        (None, Some(b)) => c.push(ck("unknown", "block_unknown", json!({"claimed": b}))),
        (None, None) => c.push(ck("info", "mempool", json!({}))),
    }
    // A swap contract: the script is the contract's, with that refund height, and the
    // contract is spent by its refund (or still waits for it).
    let shown = if p.script.is_empty() {
        None
    } else {
        check_contract(chain, n, p, tx, &mut c, tip)
    };
    // What the proof says it was: shown by the chain only for bitcoin taken out of a swap
    // contract by its refund branch, or still in one. Anything else (an offer, a deposit,
    // the balance) is the wallet's own account, and is said not to be checked.
    let kind = p.kind.as_str();
    let contract = hex::decode(&p.script)
        .ok()
        .and_then(|b| parse_htlc(Script::from_bytes(&b)))
        .map(|h| h.address(n).to_string());
    let funds = contract.as_deref() == Some(p.to.as_str());
    let checkable =
        (REFUND_KINDS.contains(&kind) && !funds && contract.as_deref() == Some(p.from.as_str()))
            || (CONTRACT_KINDS.contains(&kind) && funds);
    match shown {
        Some(true) if checkable => c.push(ck("ok", "kind", json!({"kind": p.kind}))),
        Some(false) => {}
        _ => c.push(ck("unknown", "kind_unchecked", json!({"kind": p.kind}))),
    }
    // Where it stands now (for bitcoin in a contract, the contract's check says).
    let in_contract = hex::decode(&p.script)
        .ok()
        .and_then(|b| parse_htlc(Script::from_bytes(&b)))
        .is_some_and(|h| h.address(n).to_string() == p.to);
    if let Some(v) = p.vout
        && tx.output.get(v as usize).is_some()
        && !in_contract
    {
        let op = OutPoint::new(txid, v);
        match chain.is_spent(&op) {
            Ok(false) => c.push(ck("info", "unspent", json!({"address": p.to}))),
            Ok(true) => {
                let to = spent_to(chain, &op, found.block.or(p.block).unwrap_or(0), n);
                c.push(ck("info", "spent", json!({"address": p.to, "by": to})));
            }
            Err(e) => c.push(ck("unknown", "server", json!({"error": e.to_string()}))),
        }
    }
    Report {
        verdict: verdict(&c),
        checks: c,
        tip,
    }
}

/// The swap contract a native segwit input spends through, if it does: the chain itself
/// then fixes the output it spends to the contract's address (a script-hash input whose
/// script is shown, and nothing in its script_sig).
fn contract_input(i: &bitcoin::TxIn) -> Option<crate::Htlc> {
    if !i.script_sig.is_empty() || i.witness.len() < 2 {
        return None;
    }
    parse_htlc(Script::from_bytes(i.witness.last()?))
}

/// Where the transaction spends from. An input through a swap contract shows the contract
/// itself; any other input is read from the transaction that paid it (the witness alone is
/// taken only when that cannot be read, and says so).
fn check_from(chain: &dyn BtcChain, n: Network, p: &Proof, tx: &Transaction, c: &mut Vec<Check>) {
    let inputs: Vec<&bitcoin::TxIn> = if p.spends.is_empty() {
        tx.input.iter().take(MAX_PREV_LOOKUPS).collect()
    } else {
        let op = OutPoint::from_str(&p.spends).ok();
        match tx.input.iter().find(|i| Some(i.previous_output) == op) {
            Some(i) => vec![i],
            None => {
                c.push(ck("bad", "spends_wrong", json!({"spends": p.spends})));
                return;
            }
        }
    };
    if inputs
        .iter()
        .filter_map(|i| contract_input(i))
        .any(|h| h.address(n).to_string() == p.from)
    {
        c.push(ck("ok", "from", json!({"address": p.from})));
        return;
    }
    let hint = |op: &OutPoint| {
        if op.to_string() == p.spends {
            p.spends_block
        } else if op.to_string() == p.funding {
            p.funding_block
        } else {
            None
        }
    };
    let (mut read, mut unread) = (Vec::new(), Vec::new());
    for i in &inputs {
        let op = i.previous_output;
        match chain.find_tx(&op.txid, hint(&op)) {
            Ok(Some(prev)) => match prev.tx.output.get(op.vout as usize) {
                Some(o) => read.push(addr_of(&o.script_pubkey, n).unwrap_or_default()),
                None => read.push(String::new()),
            },
            _ => unread.push(*i),
        }
    }
    if read.contains(&p.from) {
        c.push(ck("ok", "from", json!({"address": p.from})));
    } else if unread.is_empty() {
        read.dedup();
        c.push(ck(
            "bad",
            "from_wrong",
            json!({"claimed": p.from, "actual": read}),
        ));
    } else {
        let shown = unread.iter().any(|i| {
            let one = Transaction {
                version: tx.version,
                lock_time: tx.lock_time,
                input: vec![(*i).clone()],
                output: vec![],
            };
            input_addresses(&one, n)[0].as_ref().map(|a| a.to_string()) == Some(p.from.clone())
        });
        c.push(ck(
            "unknown",
            if shown {
                "from_witness"
            } else {
                "from_unknown"
            },
            json!({"address": p.from}),
        ));
    }
}

/// What the swap's own payment into the contract became: the transaction that took it
/// out with the secret (the seller's claim), if that is what the server shows.
fn funding_claimed(chain: &dyn BtcChain, htlc: &crate::Htlc, p: &Proof) -> Option<Txid> {
    let op = OutPoint::from_str(&p.funding).ok()?;
    let s = spender_near(chain, &op, p.funding_block.unwrap_or(0))?;
    htlc.find_secret(&s).map(|_| s.compute_txid())
}

/// Checks the swap contract of `p` and whether the proof is what it says it is: bitcoin
/// taken out of the contract by its refund branch (for the swap's own payment: exactly
/// that payment, never claimed by the seller), or bitcoin still in it. `Some(true)` when
/// the proof's kind is shown by the chain, `Some(false)` when the chain contradicts it,
/// `None` when it cannot be told.
fn check_contract(
    chain: &dyn BtcChain,
    n: Network,
    p: &Proof,
    tx: &Transaction,
    c: &mut Vec<Check>,
    tip: Option<u32>,
) -> Option<bool> {
    let Some(htlc) = hex::decode(&p.script)
        .ok()
        .and_then(|b| parse_htlc(Script::from_bytes(&b)))
    else {
        c.push(ck("bad", "script_bad", json!({})));
        return Some(false);
    };
    let contract = htlc.address(n).to_string();
    // The contract is either what the output pays (bitcoin still in it), or what the
    // transaction spends from (its refund).
    let funds = contract == p.to;
    let spends = contract == p.from && !funds;
    if !funds && !spends {
        c.push(ck("bad", "script_address", json!({"contract": contract})));
        return Some(false);
    }
    c.push(ck(
        "ok",
        "script",
        json!({"contract": contract, "refund_after": htlc.refund_height}),
    ));
    let mut fine = true;
    match p.refund_after {
        Some(r) if r == htlc.refund_height => {}
        Some(r) => {
            fine = false;
            c.push(ck(
                "bad",
                "refund_height",
                json!({"claimed": r, "actual": htlc.refund_height}),
            ))
        }
        None => {}
    }
    let own = OWN_PAYMENT_KINDS.contains(&p.kind.as_str());
    let funding = OutPoint::from_str(&p.funding).ok();
    let script = htlc.script().to_bytes();
    if spends {
        // Its refund: an input through this contract (native segwit: the chain fixes what it
        // spends to the contract's address), the refund branch (an empty argument, no
        // secret), and a lock time at or above the contract's.
        let Some(input) = tx.input.iter().find(|i| {
            contract_input(i).is_some_and(|h| h == htlc)
                && i.witness.last() == Some(script.as_slice())
        }) else {
            c.push(ck(
                "bad",
                if htlc.find_secret(tx).is_some() {
                    "claimed_not_refunded"
                } else {
                    "not_refund"
                },
                json!({}),
            ));
            return Some(false);
        };
        let refund = input.witness.len() == 3
            && input.witness.nth(1).is_some_and(|b| b.is_empty())
            && tx.lock_time.to_consensus_u32() >= htlc.refund_height;
        if !refund {
            c.push(ck(
                "bad",
                if htlc.find_secret(tx).is_some() {
                    "claimed_not_refunded"
                } else {
                    "not_refund"
                },
                json!({}),
            ));
            return Some(false);
        }
        let took = input.previous_output;
        c.push(ck(
            "ok",
            "refund_branch",
            json!({"refund_after": htlc.refund_height, "output": took.to_string()}),
        ));
        let Some(f) = funding else {
            // Which payment into the contract this was cannot be told.
            return None;
        };
        if own && took != f {
            c.push(ck(
                "bad",
                "refund_not_funding",
                json!({"spent": took.to_string(), "funding": f.to_string()}),
            ));
            fine = false;
        }
        if !own && took == f {
            c.push(ck(
                "unknown",
                "extra_is_funding",
                json!({"funding": f.to_string()}),
            ));
            return None;
        }
        // The swap's own payment, when it is not the one refunded: taken by the seller with
        // the secret means the swap happened.
        if took != f
            && let Some(by) = funding_claimed(chain, &htlc, p)
        {
            if own {
                c.push(ck(
                    "bad",
                    "contract_claimed",
                    json!({"txid": by.to_string()}),
                ));
            } else {
                c.push(ck(
                    "info",
                    "funding_claimed",
                    json!({"txid": by.to_string()}),
                ));
            }
        }
        return Some(fine && !c.iter().any(|x| x.level == "bad"));
    }
    let v = p.vout?;
    let op = OutPoint::new(tx.compute_txid(), v);
    let verdict = match funding {
        Some(f) if own && op != f => {
            c.push(ck(
                "bad",
                "not_swap_payment",
                json!({"output": op.to_string(), "funding": f.to_string()}),
            ));
            Some(false)
        }
        Some(f) if !own && op == f => {
            c.push(ck(
                "unknown",
                "extra_is_funding",
                json!({"funding": f.to_string()}),
            ));
            None
        }
        Some(_) => Some(fine),
        None => None,
    };
    match chain.is_spent(&op) {
        Ok(false) => c.push(ck(
            "info",
            "contract_waiting",
            json!({"refund_after": htlc.refund_height, "tip": tip,
                   "blocks": tip.map(|t| htlc.refund_height.saturating_add(1).saturating_sub(t))}),
        )),
        Ok(true) => match spender_near(chain, &op, p.block.unwrap_or(0)) {
            Some(s) if htlc.find_secret(&s).is_some() => c.push(ck(
                "info",
                "contract_taken",
                json!({"txid": s.compute_txid().to_string()}),
            )),
            Some(s) => c.push(ck(
                "info",
                "contract_refunded",
                json!({"txid": s.compute_txid().to_string(),
                       "outputs": s.output.iter().take(4).map(|o| json!({"address": addr_of(&o.script_pubkey, n), "sats": o.value.to_sat()})).collect::<Vec<_>>()}),
            )),
            _ => c.push(ck("info", "contract_spent", json!({}))),
        },
        Err(e) => c.push(ck("unknown", "server", json!({"error": e.to_string()}))),
    }
    verdict
}

/// What the chain shows of transaction `txid`: its block, where its inputs spend from,
/// and what each output pays and whether it is spent. `label` names the addresses the
/// caller knows (its own); `hint` is a block it may be in. `None` when the server does not
/// know the transaction.
pub fn look_tx(
    chain: &dyn BtcChain,
    n: Network,
    txid: &Txid,
    hint: Option<u32>,
    label: &dyn Fn(&str) -> Option<Value>,
) -> Result<Option<Value>> {
    let Some(f) = chain.find_tx(txid, hint)? else {
        return Ok(None);
    };
    let ins: Vec<Value> = input_addresses(&f.tx, n)
        .into_iter()
        .zip(&f.tx.input)
        .take(MAX_SHOWN)
        .map(|(a, i)| {
            let a = a.map(|a| a.to_string());
            json!({"prev": i.previous_output.to_string(), "address": a,
                   "mine": a.as_deref().and_then(label),
                   "contract": i.witness.last().and_then(|s| parse_htlc(Script::from_bytes(s))).map(|h| h.refund_height)})
        })
        .collect();
    let mut looks = 0;
    let outs: Vec<Value> = f
        .tx
        .output
        .iter()
        .enumerate()
        .take(MAX_SHOWN)
        .map(|(i, o)| {
            let a = addr_of(&o.script_pubkey, n);
            let mine = a.as_deref().and_then(label);
            // Spent or not is asked for the first outputs only, and the spender of the
            // caller's own.
            let spent = (looks < MAX_SPENT_LOOKUPS)
                .then(|| {
                    looks += 1;
                    chain.is_spent(&OutPoint::new(*txid, i as u32)).ok()
                })
                .flatten();
            let by = (spent == Some(true) && mine.is_some())
                .then(|| spent_to(chain, &OutPoint::new(*txid, i as u32), f.block.unwrap_or(0), n))
                .flatten();
            json!({"n": i, "address": a, "sats": o.value.to_sat(), "mine": mine, "spent": spent, "by": by})
        })
        .collect();
    Ok(Some(json!({
        "txid": txid.to_string(), "block": f.block, "time": f.time,
        "confirmed": f.confirmed, "inputs": ins, "outputs": outs,
        "inputs_total": f.tx.input.len(), "outputs_total": f.tx.output.len(),
    })))
}

/// What the chain shows of `address`: the outputs paying it (every one the server lists:
/// an Esplora server its recent history, a Bitcoin Core node the unspent ones), each with
/// its block and whether it is spent.
pub fn look_address(chain: &dyn BtcChain, address: &Address) -> Result<Value> {
    let mut outs = chain.outputs(address)?;
    outs.sort_by_key(|u| std::cmp::Reverse(u.height.unwrap_or(u32::MAX)));
    outs.dedup_by_key(|u| u.outpoint);
    let total = outs.len();
    let mut looks = 0;
    let coins: Vec<Value> = outs
        .iter()
        .take(MAX_SHOWN)
        .map(|u| {
            let spent = (looks < MAX_SPENT_LOOKUPS * 2)
                .then(|| {
                    looks += 1;
                    chain.is_spent(&u.outpoint).ok()
                })
                .flatten();
            json!({"txid": u.outpoint.txid.to_string(), "vout": u.outpoint.vout,
                   "sats": u.value.to_sat(), "block": u.height, "spent": spent})
        })
        .collect();
    let unspent: u64 = outs
        .iter()
        .zip(&coins)
        .filter(|(_, c)| c["spent"] == json!(false))
        .map(|(u, _)| u.value.to_sat())
        .sum();
    Ok(
        json!({"address": address.to_string(), "coins": coins, "total": total, "unspent_sats": unspent}),
    )
}

/// What someone pasted: a proof, a transaction id, or an address (also inside a
/// mempool.space link).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    Proof(Box<Proof>),
    Tx(Txid),
    Address(String),
}

pub fn read_pasted(text: &str) -> Result<Pasted> {
    let t = text.trim();
    ensure!(
        !t.is_empty(),
        "paste a proof, a Bitcoin transaction id or a Bitcoin address"
    );
    ensure!(t.len() <= 20_000, "that is too long for a proof");
    if t.contains("Bitcoin refund proof") {
        return Ok(Pasted::Proof(Box::new(Proof::parse(t)?)));
    }
    let word = t
        .rsplit(['/', '\\'])
        .find(|w| !w.is_empty())
        .unwrap_or(t)
        .split(['?', '#', ':'])
        .next()
        .unwrap_or("")
        .trim();
    if word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Pasted::Tx(Txid::from_str(&word.to_ascii_lowercase())?));
    }
    if Address::from_str(word).is_ok() {
        return Ok(Pasted::Address(word.to_string()));
    }
    bail!("paste a proof, a Bitcoin transaction id or a Bitcoin address")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btc::{Located, Utxo};
    use bitcoin::hashes::Hash;
    use bitcoin::secp256k1::{Secp256k1, SecretKey};
    use bitcoin::{Amount, FeeRate};
    use std::collections::HashMap;
    use std::sync::Mutex;

    const SEED: &[u8] = b"test seed of a buyer's wallet, 64 bytes in a real wallet........";

    /// A Bitcoin chain in memory: transactions with their blocks, and which outputs are spent.
    #[derive(Default)]
    struct Fake {
        txs: Mutex<HashMap<Txid, (Transaction, Option<u32>)>>,
        tip: u32,
    }

    impl Fake {
        fn add(&self, tx: &Transaction, block: Option<u32>) {
            self.txs
                .lock()
                .unwrap()
                .insert(tx.compute_txid(), (tx.clone(), block));
        }
        fn spender_of(&self, op: &OutPoint) -> Option<Transaction> {
            self.txs
                .lock()
                .unwrap()
                .values()
                .find(|(t, _)| t.input.iter().any(|i| i.previous_output == *op))
                .map(|(t, _)| t.clone())
        }
    }

    impl BtcChain for Fake {
        fn tip(&self) -> Result<u32> {
            Ok(self.tip)
        }
        fn outputs(&self, a: &Address) -> Result<Vec<Utxo>> {
            let spk = a.script_pubkey();
            Ok(self
                .txs
                .lock()
                .unwrap()
                .iter()
                .flat_map(|(id, (t, h))| {
                    t.output
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.script_pubkey == spk)
                        .map(move |(i, o)| Utxo {
                            outpoint: OutPoint::new(*id, i as u32),
                            value: o.value,
                            height: *h,
                        })
                })
                .collect())
        }
        fn is_spent(&self, op: &OutPoint) -> Result<bool> {
            Ok(self.spender_of(op).is_some())
        }
        fn spender(&self, op: &OutPoint, _from: u32) -> Result<Option<Transaction>> {
            Ok(self.spender_of(op))
        }
        fn broadcast(&self, _tx: &Transaction) -> Result<Txid> {
            bail!("read only")
        }
        fn fee_rate(&self) -> Result<FeeRate> {
            Ok(FeeRate::from_sat_per_vb(2).unwrap())
        }
        fn find_tx(&self, txid: &Txid, _hint: Option<u32>) -> Result<Option<Located>> {
            Ok(self.txs.lock().unwrap().get(txid).map(|(t, h)| Located {
                tx: t.clone(),
                block: *h,
                time: h.map(|h| 1_765_000_000 + u64::from(h) * 600),
                confirmed: Some(h.is_some()),
            }))
        }
    }

    /// A payment of `sats` to `a` in block 90 that the chain shows, and its output.
    fn paid_to(chain: &Fake, a: &Address, sats: u64, n: u8) -> Utxo {
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn {
                previous_output: OutPoint::new(Txid::from_byte_array([n; 32]), 0),
                script_sig: bitcoin::ScriptBuf::new(),
                sequence: bitcoin::Sequence::MAX,
                witness: bitcoin::Witness::new(),
            }],
            output: vec![bitcoin::TxOut {
                value: Amount::from_sat(sats),
                script_pubkey: a.script_pubkey(),
            }],
        };
        chain.add(&tx, Some(90));
        Utxo {
            outpoint: OutPoint::new(tx.compute_txid(), 0),
            value: Amount::from_sat(sats),
            height: Some(90),
        }
    }

    /// An offer's deposit sent back to the balance: the transaction, and its proof.
    fn returned(chain: &Fake) -> (Transaction, Proof) {
        let n = Network::Regtest;
        let dep = crate::deposit::key(SEED, 7);
        let from = crate::deposit::address(SEED, 7, n);
        let bal = crate::deposit::address(SEED, crate::deposit::BALANCE, n);
        let tx = crate::deposit::spend(
            &[paid_to(chain, &from, 201_000, 1)],
            &dep,
            None,
            &bal.script_pubkey(),
            FeeRate::from_sat_per_vb(2).unwrap(),
        )
        .unwrap();
        chain.add(&tx, Some(120));
        let p = Proof {
            network: "regtest".into(),
            kind: "offer-ended".into(),
            about: "A buy offer that ended without a seller.".into(),
            sats: tx.output[0].value.to_sat(),
            txid: tx.compute_txid().to_string(),
            vout: Some(0),
            to: bal.to_string(),
            to_note: "the wallet's Bitcoin balance".into(),
            from: from.to_string(),
            from_note: "the offer's deposit address".into(),
            spends: tx.input[0].previous_output.to_string(),
            spends_block: Some(90),
            block: Some(120),
            time: Some(1_765_072_000),
            state: "In the wallet's Bitcoin balance.".into(),
            made: 1_765_080_000,
            by: "Genoryn Krypton test".into(),
            ..Default::default()
        };
        (tx, p)
    }

    #[test]
    fn a_proof_reads_back_as_it_was_written() {
        let chain = Fake::default();
        let (_, p) = returned(&chain);
        let text = p.text();
        assert!(text.starts_with(HEADER) && text.ends_with(INCLUDED));
        let mut back = Proof::parse(&format!("Look, my proof:\n\n{text}\n\nthanks")).unwrap();
        assert_eq!(back.time, None, "the time is shown, not read");
        back.time = p.time;
        back.made = p.made;
        back.by = p.by.clone();
        assert_eq!(back, p);
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_798_761_599), "2026-12-31 23:59 UTC");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(btc(201_000), "0.00201000");
    }

    #[test]
    fn a_real_proof_matches_and_forged_ones_do_not() {
        let chain = Fake {
            tip: 140,
            ..Default::default()
        };
        let (_, p) = returned(&chain);
        let r = check(&chain, Network::Regtest, &Proof::parse(&p.text()).unwrap());
        // Every fact found; that it was an offer the chain cannot show, and says so.
        assert_eq!(r.verdict, "partial", "{:?}", r.checks);
        let open: Vec<&str> = r
            .checks
            .iter()
            .filter(|c| c.level == "unknown")
            .map(|c| c.code)
            .collect();
        assert_eq!(open, ["kind_unchecked"]);
        assert!(r.checks.iter().any(|c| c.code == "unspent"));
        assert!(r.checks.iter().any(|c| c.code == "from" && c.level == "ok"));
        // Another amount, another address, another source, another block, another tx.
        let forged = |f: &dyn Fn(&mut Proof)| {
            let mut q = p.clone();
            f(&mut q);
            check(&chain, Network::Regtest, &Proof::parse(&q.text()).unwrap())
        };
        let r = forged(&|q| q.sats += 100_000);
        assert_eq!(r.verdict, "mismatch");
        assert!(r.checks.iter().any(|c| c.code == "output_amount"));
        let other = crate::deposit::address(SEED, 9, Network::Regtest).to_string();
        let r = forged(&|q| q.to = other.clone());
        assert!(
            r.checks
                .iter()
                .any(|c| c.code == "output_address" && c.level == "bad")
        );
        let r = forged(&|q| q.from = other.clone());
        assert!(r.checks.iter().any(|c| c.code == "from_wrong"));
        let r = forged(&|q| q.block = Some(121));
        assert!(r.checks.iter().any(|c| c.code == "block_wrong"));
        let r = forged(&|q| q.txid = "ab".repeat(32));
        assert_eq!(r.verdict, "mismatch");
        assert!(r.checks.iter().any(|c| c.code == "tx_missing"));
        let r = forged(&|q| q.network = "signet".into());
        assert_eq!(r.verdict, "network");
        // Spent since: the proof still matches, and says where the bitcoin went.
        let next = crate::deposit::spend(
            &[Utxo {
                outpoint: OutPoint::new(Txid::from_str(&p.txid).unwrap(), 0),
                value: Amount::from_sat(p.sats),
                height: Some(120),
            }],
            &crate::deposit::key(SEED, crate::deposit::BALANCE),
            None,
            &crate::deposit::address(SEED, 9, Network::Regtest).script_pubkey(),
            FeeRate::from_sat_per_vb(2).unwrap(),
        )
        .unwrap();
        chain.add(&next, Some(130));
        let r = check(&chain, Network::Regtest, &p);
        assert_eq!(r.verdict, "partial");
        let s = r.checks.iter().find(|c| c.code == "spent").unwrap();
        assert_eq!(s.vals["by"]["txid"], json!(next.compute_txid().to_string()));
    }

    fn contract() -> (crate::Htlc, SecretKey) {
        let secp = Secp256k1::new();
        let refund = crate::derive_key(SEED, 3);
        let claim = SecretKey::from_slice(&[7u8; 32]).unwrap();
        let h = crate::Htlc::new(
            crate::Secret::from_bytes([5u8; 32]).hash(),
            PublicKey::new(claim.public_key(&secp)),
            PublicKey::new(refund.public_key(&secp)),
            150,
        )
        .unwrap();
        (h, refund)
    }

    #[test]
    fn a_contract_script_is_read_back_exactly() {
        let (h, _) = contract();
        let back = parse_htlc(&h.script()).unwrap();
        assert_eq!(back, h);
        let mut bytes = h.script().to_bytes();
        let last = bytes.len() - 1;
        bytes[last] = 0xad;
        assert!(parse_htlc(Script::from_bytes(&bytes)).is_none());
        assert!(
            parse_htlc(&crate::deposit::address(SEED, 1, Network::Regtest).script_pubkey())
                .is_none()
        );
    }

    #[test]
    fn bitcoin_in_a_contract_and_its_refund_are_proven() {
        let n = Network::Regtest;
        let chain = Fake {
            tip: 140,
            ..Default::default()
        };
        let (h, refund_key) = contract();
        let bal = crate::deposit::address(SEED, crate::deposit::BALANCE, n);
        let pay = crate::deposit::spend(
            &[paid_to(&chain, &bal, 500_000, 2)],
            &crate::deposit::key(SEED, crate::deposit::BALANCE),
            Some((&h.script_pubkey(), Amount::from_sat(300_000))),
            &bal.script_pubkey(),
            FeeRate::from_sat_per_vb(2).unwrap(),
        )
        .unwrap();
        chain.add(&pay, Some(125));
        let funding = OutPoint::new(pay.compute_txid(), 0);
        let waiting = Proof {
            network: "regtest".into(),
            kind: "contract-waiting".into(),
            sats: 300_000,
            txid: pay.compute_txid().to_string(),
            vout: Some(0),
            to: h.address(n).to_string(),
            from: bal.to_string(),
            spends: pay.input[0].previous_output.to_string(),
            spends_block: Some(90),
            funding: funding.to_string(),
            funding_block: Some(125),
            block: Some(125),
            refund_after: Some(150),
            script: hex::encode(h.script().as_bytes()),
            ..Default::default()
        };
        let r = check(&chain, n, &Proof::parse(&waiting.text()).unwrap());
        assert_eq!(r.verdict, "matches", "{:?}", r.checks);
        assert!(r.checks.iter().any(|c| c.code == "kind" && c.level == "ok"));
        // Another payment into the contract said to be the swap's own: not so.
        let mut q = waiting.clone();
        q.funding = OutPoint::new(pay.compute_txid(), 1).to_string();
        let r2 = check(&chain, n, &q);
        assert!(
            r2.checks
                .iter()
                .any(|c| c.code == "not_swap_payment" && c.level == "bad")
        );
        // Without the swap's payment named, what it is cannot be told.
        q = waiting.clone();
        q.funding = String::new();
        assert!(
            check(&chain, n, &q)
                .checks
                .iter()
                .any(|c| c.code == "kind_unchecked")
        );
        let w = r
            .checks
            .iter()
            .find(|c| c.code == "contract_waiting")
            .unwrap();
        assert_eq!(w.vals["blocks"], json!(11));
        // A refund height that is not the script's, or a script that is not the contract's.
        q = waiting.clone();
        q.refund_after = Some(140);
        assert!(
            check(&chain, n, &q)
                .checks
                .iter()
                .any(|c| c.code == "refund_height")
        );
        let (other, _) = {
            let secp = Secp256k1::new();
            let k = SecretKey::from_slice(&[9u8; 32]).unwrap();
            (
                crate::Htlc::new(
                    [1; 32],
                    PublicKey::new(k.public_key(&secp)),
                    PublicKey::new(k.public_key(&secp)),
                    150,
                )
                .unwrap(),
                (),
            )
        };
        q = waiting.clone();
        q.script = hex::encode(other.script().as_bytes());
        assert!(
            check(&chain, n, &q)
                .checks
                .iter()
                .any(|c| c.code == "script_address")
        );
        // A payment into the contract said to come from the contract itself.
        q = waiting.clone();
        q.from = q.to.clone();
        let r = check(&chain, n, &q);
        assert_eq!(r.verdict, "mismatch");
        assert!(
            r.checks.iter().any(|c| c.code == "from_wrong"),
            "{:?}",
            r.checks
        );
        assert!(
            r.checks.iter().any(|c| c.code == "contract_waiting"),
            "still read as a payment into it"
        );
        // The refund after the lock.
        let back = h
            .refund(
                crate::Funding {
                    outpoint: OutPoint::new(pay.compute_txid(), 0),
                    value: Amount::from_sat(300_000),
                },
                &bal.script_pubkey(),
                FeeRate::from_sat_per_vb(2).unwrap(),
                &refund_key,
            )
            .unwrap();
        chain.add(&back, Some(151));
        let r = check(&chain, n, &waiting);
        assert!(
            r.checks.iter().any(|c| c.code == "contract_refunded"),
            "{:?}",
            r.checks
        );
        let refunded = Proof {
            network: "regtest".into(),
            kind: "swap-refund".into(),
            sats: back.output[0].value.to_sat(),
            txid: back.compute_txid().to_string(),
            vout: Some(0),
            to: bal.to_string(),
            from: h.address(n).to_string(),
            spends: funding.to_string(),
            spends_block: Some(125),
            funding: funding.to_string(),
            funding_block: Some(125),
            block: Some(151),
            refund_after: Some(150),
            script: hex::encode(h.script().as_bytes()),
            ..Default::default()
        };
        let r = check(&chain, n, &Proof::parse(&refunded.text()).unwrap());
        assert_eq!(r.verdict, "matches", "{:?}", r.checks);
        assert!(r.checks.iter().any(|c| c.code == "refund_branch"));
        assert!(r.checks.iter().any(|c| c.code == "kind" && c.level == "ok"));
        assert!(r.checks.iter().any(|c| c.code == "from"));
        assert!(
            r.checks.iter().any(|c| c.code == "unspent"),
            "and where it is now"
        );
    }

    /// Review fix: the seller took the swap's own payment with the secret; the buyer paid a
    /// little more into the contract and refunded that. Called a refund of the swap, the
    /// proof is refused; called what it is, an extra payment returned, it matches.
    #[test]
    fn a_refund_of_an_extra_payment_is_not_a_refund_of_the_swap() {
        let n = Network::Regtest;
        let chain = Fake {
            tip: 160,
            ..Default::default()
        };
        let (h, refund_key) = contract();
        let bal = crate::deposit::address(SEED, crate::deposit::BALANCE, n);
        let rate = FeeRate::from_sat_per_vb(2).unwrap();
        let pay = crate::deposit::spend(
            &[paid_to(&chain, &bal, 500_000, 2)],
            &crate::deposit::key(SEED, crate::deposit::BALANCE),
            Some((&h.script_pubkey(), Amount::from_sat(300_000))),
            &bal.script_pubkey(),
            rate,
        )
        .unwrap();
        chain.add(&pay, Some(125));
        let funding = OutPoint::new(pay.compute_txid(), 0);
        let claim = h
            .claim(
                crate::Funding {
                    outpoint: funding,
                    value: Amount::from_sat(300_000),
                },
                &crate::deposit::address(SEED, 77, n).script_pubkey(),
                rate,
                &SecretKey::from_slice(&[7u8; 32]).unwrap(),
                &crate::Secret::from_bytes([5u8; 32]),
            )
            .unwrap();
        chain.add(&claim, Some(127));
        let extra = paid_to(&chain, &h.address(n), 20_000, 3);
        let back = h
            .refund(
                crate::Funding {
                    outpoint: extra.outpoint,
                    value: extra.value,
                },
                &bal.script_pubkey(),
                rate,
                &refund_key,
            )
            .unwrap();
        chain.add(&back, Some(151));
        let forged = Proof {
            network: "regtest".into(),
            kind: "swap-refund".into(),
            sats: back.output[0].value.to_sat(),
            txid: back.compute_txid().to_string(),
            vout: Some(0),
            to: bal.to_string(),
            from: h.address(n).to_string(),
            spends: extra.outpoint.to_string(),
            funding: funding.to_string(),
            funding_block: Some(125),
            block: Some(151),
            refund_after: Some(150),
            script: hex::encode(h.script().as_bytes()),
            ..Default::default()
        };
        let r = check(&chain, n, &Proof::parse(&forged.text()).unwrap());
        assert_eq!(r.verdict, "mismatch", "{:?}", r.checks);
        assert!(
            r.checks
                .iter()
                .any(|c| c.code == "refund_not_funding" && c.level == "bad")
        );
        let cl = r
            .checks
            .iter()
            .find(|c| c.code == "contract_claimed")
            .expect("the claim is found");
        assert_eq!(cl.level, "bad");
        assert_eq!(cl.vals["txid"], json!(claim.compute_txid().to_string()));
        assert!(!r.checks.iter().any(|c| c.code == "kind" && c.level == "ok"));
        // Without the swap's payment named, it is not called a refund of the swap either.
        let mut q = forged.clone();
        q.funding = String::new();
        let r = check(&chain, n, &q);
        assert_ne!(r.verdict, "matches");
        assert!(r.checks.iter().any(|c| c.code == "kind_unchecked"));
        // Called what it is.
        q = forged.clone();
        q.kind = "extra-refund".into();
        let r = check(&chain, n, &q);
        assert_eq!(r.verdict, "matches", "{:?}", r.checks);
        assert!(
            r.checks
                .iter()
                .any(|c| c.code == "funding_claimed" && c.level == "info")
        );
        // The claim itself, called a refund: refused.
        q = forged.clone();
        q.txid = claim.compute_txid().to_string();
        q.to = crate::deposit::address(SEED, 77, n).to_string();
        q.sats = claim.output[0].value.to_sat();
        q.spends = funding.to_string();
        q.block = Some(127);
        let r = check(&chain, n, &q);
        assert!(
            r.checks
                .iter()
                .any(|c| c.code == "claimed_not_refunded" && c.level == "bad")
        );
    }

    /// Review fix: only the proof's own lines are read, each once, and an amount says one
    /// thing.
    #[test]
    fn a_proof_is_read_from_its_first_line_to_its_last_each_fact_once() {
        let chain = Fake::default();
        let (_, p) = returned(&chain);
        let text = p.text();
        // Lines after the proof (a reply in a chat) do not change it.
        let after = format!("{text}\nTransaction: {}\nAmount: 9 BTC", "cd".repeat(32));
        let q = Proof::parse(&after).unwrap();
        assert_eq!(q.txid, p.txid);
        assert_eq!(q.sats, p.sats);
        // A fact said twice inside it is refused.
        let twice = text.replacen("Amount:", "Amount: 9 BTC (900000000 sat)\nAmount:", 1);
        assert!(
            Proof::parse(&twice)
                .unwrap_err()
                .to_string()
                .contains("twice")
        );
        let twice = text.replacen("Paid to:", &format!("Paid to: {}\nPaid to:", p.from), 1);
        assert!(Proof::parse(&twice).is_err());
        // An amount whose BTC and sat disagree.
        let wrong = text.replace(
            &format!("({} sat)", p.sats),
            &format!("({} sat)", p.sats + 1),
        );
        assert!(
            Proof::parse(&wrong)
                .unwrap_err()
                .to_string()
                .contains("disagree")
        );
        // Cut off before its last line.
        let cut = text.replace(INCLUDED, "");
        assert!(
            Proof::parse(&cut)
                .unwrap_err()
                .to_string()
                .contains("cut off")
        );
        assert_eq!(parse_sats("0.001 BTC").unwrap(), 100_000);
        assert_eq!(parse_sats("0.001 BTC (100000 sat)").unwrap(), 100_000);
    }

    /// Review fix: where a payment came from is read from the transaction that paid it; the
    /// spending input's witness alone only stands in, and says so.
    #[test]
    fn paid_from_is_read_from_the_earlier_transaction() {
        let n = Network::Regtest;
        let chain = Fake {
            tip: 140,
            ..Default::default()
        };
        // The output pays deposit 8, but the input carries the key of deposit 7.
        let other = crate::deposit::address(SEED, 8, n);
        let claimed = crate::deposit::address(SEED, 7, n);
        let coin8 = paid_to(&chain, &other, 50_000, 4);
        let bal = crate::deposit::address(SEED, crate::deposit::BALANCE, n);
        let tx = crate::deposit::spend(
            &[coin8],
            &crate::deposit::key(SEED, 7),
            None,
            &bal.script_pubkey(),
            FeeRate::from_sat_per_vb(2).unwrap(),
        )
        .unwrap();
        chain.add(&tx, Some(120));
        let p = Proof {
            network: "regtest".into(),
            kind: "offer-ended".into(),
            sats: tx.output[0].value.to_sat(),
            txid: tx.compute_txid().to_string(),
            vout: Some(0),
            to: bal.to_string(),
            from: claimed.to_string(),
            block: Some(120),
            ..Default::default()
        };
        let r = check(&chain, n, &p);
        let f = r
            .checks
            .iter()
            .find(|c| c.code.starts_with("from"))
            .unwrap();
        assert_eq!((f.level, f.code), ("bad", "from_wrong"), "{:?}", r.checks);
        // The earlier transaction out of reach: the witness stands in, marked as such.
        chain.txs.lock().unwrap().remove(&coin8.outpoint.txid);
        let r = check(&chain, n, &p);
        let f = r
            .checks
            .iter()
            .find(|c| c.code.starts_with("from"))
            .unwrap();
        assert_eq!((f.level, f.code), ("unknown", "from_witness"));
        // An output it does not spend named as the one it spends.
        let mut q = p.clone();
        q.spends = OutPoint::new(Txid::from_byte_array([9; 32]), 0).to_string();
        assert!(
            check(&chain, n, &q)
                .checks
                .iter()
                .any(|c| c.code == "spends_wrong" && c.level == "bad")
        );
    }

    #[test]
    fn what_is_pasted_is_told_apart() {
        let id = "ab".repeat(32);
        assert_eq!(
            read_pasted(&id).unwrap(),
            Pasted::Tx(Txid::from_str(&id).unwrap())
        );
        assert_eq!(
            read_pasted(&format!("https://mempool.space/tx/{id}#vout=1")).unwrap(),
            Pasted::Tx(Txid::from_str(&id).unwrap())
        );
        let a = crate::deposit::address(SEED, 1, Network::Regtest).to_string();
        assert_eq!(
            read_pasted(&format!(" {a} ")).unwrap(),
            Pasted::Address(a.clone())
        );
        assert_eq!(
            read_pasted(&format!("https://mempool.space/address/{a}")).unwrap(),
            Pasted::Address(a)
        );
        assert!(read_pasted("hello").is_err());
        assert!(read_pasted("").is_err());
        assert!(read_pasted("Bitcoin refund proof\nTransaction: zz").is_err());
    }

    #[test]
    fn what_a_transaction_shows() {
        let chain = Fake {
            tip: 140,
            ..Default::default()
        };
        let (tx, p) = returned(&chain);
        let to = p.to.clone();
        let v = look_tx(&chain, Network::Regtest, &tx.compute_txid(), None, &|a| {
            (a == to).then(|| json!({"kind": "balance"}))
        })
        .unwrap()
        .unwrap();
        assert_eq!(v["block"], json!(120));
        assert_eq!(v["inputs"][0]["address"], json!(p.from));
        assert_eq!(v["outputs"][0]["mine"]["kind"], json!("balance"));
        assert_eq!(v["outputs"][0]["spent"], json!(false));
        assert!(
            look_tx(
                &chain,
                Network::Regtest,
                &Txid::from_byte_array([3; 32]),
                None,
                &|_| None
            )
            .unwrap()
            .is_none()
        );
        let a = look_address(&chain, &Address::from_str(&p.to).unwrap().assume_checked()).unwrap();
        assert_eq!(a["unspent_sats"], json!(p.sats));
    }
}
