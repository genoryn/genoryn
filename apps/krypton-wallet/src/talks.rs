//! Genoryn Talks in the wallet: the live chat to read, and to write in once the wallet is
//! linked to a Talks account with a code confirmed on genoryn.io.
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
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SITE: &str = "https://genoryn.io/talks";
/// A code lasts five minutes on Talks.
const CODE_LIFE: Duration = Duration::from_secs(300);
/// The longest message Talks takes (1.2.4); it asks less of new members and says so itself.
const MAX_TEXT: usize = 4000;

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

/// The Talks name this wallet writes as, when it is linked.
pub(crate) fn linked(app: &App) -> Option<String> {
    load(app).map(|l| l.name)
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

/// The most of an answer from Talks that is read: Talks keeps its feed of the chat's newest
/// messages under 384 KB.
const MAX_ANSWER: usize = 512 * 1024;

/// Characters that change how text around them reads without being seen: direction
/// overrides and marks, and zero-width ones. A name or a message never needs them.
pub(crate) fn hidden(c: char) -> bool {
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

/// The answer to anything that would ask Talks while Talks is turned off in Settings.
fn off(app: &App) -> Option<Response> {
    app.settings.lock().talks_off.then(|| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "Talks is turned off in Settings.", "off": true})),
        )
            .into_response()
    })
}

#[derive(Deserialize)]
pub struct EnabledReq {
    on: bool,
}

/// `POST /api/talks/enabled {"on": bool}`: turns Talks on or off. Off, the wallet asks Talks
/// for nothing (the chat, pictures, a sign-in) and a sign-in that waits for its code ends;
/// the link stays, for when Talks is turned on again.
pub async fn set_enabled(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(b): Json<EnabledReq>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    app.settings.lock().talks_off = !b.on;
    if !b.on {
        *PENDING.lock() = None;
    }
    if let Err(e) = app.save_settings() {
        return err(e);
    }
    Json(json!({"ok": true, "on": b.on})).into_response()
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

/// The newest messages of the live chat, as plain data.
pub async fn feed(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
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
        .map(|a| a.iter().take(200).map(msg_view).collect())
        .unwrap_or_default();
    Json(json!({
        "online": v["online"].as_i64().unwrap_or(0),
        "msgs": msgs,
        "me": load(&app).map(|l| l.name),
    }))
    .into_response()
}

/// One message of the feed as the page gets it: plain text without direction or invisible
/// characters, and its proof card only when the card passes and the name above it does not
/// call itself verified or official.
fn msg_view(m: &Value) -> Value {
    json!({
        "id": m["id"].as_i64().unwrap_or(0),
        "uid": m["uid"].as_i64().unwrap_or(0),
        "name": plain(&m["name"], 40),
        "creator": m["creator"].as_bool().unwrap_or(false),
        "rank": plain(&m["rank"], 30),
        "text": plain(&m["text"], MAX_TEXT),
        "t": m["t"].as_i64().unwrap_or(0),
        "avatar": avatar_path(&m["avatar"]).unwrap_or_default(),
        "reply": m["reply"].is_object().then(|| json!({"name": plain(&m["reply"]["name"], 40), "text": plain(&m["reply"]["text"], 200)})),
        "card": if claims_trust(m["name"].as_str().unwrap_or("")) { None } else { card(&m["card"]) },
    })
}

/// The fields a proof card may have besides `v`, `kind`, `net` and `note`.
const CARD_HEX: [&str; 8] = [
    "btc_lock",
    "btc_claim",
    "btc_refund",
    "gnr_lock",
    "gnr_claim",
    "gnr_refund",
    "hash_lock",
    "secret",
];
const CARD_KEYS: [&str; 18] = [
    "v",
    "kind",
    "net",
    "gnr",
    "btc",
    "btc_contract",
    "btc_lock",
    "btc_vout",
    "btc_claim",
    "btc_to",
    "btc_height",
    "gnr_claim",
    "gnr_height",
    "hash_lock",
    "secret",
    "btc_refund",
    "gnr_lock",
    "gnr_refund",
];
const NOTE_MAX: usize = 4000;

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// "0.00215", "125": no sign, no leading zero, at most 8 decimals, more than zero, at most
/// `int_digits` digits before the point and no more than `max`.
fn amount(s: &str, int_digits: usize, max: u64) -> bool {
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    !i.is_empty()
        && i.len() <= int_digits
        && digits(i)
        && (i == "0" || !i.starts_with('0'))
        && (!s.contains('.') || ((1..=8).contains(&f.len()) && digits(f)))
        && i.parse::<u64>().is_ok_and(|n| n <= max)
        && (i.parse::<u64>().is_ok_and(|n| n < max) || f.bytes().all(|b| b == b'0'))
        && s.bytes().any(|b| (b'1'..=b'9').contains(&b))
}

/// A Bitcoin address of the card's network, with its checksum, in the forms a swap uses:
/// bc1q/bc1p, 1 or 3 on the main network; bcrt1q/bcrt1p, m, n or 2 on regtest.
pub(crate) fn btc_address(s: &str, regtest: bool) -> bool {
    use krypton_swap::bitcoin::address::NetworkUnchecked;
    use krypton_swap::bitcoin::{Address, Network};
    let forms: &[&str] = if regtest {
        &["bcrt1q", "bcrt1p", "m", "n", "2"]
    } else {
        &["bc1q", "bc1p", "1", "3"]
    };
    let lower_bech32 = !s.starts_with("bc") || !s.bytes().any(|b| b.is_ascii_uppercase());
    s.len() <= 90
        && lower_bech32
        && s.bytes().all(|b| b.is_ascii_alphanumeric())
        && forms.iter().any(|f| s.starts_with(f))
        && s.parse::<Address<NetworkUnchecked>>().is_ok_and(|a| {
            a.is_valid_for_network(if regtest {
                Network::Regtest
            } else {
                Network::Bitcoin
            })
        })
}

/// Text as a trust word is looked for in it: without invisible and direction characters,
/// compatibility forms as plain letters (fullwidth, mathematical), without accents, in lower
/// case, Cyrillic and Greek lookalikes as the Latin letters they look like, and digits and
/// signs that stand in for letters ("ver1fied", "0fficial") as those letters.
pub(crate) fn trust_fold(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    let visible: String = s
        .chars()
        .filter(|c| !hidden(*c) && *c != '\u{00AD}')
        .collect();
    let compat: String = visible.nfkc().collect();
    compat
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'а' | 'α' | '4' | '@' => 'a',
            'в' | 'β' | '8' => 'b',
            'с' | 'ϲ' => 'c',
            'е' | 'ё' | 'ε' | '3' => 'e',
            'н' | 'η' => 'h',
            'і' | 'ї' | 'ι' | '1' | '!' | '|' => 'i',
            'ј' => 'j',
            'к' | 'κ' => 'k',
            'м' => 'm',
            'о' | 'ο' | 'σ' | '0' => 'o',
            'р' | 'ρ' => 'p',
            'ѕ' | '5' | '$' => 's',
            'т' | 'τ' | '7' => 't',
            'у' | 'υ' => 'y',
            'х' | 'χ' => 'x',
            'ν' => 'v',
            'ԁ' => 'd',
            'ɡ' => 'g',
            'ӏ' => 'l',
            'ԛ' => 'q',
            'ԝ' => 'w',
            'ᴢ' => 'z',
            c => c,
        })
        .collect()
}

/// Whether a card's note, or the name above it, calls it verified, official or the like, as
/// Talks refuses it to: a card is never more than what its author says. Letters spaced out
/// and text written backwards (for a direction override) count too.
fn claims_trust(text: &str) -> bool {
    const STEMS: [&str; 8] = [
        "verif",
        "official",
        "guarant",
        "certif",
        "approv",
        "endors",
        "authentic",
        "legit",
    ];
    const RUN_ON: [&str; 13] = [
        "verified",
        "verify",
        "official",
        "guarantee",
        "certified",
        "certify",
        "authentic",
        "approved",
        "endorsed",
        "checkedbytalks",
        "confirmedbytalks",
        "talkschecked",
        "talksconfirmed",
    ];
    let low = trust_fold(text);
    let squeezed: String = low.chars().filter(|c| c.is_alphanumeric()).collect();
    let backwards: String = squeezed.chars().rev().collect();
    low.split(|c: char| !c.is_alphanumeric())
        .any(|w| STEMS.iter().any(|s| w.starts_with(s)))
        || RUN_ON
            .iter()
            .any(|w| squeezed.contains(w) || backwards.contains(w))
}

/// A proof card as Talks sends it (`card` of a message), rebuilt from typed fields that pass
/// the same rules Talks applies. One field out of form, or one this wallet does not know, and
/// there is no card: the page then shows the message as its text. The page checks it again.
fn card(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    if o.keys()
        .any(|k| k != "note" && !CARD_KEYS.contains(&k.as_str()))
        || o.get("v") != Some(&json!(1))
    {
        return None;
    }
    let kind = o
        .get("kind")?
        .as_str()
        .filter(|k| *k == "swap" || *k == "refund")?;
    let regtest = match o.get("net").and_then(Value::as_str) {
        Some("main") => false,
        Some("regtest") => true,
        _ => return None,
    };
    let mut out = serde_json::Map::new();
    out.insert("v".into(), json!(1));
    out.insert("kind".into(), json!(kind));
    out.insert(
        "net".into(),
        json!(if regtest { "regtest" } else { "main" }),
    );
    for (k, val) in o {
        let ok = match k.as_str() {
            "v" | "kind" | "net" | "note" => continue,
            "btc_vout" => val.as_u64().is_some_and(|n| n <= 99_999),
            "btc_height" | "gnr_height" => {
                val.as_u64().is_some_and(|n| (1..=999_999_999).contains(&n))
            }
            "gnr" => val.as_str().is_some_and(|s| amount(s, 12, 999_999_999_999)),
            "btc" => val.as_str().is_some_and(|s| amount(s, 8, 21_000_000)),
            "btc_contract" | "btc_to" => val.as_str().is_some_and(|s| btc_address(s, regtest)),
            h if CARD_HEX.contains(&h) => val.as_str().is_some_and(hex64),
            _ => false,
        };
        if !ok {
            return None;
        }
        out.insert(k.clone(), val.clone());
    }
    if out.contains_key("btc_vout") && !out.contains_key("btc_lock") {
        return None;
    }
    let has = |k: &str| out.contains_key(k);
    let fits = if kind == "swap" {
        has("hash_lock")
            && has("secret")
            && (has("btc_claim") || has("gnr_claim"))
            && !has("btc_refund")
            && !has("gnr_refund")
    } else {
        (has("btc_refund") || has("gnr_refund"))
            && !has("secret")
            && !has("btc_claim")
            && !has("gnr_claim")
    };
    if !fits {
        return None;
    }
    let note = match o.get("note") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) if s.chars().count() <= NOTE_MAX && !claims_trust(s) => {
            plain(&json!(s), NOTE_MAX)
        }
        _ => return None,
    };
    out.insert("note".into(), json!(note));
    Some(Value::Object(out))
}

/// A member's picture as Talks names it: a path on the Talks site itself (`/talks/...`),
/// plain characters only. Anything else (another site, a way out of `/talks/`) is no picture.
fn avatar_path(v: &Value) -> Option<String> {
    let p = v.as_str()?;
    if p == CREATOR_AVATAR {
        return Some(p.to_string());
    }
    let ok = p.len() <= 200
        && p.starts_with("/talks/")
        && !p.contains("..")
        && !p.contains("//")
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    ok.then(|| p.to_string())
}

/// Where a picture path is read from: the scheme, host and port of [`base`].
fn avatar_url(path: &str) -> Option<String> {
    let b = reqwest::Url::parse(&base()).ok()?;
    let host = b.host_str()?;
    Some(match b.port() {
        Some(port) => format!("{}://{host}:{port}{path}", b.scheme()),
        None => format!("{}://{host}{path}", b.scheme()),
    })
}

/// The creator's portrait, the one picture Talks names outside `/talks/`.
const CREATOR_AVATAR: &str = "/assets/author/zarazi-avatar-128.webp";

/// Whether `path` is one of the pictures Talks draws itself (`/talks/av/<member>-<0..7>.svg`):
/// the only places an SVG is taken from. The page shows it as an image only, where an SVG
/// runs no script.
fn drawn_avatar(path: &str) -> bool {
    path.strip_prefix("/talks/av/")
        .and_then(|r| r.strip_suffix(".svg"))
        .and_then(|r| r.split_once('-'))
        .is_some_and(|(id, v)| {
            !id.is_empty()
                && id.len() <= 12
                && !id.starts_with('0')
                && id.bytes().all(|b| b.is_ascii_digit())
                && v.len() == 1
                && (b'0'..=b'7').contains(&v.as_bytes()[0])
        })
}

/// The most of a picture that is read, and how many are kept (for an hour).
const MAX_AVATAR: usize = 256 * 1024;
const AVATARS_KEPT: usize = 300;
const AVATAR_LIFE: Duration = Duration::from_secs(3600);

type Picture = (Vec<u8>, &'static str, Instant);
static AVATARS: Mutex<Option<std::collections::HashMap<String, Picture>>> = Mutex::new(None);

/// The policy of a picture: nothing in it runs or loads, and no page frames it.
pub(crate) const AVATAR_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; sandbox; frame-ancestors 'none'";

/// A picture as the page gets it.
pub(crate) fn picture_response(b: &[u8], ct: &'static str) -> Response {
    (
        [
            (axum::http::header::CONTENT_TYPE, ct),
            (axum::http::header::CACHE_CONTROL, "private, max-age=3600"),
            (axum::http::header::CONTENT_SECURITY_POLICY, AVATAR_CSP),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        b.to_vec(),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct AvatarQuery {
    p: String,
}

/// `GET /api/talks/avatar?p=/talks/...`: a member's picture, fetched from Talks by this
/// wallet (so the page asks nobody else) and only when it is a PNG, JPEG, WebP or GIF image.
pub async fn avatar(
    axum::extract::State(app): S,
    axum::extract::Query(q): axum::extract::Query<AvatarQuery>,
    h: HeaderMap,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
        return x;
    }
    let Some(path) = avatar_path(&Value::String(q.p)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let picture = |p: &Picture| picture_response(&p.0, p.1);
    if let Some(p) = AVATARS
        .lock()
        .as_ref()
        .and_then(|m| m.get(&path))
        .filter(|p| p.2.elapsed() < AVATAR_LIFE)
    {
        return picture(p);
    }
    let Some(url) = avatar_url(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(mut r) = client().get(url).send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let ct = match r
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .as_deref()
    {
        Some("image/png") => "image/png",
        Some("image/jpeg") => "image/jpeg",
        Some("image/webp") => "image/webp",
        Some("image/gif") => "image/gif",
        Some("image/svg+xml") if drawn_avatar(&path) => "image/svg+xml",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if !r.status().is_success() || r.content_length().is_some_and(|n| n > MAX_AVATAR as u64) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut body = Vec::new();
    loop {
        match r.chunk().await {
            Ok(Some(chunk)) if body.len() + chunk.len() <= MAX_AVATAR => {
                body.extend_from_slice(&chunk)
            }
            Ok(None) if !body.is_empty() => break,
            _ => return StatusCode::NOT_FOUND.into_response(),
        }
    }
    let p: Picture = (body, ct, Instant::now());
    let out = picture(&p);
    let mut kept = AVATARS.lock();
    let m = kept.get_or_insert_with(Default::default);
    if m.len() >= AVATARS_KEPT {
        m.retain(|_, p| p.2.elapsed() < AVATAR_LIFE);
        if m.len() >= AVATARS_KEPT {
            m.clear();
        }
    }
    m.insert(path, p);
    out
}

/// Asks Talks for a code and opens the page that confirms it in the browser.
pub async fn start(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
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
    if let Some(x) = off(&app) {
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
    if let Some(x) = off(&app) {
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

/// Writes in the live chat as the linked member. Talks checks the rest (links, proofs, a new
/// member's shorter limit) and its answer is shown as it is.
pub async fn send(axum::extract::State(app): S, h: HeaderMap, Json(b): Json<SendReq>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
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
        let why = plain(&v["error"], 1000);
        let why = if why.is_empty() {
            format!("Talks did not take the message (HTTP {}).", status.as_u16())
        } else {
            why
        };
        return (status, Json(json!({"error": why}))).into_response();
    }
    Json(json!({"ok": true, "id": v["id"].as_i64().unwrap_or(0)})).into_response()
}

/// Positive message IDs that can be represented exactly in the page. Automatic swap
/// reports have a hash lock instead of an ID and never go through either endpoint.
const MAX_MSG_ID: u64 = (1 << 53) - 1;

#[derive(Deserialize)]
pub struct ReactionQuery {
    ids: String,
}

fn reaction_ids(query: &str) -> Option<HashSet<u64>> {
    let mut ids = HashSet::new();
    for item in query.split(',') {
        let id = item.parse::<u64>().ok()?;
        if !(1..=MAX_MSG_ID).contains(&id)
            || id.to_string() != item
            || !ids.insert(id)
            || ids.len() > 200
        {
            return None;
        }
    }
    Some(ids)
}

/// Only counts and the viewer's own selection cross the wallet's UI boundary.
fn reaction_view(v: &Value, signed: bool) -> Option<Value> {
    let id = v["id"].as_u64().filter(|n| (1..=MAX_MSG_ID).contains(n))?;
    let up = v["up"].as_u64().filter(|n| *n <= MAX_MSG_ID)?;
    let down = v["down"].as_u64().filter(|n| *n <= MAX_MSG_ID)?;
    let mine = if signed {
        v["mine"].as_i64().filter(|n| (-1..=1).contains(n))?
    } else {
        0
    };
    if (mine == 1 && up == 0) || (mine == -1 && down == 0) {
        return None;
    }
    Some(json!({"id": id, "up": up, "down": down, "mine": mine}))
}

/// One batch for the visible feed. The normal, public chat poll stays anonymous.
pub async fn reactions(
    axum::extract::State(app): S,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ReactionQuery>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
        return x;
    }
    let Some(mut ids) = reaction_ids(&q.ids) else {
        return err("invalid message IDs");
    };
    let link = load(&app);
    let mut req = client().get(format!("{}/api/chat/reactions?ids={}", base(), q.ids));
    if let Some(l) = &link {
        req = req.bearer_auth(&l.token);
    }
    let Ok(r) = req.send().await else {
        return unreachable();
    };
    let (status, v) = answer(r).await;
    let Some(rows) = v["reactions"]
        .as_array()
        .filter(|rows| status.is_success() && rows.len() <= ids.len())
    else {
        return unreachable();
    };
    let rows: Vec<_> = rows
        .iter()
        .filter_map(|r| reaction_view(r, link.is_some()))
        .filter(|r| ids.remove(&r["id"].as_u64().unwrap_or(0)))
        .collect();
    Json(json!({"reactions": rows})).into_response()
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionReq {
    id: u64,
    reaction: i8,
}

/// Set a thumb or clear it. Sending the same choice twice is idempotent.
pub async fn reaction(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(b): Json<ReactionReq>,
) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    if let Some(x) = off(&app) {
        return x;
    }
    if !(1..=MAX_MSG_ID).contains(&b.id) || !(-1..=1).contains(&b.reaction) {
        return err("invalid reaction");
    }
    let signed_out = || {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "This wallet is no longer signed in to Talks.", "signed_out": true
            })),
        )
            .into_response()
    };
    let Some(l) = load(&app) else {
        return signed_out();
    };
    let Ok(r) = client()
        .post(format!("{}/api/chat/reaction", base()))
        .bearer_auth(&l.token)
        .json(&b)
        .send()
        .await
    else {
        return unreachable();
    };
    let (status, v) = answer(r).await;
    if status == StatusCode::UNAUTHORIZED {
        if load(&app).is_some_and(|current| current.token == l.token) {
            forget(&app);
        }
        return signed_out();
    }
    let issue = match status {
        StatusCode::TOO_MANY_REQUESTS => Some("slow"),
        StatusCode::FORBIDDEN => Some("restricted"),
        StatusCode::NOT_FOUND => Some("missing"),
        StatusCode::BAD_REQUEST
            if v["error"] == "New members can react two minutes after joining." =>
        {
            Some("new")
        }
        StatusCode::BAD_REQUEST => Some("rejected"),
        _ => None,
    };
    if let Some(issue) = issue {
        return (
            status,
            Json(json!({"error": "Reaction declined.", "reaction_issue": issue})),
        )
            .into_response();
    }
    if status.is_success()
        && v["ok"] == true
        && v["id"] == b.id
        && v["mine"] == i64::from(b.reaction)
        && let Some(row) = reaction_view(&v, true)
    {
        return Json(row).into_response();
    }
    // Never relay arbitrary upstream response fields or headers to the page.
    unreachable()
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
    fn reaction_batches_are_exact_and_bounded() {
        for raw in [
            "",
            "0",
            "-1",
            "01",
            "+1",
            "1,1",
            "1,",
            "1&extra=x",
            "9007199254740992",
        ] {
            assert!(reaction_ids(raw).is_none());
        }
        let batch = (1..=200)
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(reaction_ids(&batch).unwrap().len(), 200);
        assert!(reaction_ids(&(batch + ",201")).is_none());
    }

    #[test]
    fn reactions_only_return_totals_and_a_single_valid_thumb() {
        let row = json!({"id": 5, "up": 2, "down": 1, "mine": -1, "voters": ["private"]});
        assert_eq!(
            reaction_view(&row, true),
            Some(json!({"id": 5, "up": 2, "down": 1, "mine": -1}))
        );
        assert_eq!(reaction_view(&row, false).unwrap()["mine"], 0);
        for (field, invalid) in [
            ("id", json!(0)),
            ("up", json!(-1)),
            ("down", json!(0)),
            ("mine", json!(2)),
            ("mine", json!("up")),
            ("up", json!(1.5)),
        ] {
            let mut bad = row.clone();
            bad[field] = invalid;
            assert!(reaction_view(&bad, true).is_none());
        }
    }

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

    fn swap_card() -> Value {
        json!({"v": 1, "kind": "swap", "net": "main", "gnr": "125.5", "btc": "0.00215",
            "btc_contract": "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4", "btc_lock": "ab".repeat(32), "btc_vout": 1,
            "btc_claim": "cd".repeat(32), "btc_to": "1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2", "btc_height": 870_000,
            "gnr_claim": "ef".repeat(32), "gnr_height": 4200, "hash_lock": "01".repeat(32), "secret": "23".repeat(32),
            "note": "my first swap"})
    }

    #[test]
    fn a_proof_card_is_rebuilt_from_fields_in_form() {
        let c = card(&swap_card()).expect("a good card");
        assert_eq!(c, swap_card());
        assert_eq!(card(&Value::Null), None);
        let r = json!({"v": 1, "kind": "refund", "net": "regtest", "btc": "0.001", "btc_refund": "ab".repeat(32),
            "btc_contract": "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080", "btc_to": "mipcBbFg9gMiCh81Kj8tqqdgoZub1ZJRfn",
            "gnr_lock": "cd".repeat(32), "gnr_refund": "ef".repeat(32)});
        let rc = card(&r).expect("a good refund card");
        assert_eq!(rc["note"], "");
        for (k, v) in [
            (
                "btc_contract",
                json!("bc1p5d7rjq7g6rdk2yhzks9smlaqtedr4dekq08ge8ztwac72sfr9rusxg3297"),
            ),
            ("btc_to", json!("3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy")),
            ("gnr", json!("0.00000001")),
            ("btc", json!("21000000")),
            ("gnr_height", json!(999_999_999)),
        ] {
            let mut c = swap_card();
            c[k] = v.clone();
            assert!(card(&c).is_some(), "{k} = {v}");
        }
    }

    #[test]
    fn a_proof_card_out_of_form_is_no_card() {
        for (k, v) in [
            ("v", json!(2)),
            ("kind", json!("gift")),
            ("net", json!("testnet")),
            ("btc_claim", json!("CD".repeat(32))),
            ("hash_lock", json!("01".repeat(31))),
            ("secret", json!("javascript:alert(1)")),
            ("btc_contract", json!("javascript:alert(1)")),
            (
                "btc_contract",
                json!("bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080"),
            ),
            (
                "btc_contract",
                json!("BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4"),
            ),
            (
                "btc_contract",
                json!("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5"),
            ),
            ("btc_to", json!("1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN3")),
            ("btc_to", json!("mipcBbFg9gMiCh81Kj8tqqdgoZub1ZJRfn")),
            ("gnr", json!("01")),
            ("gnr", json!("0")),
            ("gnr", json!("1.123456789")),
            ("gnr", json!(125.5)),
            ("btc", json!("21000000.1")),
            ("btc", json!("-1")),
            ("btc_height", json!(0)),
            ("btc_height", json!("870000")),
            ("gnr_height", json!(1_000_000_000)),
            ("btc_vout", json!(100_000)),
            ("note", json!("x".repeat(NOTE_MAX + 1))),
            ("note", json!(5)),
            ("note", json!("Verified by Talks")),
            ("note", json!("o.f.f.i.c.i.a.l.l.y fine")),
            ("note", json!("checked by talks")),
            ("verified", json!(true)),
            ("btc_refund", json!("ab".repeat(32))),
        ] {
            let mut c = swap_card();
            c[k] = v.clone();
            assert_eq!(card(&c), None, "{k} = {v}");
        }
        let mut c = swap_card();
        c.as_object_mut().unwrap().remove("secret");
        assert_eq!(card(&c), None, "a swap without its secret");
        let mut c = swap_card();
        let o = c.as_object_mut().unwrap();
        o.remove("btc_claim");
        o.remove("gnr_claim");
        assert_eq!(card(&c), None, "a swap without a claim");
        let mut c = swap_card();
        c.as_object_mut().unwrap().remove("btc_lock");
        assert_eq!(card(&c), None, "an output without its transaction");
        let r = json!({"v": 1, "kind": "refund", "net": "main", "btc_refund": "ab".repeat(32), "secret": "23".repeat(32)});
        assert_eq!(card(&r), None, "a refund with a secret");
        // The note is text: what cannot be seen is taken out, and it is never trusted.
        let mut c = swap_card();
        c["note"] = json!("ok\u{202E}evil <b>bold</b>");
        assert_eq!(card(&c).unwrap()["note"], "okevil <b>bold</b>");
    }

    #[test]
    fn trust_words_are_found_however_they_are_written() {
        for bad in [
            "Verified",
            "ＶＥＲＩＦＩＥＤ",
            "𝐕𝐞𝐫𝐢𝐟𝐢𝐞𝐝 swap",
            "vérified",
            "ver1fied",
            "0fficial",
            "v3r1f13d",
            "vеrіfіеd",
            "οfficial",
            "v e r i f i e d",
            "v.e.r.i.f.i.e.d",
            "\u{202E}deifirev",
            "deifirev",
            "veri\u{200B}fied",
            "veri\u{00AD}fied",
            "o\u{0301}fficial",
            "guarantеed",
            "checked by talks",
            "CERTIFIED",
            "Verified Escrow",
        ] {
            assert!(claims_trust(bad), "{bad:?}");
        }
        for fine in [
            "My first swap from the offer board. Look it up yourself.",
            "",
            "125.5 GNR for 0.00215 BTC",
            "Check the contract on mempool.space",
            "Dana Wallet",
            "Zarazi Sokani",
        ] {
            assert!(!claims_trust(fine), "{fine:?}");
        }
    }

    #[test]
    fn a_message_cannot_turn_text_around_nor_a_trusted_name_head_a_card() {
        let m = json!({"id": 1, "uid": 2, "name": "Eve\u{202E}evil\u{2066}x\u{200F}", "text": "a\u{202D}b\u{2069}c\u{061C}d\u{200E}e",
            "reply": {"name": "R\u{202B}", "text": "q\u{2067}"}, "card": swap_card()});
        let v = msg_view(&m);
        assert_eq!(
            (v["name"].as_str(), v["text"].as_str()),
            (Some("Eveevilx"), Some("abcde"))
        );
        assert_eq!(
            (v["reply"]["name"].as_str(), v["reply"]["text"].as_str()),
            (Some("R"), Some("q"))
        );
        assert!(v["card"].is_object(), "an ordinary name keeps its card");
        for name in [
            "Verified Escrow",
            "ＯＦＦＩＣＩＡＬ",
            "0fficial desk",
            "\u{202E}deifireV",
        ] {
            let mut m = m.clone();
            m["name"] = json!(name);
            assert!(msg_view(&m)["card"].is_null(), "{name:?}");
        }
        let mut c = swap_card();
        c["note"] = json!("𝐕𝐞𝐫𝐢𝐟𝐢𝐞𝐝");
        assert_eq!(card(&c), None);
    }

    #[test]
    fn pictures_come_from_talks_only() {
        assert_eq!(
            avatar_path(&json!("/talks/uploads/avatars/12-ab_c.webp")).as_deref(),
            Some("/talks/uploads/avatars/12-ab_c.webp")
        );
        for bad in [
            json!("https://evil.example/a.png"),
            json!("//evil.example/a.png"),
            json!("/talks//evil.example/a.png"),
            json!("/talks/../admin"),
            json!("/other/a.png"),
            json!("/talks/a.png?x=1"),
            json!("/talks/a b.png"),
            json!(""),
            json!(null),
            json!(5),
        ] {
            assert_eq!(avatar_path(&bad), None, "{bad}");
        }
        // The creator's portrait is the one picture outside /talks/.
        assert!(avatar_path(&json!(CREATOR_AVATAR)).is_some());
        assert_eq!(avatar_path(&json!("/assets/author/other.webp")), None);
        // An SVG is taken only from the pictures Talks draws itself.
        for good in [
            "/talks/av/4-5.svg",
            "/talks/av/123456-0.svg",
            "/talks/av/9-7.svg",
        ] {
            assert!(drawn_avatar(good), "{good}");
        }
        for bad in [
            "/talks/av/0-1.svg",
            "/talks/av/4-8.svg",
            "/talks/av/4-12.svg",
            "/talks/av/-1.svg",
            "/talks/av/x-1.svg",
            "/talks/uploads/avatars/12-ab.svg",
            "/talks/av/4-5.svg.png",
            "/talks/av/4-5.png",
        ] {
            assert!(!drawn_avatar(bad), "{bad}");
        }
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
        assert_eq!(
            avatar_url("/talks/a.png").as_deref(),
            Some("http://127.0.0.1:47995/talks/a.png")
        );
        unsafe { std::env::remove_var("GENORYN_TALKS_URL") };
        assert_eq!(base(), SITE);
        assert_eq!(
            avatar_url("/talks/a.png").as_deref(),
            Some("https://genoryn.io/talks/a.png")
        );
    }
}
