//! Small helpers shared by the request handlers.

use anyhow::{Result, anyhow};
use serde_json::Value;
use std::collections::HashMap;

/// `/api/x?a=1&b=two` as the path and its query.
pub fn split_path(path: &str) -> (String, HashMap<String, String>) {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let q = url::form_urlencoded::parse(q.as_bytes())
        .take(32)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    (p.to_string(), q)
}

/// The path without its `_poll` parameter, and whether it was `_poll=1`: the extension's
/// pages mark the requests they send on a timer so, which are not use by the owner.
pub fn strip_poll(path: &str) -> (String, bool) {
    let Some((p, q)) = path.split_once('?') else {
        return (path.to_string(), false);
    };
    let mut poll = false;
    let rest: Vec<&str> = q
        .split('&')
        .filter(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            if k == "_poll" {
                poll |= v == "1";
                return false;
            }
            !kv.is_empty()
        })
        .collect();
    if rest.is_empty() {
        (p.to_string(), poll)
    } else {
        (format!("{p}?{}", rest.join("&")), poll)
    }
}

/// An address as a person gave it: without spaces and line breaks, in lower case.
pub fn address_text(s: &str) -> String {
    s.split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Node JSON shown in the page is informational: numbers and plain tokens only.
pub fn scrub(v: Value) -> Value {
    match v {
        Value::String(s) => {
            let ok = s.len() <= 160
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " ._:/+-≈()".contains(c));
            Value::String(if ok { s } else { String::new() })
        }
        Value::Array(a) => Value::Array(a.into_iter().take(10_000).map(scrub).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .take(256)
                .filter(|(k, _)| {
                    k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
                .map(|(k, v)| (k, scrub(v)))
                .collect(),
        ),
        other => other,
    }
}

/// The truncated hash a wallet is known by while it is locked.
pub fn address_fingerprint(encoded: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(format!("Krypton/wallet-fingerprint/{}", encoded.trim()));
    hex::encode(&h[..12])
}

pub fn sanitize(n: &str) -> String {
    n.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(24)
        .collect()
}

pub fn valid_name(n: &str) -> Result<String> {
    let n = n.trim();
    anyhow::ensure!(!n.is_empty(), "give the wallet a name");
    anyhow::ensure!(
        n.chars().count() <= 40,
        "use at most 40 characters for the name"
    );
    anyhow::ensure!(
        !n.chars().any(|c| c.is_control()),
        "the name contains invalid characters"
    );
    Ok(n.to_string())
}

/// A string field of a request body (missing: empty).
pub fn s(b: &Value, k: &str) -> String {
    b.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// A secret field of a request body, wiped when dropped.
pub fn secret(b: &Value, k: &str) -> zeroize::Zeroizing<String> {
    zeroize::Zeroizing::new(s(b, k))
}

/// The request body's JSON, wiped where it held secrets: the caller's copy of the
/// passwords goes when the handler is done.
pub fn wipe(mut b: Value) {
    fn walk(v: &mut Value) {
        match v {
            Value::String(s) => zeroize::Zeroize::zeroize(s),
            Value::Array(a) => a.iter_mut().for_each(walk),
            Value::Object(o) => o.values_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut b);
}

pub fn wrong_password(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("wrong password")
}

pub fn not_found(path: &str) -> anyhow::Error {
    anyhow!("{path} is not available in the extension")
}

pub fn query_u64(q: &HashMap<String, String>, k: &str) -> Option<u64> {
    q.get(k).and_then(|v| v.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_poll_mark_is_taken_off() {
        use super::strip_poll;
        assert_eq!(strip_poll("/api/state"), ("/api/state".into(), false));
        assert_eq!(
            strip_poll("/api/state?_poll=1"),
            ("/api/state".into(), true)
        );
        assert_eq!(
            strip_poll("/api/history?offset=0&_poll=1&q=a%26b"),
            ("/api/history?offset=0&q=a%26b".into(), true)
        );
        assert_eq!(
            strip_poll("/api/state?_poll=0"),
            ("/api/state".into(), false)
        );
        assert_eq!(strip_poll("/api/qr?d=x"), ("/api/qr?d=x".into(), false));
    }
}
