//! A website may suggest an offer ID, amount or pair of fixed amounts to review.
//! No private IPC address, payment address, callback or executable parameters
//! are exchanged with the browser. A draft is never a quote or an instruction.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::time::{Duration, Instant};

const FLAG: &str = "--market-review";
const SCHEME: &str = "genoryn-market:";
const TTL: Duration = Duration::from_secs(120);
const MAX_ATOMS: u64 = 2_100_000_000_000_000;
const MIN_PUBLISH_ATOMS: u64 = 2 * krypton_wallet_core::DEFAULT_FEE + 1;

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn number(raw: &str, max: u64) -> Option<u64> {
    let n = raw.parse::<u64>().ok()?;
    (n > 0 && n <= max && n.to_string() == raw).then_some(n)
}

fn publish_ttl(until: u64, now: u64) -> Option<Duration> {
    let remaining = until.checked_sub(now)?;
    (1..=TTL.as_secs())
        .contains(&remaining)
        .then(|| Duration::from_secs(remaining))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Draft {
    Offer {
        id: String,
    },
    Quick {
        side: String,
        atoms: u64,
    },
    Publish {
        side: String,
        atoms: u64,
        sats: u64,
        until: u64,
    },
    Order {
        side: String,
        id: String,
        atoms: u64,
        sats: u64,
        until: u64,
    },
}

impl Draft {
    /// No percent-decoding, host/path normalization or URL argument handling.
    pub fn parse(raw: &str) -> Option<Self> {
        if !raw.is_ascii() || raw.len() > 112 {
            return None;
        }
        let tail = raw.strip_prefix(SCHEME)?;
        if let Some(id) = tail.strip_prefix("offer/") {
            return (id.len() == 32
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
            .then(|| Self::Offer { id: id.to_owned() });
        }
        if let Some(publish) = tail.strip_prefix("publish/") {
            let mut parts = publish.split('/');
            let side = parts.next()?;
            let atoms = number(parts.next()?, MAX_ATOMS)?;
            let sats = number(parts.next()?, krypton_swap::board::MAX_OFFER_SATS)?;
            let until = number(parts.next()?, 9_999_999_999)?;
            if !matches!(side, "buy" | "sell")
                || atoms < MIN_PUBLISH_ATOMS
                || sats < 10_000
                || parts.next().is_some()
            {
                return None;
            }
            publish_ttl(until, unix_seconds())?;
            return Some(Self::Publish {
                side: side.into(),
                atoms,
                sats,
                until,
            });
        }
        if let Some(order) = tail.strip_prefix("order/") {
            let mut parts = order.split('/');
            let side = parts.next()?;
            let id = parts.next()?;
            if !matches!(side, "buy" | "sell")
                || id.len() != 32
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return None;
            }
            let atoms = number(parts.next()?, MAX_ATOMS)?;
            let sats = number(parts.next()?, 100_000_000_000)?;
            let until = number(parts.next()?, 9_999_999_999)?;
            if parts.next().is_some() {
                return None;
            }
            return Some(Self::Order {
                side: side.into(),
                id: id.into(),
                atoms,
                sats,
                until,
            });
        }
        let (side, text) = tail.strip_prefix("quick/")?.split_once('/')?;
        if !matches!(side, "buy" | "sell")
            || text.starts_with('0')
            || !text.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let atoms = text.parse::<u64>().ok()?;
        (1..=MAX_ATOMS).contains(&atoms).then(|| Self::Quick {
            side: side.to_owned(),
            atoms,
        })
    }

    /// Forward only freshly rendered, validated data to the local wallet process.
    pub fn uri(&self) -> String {
        match self {
            Self::Offer { id } => format!("{SCHEME}offer/{id}"),
            Self::Publish {
                side,
                atoms,
                sats,
                until,
            } => format!("{SCHEME}publish/{side}/{atoms}/{sats}/{until}"),
            Self::Order {
                side,
                id,
                atoms,
                sats,
                until,
            } => format!("{SCHEME}order/{side}/{id}/{atoms}/{sats}/{until}"),
            Self::Quick { side, atoms } => format!("{SCHEME}quick/{side}/{atoms}"),
        }
    }
}

/// A launch without an order is the same as clicking the desktop shortcut.
/// Never forward the URL into the wallet's request inbox or CLI parser.
pub fn open_only(args: &[OsString]) -> bool {
    matches!(args, [flag, uri] if flag == FLAG && uri == "genoryn-market:open")
}

/// Called before clap. A Windows activation always has the fixed sentinel
/// *before* the variable argument. Stray tokens never become CLI options.
pub fn activation(args: &[OsString]) -> Result<Option<Draft>, ()> {
    if !args
        .iter()
        .filter_map(|a| a.to_str())
        .any(|s| s.starts_with(FLAG) || s.starts_with(SCHEME))
    {
        return Ok(None);
    }
    match args {
        [flag, uri] if flag == FLAG => uri.to_str().and_then(Draft::parse).map(Some).ok_or(()),
        _ => Err(()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    request: String,
    wallet: String,
    dismiss: bool,
}

struct Pending {
    request: String,
    draft: Draft,
    until: Instant,
    owner: Option<String>,
}

impl Pending {
    fn expired(&self, now: Instant) -> bool {
        now >= self.until
            || matches!(&self.draft, Draft::Publish { until, .. } if publish_ttl(*until, unix_seconds()).is_none())
    }
}

#[derive(Default)]
pub struct Inbox(Option<Pending>);

impl Inbox {
    /// One pending item. A second page cannot replace what a user is reading.
    pub fn offer(&mut self, draft: Draft, now: Instant) -> bool {
        let ttl = if let Draft::Publish { until, .. } = &draft {
            let Some(ttl) = publish_ttl(*until, unix_seconds()) else {
                return false;
            };
            ttl
        } else if let Draft::Order { until, .. } = &draft {
            let t = unix_seconds();
            if *until <= t || *until > t.saturating_add(135) {
                return false;
            }
            TTL.min(Duration::from_secs(*until - t))
        } else {
            TTL
        };
        if self.0.as_ref().is_some_and(|p| !p.expired(now)) {
            return false;
        }
        self.0 = Some(Pending {
            request: hex::encode(rand::random::<[u8; 16]>()),
            draft,
            until: now + ttl,
            owner: None,
        });
        true
    }

    /// A cold launch waits for unlock. After display, a lock or switch dismisses it.
    pub fn view(&mut self, active: Option<&str>, now: Instant) -> Value {
        let Some(p) = self.0.as_mut() else {
            return Value::Null;
        };
        if p.expired(now) || p.owner.is_some() && p.owner.as_deref() != active {
            self.0 = None;
            return Value::Null;
        }
        let Some(id) = active.filter(|id| !id.is_empty()) else {
            return Value::Null;
        };
        p.owner.get_or_insert_with(|| id.to_owned());
        json!({"request":p.request, "draft":p.draft, "remaining_ms":(p.until-now).as_millis()})
    }

    /// Consume exactly the notice displayed for this unlocked wallet.
    /// Returns a draft for local review only, never a signed request.
    pub fn finish(&mut self, decision: Decision, active: &str, now: Instant) -> Option<Value> {
        let p = self.0.as_ref()?;
        if p.expired(now)
            || p.owner.as_deref() != Some(active)
            || decision.wallet != active
            || p.request != decision.request
        {
            return None;
        }
        let done = self.0.take()?;
        Some(if decision.dismiss {
            Value::Null
        } else {
            json!(done.draft)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OFFER: &str = "genoryn-market:offer/0123456789abcdef0123456789abcdef";

    #[test]
    fn open_only_requires_the_exact_launch_pair_and_creates_no_draft() {
        let uri = "genoryn-market:open";
        let accepts = |a: &[&str]| open_only(&a.iter().map(OsString::from).collect::<Vec<_>>());
        assert!(accepts(&[FLAG, uri]));
        assert!(Draft::parse(uri).is_none());
        assert!(activation(&[FLAG.into(), uri.into()]).is_err());
        for args in [
            vec![uri],
            vec![FLAG],
            vec![FLAG, OFFER],
            vec![FLAG, uri, "--no-browser"],
            vec!["--network", FLAG, uri],
            vec![FLAG, "genoryn-market:OPEN"],
            vec![FLAG, "genoryn-market:open?review=1"],
            vec![FLAG, "genoryn-market:open/"],
            vec![FLAG, "genoryn-market://open"],
            vec![FLAG, "genoryn-market:open%20--network"],
        ] {
            assert!(!accepts(&args));
        }
    }
    const BUY: &str = "genoryn-market:quick/buy/1";
    const SELL: &str = "genoryn-market:quick/sell/2100000000000000";

    fn launch(args: &[&str]) -> Result<Option<Draft>, ()> {
        activation(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn order_handoff_is_bounded_and_canonical() {
        let id = "0123456789abcdef0123456789abcdef";
        let raw = format!("genoryn-market:order/buy/{id}/100000000/10000/1800000000");
        let draft = launch(&[FLAG, &raw]).unwrap().unwrap();
        assert_eq!(draft.uri(), raw);
        for bad in [
            raw.replace("buy", "BUY"),
            raw.replace("buy", "buy?"),
            raw.replace("/10000/", "/0/"),
            raw.replace("/10000/", "/+10000/"),
            raw.replace("/10000/", "/100000000001/"),
            raw.replace(id, "ff"),
            format!("{raw}/"),
            format!("{raw}#fragment"),
        ] {
            assert!(launch(&[FLAG, &bad]).is_err());
        }
        let mut inbox = Inbox::default();
        let before = Instant::now();
        assert!(!inbox.offer(
            Draft::parse(&raw.replace("1800000000", "1")).unwrap(),
            before
        ));
        assert!(!inbox.offer(
            Draft::parse(&raw.replace("1800000000", "9999999999")).unwrap(),
            before
        ));
    }

    #[test]
    fn publish_requires_exact_whole_offer_terms_and_fresh_deadline() {
        assert_eq!(publish_ttl(120, 0), Some(TTL));
        assert_eq!(publish_ttl(121, 0), None);
        assert_eq!(publish_ttl(10, 10), None);
        assert_eq!(publish_ttl(10, 11), None);
        assert_eq!(MIN_PUBLISH_ATOMS, 5_121);
        let end = unix_seconds() + 90;
        for terms in ["buy/5121/10000", "sell/2100000000000000/100000000000"] {
            let raw = format!("{SCHEME}publish/{terms}/{end}");
            let d = launch(&[FLAG, &raw]).unwrap().unwrap();
            assert_eq!(d.uri(), raw);
            assert_eq!(json!(d)["kind"], "publish");
            assert!(launch(&[FLAG, &raw, "--port"]).is_err());
            for extra in ["/", "/1", "?auto=1", "#address", " ", "%20"] {
                assert!(Draft::parse(&format!("{raw}{extra}")).is_none());
            }
        }
        for terms in [
            "BUY/5121/10000",
            "send/5121/10000",
            "buy/5120/10000",
            "sell/5121/9999",
            "sell/2100000000000001/10000",
            "buy/5121/100000000001",
            "buy/+5121/10000",
            "sell/05121/10000",
            "sell/5121/010000",
            "buy/5121.0/10000",
            "buy/5121/1e4",
        ] {
            assert!(Draft::parse(&format!("{SCHEME}publish/{terms}/{end}")).is_none());
        }
        for until in ["1".to_owned(), format!("0{end}"), (end + 300).to_string()] {
            assert!(Draft::parse(&format!("{SCHEME}publish/sell/5121/10000/{until}")).is_none());
        }
    }

    #[test]
    fn publishing_is_bound_to_the_notified_wallet_and_expires_while_locked() {
        let now = Instant::now();
        let until = unix_seconds() + 60;
        let draft = Draft::parse(&format!("{SCHEME}publish/buy/110000000/10000/{until}")).unwrap();
        let mut inbox = Inbox::default();
        assert!(inbox.offer(draft.clone(), now));
        assert!(inbox.view(None, now).is_null());
        assert!(
            inbox
                .view(Some("a"), now + Duration::from_secs(60))
                .is_null()
        );
        assert!(inbox.offer(draft.clone(), now));
        let request = inbox.view(Some("a"), now);
        assert_eq!(request["draft"], json!(draft));
        assert!(!inbox.offer(Draft::parse(SELL).unwrap(), now));
        let accept = || Decision {
            request: request["request"].as_str().unwrap().to_owned(),
            wallet: "a".into(),
            dismiss: false,
        };
        assert!(inbox.finish(accept(), "b", now).is_none());
        assert_eq!(inbox.finish(accept(), "a", now), Some(json!(draft)));
        assert!(inbox.finish(accept(), "a", now).is_none());
    }

    #[test]
    fn activation_never_accepts_additional_arguments_or_silent_mode() {
        for raw in [OFFER, BUY, SELL] {
            let draft = launch(&[FLAG, raw]).unwrap().unwrap();
            assert_eq!(draft.uri(), raw);
            assert!(launch(&[FLAG, raw, "--no-browser"]).is_err());
            assert!(launch(&["--network", "devnet", FLAG, raw]).is_err());
            assert!(launch(&[raw]).is_err());
        }
        assert!(launch(&[FLAG]).is_err());
        assert!(launch(&[FLAG, "--help"]).is_err());
        assert_eq!(launch(&["--network", "devnet", "--no-browser"]), Ok(None));
        assert_eq!(launch(&[]), Ok(None));
    }

    #[test]
    fn reject_noncanonical_amounts_ids_and_arbitrary_urls() {
        for text in [
            "",
            "0",
            "01",
            "-1",
            "+1",
            "1.1",
            "1e9",
            "2100000000000001",
            "18446744073709551616",
            " 1",
            "1 ",
            "１",
            "1/",
            "1#x",
            "1?price=1",
            "1%20",
            "1\r\n",
            "1\" --port 7",
        ] {
            assert!(
                Draft::parse(&format!("{SCHEME}quick/buy/{text}")).is_none(),
                "{text:?}"
            );
        }
        for raw in [
            "",
            "https://genoryn.io/exchange",
            "genoryn-market://quick/buy/1",
            "genoryn-market:quick/send/1",
            "genoryn-market:quick/BUY/1",
            "genoryn-market:offer/1",
            "genoryn-market:offer/0123456789abcdef0123456789abcdeF",
            "genoryn-market:offer/0123456789abcdef0123456789abcdef0",
            "genoryn-market:offer/0123456789abcdef0123456789abcde%",
        ] {
            assert!(launch(&[FLAG, raw]).is_err());
        }
    }

    #[test]
    fn notice_cannot_be_replaced_replayed_or_carried_to_another_wallet() {
        let t = Instant::now();
        let mut inbox = Inbox::default();
        let quote = Draft::parse(BUY).unwrap();
        assert!(inbox.offer(quote.clone(), t));
        assert!(inbox.view(None, t).is_null());
        let view = inbox.view(Some("a"), t);
        assert_eq!(view["draft"]["atoms"], 1);
        assert!(!inbox.offer(Draft::parse(SELL).unwrap(), t));
        let decide = |v: &Value, dismiss| Decision {
            request: v["request"].as_str().unwrap().to_owned(),
            wallet: "a".into(),
            dismiss,
        };
        assert!(inbox.finish(decide(&view, false), "b", t).is_none());
        assert_eq!(
            inbox.finish(decide(&view, false), "a", t),
            Some(json!(quote))
        );
        assert!(inbox.finish(decide(&view, false), "a", t).is_none());
        assert!(inbox.offer(quote.clone(), t));
        let newer = inbox.view(Some("a"), t);
        assert!(inbox.finish(decide(&view, false), "a", t).is_none());
        assert_eq!(
            inbox.finish(decide(&newer, true), "a", t),
            Some(Value::Null)
        );
        for other in [None, Some("b")] {
            assert!(inbox.offer(quote.clone(), t));
            inbox.view(Some("a"), t);
            assert!(inbox.view(other, t).is_null());
            assert!(inbox.view(Some("a"), t).is_null());
        }
        assert!(inbox.offer(quote, t));
        let last = inbox.view(Some("a"), t);
        assert!(inbox.finish(decide(&last, false), "a", t + TTL).is_none());
        assert!(inbox.view(Some("a"), t + TTL).is_null());
    }
}
