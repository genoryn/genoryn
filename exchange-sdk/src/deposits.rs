//! Deposit rules, free of I/O so each one is tested on its own: when crediting is allowed
//! at all (fail-closed), how a payment is classified, what a reorganisation does to a
//! deposit, and when a deposit is credited.

use crate::config::DepositConfig;
use crate::db::{Deposit, DepositStatus};

/// What the node and the wallet said in this cycle.
#[derive(Clone, Debug)]
pub struct GateInput {
    pub node_height: u64,
    /// The highest height any peer claims; `None` when the node does not report it.
    pub best_peer_height: Option<u64>,
    /// The median of the heights the node's peers reported (`/v1/peers`), if at least
    /// three did: one or two peers cannot move it.
    pub peer_median: Option<u64>,
    pub peers: usize,
    /// How long the proven tip has not moved (seconds).
    pub stalled_secs: u64,
    /// The tip proven by proof of work, and its time.
    pub proven_height: u64,
    pub proven_time: u64,
    pub synced: Option<u64>,
    pub now: u64,
}

/// Whether deposits may be credited now. Any doubt (wallet not at the proven tip, too few
/// peers, the node behind its peers, a stale tip) says no; nothing is credited then, and
/// the next cycle asks again.
pub fn gate(i: &GateInput, c: &DepositConfig) -> Result<(), String> {
    if i.synced != Some(i.proven_height) {
        return Err(format!(
            "the wallet is at block {} but the node's proven tip is {}",
            i.synced.map_or("none".into(), |s| s.to_string()),
            i.proven_height
        ));
    }
    if i.node_height > i.proven_height.saturating_add(1) {
        return Err(format!(
            "the node reports block {} but proved only {}",
            i.node_height, i.proven_height
        ));
    }
    if i.peers < c.min_peers {
        return Err(format!(
            "the node has {} peers (at least {} are required to know it is not behind)",
            i.peers, c.min_peers
        ));
    }
    let limit = i.proven_height.saturating_add(c.max_behind_blocks);
    if let Some(m) = i.peer_median
        && m > limit
    {
        return Err(format!(
            "the node is behind: its peers are at block {m} (median), it is at {}",
            i.proven_height
        ));
    }
    // A single peer can claim any height: its claim alone stops crediting only once the
    // node has not moved for a while, which a node that is really behind and stuck shows.
    match i.best_peer_height {
        Some(b) if b > limit && i.stalled_secs >= c.behind_grace_secs => {
            return Err(format!(
                "the node may be stuck: a peer claims block {b}, the node is at {} and has not moved for {} s",
                i.proven_height, i.stalled_secs
            ));
        }
        None if c.min_peers > 0 => {
            return Err("the node does not report its best peer's height (update kryptond)".into());
        }
        _ => {}
    }
    if c.max_tip_age_secs > 0 && i.now > i.proven_time.saturating_add(c.max_tip_age_secs) {
        return Err(format!(
            "the newest block is {} s old (limit {} s): the node may be stuck or cut off",
            i.now - i.proven_time,
            c.max_tip_age_secs
        ));
    }
    Ok(())
}

pub fn confirmations(height: u64, tip: u64) -> u64 {
    if tip >= height { tip - height + 1 } else { 0 }
}

/// Invisible formatting characters (Unicode Cf: bidirectional controls, zero-width
/// characters, soft hyphen, tags) that can make a memo read as something it is not.
fn is_format(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x061C | 0x070F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB
        | 0x110BD | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// The memo without control and invisible formatting characters (a log or a terminal
/// would run escape sequences; bidi and zero-width characters disguise text), and
/// whether anything was removed.
pub fn clean_memo(m: &str) -> (String, bool) {
    let s: String = m
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .collect();
    let changed = s.len() != m.len();
    (s, changed)
}

/// How a new payment to the exchange is filed. `own`: the transaction spends one of the
/// wallet's own notes (change, a merge), so it is the exchange's own money. `challenge`
/// says whether a `gxc1.` memo is a challenge this exchange issued; `lookup` maps a
/// reference to its account.
pub fn classify(
    memo: &str,
    amount: u64,
    is_gnr: bool,
    own: bool,
    c: &DepositConfig,
    challenge: impl FnOnce(&str) -> bool,
    lookup: impl FnOnce(&str) -> Option<String>,
) -> (DepositStatus, Option<String>, Option<String>) {
    if own {
        return (DepositStatus::Own, None, None);
    }
    if !is_gnr {
        return (DepositStatus::NotGnr, None, None);
    }
    if memo.trim_start().starts_with("gxc1.") && challenge(memo.trim()) {
        return (DepositStatus::Challenge, None, None);
    }
    if amount < c.min_amount {
        return (DepositStatus::Dust, None, None);
    }
    match crate::reference::normalize(memo, &c.reference_prefix) {
        Some(r) => match lookup(&r) {
            Some(acct) => (DepositStatus::Pending, Some(r), Some(acct)),
            None => (DepositStatus::Unknown, Some(r), None),
        },
        None => (DepositStatus::Unknown, None, None),
    }
}

/// What the proven chain says about a deposit's block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockCheck {
    /// The block is still at its height in the proven chain.
    Same,
    /// The proven chain has another block at that height (or is shorter).
    Gone,
}

/// Applies a block check. A credited deposit whose block is gone is reversed (the operator
/// must act); anything else is orphaned until the payment is mined again.
pub fn on_block_check(d: &mut Deposit, chk: BlockCheck, tip: u64, now: u64) -> bool {
    match chk {
        BlockCheck::Same => {
            d.confirmations = confirmations(d.height, tip);
            false
        }
        BlockCheck::Gone => {
            d.confirmations = 0;
            d.updated = now;
            match d.status {
                DepositStatus::Credited => {
                    d.status = DepositStatus::Reversed;
                    d.reversed_at = Some(now);
                    true
                }
                DepositStatus::Reversed | DepositStatus::Orphaned => false,
                s => {
                    d.prev_status = Some(s);
                    d.status = DepositStatus::Orphaned;
                    true
                }
            }
        }
    }
}

/// The wallet sees a recorded payment (again) at `height` in block `hash`.
pub fn on_seen(d: &mut Deposit, height: u64, hash: &str, now: u64) -> bool {
    let moved = d.height != height || d.block_hash != hash;
    match d.status {
        DepositStatus::Reversed => {
            if moved && d.seen_again_height != Some(height) {
                d.seen_again_height = Some(height);
                d.updated = now;
                return true;
            }
            false
        }
        DepositStatus::Credited if moved => {
            // Its block was replaced: the credit no longer stands on the block it was given for.
            d.status = DepositStatus::Reversed;
            d.reversed_at = Some(now);
            d.seen_again_height = Some(height);
            d.confirmations = 0;
            d.updated = now;
            true
        }
        DepositStatus::Orphaned => {
            d.status = d.prev_status.take().unwrap_or(DepositStatus::Unknown);
            d.height = height;
            d.block_hash = hash.to_string();
            d.updated = now;
            true
        }
        _ if moved => {
            d.height = height;
            d.block_hash = hash.to_string();
            d.updated = now;
            true
        }
        _ => false,
    }
}

/// Credits a pending deposit with an account once it has its confirmations.
pub fn try_credit(d: &mut Deposit, c: &DepositConfig, now: u64) -> bool {
    if d.status == DepositStatus::Pending
        && d.account.is_some()
        && d.confirmations >= c.confirmations
    {
        d.status = DepositStatus::Credited;
        d.credited_at = Some(now);
        d.updated = now;
        return true;
    }
    false
}

/// Whether the deposit's block is still re-checked.
pub fn watched(d: &Deposit, tip: u64, c: &DepositConfig) -> bool {
    match d.status {
        DepositStatus::Reversed | DepositStatus::Orphaned => false,
        DepositStatus::Pending => true,
        _ => {
            tip < d
                .height
                .saturating_add(c.confirmations)
                .saturating_add(c.reorg_watch_blocks)
        }
    }
}

/// Every wallet transaction expires at most this many blocks above the height it was
/// made at; after that it can never be mined.
pub const TX_LIFETIME: u64 = 120;

/// A submitted withdrawal counts as expired only once a reorganisation of up to
/// `watch` blocks can no longer bring back a block that mined it.
pub fn expired(expiry: u64, tip: u64, watch: u64) -> bool {
    tip > expiry.saturating_add(watch)
}

/// The lowest height at which the wallet shows one of its notes spent without a payment
/// of its own confirmed at that height (`sends`: heights of its confirmed sends), from
/// `from` on. Such a spend may be a payment whose record was lost.
pub fn unexplained_spend(
    spent: impl IntoIterator<Item = u64>,
    sends: &std::collections::HashSet<u64>,
    from: u64,
) -> Option<u64> {
    spent
        .into_iter()
        .filter(|h| *h >= from && !sends.contains(h))
        .min()
}

/// Whether a withdrawal whose sending is uncertain (started at `started`) may be cancelled:
/// only when no transaction made then can still be mined (its lifetime and the
/// reorganisation window have passed) and the wallet shows no spend nobody explains.
pub fn may_cancel_uncertain(
    started: u64,
    synced: u64,
    watch: u64,
    unexplained: Option<u64>,
) -> Result<(), String> {
    let safe_from = started.saturating_add(TX_LIFETIME).saturating_add(watch);
    if synced <= safe_from {
        return Err(format!(
            "CONFLICT: it may still be mined: wait until the wallet is past block {safe_from} (it is at {synced})"
        ));
    }
    if let Some(h) = unexplained {
        return Err(format!(
            "CONFLICT: the wallet shows coins spent at block {h} that no recorded payment explains: this withdrawal may have been paid; resolve it with paid_by"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DepositConfig {
        DepositConfig {
            confirmations: 10,
            min_peers: 1,
            max_behind_blocks: 0,
            max_tip_age_secs: 7200,
            ..Default::default()
        }
    }

    fn input() -> GateInput {
        GateInput {
            node_height: 100,
            best_peer_height: Some(100),
            peer_median: Some(100),
            peers: 3,
            stalled_secs: 30,
            proven_height: 100,
            proven_time: 1_000_000,
            synced: Some(100),
            now: 1_000_100,
        }
    }

    #[test]
    fn gate_is_fail_closed() {
        let c = cfg();
        assert!(gate(&input(), &c).is_ok());
        // Most peers ahead: behind.
        let mut i = input();
        i.peer_median = Some(101);
        assert!(gate(&i, &c).unwrap_err().contains("behind"));
        let mut lenient = cfg();
        lenient.max_behind_blocks = 1;
        assert!(gate(&i, &lenient).is_ok());
        // One peer claiming more stalls nothing while the tip moves...
        let mut i = input();
        i.best_peer_height = Some(1_000_000);
        assert!(gate(&i, &c).is_ok());
        // ...but does once the node has not moved for the grace period.
        i.stalled_secs = c.behind_grace_secs;
        assert!(gate(&i, &c).unwrap_err().contains("stuck"));
        let mut i = input();
        i.synced = Some(99);
        assert!(gate(&i, &c).is_err());
        i.synced = None;
        assert!(gate(&i, &c).is_err());
        let mut i = input();
        i.peers = 0;
        assert!(gate(&i, &c).unwrap_err().contains("peers"));
        let mut i = input();
        i.best_peer_height = None;
        assert!(gate(&i, &c).is_err());
        let mut i = input();
        i.now = i.proven_time + 7201;
        assert!(gate(&i, &c).unwrap_err().contains("old"));
        let mut i = input();
        i.node_height = 105;
        assert!(gate(&i, &c).is_err());
        let mut test = cfg();
        test.min_peers = 0;
        let mut i = input();
        i.peers = 0;
        i.best_peer_height = None;
        assert!(gate(&i, &test).is_ok());
    }

    #[test]
    fn classification() {
        let c = cfg();
        let known = |r: &str| (r == "GX0123456789AB").then(|| "alice".to_string());
        let ours = |m: &str| m == "gxc1.ex.1.aa.bb";
        let k = |memo: &str, amount: u64, gnr: bool, own: bool, c: &DepositConfig| {
            classify(memo, amount, gnr, own, c, ours, known)
        };
        assert_eq!(
            k(" gx0123456789ab ", 5, true, false, &c),
            (
                DepositStatus::Pending,
                Some("GX0123456789AB".into()),
                Some("alice".into())
            )
        );
        assert_eq!(
            k("GX0123456789AC", 5, true, false, &c).0,
            DepositStatus::Unknown
        );
        assert_eq!(k("for alice", 5, true, false, &c).0, DepositStatus::Unknown);
        assert_eq!(k("", 5, true, false, &c).0, DepositStatus::Unknown);
        assert_eq!(
            k("GX0123456789AB", 5, false, false, &c).0,
            DepositStatus::NotGnr
        );
        assert_eq!(
            k("gxc1.ex.1.aa.bb", 5, true, false, &c).0,
            DepositStatus::Challenge
        );
        assert_eq!(
            k("gxc1.ex.1.aa.cc", 5, true, false, &c).0,
            DepositStatus::Unknown,
            "a challenge-looking memo this exchange did not issue stays visible"
        );
        assert_eq!(
            k("GX0123456789AB", 5, true, true, &c).0,
            DepositStatus::Own,
            "change of the exchange's own spend is never a deposit, whatever its memo"
        );
        let mut dust = cfg();
        dust.min_amount = 10;
        assert_eq!(
            k("GX0123456789AB", 9, true, false, &dust).0,
            DepositStatus::Dust
        );
        assert_eq!(clean_memo("a\u{1b}[2Jb\n"), ("a[2Jb".into(), true));
        assert_eq!(
            clean_memo("GX01\u{202e}23\u{200b}45"),
            ("GX012345".into(), true),
            "bidi and zero-width characters are removed and flagged"
        );
        assert_eq!(clean_memo("plain memo"), ("plain memo".into(), false));
    }

    #[test]
    fn withdrawal_safety_rules() {
        assert!(!expired(500, 600, 100));
        assert!(expired(500, 601, 100));
        let sends: std::collections::HashSet<u64> = [10, 20].into();
        assert_eq!(unexplained_spend([10, 20, 15, 30], &sends, 0), Some(15));
        assert_eq!(unexplained_spend([10, 20, 5], &sends, 8), None);
        assert!(
            may_cancel_uncertain(100, 320, 100, None).is_err(),
            "can still be mined"
        );
        assert!(may_cancel_uncertain(100, 321, 100, None).is_ok());
        assert!(
            may_cancel_uncertain(100, 400, 100, Some(150))
                .unwrap_err()
                .contains("paid_by")
        );
    }

    fn dep(status: DepositStatus) -> Deposit {
        Deposit {
            key: "t:0".into(),
            txid: "t".into(),
            output: 0,
            cm: "c".into(),
            amount: 1,
            memo: String::new(),
            memo_flagged: false,
            reference: None,
            account: Some("alice".into()),
            height: 50,
            block_hash: "h50".into(),
            confirmations: 0,
            status,
            prev_status: None,
            first_seen: 0,
            updated: 0,
            credited_at: None,
            reversed_at: None,
            assigned_by: None,
            seen_again_height: None,
            seq: 0,
        }
    }

    #[test]
    fn credit_only_after_n_confirmations() {
        let c = cfg();
        let mut d = dep(DepositStatus::Pending);
        on_block_check(&mut d, BlockCheck::Same, 58, 1);
        assert_eq!(d.confirmations, 9);
        assert!(!try_credit(&mut d, &c, 1));
        on_block_check(&mut d, BlockCheck::Same, 59, 2);
        assert!(try_credit(&mut d, &c, 2));
        assert_eq!(d.status, DepositStatus::Credited);
        assert!(!try_credit(&mut d, &c, 3), "credited once");
        let mut u = dep(DepositStatus::Unknown);
        u.confirmations = 100;
        assert!(
            !try_credit(&mut u, &c, 1),
            "an unknown memo is never credited"
        );
        let mut n = dep(DepositStatus::Pending);
        n.account = None;
        n.confirmations = 100;
        assert!(!try_credit(&mut n, &c, 1));
    }

    #[test]
    fn reorganisations() {
        let mut d = dep(DepositStatus::Credited);
        assert!(on_block_check(&mut d, BlockCheck::Gone, 70, 5));
        assert_eq!(d.status, DepositStatus::Reversed);
        assert!(!on_block_check(&mut d, BlockCheck::Gone, 70, 6));
        // Mined again elsewhere: noted, but it stays reversed for the operator.
        assert!(on_seen(&mut d, 52, "h52", 7));
        assert_eq!(
            (d.status, d.seen_again_height),
            (DepositStatus::Reversed, Some(52))
        );
        assert!(!on_seen(&mut d, 52, "h52", 8));

        let mut p = dep(DepositStatus::Pending);
        assert!(on_block_check(&mut p, BlockCheck::Gone, 70, 5));
        assert_eq!(p.status, DepositStatus::Orphaned);
        assert!(on_seen(&mut p, 53, "h53", 6));
        assert_eq!(
            (p.status, p.height, p.block_hash.as_str()),
            (DepositStatus::Pending, 53, "h53")
        );

        let mut u = dep(DepositStatus::Unknown);
        on_block_check(&mut u, BlockCheck::Gone, 70, 5);
        on_seen(&mut u, 50, "other", 6);
        assert_eq!(
            (u.status, u.block_hash.as_str()),
            (DepositStatus::Unknown, "other")
        );

        let mut c = dep(DepositStatus::Credited);
        assert!(
            !on_seen(&mut c, 50, "h50", 1),
            "same block: nothing changes"
        );
        assert!(
            on_seen(&mut c, 50, "h50b", 1),
            "another block at the same height"
        );
        assert_eq!(c.status, DepositStatus::Reversed);
    }

    #[test]
    fn watch_window() {
        let c = cfg();
        let d = dep(DepositStatus::Credited);
        assert!(watched(&d, 50 + 10 + 99, &c));
        assert!(!watched(&d, 50 + 10 + 100, &c));
        assert!(watched(&dep(DepositStatus::Pending), 1_000_000, &c));
        assert!(!watched(&dep(DepositStatus::Reversed), 51, &c));
    }
}
