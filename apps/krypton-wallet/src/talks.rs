//! Genoryn Talks in the wallet: the live chat (#General) to read, and to write in once the
//! wallet is linked to a Talks account with a code confirmed on genoryn.io.
//!
//! The link has nothing to do with the wallet's keys or coins. The token Talks gives can
//! only write in the chat. It is kept in a file of its own next to the wallet's settings
//! (never in a wallet file) and never reaches the page. The wallet talks to genoryn.io/talks
//! only, and shows what members write as plain text: nothing a member writes can run here.

use crate::{App, S, check, err, open_browser};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SITE: &str = "https://genoryn.io/talks";
/// A code lasts five minutes on Talks.
const CODE_LIFE: Duration = Duration::from_secs(300);
const MAX_TEXT: usize = 1000;

/// Talks itself, or a Talks on this computer for tests (`GENORYN_TALKS_URL`): never
/// another site.
fn base() -> String {
    let local = |u: &str| {
        reqwest::Url::parse(u).is_ok_and(|x| {
            x.scheme() == "http"
                && x.host_str() == Some("127.0.0.1")
                && x.port().is_some()
                && x.username().is_empty()
                && x.password().is_none()
                && x.path() == "/talks"
                && x.query().is_none()
                && x.fragment().is_none()
        })
    };
    match std::env::var("GENORYN_TALKS_URL") {
        Ok(u) if local(&u) => u,
        _ => SITE.to_string(),
    }
}

fn client() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("GenorynKryptonWallet/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("an HTTP client")
    })
}

struct Pending {
    code: String,
    poll: String,
    at: Instant,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

#[derive(Serialize, Deserialize, Clone)]
struct Link {
    token: String,
    name: String,
    expires: i64,
}

fn path(app: &App) -> PathBuf {
    app.dir.join("talks-link.json")
}

fn load(app: &App) -> Option<Link> {
    let l: Link = serde_json::from_slice(&std::fs::read(path(app)).ok()?).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (l.token.len() == 64 && l.token.bytes().all(|b| b.is_ascii_hexdigit()) && l.expires > now)
        .then_some(l)
}

fn save(app: &App, l: &Link) -> std::io::Result<()> {
    use std::io::Write;
    let p = path(app);
    let tmp = p.with_extension("json.tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(&serde_json::to_vec(l)?)?;
    std::fs::rename(&tmp, &p)
}

fn forget(app: &App) {
    let _ = std::fs::remove_file(path(app));
}

/// Text from Talks as the page may show it: no control characters but line breaks, and
/// at most `max` characters.
fn plain(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| *c == '\n' || !(c.is_control() || hidden(*c)))
        .take(max)
        .collect()
}

/// The most of an answer from Talks that is read: the chat's newest 80 messages are
/// about 100 KB.
const MAX_ANSWER: usize = 512 * 1024;

/// Characters that change how text around them reads without being seen: direction
/// overrides and marks, and zero-width ones. A name or a message never needs them.
fn hidden(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{180E}')
}

/// What Talks answered, as `{"error": ...}` when it refused. A longer answer is not read.
async fn answer(mut r: reqwest::Response) -> (StatusCode, Value) {
    let status = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    if r.content_length().is_some_and(|n| n > MAX_ANSWER as u64) {
        return (StatusCode::BAD_GATEWAY, Value::Null);
    }
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = r.chunk().await {
        if body.len() + chunk.len() > MAX_ANSWER {
            return (StatusCode::BAD_GATEWAY, Value::Null);
        }
        body.extend_from_slice(&chunk);
    }
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn unreachable() -> Response {
    (
        StatusCode::BAD_GATEWAY,
        Json(json!({"error": "Genoryn Talks cannot be reached right now. Try again in a moment."})),
    )
        .into_response()
}

/// Whether this wallet is linked, and as whom.
pub async fn state(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let pending = PENDING
        .lock()
        .as_ref()
        .filter(|p| p.at.elapsed() < CODE_LIFE)
        .map(|p| p.code.clone());
    match load(&app) {
        Some(l) => {
            Json(json!({"signed_in": true, "name": l.name, "expires": l.expires})).into_response()
        }
        None => Json(json!({"signed_in": false, "pending": pending})).into_response(),
    }
}

/// The newest messages of #General, as plain data.
pub async fn feed(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Ok(r) = client()
        .get(format!("{}/api/chat/feed", base()))
        .send()
        .await
    else {
        return unreachable();
    };
    let (status, v) = answer(r).await;
    if !status.is_success() {
        return (status, Json(json!({"error": plain(&v["error"], 300)}))).into_response();
    }
    let msgs: Vec<Value> = v["msgs"]
        .as_array()
        .map(|a| {
            a.iter()
                .take(200)
                .map(|m| {
                    json!({
                        "id": m["id"].as_i64().unwrap_or(0),
                        "uid": m["uid"].as_i64().unwrap_or(0),
                        "name": plain(&m["name"], 40),
                        "creator": m["creator"].as_bool().unwrap_or(false),
                        "rank": plain(&m["rank"], 30),
                        "text": plain(&m["text"], 2000),
                        "t": m["t"].as_i64().unwrap_or(0),
                        "reply": m["reply"].is_object().then(|| json!({"name": plain(&m["reply"]["name"], 40), "text": plain(&m["reply"]["text"], 200)})),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Json(json!({
        "room": plain(&v["room"], 30),
        "name": plain(&v["name"], 40),
        "online": v["online"].as_i64().unwrap_or(0),
        "msgs": msgs,
        "me": load(&app).map(|l| l.name),
    }))
    .into_response()
}

/// Asks Talks for a code and opens the page that confirms it in the browser.
pub async fn start(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Ok(r) = client()
        .post(format!("{}/api/link/start", base()))
        .json(&json!({}))
        .send()
        .await
    else {
        return unreachable();
    };
    let (status, v) = answer(r).await;
    let code = plain(&v["code"], 7);
    let poll = plain(&v["poll"], 64);
    let well_formed = code.len() == 7
        && code.as_bytes()[3] == b'-'
        && code
            .bytes()
            .filter(|b| *b != b'-')
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && poll.len() == 64
        && poll.bytes().all(|b| b.is_ascii_hexdigit());
    if !status.is_success() || !well_formed {
        return (
            if status.is_success() {
                StatusCode::BAD_GATEWAY
            } else {
                status
            },
            Json(json!({"error": plain(&v["error"], 300)})),
        )
            .into_response();
    }
    // The page asks the member to type the code: it is never in the address.
    let url = format!("{}/link", base());
    *PENDING.lock() = Some(Pending {
        code: code.clone(),
        poll,
        at: Instant::now(),
    });
    // A test server on this computer is confirmed by the test itself. With a proxy (Tor)
    // the wallet shows the address instead: the browser would not go through the proxy.
    let opened = base() == SITE && !crate::proxy::active();
    if opened {
        open_browser(&url);
    }
    Json(json!({"code": code, "url": url, "opened": opened})).into_response()
}

/// Opens the page that confirms the waiting code again (a browser closed by mistake).
pub async fn reopen(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let waiting = PENDING
        .lock()
        .as_ref()
        .is_some_and(|p| p.at.elapsed() < CODE_LIFE);
    if !waiting {
        return err("no sign-in is waiting");
    }
    if base() == SITE && !crate::proxy::active() {
        open_browser(&format!("{SITE}/link"));
    }
    Json(json!({"ok": true})).into_response()
}

/// Whether the code was confirmed on the site; when it was, the wallet is linked.
pub async fn poll(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Some((code, poll)) = PENDING
        .lock()
        .as_ref()
        .filter(|p| p.at.elapsed() < CODE_LIFE)
        .map(|p| (p.code.clone(), p.poll.clone()))
    else {
        return Json(json!({"state": "ended"})).into_response();
    };
    let Ok(r) = client()
        .post(format!("{}/api/link/poll", base()))
        .json(&json!({"code": code, "poll": poll}))
        .send()
        .await
    else {
        return Json(json!({"state": "pending"})).into_response();
    };
    let (status, v) = answer(r).await;
    let token = plain(&v["token"], 64);
    if status.is_success() && token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        *PENDING.lock() = None;
        let l = Link {
            token,
            name: plain(&v["name"], 40),
            expires: v["expires"].as_i64().unwrap_or(0),
        };
        if save(&app, &l).is_err() {
            return err("the link could not be saved on this computer");
        }
        return Json(json!({"state": "done", "name": l.name})).into_response();
    }
    if status.is_success() {
        return Json(json!({"state": "pending"})).into_response();
    }
    *PENDING.lock() = None;
    Json(json!({"state": if status == StatusCode::FORBIDDEN { "denied" } else { "ended" }}))
        .into_response()
}

#[derive(Deserialize)]
pub struct SendReq {
    text: String,
    #[serde(default)]
    reply_to: i64,
}

/// Writes in #General as the linked member.
pub async fn send(axum::extract::State(app): S, h: HeaderMap, Json(b): Json<SendReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let Some(l) = load(&app) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "sign in to write", "signed_out": true})),
        )
            .into_response();
    };
    let text = b.text.trim();
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return err(format!("a message has 1 to {MAX_TEXT} characters"));
    }
    let Ok(r) = client()
        .post(format!("{}/api/chat", base()))
        .bearer_auth(&l.token)
        .json(&json!({"room": "general", "body": text, "reply_to": b.reply_to.max(0)}))
        .send()
        .await
    else {
        return unreachable();
    };
    let (status, v) = answer(r).await;
    if status == StatusCode::UNAUTHORIZED {
        forget(&app);
        return (status, Json(json!({"error": "This wallet is no longer signed in to Talks.", "signed_out": true}))).into_response();
    }
    if !status.is_success() {
        return (status, Json(json!({"error": plain(&v["error"], 400)}))).into_response();
    }
    Json(json!({"ok": true, "id": v["id"].as_i64().unwrap_or(0)})).into_response()
}

/// Ends this wallet's link, on Talks too.
pub async fn signout(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    *PENDING.lock() = None;
    if let Some(l) = load(&app) {
        let _ = client()
            .post(format!("{}/api/link/unlink", base()))
            .bearer_auth(&l.token)
            .send()
            .await;
    }
    forget(&app);
    Json(json!({"ok": true})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_talks_is_plain_and_short() {
        assert_eq!(plain(&json!("a\u{0}b\u{1b}[31mc\nd"), 100), "ab[31mc\nd");
        assert_eq!(plain(&json!("xxxxx"), 3), "xxx");
        assert_eq!(plain(&json!(5), 3), "");
        assert_eq!(
            plain(&json!("Creat\u{200B}or \u{202E}evil"), 100),
            "Creator evil"
        );
    }

    #[test]
    fn only_talks_or_a_local_test_server() {
        // SAFETY: tests of this module only; no other test reads this variable.
        for bad in [
            "https://evil.example/talks",
            "http://127.0.0.1:1@evil.example/talks",
            "http://127.0.0.1/talks",
            "http://127.0.0.1:47995/talks?x=1",
        ] {
            unsafe { std::env::set_var("GENORYN_TALKS_URL", bad) };
            assert_eq!(base(), SITE, "{bad}");
        }
        unsafe { std::env::set_var("GENORYN_TALKS_URL", "http://127.0.0.1:47995/talks") };
        assert_eq!(base(), "http://127.0.0.1:47995/talks");
        unsafe { std::env::remove_var("GENORYN_TALKS_URL") };
        assert_eq!(base(), SITE);
    }
}
