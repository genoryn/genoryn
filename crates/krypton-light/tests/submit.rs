//! What a failed submission means: only a node's explicit refusal says that it did not
//! take the transaction; a timeout, a broken connection or an unreadable answer do not.

use krypton_core::types::{HexHash, NOTE_CIPHERTEXT_LEN, Output, TX_VERSION, Transaction, TxKind};
use krypton_light::client::NodeClient;
use krypton_light::{Refused, refused, submit_outcome};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

fn tx() -> Transaction {
    let out = || Output {
        cm: [7; 32],
        ciphertext: vec![0; NOTE_CIPHERTEXT_LEN],
    };
    Transaction {
        version: TX_VERSION,
        kind: TxKind::Transfer,
        anchor: [1; 32],
        nullifiers: [HexHash([2; 32]), HexHash([3; 32])],
        outputs: [out(), out()],
        fee: 1_000,
        mint: 0,
        expiry_height: 10,
        lock: None,
        proof: vec![9; 64],
        asset: None,
    }
}

/// A one-shot HTTP server that reads the request (its body in full, as a node does) and
/// then answers `reply`; with `None` it closes the connection without an answer.
fn node(reply: Option<&'static str>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            req.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&req).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let len = text[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if req.len() >= end + 4 + len {
                    break;
                }
            }
        }
        if let Some(r) = reply {
            let _ = s.write_all(r.as_bytes());
        }
    });
    format!("http://{addr}")
}

fn answer(status: &str, body: &str) -> &'static str {
    Box::leak(
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_boxed_str(),
    )
}

fn submit(reply: Option<&'static str>) -> anyhow::Result<krypton_core::Hash32> {
    NodeClient::new(&node(reply)).unwrap().submit(&tx())
}

#[test]
fn only_a_nodes_refusal_counts_as_refused() {
    let e = submit(Some(answer(
        "400 Bad Request",
        r#"{"error":"nullifier already spent"}"#,
    )))
    .unwrap_err();
    assert!(refused(&e), "{e}");
    assert_eq!(
        e.to_string(),
        "transaction rejected: nullifier already spent"
    );

    for (what, reply) in [
        (
            "busy",
            Some(answer("503 Service Unavailable", r#"{"error":"busy"}"#)),
        ),
        (
            "internal",
            Some(answer("500 Internal Server Error", r#"{"error":"x"}"#)),
        ),
        (
            "rate limit",
            Some(answer("429 Too Many Requests", r#"{"error":"slow down"}"#)),
        ),
        (
            "timeout status",
            Some(answer("408 Request Timeout", r#"{"error":"late"}"#)),
        ),
        (
            "4xx without a reason",
            Some(answer("400 Bad Request", "<html>proxy</html>")),
        ),
        ("unreadable 200", Some(answer("200 OK", "{not json"))),
        ("200 without txid", Some(answer("200 OK", "{}"))),
        ("connection closed", None),
    ] {
        let e = submit(reply).unwrap_err();
        assert!(!refused(&e), "{what}: {e}");
    }
    let id = tx().txid();
    let ok = format!(r#"{{"txid":"{}"}}"#, hex::encode(id));
    assert_eq!(submit(Some(answer("200 OK", &ok))).unwrap(), id);
}

#[test]
fn several_nodes_refuse_only_together() {
    let r = || Err::<krypton_core::Hash32, _>(anyhow::Error::from(Refused("bad".into())));
    let u = || Err::<krypton_core::Hash32, _>(anyhow::anyhow!("operation timed out"));
    assert_eq!(
        submit_outcome(vec![r(), Ok([5; 32]), u()]).unwrap(),
        [5; 32]
    );
    assert!(refused(&submit_outcome(vec![r(), r()]).unwrap_err()));
    assert!(!refused(&submit_outcome(vec![r(), u(), r()]).unwrap_err()));
    assert!(!refused(&submit_outcome(vec![u()]).unwrap_err()));
    // Nothing was sent anywhere: as good as refused.
    assert!(refused(&submit_outcome(vec![]).unwrap_err()));
}
