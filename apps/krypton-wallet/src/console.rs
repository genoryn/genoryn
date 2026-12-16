//! The Console tab: questions to the chain and to the open wallet, typed as commands.
//!
//! Every command only reads. None can send GNR, show a recovery phrase or a key, or change
//! a setting, so a command that someone tells a user to paste here cannot take their coins.
//! Arguments are checked before they become part of a request to a node, and a node's
//! answer is cut to size here and shown by the page as plain text.

use crate::{App, S, active_view, blocking, check, err, resolve_short_any, vault};
use anyhow::{Context, Result, anyhow, bail, ensure};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use krypton_core::address::Address;
use krypton_core::emission::format_amount;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// The longest line taken: a full address is about 2,600 characters.
const MAX_LINE: usize = 4_096;
/// The most a node may answer to one command.
const MAX_ANSWER: u64 = 2 << 20;

pub struct Cmd {
    pub name: &'static str,
    pub args: &'static str,
    pub group: &'static str,
    pub about: &'static str,
}

const fn cmd(
    name: &'static str,
    args: &'static str,
    group: &'static str,
    about: &'static str,
) -> Cmd {
    Cmd {
        name,
        args,
        group,
        about,
    }
}

pub const COMMANDS: &[Cmd] = &[
    cmd(
        "getblockchaininfo",
        "",
        "Blockchain",
        "Height, tip, difficulty, supply and hashrate, as the node reports them.",
    ),
    cmd(
        "getblockcount",
        "",
        "Blockchain",
        "The height of the newest block.",
    ),
    cmd(
        "getbestblockhash",
        "",
        "Blockchain",
        "The hash of the newest block.",
    ),
    cmd(
        "getblockhash",
        "<height>",
        "Blockchain",
        "The hash of the block at a height.",
    ),
    cmd(
        "getblock",
        "<height|hash>",
        "Blockchain",
        "A block: header, transactions, shares and payouts.",
    ),
    cmd(
        "getblockheader",
        "<height>",
        "Blockchain",
        "The header of the block at a height.",
    ),
    cmd(
        "getrecentblocks",
        "[count]",
        "Blockchain",
        "The newest blocks, newest first (10 unless you say how many, at most 100).",
    ),
    cmd(
        "getdifficulty",
        "",
        "Blockchain",
        "The difficulty of the next block.",
    ),
    cmd(
        "getsupply",
        "",
        "Blockchain",
        "GNR issued so far and what is still to be mined.",
    ),
    cmd(
        "gettransaction",
        "<txid>",
        "Transactions",
        "Whether a transaction is confirmed, its block and its fee. Amounts and parties are hidden on chain.",
    ),
    cmd(
        "getmempoolinfo",
        "",
        "Transactions",
        "Transactions waiting for a block.",
    ),
    cmd(
        "getnullifier",
        "<nullifier>",
        "Transactions",
        "Whether a nullifier is spent, and in which block.",
    ),
    cmd(
        "estimatefee",
        "",
        "Transactions",
        "The fee rates the node suggests, in krypton per KB.",
    ),
    cmd(
        "getnetworkhashps",
        "",
        "Mining",
        "The network's estimated hashes per second.",
    ),
    cmd(
        "getshares",
        "",
        "Mining",
        "Shares waiting for the next block, and the share rules.",
    ),
    cmd(
        "getminerinfo",
        "[address|owner]",
        "Mining",
        "Unpaid rewards and recent shares of a miner: this wallet when you name none. Mining income is public per miner.",
    ),
    #[cfg(not(target_os = "macos"))]
    cmd(
        "getmininginfo",
        "",
        "Mining",
        "This computer's miner: running or not, device and hashrate.",
    ),
    cmd(
        "getpeerinfo",
        "",
        "Network",
        "The peers of the node this wallet asks.",
    ),
    cmd(
        "getconnectioncount",
        "",
        "Network",
        "How many peers that node has.",
    ),
    cmd(
        "getnetworkinfo",
        "",
        "Network",
        "How this wallet is connected: light or full node, which nodes, their version.",
    ),
    cmd(
        "validateaddress",
        "<address>",
        "Addresses",
        "Checks an address (full or short) and shows its network and short form.",
    ),
    cmd(
        "resolveaddress",
        "<short address>",
        "Addresses",
        "The full address behind a short one, checked against it.",
    ),
    cmd(
        "getaddressinfo",
        "<address>",
        "Addresses",
        "What the chain shows publicly about an address: whether its short form is published and its mining.",
    ),
    cmd(
        "getmarketinfo",
        "",
        "Exchange",
        "The market price and the offer board in numbers.",
    ),
    cmd(
        "verifymarketprice",
        "",
        "Exchange",
        "Computes the market price again from the board's history of completed swaps and the funded offers it recorded, and compares it with the board's.",
    ),
    cmd(
        "getwalletinfo",
        "",
        "Wallet",
        "The open wallet: name, short address, synced height, swaps in progress.",
    ),
    cmd(
        "getbalance",
        "",
        "Wallet",
        "The open wallet's balance in GNR.",
    ),
    cmd(
        "getaddress",
        "",
        "Wallet",
        "The open wallet's short and full address.",
    ),
    cmd(
        "listtransactions",
        "[count]",
        "Wallet",
        "The open wallet's latest payments (10 unless you say how many, at most 100).",
    ),
    cmd(
        "listwallets",
        "",
        "Wallet",
        "The wallets in this app and whether each is unlocked.",
    ),
    cmd("getversion", "", "Console", "The version of this wallet."),
    cmd(
        "help",
        "[command]",
        "Console",
        "Lists the commands, or explains one.",
    ),
    cmd("clear", "", "Console", "Empties the window."),
];

fn find(name: &str) -> Option<&'static Cmd> {
    let name = match name {
        "getinfo" => "getblockchaininfo",
        "getblocks" => "getrecentblocks",
        "getfee" | "estimatesmartfee" => "estimatefee",
        "getpeers" => "getpeerinfo",
        "getmarket" => "getmarketinfo",
        "getnewaddress" => "getaddress",
        "version" => "getversion",
        "?" => "help",
        other => other,
    };
    COMMANDS.iter().find(|c| c.name == name)
}

/// The command list, for the page's help and completion.
pub async fn commands(State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    Json(json!({
        "commands": COMMANDS.iter().map(|c| json!({"name": c.name, "args": c.args, "group": c.group, "about": c.about})).collect::<Vec<_>>(),
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct Req {
    line: String,
}

pub async fn run(State(app): S, h: HeaderMap, Json(r): Json<Req>) -> Response {
    if let Err(x) = check(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || exec(&a, &r.line)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

fn height(s: &str) -> Result<u64> {
    ensure!(
        !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit()),
        "a block height is a number, for example 21000"
    );
    Ok(s.parse()?)
}

fn hash(s: &str, what: &str) -> Result<String> {
    ensure!(
        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "{what} is 64 hexadecimal characters"
    );
    Ok(s.to_ascii_lowercase())
}

fn count(s: Option<&str>) -> Result<usize> {
    let Some(s) = s else { return Ok(10) };
    let n = height(s).map_err(|_| anyhow!("how many: a number from 1 to 100"))?;
    ensure!((1..=100).contains(&n), "how many: a number from 1 to 100");
    Ok(n as usize)
}

/// An address as typed: letters and digits only, so it can stand in a request path.
fn address(s: &str) -> Result<&str> {
    ensure!(
        s.len() >= 8 && s.len() <= 3_600 && s.bytes().all(|b| b.is_ascii_alphanumeric()),
        "this is not an address"
    );
    Ok(s)
}

/// A node's answer made safe to show: bounded in depth, length and count, and free of
/// control characters. The page prints it as text, never as markup.
fn tidy(v: Value, depth: usize) -> Value {
    match v {
        Value::String(s) => {
            Value::String(s.chars().filter(|c| !c.is_control()).take(4_096).collect())
        }
        Value::Array(a) if depth < 12 => Value::Array(
            a.into_iter()
                .take(2_000)
                .map(|x| tidy(x, depth + 1))
                .collect(),
        ),
        Value::Object(o) if depth < 12 => Value::Object(
            o.into_iter()
                .take(512)
                .map(|(k, x)| {
                    (
                        k.chars().filter(|c| !c.is_control()).take(64).collect(),
                        tidy(x, depth + 1),
                    )
                })
                .collect(),
        ),
        Value::Array(_) | Value::Object(_) => Value::String("…".into()),
        other => other,
    }
}

fn gnr(krypton: u64) -> String {
    format!("{} GNR", format_amount(krypton))
}

/// The open wallet's last snapshot: wallet commands answer from it, so they never wait
/// for a sync and never touch the keys.
fn wallet(a: &Arc<App>) -> Result<Value> {
    let id = a.vault.active_id();
    ensure!(
        a.vault.locks_in(&id).is_some() && !vault::expired(a, &id),
        "unlock the wallet first"
    );
    active_view(a).context("the wallet is still opening; try again in a moment")
}

/// The market price computed again from the board's history (the method is public and
/// deterministic: the same swaps give the same price), next to the board's own.
fn verify_market(a: &Arc<App>) -> Result<(Value, Option<String>)> {
    use krypton_swap::price;
    let base = crate::board::board_url(a);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(VERIFY_SECS);
    let base = Board {
        base: base.as_str(),
        until,
    };
    let mut m = base.fetch("/v1/swap/market", MAX_MARKET_ANSWER)?;
    let genesis = a.network.params().genesis_time;
    // From 1.0.67 (gnr-price-3, and 3.1 from 1.0.68) the price also reads the funded book
    // the board recorded; a board of 1.0.66 or before publishes gnr-price-2 (or, before
    // 1.0.53, no name), checked as before. A name this wallet does not know is not checked
    // by other rules.
    if reads_book(&m)? {
        // A swap whose bitcoin the board finds between the answers changes the inputs, and
        // the published price moves on with the minute: once they disagree, all are read
        // again.
        for attempt in 1..=2 {
            let v = base.fetch("/v1/swap/price-inputs", MAX_INPUTS_ANSWER)?;
            if attempt == 2 {
                m = base.fetch("/v1/swap/market", MAX_MARKET_ANSWER)?;
            }
            ensure!(
                v["algorithm"] == m["market"]["algorithm"],
                "the board's price inputs name another method than its market price"
            );
            let at = v["at"]
                .as_u64()
                .context("the board publishes no inputs of its price")?;
            board_time_ok(at, krypton_core::now(), genesis)?;
            let swaps = history(&base, at)?;
            let mut r = verify_book(&base, &v, &swaps, at)?;
            let market_same = market_is_inputs(&m, &v);
            r["market_price"] = m["market"]["reference_price"].clone();
            r["market_price_at"] = m["price_at"].clone();
            r["market_price_is_the_inputs"] = json!(market_same);
            r["the_same"] = json!(r["the_same"] == true && market_same);
            r["attempts"] = json!(attempt);
            if r["the_same"] == true || attempt == 2 {
                return Ok((r, Some(base.base.to_string())));
            }
        }
    }
    let now = m["now"].as_u64().context("the board gives no time")?;
    board_time_ok(now, krypton_core::now(), genesis)?;
    let swaps = history(&base, now)?;
    let mine = price::assess(&swaps, now);
    let board = m["market"]["reference_price"].as_f64();
    let ours = mine.price.map(price::to_f64);
    let same = match (board, ours) {
        (Some(b), Some(o)) => (b - o).abs() <= b.abs() * 1e-9 + 1e-6,
        (None, None) => true,
        _ => false,
    };
    Ok((
        json!({
            "algorithm": price::ALGORITHM,
            "board_algorithm": m["market"]["algorithm"],
            "board_price": board,
            "recomputed_price": ours,
            "the_same": same,
            "status": mine.status.as_str(),
            "confidence": mine.confidence,
            "swaps_read": swaps.len(),
            "at": now,
        }),
        Some(base.base.to_string()),
    ))
}

/// Whether the board's market (`/v1/swap/market`) prices by a method that reads the funded
/// book (`gnr-price-3`, `gnr-price-3.1`); `false` for `gnr-price-2` or no name (before
/// 1.0.53). Any other name is an error: it is not checked by other rules.
fn reads_book(m: &Value) -> Result<bool> {
    use krypton_swap::price;
    let algorithm = m["market"]["algorithm"].as_str().unwrap_or_default();
    let book = [price::ALGORITHM_V3, price::ALGORITHM_V31].contains(&algorithm);
    ensure!(
        book || algorithm.is_empty() || algorithm == price::ALGORITHM,
        "the board prices by a method this wallet does not know ({}); update the wallet",
        algorithm.chars().take(40).collect::<String>()
    );
    Ok(book)
}

/// Whether the price the market shows is the one the inputs give: the same moment and the
/// same integer. A board of 1.0.67 publishes neither with the market: its price as a number
/// is compared.
fn market_is_inputs(m: &Value, v: &Value) -> bool {
    match m["price_at"].as_u64() {
        Some(t) => Some(t) == v["at"].as_u64() && m["price_scaled"] == v["price_scaled"],
        None => match (m["market"]["reference_price"].as_f64(), v["price"].as_f64()) {
            (Some(b), Some(o)) => (b - o).abs() <= b.abs() * 1e-9 + 1e-6,
            (None, None) => true,
            _ => false,
        },
    }
}

/// `gnr-price-3` and `gnr-price-3.1`: the price computed again, by the rules the inputs
/// name, from the swaps and the funded book the board published (`/v1/swap/price-inputs`),
/// exactly; and each offer that counted at that moment looked up on the board's offer list.
fn verify_book(
    base: &Board,
    v: &Value,
    swaps: &[krypton_swap::price::Swap],
    at: u64,
) -> Result<Value> {
    use krypton_swap::price;
    let (book, cut) = book_of(v, at)?;
    let live = &book.live;
    let mine = match v["algorithm"].as_str() {
        Some(price::ALGORITHM_V31) => price::assess31(swaps, &book, at),
        Some(price::ALGORITHM_V3) => price::assess3(swaps, &book, at),
        _ => bail!("the board's price inputs name no method this wallet knows"),
    };
    let ours = mine.price.map(|p| p.to_string());
    let same = ours.as_deref() == v["price_scaled"].as_str();
    // The board's offers now, open and taken: those that counted a moment ago should mostly
    // be there. The list can be long; a board that does not give it in time is not checked.
    let on_board = base
        .fetch("/v1/swap/offers", MAX_OFFERS_ANSWER)
        .ok()
        .map(|b| still_listed(&v["live"], live, &b));
    Ok(json!({
        "algorithm": mine.algorithm,
        "board_algorithm": v["algorithm"],
        "board_price": v["price"],
        "recomputed_price": mine.price.map(price::to_f64),
        "the_same": same,
        "anchor_price": mine.swaps.price.map(price::to_f64),
        "band_anchor": mine.band_anchor.map(price::to_f64),
        "book_low": mine.book.as_ref().map(|b| price::to_f64(b.low)),
        "book_high": mine.book.as_ref().map(|b| price::to_f64(b.high)),
        "quiet": mine.quiet,
        "status": mine.swaps.status.as_str(),
        "confidence": mine.swaps.confidence,
        "swaps_read": swaps.len(),
        "book_hours_read": book.samples.len(),
        "offers_counted": live.len(),
        "offers_counted_still_on_board": on_board,
        // What the board published beyond what a price reads or a board writes: left
        // out (an honest board never has any).
        "book_hours_left_out": cut.hours,
        "book_offers_left_out": cut.offers,
        "at": at,
    }))
}

/// Swaps asked for in one page of a board's history, and the most read in all.
const HISTORY_PAGE: usize = 200;
const MAX_HISTORY_SWAPS: usize = 20_000;
/// The most a board's answers to `verifymarketprice` may be. An honest page of 200 swaps
/// is about 110 KB; the inputs at most 195 hours of 100 offers of about 80 bytes, 1.6 MB;
/// the market about 50 KB. The offer list carries every offer's key (3 KB each, up to
/// 5,000 offers).
const MAX_MARKET_ANSWER: usize = 1 << 20;
const MAX_HISTORY_ANSWER: usize = 1 << 20;
const MAX_INPUTS_ANSWER: usize = 2 << 20;
const MAX_OFFERS_ANSWER: usize = 32 << 20;
/// Each answer must have arrived in full within this long, and each read within
/// [`FETCH_READ_SECS`]: a board that sends a byte now and then is cut off.
const FETCH_SECS: u64 = 20;
const FETCH_READ_SECS: u64 = 5;

/// The whole of `verifymarketprice`, every answer it reads, takes at most this long.
const VERIFY_SECS: u64 = 120;

/// The board `verifymarketprice` reads, and when it must have done so.
struct Board<'a> {
    base: &'a str,
    until: std::time::Instant,
}

impl Board<'_> {
    /// A board's answer: at most `max` bytes, all of it within [`FETCH_SECS`] and before
    /// the command's own deadline. The body is read here, piece by piece, so neither a slow
    /// board nor a long one can hold the console.
    fn fetch(&self, path: &str, max: usize) -> Result<Value> {
        let left = self
            .until
            .saturating_duration_since(std::time::Instant::now())
            .min(std::time::Duration::from_secs(FETCH_SECS));
        ensure!(
            !left.is_zero(),
            "the board answers too slowly to check its price; try again later"
        );
        fetch_within(self.base, path, max, left)
    }
}

fn fetch_within(base: &str, path: &str, max: usize, within: std::time::Duration) -> Result<Value> {
    use std::io::Read;
    use std::time::{Duration, Instant};
    static C: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();
    let client = C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(FETCH_READ_SECS))
            .timeout(Duration::from_secs(FETCH_READ_SECS))
            .user_agent("genoryn-krypton-wallet")
            .build()
            .expect("http client")
    });
    let deadline = Instant::now() + within;
    let mut r = client
        .get(format!("{}{path}", base.trim_end_matches('/')))
        .timeout(within)
        .send()?;
    let status = r.status();
    let mut body = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        ensure!(
            Instant::now() < deadline,
            "the board takes too long to answer"
        );
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ensure!(
            body.len() + n <= max,
            "the board's answer is larger than any honest one"
        );
        body.extend_from_slice(&buf[..n]);
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    ensure!(
        status.is_success(),
        "board: {}",
        v["error"].as_str().unwrap_or(status.as_str())
    );
    Ok(v)
}

/// The swaps a price at `at` reads, from the board's history.
fn history(base: &Board, at: u64) -> Result<Vec<krypton_swap::price::Swap>> {
    let since = history_since(at);
    let mut swaps = Vec::new();
    let mut offset = 0usize;
    for _ in 0..MAX_HISTORY_SWAPS / HISTORY_PAGE {
        let v = base
            .fetch(
                &format!("/v1/swap/history?limit={HISTORY_PAGE}&offset={offset}&since={since}"),
                MAX_HISTORY_ANSWER,
            )
            .context("the board has no trade history (it runs a version before 1.0.53)")?;
        let (read, more) = read_history_page(&v, since, at, &mut swaps)?;
        offset += read;
        if !more {
            break;
        }
    }
    Ok(swaps)
}

/// The oldest swap the price at `at` reads: 30 days (version 2's widest window) before the
/// first hour of the week it is rebuilt over. Both versions read nothing older.
fn history_since(at: u64) -> u64 {
    use krypton_swap::price::{REBUILD_HOURS, WINDOWS};
    ((at / 3600).saturating_sub(REBUILD_HOURS) * 3600).saturating_sub(WINDOWS[3])
}

/// Reads one page of a board's history into `swaps`: the swaps recorded from `since` to
/// `at`, never more than [`MAX_HISTORY_SWAPS`] in all. A page with more swaps than were
/// asked for is refused. Says how many the page held and whether to ask for the next one.
fn read_history_page(
    v: &Value,
    since: u64,
    at: u64,
    swaps: &mut Vec<krypton_swap::price::Swap>,
) -> Result<(usize, bool)> {
    let list = v["swaps"].as_array().map(Vec::as_slice).unwrap_or_default();
    ensure!(
        list.len() <= HISTORY_PAGE,
        "the board's history answers with more swaps than were asked for"
    );
    for x in list {
        if swaps.len() >= MAX_HISTORY_SWAPS {
            break;
        }
        let (Some(t), Some(gnr), Some(sats)) =
            (x["at"].as_u64(), x["gnr"].as_u64(), x["sats"].as_u64())
        else {
            continue;
        };
        if (since..=at).contains(&t) {
            swaps.push(krypton_swap::price::Swap {
                at: t,
                gnr,
                sats,
                paid: x["paid_sats"].as_u64().unwrap_or(0),
            });
        }
    }
    let more =
        !list.is_empty() && swaps.len() < MAX_HISTORY_SWAPS && v["more"].as_bool().unwrap_or(false);
    Ok((list.len(), more))
}

/// A board's time is checked only near this computer's: not more than a day ahead, and
/// not before the network began. A hostile time cannot make the price's hourly loops run
/// from or to the ends of u64.
fn board_time_ok(at: u64, local: u64, genesis: u64) -> Result<()> {
    ensure!(
        at <= local.saturating_add(86_400) && at >= genesis,
        "the board's clock ({at}) is far from this computer's ({local}); its price cannot be checked"
    );
    Ok(())
}

/// How many of the offers that counted (`live`, as published and as read) are on the
/// board's offer list (`/v1/swap/offers`): open with the same id, amounts and listing time,
/// or taken (`in_progress`, which shows a part's amounts) with the same id, side and listing
/// time. The lists are looked up by id (the first entry of an id counts), so long lists
/// cost no more than reading them.
fn still_listed(
    published: &Value,
    live: &[krypton_swap::price::BookOffer],
    board: &Value,
) -> usize {
    let list = |k: &str| board[k].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut by_id: std::collections::HashMap<&str, (&Value, bool)> = Default::default();
    for (k, taken) in [("offers", false), ("in_progress", true)] {
        for y in list(k) {
            if let Some(id) = y["id"].as_str() {
                by_id.entry(id).or_insert((y, taken));
            }
        }
    }
    published
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .zip(live)
        .filter(|(x, o)| {
            x["id"]
                .as_str()
                .and_then(|id| by_id.get(id))
                .is_some_and(|(y, taken)| {
                    y["listed"].as_u64() == Some(o.since)
                        && if *taken {
                            y["side"] == x["side"]
                        } else {
                            y["gnr"].as_u64() == Some(o.gnr) && y["sats"].as_u64() == Some(o.sats)
                        }
                })
        })
        .count()
}

/// The funded book a board published with its price at `at` (`/v1/swap/price-inputs`),
/// read only as far as a price reads it and a board writes it (`price::trim_book`): the
/// recorded hours of the [`price::BOOK_HOURS`] before `at`, the first of each hour, and
/// the first [`price::BOOK_MAX_LIVE`] offers of each hour and of the live book. What was
/// left out is counted.
fn book_of(
    v: &Value,
    at: u64,
) -> Result<(krypton_swap::price::Book, krypton_swap::price::Trimmed)> {
    use krypton_swap::price::{BOOK_HOURS, BOOK_MAX_LIVE, Book, BookOffer, Trimmed};
    let mut cut = Trimmed::default();
    let mut first_offers = |x: &Value| -> Result<Vec<BookOffer>> {
        let all = x
            .as_array()
            .context("the board publishes no list of offers")?;
        cut.offers += all.len().saturating_sub(BOOK_MAX_LIVE);
        all.iter()
            .take(BOOK_MAX_LIVE)
            .map(|o| Ok(serde_json::from_value(o.clone())?))
            .collect()
    };
    let (last, mut book) = (at / 3600, Book::default());
    let first = last.saturating_sub(BOOK_HOURS);
    let mut hours_out = 0;
    for x in v["samples"]
        .as_array()
        .context("the board publishes no recorded book")?
    {
        let hour = x["hour"]
            .as_u64()
            .context("a recorded hour without its time")?;
        if !(first..=last).contains(&hour) || book.samples.contains_key(&hour) {
            hours_out += 1;
            continue;
        }
        book.samples.insert(hour, first_offers(&x["offers"])?);
    }
    book.live = first_offers(&v["live"])?;
    cut.hours = hours_out;
    Ok((book, cut))
}

fn exec(a: &Arc<App>, line: &str) -> Result<Value> {
    ensure!(line.len() <= MAX_LINE, "this line is too long");
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or("").to_ascii_lowercase();
    let args: Vec<&str> = words.collect();
    let c = find(&name).with_context(|| {
        format!(
            "unknown command \"{}\": type help for the list",
            name.chars().take(40).collect::<String>()
        )
    })?;
    let most = c.args.split_whitespace().count();
    ensure!(
        args.len() <= most,
        "{} takes {}: {} {}",
        c.name,
        if most == 0 {
            "no arguments".to_string()
        } else {
            format!("at most {most}")
        },
        c.name,
        c.args
    );
    let need = |i: usize| -> Result<&str> {
        args.get(i)
            .copied()
            .with_context(|| format!("usage: {} {}", c.name, c.args))
    };
    // One node answers: the wallet's own in full-node mode, else the first configured.
    let node = || -> Result<krypton_light::client::NodeClient> {
        a.sources()?
            .into_iter()
            .next()
            .context("no node configured")
    };
    let ask = |path: String| -> Result<(Value, Option<String>)> {
        let n = node()?;
        let v = n.view(&path, MAX_ANSWER)?;
        Ok((tidy(v, 0), Some(n.base_url().to_string())))
    };
    let (result, from): (Value, Option<String>) = match c.name {
        "getblockchaininfo" => ask("/v1/info".into())?,
        "getblockcount" => {
            let (v, n) = ask("/v1/info".into())?;
            (v["height"].clone(), n)
        }
        "getbestblockhash" => {
            let (v, n) = ask("/v1/info".into())?;
            (v["tip"].clone(), n)
        }
        "getdifficulty" => {
            let (v, n) = ask("/v1/info".into())?;
            (v["difficulty"].clone(), n)
        }
        "getnetworkhashps" => {
            let (v, n) = ask("/v1/info".into())?;
            (v["hashrate"].clone(), n)
        }
        "getblockhash" => {
            let (v, n) = ask(format!("/v1/header/{}", height(need(0)?)?))?;
            (v["hash"].clone(), n)
        }
        "getblockheader" => ask(format!("/v1/header/{}", height(need(0)?)?))?,
        "getblock" => {
            let id = need(0)?;
            let id = match height(id) {
                Ok(h) => h.to_string(),
                Err(_) => hash(id, "a block is named by its height or its hash; a hash")?,
            };
            ask(format!("/v1/block/{id}"))?
        }
        "getrecentblocks" => ask(format!(
            "/v1/blocks?count={}",
            count(args.first().copied())?
        ))?,
        "getsupply" => ask("/v1/supply".into())?,
        "gettransaction" => ask(format!("/v1/tx/{}", hash(need(0)?, "a transaction id")?))?,
        "getmempoolinfo" => ask("/v1/mempool".into())?,
        "getnullifier" => ask(format!("/v1/nullifier/{}", hash(need(0)?, "a nullifier")?))?,
        "estimatefee" => ask("/v1/fee".into())?,
        "getshares" => ask("/v1/shares".into())?,
        "getminerinfo" => {
            let who = match args.first() {
                Some(x) if x.len() == 64 => hash(x, "an owner id")?,
                Some(x) => {
                    let x = address(x)?;
                    if x.contains("s1") && x.len() < 120 {
                        resolve_short_any(a, x)?
                    } else {
                        x.to_string()
                    }
                }
                None => wallet(a)?["owner"]
                    .as_str()
                    .context("unlock the wallet first, or name a miner")?
                    .to_string(),
            };
            ask(format!("/v1/miner/{who}"))?
        }
        #[cfg(not(target_os = "macos"))]
        "getmininginfo" => {
            let running = a.miner_running();
            let ms = a.miner_stats.lock().clone();
            (
                json!({
                    "running": running,
                    "backend": ms.backend,
                    "device": ms.device,
                    "hashrate": if running { ms.hashrate } else { 0.0 },
                    "shares_found": ms.shares,
                    "blocks_found": ms.blocks,
                    "share_of_network": ms.network_fraction,
                    "expected_gnr_per_day": ms.expected_per_day,
                }),
                None,
            )
        }
        "getpeerinfo" => ask("/v1/peers".into())?,
        "getconnectioncount" => {
            let (v, n) = ask("/v1/peers".into())?;
            (json!(v.as_array().map_or(0, Vec::len)), n)
        }
        "getnetworkinfo" => {
            let s = a.settings.lock().clone();
            let nodes: Vec<Value> = a
                .sources()?
                .iter()
                .map(|n| match n.info() {
                    Ok(i) => json!({"node": n.base_url(), "reachable": true, "version": i.version, "height": i.height, "peers": i.peers}),
                    Err(_) => json!({"node": n.base_url(), "reachable": false}),
                })
                .collect();
            (
                tidy(
                    json!({
                        "network": a.network.as_str(),
                        "mode": if s.mode == "full" { "full node (this computer validates every block)" } else { "light (nodes provide data; this computer verifies it)" },
                        "nodes": nodes,
                    }),
                    0,
                ),
                None,
            )
        }
        "validateaddress" => {
            let x = address(need(0)?)?;
            if x.contains("s1") && x.len() < 120 {
                match Address::parse_short(x) {
                    Ok((net, _)) => (
                        json!({"valid": net == a.network, "network": net.as_str(), "short": x, "form": "short"}),
                        None,
                    ),
                    Err(e) => (json!({"valid": false, "error": e.to_string()}), None),
                }
            } else {
                match Address::decode(x) {
                    Ok(d) => (
                        json!({"valid": d.network == a.network, "network": d.network.as_str(), "short": d.short(), "form": "full"}),
                        None,
                    ),
                    Err(e) => (json!({"valid": false, "error": e.to_string()}), None),
                }
            }
        }
        "resolveaddress" => {
            let x = address(need(0)?)?;
            ensure!(
                x.contains("s1") && x.len() < 120,
                "resolveaddress takes a short address (it has s1 in it)"
            );
            let full = resolve_short_any(a, x)?;
            (json!({"short": x, "address": full}), None)
        }
        "getaddressinfo" => ask(format!("/v1/address-info/{}", address(need(0)?)?))?,
        "getmarketinfo" => {
            let (v, n) = ask("/v1/swap/market".into())?;
            (v["market"].clone(), n)
        }
        "verifymarketprice" => verify_market(a)?,
        "getwalletinfo" => {
            let v = wallet(a)?;
            let reg = a.vault.reg.lock().clone();
            (
                json!({
                    "name": reg.get(&reg.active).map(|e| e.name.clone()),
                    "network": a.network.as_str(),
                    "short_address": v["short"],
                    "synced_height": v["synced_height"],
                    "payments": v["history"].as_array().map_or(0, Vec::len),
                    "swaps_in_progress": v["swaps_open"],
                    "locks_itself_in_seconds": a.vault.locks_in(&reg.active).filter(|s| *s != u64::MAX),
                }),
                None,
            )
        }
        "getbalance" => {
            let v = wallet(a)?;
            let b = &v["balance"];
            let k = |f: &str| gnr(b[f].as_u64().unwrap_or(0));
            (
                json!({
                    "spendable": k("spendable"),
                    "incoming": k("pending"),
                    "maturing_mining_rewards": k("immature"),
                    "set_aside_for_offers": k("held"),
                    "locked_in_swaps": gnr(v["swap_locked"].as_u64().unwrap_or(0)),
                    "total": k("total"),
                }),
                None,
            )
        }
        "getaddress" => {
            let v = wallet(a)?;
            (json!({"short": v["short"], "address": v["address"]}), None)
        }
        "listtransactions" => {
            let n = count(args.first().copied())?;
            let v = wallet(a)?;
            let rows: Vec<Value> = v["history"]
                .as_array()
                .map(|h| {
                    h.iter()
                        .filter(|e| !e["txid"].as_str().unwrap_or("").starts_with("self:"))
                        .take(n)
                        .map(|e| {
                            let amount = e["amount"].as_i64().unwrap_or(0);
                            json!({
                                "block": e["height"],
                                "amount": format!("{}{}", if amount < 0 { "-" } else { "+" }, gnr(amount.unsigned_abs())),
                                "fee": gnr(e["fee"].as_u64().unwrap_or(0)),
                                "memo": e["memo"],
                                "txid": e["txid"],
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            (tidy(Value::Array(rows), 0), None)
        }
        "listwallets" => {
            let reg = a.vault.reg.lock().clone();
            (
                Value::Array(
                    reg.wallets
                        .iter()
                        .map(|e| json!({"name": e.name, "active": e.id == reg.active, "unlocked": a.vault.locks_in(&e.id).is_some()}))
                        .collect(),
                ),
                None,
            )
        }
        "getversion" => (
            json!({"wallet": env!("CARGO_PKG_VERSION"), "network": a.network.as_str()}),
            None,
        ),
        "help" => match args.first() {
            Some(x) => {
                let c = find(&x.to_ascii_lowercase())
                    .with_context(|| "no such command: type help for the list".to_string())?;
                (
                    Value::String(
                        format!("{} {}\n\n{}", c.name, c.args, c.about).replace(" \n", "\n"),
                    ),
                    None,
                )
            }
            None => {
                let mut out = String::new();
                let mut group = "";
                for c in COMMANDS {
                    if c.group != group {
                        group = c.group;
                        out.push_str(&format!("\n== {group} ==\n"));
                    }
                    out.push_str(&format!("{} {}\n", c.name, c.args).replace(" \n", "\n"));
                }
                out.push_str("\nhelp <command> explains one. Tab completes a name; the arrow keys bring back earlier lines.");
                (Value::String(out.trim_start().to_string()), None)
            }
        },
        "clear" => (Value::Null, None),
        _ => bail!("unknown command"),
    };
    Ok(json!({"command": c.name, "result": result, "node": from}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_cannot_leave_their_place_in_a_request() {
        for bad in ["1/../../x", "12?x=1", "-1", "1e3", "", "99999999999999"] {
            assert!(height(bad).is_err(), "{bad}");
        }
        assert_eq!(height("21000").unwrap(), 21_000);
        let h = "Ab".repeat(32);
        assert_eq!(hash(&h, "x").unwrap(), "ab".repeat(32));
        for bad in ["ab", &"zz".repeat(32), &format!("{}/", "a".repeat(63))] {
            assert!(hash(bad, "x").is_err());
        }
        for bad in ["gnrs1abc/../x", "gnrs1abc?x", "gnr 1", "short"] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert!(address("gnrs1qqqqqqqqqqqq").is_ok());
        assert!(count(Some("0")).is_err() && count(Some("101")).is_err());
        assert_eq!(count(None).unwrap(), 10);
    }

    #[test]
    fn no_command_spends_reveals_or_changes() {
        for c in COMMANDS {
            for word in [
                "send", "dump", "import", "sign", "key", "phrase", "password", "set", "unlock",
                "backup", "export",
            ] {
                assert!(
                    !c.name.contains(word),
                    "{} must not be a console command",
                    c.name
                );
            }
            assert!(find(c.name).is_some());
        }
    }

    #[test]
    fn an_answer_is_cut_to_size() {
        let deep = (0..40).fold(json!("x"), |v, _| json!([v]));
        let s = serde_json::to_string(&tidy(deep, 0)).unwrap();
        assert!(s.len() < 200);
        let long = tidy(
            json!({"a": "y".repeat(10_000), "b\u{7}": "ok\u{1b}[31m"}),
            0,
        );
        assert_eq!(long["a"].as_str().unwrap().len(), 4_096);
        assert_eq!(long["b"], "ok[31m");
    }

    /// The book of a board's `/v1/swap/price-inputs`, as 1.0.67 boards write it, gives the
    /// board's price; an answer without it is refused, not read as an empty book.
    #[test]
    fn the_published_book_is_read_as_the_board_wrote_it() {
        use krypton_swap::price::{self, Swap};
        let now = 10_000 * 3600;
        let swaps: Vec<Swap> = (0..6)
            .map(|k| Swap {
                at: now - 30 * 3600 + k * 6 * 3600,
                gnr: 300_000 * 100_000_000 / 122,
                sats: 300_000,
                paid: 300_000,
            })
            .collect();
        let o = |side: &str, gnr: u64| json!({"side": side, "gnr": gnr, "sats": 300_000, "since": now - 20 * 3600});
        let offers = json!([
            o("sell_gnr", 300_000 * 100_000_000 / 33),
            o("buy_gnr", 300_000 * 100_000_000 / 78)
        ]);
        let samples: Vec<Value> = (now / 3600 - 12..=now / 3600)
            .map(|h| json!({"hour": h, "offers": offers}))
            .collect();
        let mut live = offers.clone();
        live[0]["id"] = json!("ab".repeat(16));
        let v = json!({"samples": samples, "live": live});
        let (book, cut) = book_of(&v, now).unwrap();
        assert_eq!((book.samples.len(), book.live.len()), (13, 2));
        assert_eq!(cut, price::Trimmed::default());
        let p = price::published3(&swaps, &book, now).map(price::to_f64);
        assert!(p.is_some_and(|p| p < 122.0 * 0.9 && p > 77.0), "{p:?}");
        assert!(book_of(&json!({"live": []}), now).is_err());
        assert!(book_of(&json!({"samples": []}), now).is_err());
    }

    /// Review of 1.0.67, 4 and 5: the history is read from where the price reads it, a page
    /// with more swaps than asked for is refused, swaps outside the window are dropped, and
    /// no more than 20,000 are kept, however many pages a board says there are.
    #[test]
    fn a_hostile_history_is_read_quickly_and_within_bounds() {
        use krypton_swap::price::Swap;
        let started = std::time::Instant::now();
        let at = 10_000 * 3600u64;
        let since = history_since(at);
        assert_eq!(since, (10_000 - 168) * 3600 - 30 * 86_400);
        assert_eq!(history_since(0), 0);
        assert_eq!(
            history_since(u64::MAX),
            (u64::MAX / 3600 - 168) * 3600 - 30 * 86_400
        );
        let s =
            |t: u64| json!({"at": t, "gnr": 100_000_000, "sats": 200_000, "paid_sats": 200_000});
        let mut swaps: Vec<Swap> = Vec::new();
        let huge =
            json!({"swaps": (0..10_000).map(|k| s(at - k)).collect::<Vec<_>>(), "more": true});
        assert!(read_history_page(&huge, since, at, &mut swaps).is_err());
        assert!(swaps.is_empty());
        let page = json!({"swaps": [s(since - 1), s(since), s(at), s(at + 1), {"at": "x"}, s(u64::MAX)], "more": true});
        let (n, more) = read_history_page(&page, since, at, &mut swaps).unwrap();
        assert_eq!((n, more, swaps.len()), (6, true, 2));
        let full = json!({"swaps": (0..200).map(|k| s(at - k)).collect::<Vec<_>>(), "more": true});
        let mut pages = 0;
        while read_history_page(&full, since, at, &mut swaps).unwrap().1 {
            pages += 1;
            assert!(pages < 200);
        }
        assert_eq!(swaps.len(), MAX_HISTORY_SWAPS);
        assert!(
            !read_history_page(
                &json!({"swaps": [], "more": true}),
                since,
                at,
                &mut Vec::new()
            )
            .unwrap()
            .1
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    /// Review of 3.1, 4: the market's method must be one this wallet checks, and the price the
    /// market shows must be exactly the one the inputs give, at the same moment.
    #[test]
    fn the_market_price_must_be_the_inputs_price() {
        use krypton_swap::price;
        let market = |alg: &str| json!({"market": {"algorithm": alg}});
        assert!(reads_book(&market(price::ALGORITHM_V31)).unwrap());
        assert!(reads_book(&market(price::ALGORITHM_V3)).unwrap());
        assert!(!reads_book(&market(price::ALGORITHM)).unwrap());
        assert!(!reads_book(&json!({"market": {}})).unwrap());
        assert!(reads_book(&market("gnr-price-9")).is_err());
        let v = json!({"at": 1_000, "price": 89.03297, "price_scaled": "89032970"});
        let m = |at: u64, scaled: &str| json!({"market": {"reference_price": 89.03297}, "price_at": at, "price_scaled": scaled});
        assert!(market_is_inputs(&m(1_000, "89032970"), &v));
        assert!(!market_is_inputs(&m(1_000, "89032971"), &v));
        assert!(!market_is_inputs(&m(1_060, "89032970"), &v));
        // A board of 1.0.67: the market's price as a number.
        assert!(market_is_inputs(
            &json!({"market": {"reference_price": 89.03297}}),
            &v
        ));
        assert!(!market_is_inputs(
            &json!({"market": {"reference_price": 95.0}}),
            &v
        ));
    }

    /// Third review of 1.0.67, 7: a counted offer that has since been taken is found among
    /// the swaps in progress (they show a part's amounts, so the side and listing time are
    /// compared). Before, only the open offers were looked at, and it was missed.
    #[test]
    fn a_counted_offer_that_was_taken_is_still_found() {
        use krypton_swap::{board::Side, price::BookOffer};
        let o = BookOffer {
            side: Side::BuyGnr,
            gnr: 300_000_000,
            sats: 300_000,
            since: 1_000,
            taken: true,
        };
        let live = vec![o.clone(), o.clone(), o];
        let published = json!([
            {"id": "a", "side": "buy_gnr"},
            {"id": "b", "side": "buy_gnr"},
            {"id": "c", "side": "buy_gnr"},
        ]);
        let board = json!({
            "offers": [{"id": "a", "gnr": 300_000_000, "sats": 300_000, "listed": 1_000}],
            "in_progress": [
                {"id": "b", "side": "buy_gnr", "gnr": 1, "sats": 1, "listed": 1_000},
                {"id": "c", "side": "sell_gnr", "listed": 1_000},
            ],
        });
        assert_eq!(still_listed(&published, &live, &board), 2);
        let open_only = json!({ "offers": board["offers"].clone() });
        assert_eq!(still_listed(&published, &live, &open_only), 1);
    }

    /// Third review of 1.0.67, 6: a board that sends its answer a byte at a time, or more
    /// than any honest answer, is cut off in time and at the size, not waited for.
    #[test]
    fn a_slow_or_huge_answer_is_cut_off() {
        use std::io::{Read, Write};
        use std::time::{Duration, Instant};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (k, s) in listener.incoming().take(2).enumerate() {
                let Ok(mut s) = s else { continue };
                let mut req = [0u8; 1024];
                let _ = s.read(&mut req);
                let _ = s.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 50000000\r\n\r\n[",
                );
                if k == 0 {
                    // A byte every 300 ms, for ever.
                    for _ in 0..100 {
                        std::thread::sleep(Duration::from_millis(300));
                        if s.write_all(b"1,").is_err() {
                            break;
                        }
                    }
                } else {
                    let chunk = vec![b'1'; 64 * 1024];
                    for _ in 0..100 {
                        if s.write_all(&chunk).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let started = Instant::now();
        let slow = fetch_within(&base, "/slow", 1 << 20, Duration::from_secs(2));
        assert!(slow.is_err(), "{slow:?}");
        assert!(
            started.elapsed() < Duration::from_secs(9),
            "{:?}",
            started.elapsed()
        );
        let started = Instant::now();
        let huge = fetch_within(&base, "/huge", 1 << 20, Duration::from_secs(20));
        assert!(huge.is_err(), "{huge:?}");
        assert!(
            started.elapsed() < Duration::from_secs(9),
            "{:?}",
            started.elapsed()
        );
    }

    /// Final review of 1.0.67, 2: the command as a whole has a deadline. Once it has passed,
    /// no board is asked anything more, and the last answer is cut off at it.
    #[test]
    fn the_whole_check_has_a_deadline() {
        use std::time::{Duration, Instant};
        let gone = Board {
            base: "http://127.0.0.1:9",
            until: Instant::now(),
        };
        let started = Instant::now();
        let e = gone.fetch("/v1/swap/market", 1 << 20).unwrap_err();
        assert!(e.to_string().contains("too slowly"), "{e}");
        assert!(history(&gone, 10_000 * 3600).is_err());
        assert!(started.elapsed() < Duration::from_millis(500));
        // A board that drips: cut off at the command's deadline, not after 20 seconds.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Some(Ok(mut s)) = listener.incoming().next() {
                let _ = s.read(&mut [0u8; 1024]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 9999\r\n\r\n[");
                for _ in 0..100 {
                    std::thread::sleep(Duration::from_millis(200));
                    if s.write_all(b"1,").is_err() {
                        break;
                    }
                }
            }
        });
        let soon = Board {
            base: &base,
            until: Instant::now() + Duration::from_secs(1),
        };
        let started = Instant::now();
        assert!(soon.fetch("/v1/swap/market", 1 << 20).is_err());
        assert!(
            started.elapsed() < Duration::from_secs(6),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_board_time_far_from_ours_is_refused() {
        let (local, genesis) = (1_800_000_000, 1_793_666_400);
        assert!(board_time_ok(local, local, genesis).is_ok());
        assert!(board_time_ok(local + 86_400, local, genesis).is_ok());
        assert!(board_time_ok(genesis, local, genesis).is_ok());
        for bad in [local + 86_401, u64::MAX, u64::MAX - 3_599, genesis - 1, 0] {
            assert!(board_time_ok(bad, local, genesis).is_err(), "{bad}");
        }
        // A computer whose own clock is at the end of u64 does not wrap either.
        assert!(board_time_ok(u64::MAX, u64::MAX, genesis).is_ok());
    }

    /// A hostile board's inputs: a hundred thousand recorded hours (most of them outside the
    /// week, many twice), hours of thousands of offers, a live book of fifty thousand, and an
    /// offer list with every id given twice. Read and checked in moments,
    /// no more than a board publishes, the same way every time.
    #[test]
    fn hostile_price_inputs_are_read_quickly_and_cut_to_size() {
        use krypton_swap::price::{self, BOOK_HOURS, BOOK_MAX_LIVE, Swap};
        let started = std::time::Instant::now();
        let now = 10_000 * 3600u64;
        let o = |i: u64| json!({"id": format!("{i:032x}"), "side": "buy_gnr", "gnr": 100_000_000 + i, "sats": 200_000, "since": 0});
        let many: Vec<Value> = (0..3_000).map(o).collect();
        let samples: Vec<Value> = (0..100_000u64)
            .map(|k| {
                let hour = match k % 4 {
                    0 => now / 3600 - k % 300,
                    1 => now / 3600 + 1 + k,
                    2 => u64::MAX - k,
                    _ => k,
                };
                if k < 40 {
                    json!({"hour": hour, "offers": many})
                } else {
                    json!({"hour": hour, "offers": []})
                }
            })
            .collect();
        let live: Vec<Value> = (0..50_000).map(o).collect();
        let v = json!({"samples": samples, "live": live});
        let (book, cut) = book_of(&v, now).unwrap();
        assert!(book.samples.len() <= BOOK_HOURS as usize + 1);
        assert!(book.samples.values().all(|x| x.len() <= BOOK_MAX_LIVE));
        assert_eq!(book.live.len(), BOOK_MAX_LIVE);
        assert_eq!(cut.hours, 100_000 - book.samples.len());
        assert!(cut.offers >= 50_000 - BOOK_MAX_LIVE);
        assert_eq!(
            book_of(&v, now).unwrap(),
            (book.clone(), cut),
            "deterministic"
        );
        // At the end of u64 nothing of it is read, and nothing wraps.
        let (far, far_cut) = book_of(&v, u64::MAX).unwrap();
        assert!(far.samples.len() <= BOOK_HOURS as usize + 1 && far_cut.hours > 0);
        let swaps: Vec<Swap> = (0..6)
            .map(|k| Swap {
                at: now - k * 3600,
                gnr: 6_000_000_000,
                sats: 300_000,
                paid: 300_000,
            })
            .collect();
        let _ = price::assess3(&swaps, &book, now);
        let _ = price::assess3(&swaps, &far, u64::MAX);
        // The offer list by id: the first offer of an id counts, the copies after it not.
        let mut listed: Vec<Value> = (0..20_000u64)
            .map(|i| {
                let mut x = o(i % 10_000);
                x["listed"] = json!(0);
                if i >= 10_000 {
                    x["gnr"] = json!(1);
                }
                x
            })
            .collect();
        listed.push(json!({"id": 5}));
        let n = still_listed(&v["live"], &book.live, &json!({ "offers": listed }));
        assert_eq!(n, BOOK_MAX_LIVE);
        assert_eq!(
            still_listed(&v["live"], &book.live, &json!("not a list")),
            0
        );
        assert_eq!(still_listed(&json!(null), &book.live, &json!([])), 0);
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
    }
}
