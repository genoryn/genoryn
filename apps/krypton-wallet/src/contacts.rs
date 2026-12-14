//! Contacts (1.0.68): the people this wallet pays, by name. The list lives in the active
//! wallet's own encrypted file (its app data), one list per wallet; it is never written to
//! the plain settings. Every address is checked as Send checks it, and names are unique, so
//! an imported list cannot slip a second "Alice" with another address in beside the first.

use crate::{S, blocking, check_open, err};
use anyhow::{Context, Result, anyhow, ensure};
use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use krypton_core::Network;
use krypton_core::address::Address;
use krypton_wallet_core::Wallet;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const STORE_KEY: &str = "contacts";
pub const MAX: usize = 1000;
const NAME_MAX: usize = 60;
const NOTE_MAX: usize = 300;
/// A full address is about 2,400 characters; anything much longer is not one.
const ADDR_MAX: usize = 6000;
/// The largest file an import reads.
pub const IMPORT_MAX: usize = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    /// The address as saved: the full one, or a short one when only that was given.
    pub address: String,
    /// Its short form (the same text for a short address).
    pub short: String,
    pub added: u64,
    pub updated: u64,
}

fn load(w: &Wallet) -> Vec<Contact> {
    w.app_data(STORE_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn store(w: &mut Wallet, list: &[Contact]) -> Result<()> {
    w.set_app_data(STORE_KEY, serde_json::to_value(list)?)
}

/// Characters that change how text around them reads without being seen: direction
/// overrides and marks, and zero-width ones. A name or a message never needs them.
fn hidden(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{180E}')
}

/// Text as a trust word is looked for in it: without invisible and direction characters,
/// compatibility forms as plain letters (fullwidth, mathematical), without accents, in lower
/// case, Cyrillic and Greek lookalikes as the Latin letters they look like, and digits and
/// signs that stand in for letters ("ver1fied", "0fficial") as those letters.
fn trust_fold(s: &str) -> String {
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

/// Characters that show nothing or turn the text around, so two names that look the same
/// could differ by them.
fn invisible(c: char) -> bool {
    hidden(c)
        || matches!(
            c,
            '\u{00AD}' | '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}'
        )
}

/// A name as it is kept: trimmed, inner runs of white space as one space, in NFKC form, no
/// control or invisible characters, at most [`NAME_MAX`] characters.
fn clean_name(s: &str) -> Result<String> {
    use unicode_normalization::UnicodeNormalization;
    ensure!(
        !s.chars().any(|c| c.is_control() && !c.is_whitespace()),
        "a name cannot hold control characters"
    );
    ensure!(
        !s.chars().any(invisible),
        "a name cannot hold invisible characters or characters that turn the text around"
    );
    let s: String = s.nfkc().collect();
    let n = s.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(!n.is_empty(), "give the contact a name");
    ensure!(
        n.chars().count() <= NAME_MAX,
        "a name is at most {NAME_MAX} characters"
    );
    Ok(n)
}

fn clean_note(s: &str) -> Result<String> {
    ensure!(
        !s.chars().any(|c| c.is_control() && c != '\n'),
        "a note cannot hold control characters"
    );
    ensure!(
        !s.chars().any(invisible),
        "a note cannot hold invisible characters or characters that turn the text around"
    );
    let n = s.trim().to_string();
    ensure!(
        n.chars().count() <= NOTE_MAX,
        "a note is at most {NOTE_MAX} characters"
    );
    Ok(n)
}

/// An address as Send reads it (white space dropped, lower case): a full address with a
/// valid checksum, or a short one in its form, both of `net`. Returns it and its short form.
pub fn check_address(net: Network, text: &str) -> Result<(String, String)> {
    let t = crate::address_text(text);
    ensure!(!t.is_empty(), "enter the address");
    ensure!(t.len() <= ADDR_MAX, "this is not an address");
    if t.contains("s1") && t.len() < 120 {
        let (n, _) =
            Address::parse_short(&t).map_err(|_| anyhow!("this is not a valid short address"))?;
        ensure!(
            n == net,
            "this short address is for {}, not {}",
            n.as_str(),
            net.as_str()
        );
        return Ok((t.clone(), t));
    }
    let a = Address::decode(&t)
        .map_err(|e| anyhow!("this is not a valid {} address: {e}", net.as_str()))?;
    ensure!(
        a.network == net,
        "this address is for {}, not {}",
        a.network.as_str(),
        net.as_str()
    );
    Ok((t, a.short()))
}

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}

/// Two names are the same when they look alike: lookalike letters of other scripts, accents,
/// wide forms, digits for letters, invisible characters, case and spacing do not count.
fn same_name(a: &str, b: &str) -> bool {
    // A capital I, a small l and a 1 look the same in many fonts.
    let look = |s: &str| {
        trust_fold(s)
            .replace('l', "i")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    look(a) == look(b)
}

/// Adds `c` (a new id) or puts it in place of the contact with its id. The address and the
/// name must not be another contact's.
fn upsert(list: &mut Vec<Contact>, mut c: Contact, now: u64) -> Result<Contact> {
    if let Some(o) = list.iter().find(|o| o.id != c.id && o.short == c.short) {
        anyhow::bail!("this address is saved already, as “{}”", o.name);
    }
    if let Some(o) = list
        .iter()
        .find(|o| o.id != c.id && same_name(&o.name, &c.name))
    {
        anyhow::bail!(
            "there is a contact named “{}” already: give this one another name",
            o.name
        );
    }
    match list.iter_mut().find(|o| o.id == c.id) {
        Some(o) => {
            c.added = o.added;
            c.updated = now;
            *o = c.clone();
        }
        None => {
            ensure!(list.len() < MAX, "the list is full: {MAX} contacts at most");
            c.added = now;
            c.updated = now;
            list.push(c.clone());
        }
    }
    Ok(c)
}

#[derive(Deserialize)]
pub struct SaveReq {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    note: String,
    address: String,
}

fn save_in(list: &mut Vec<Contact>, net: Network, r: &SaveReq, now: u64) -> Result<Contact> {
    let (address, short) = check_address(net, &r.address)?;
    let id = if r.id.is_empty() {
        new_id()
    } else {
        ensure!(
            list.iter().any(|o| o.id == r.id),
            "this contact is gone: it may have been deleted"
        );
        r.id.clone()
    };
    let c = Contact {
        id,
        name: clean_name(&r.name)?,
        note: clean_note(&r.note)?,
        address,
        short,
        added: 0,
        updated: 0,
    };
    upsert(list, c, now)
}

/// What the page shows of a contact, with whether its address is the full one.
fn view(c: &Contact) -> Value {
    json!({
        "id": c.id, "name": c.name, "note": c.note, "address": c.address, "short": c.short,
        "full": c.address != c.short, "added": c.added, "updated": c.updated,
    })
}

fn with_wallet<T>(a: &crate::App, f: impl FnOnce(&mut Wallet) -> Result<T>) -> Result<T> {
    let mut g = a.wallet.lock();
    let w = g.as_mut().context("unlock the wallet first")?;
    f(w)
}

pub async fn list(axum::extract::State(app): S, h: HeaderMap) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        with_wallet(&a, |w| {
            let mut l = load(w);
            l.sort_by_key(|c| c.name.to_lowercase());
            Ok(json!({"contacts": l.iter().map(view).collect::<Vec<_>>(), "max": MAX}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

pub async fn save(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<SaveReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let net = a.network;
        with_wallet(&a, |w| {
            let mut l = load(w);
            let c = save_in(&mut l, net, &r, krypton_core::now())?;
            store(w, &l)?;
            Ok(json!({"contact": view(&c)}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct IdReq {
    id: String,
}

pub async fn delete(axum::extract::State(app): S, h: HeaderMap, Json(r): Json<IdReq>) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        with_wallet(&a, |w| {
            let mut l = load(w);
            let n = l.len();
            l.retain(|c| c.id != r.id);
            ensure!(l.len() < n, "this contact is gone already");
            store(w, &l)?;
            Ok(json!({"ok": true}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

const FORMAT: &str = "genoryn-contacts";

fn export_json(net: Network, list: &[Contact]) -> String {
    let rows: Vec<Value> = list
        .iter()
        .map(|c| json!({"name": c.name, "note": c.note, "address": c.address}))
        .collect();
    serde_json::to_string_pretty(
        &json!({"format": FORMAT, "version": 1, "network": net.as_str(), "contacts": rows}),
    )
    .unwrap_or_default()
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Imported {
    added: usize,
    known: usize,
    names: usize,
    invalid: usize,
    full: usize,
}

/// Adds the contacts of an exported file (or a plain list of `{name, address, note}`).
/// An address already in the list, a name already used for another address, an invalid
/// row and anything past [`MAX`] are left out and counted.
fn import_into(list: &mut Vec<Contact>, net: Network, data: &str, now: u64) -> Result<Imported> {
    ensure!(
        data.len() <= IMPORT_MAX,
        "this file is too large for a list of contacts"
    );
    let v: Value =
        serde_json::from_str(data).map_err(|_| anyhow!("this is not a file of contacts (JSON)"))?;
    let rows = match &v {
        Value::Array(a) => a,
        Value::Object(o) => {
            if let Some(n) = o.get("network").and_then(Value::as_str) {
                ensure!(
                    n == net.as_str(),
                    "this file holds contacts of {n}, not {}",
                    net.as_str()
                );
            }
            o.get("contacts")
                .and_then(Value::as_array)
                .context("this is not a file of contacts")?
        }
        _ => anyhow::bail!("this is not a file of contacts"),
    };
    let mut out = Imported::default();
    for r in rows {
        let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let req = SaveReq {
            id: String::new(),
            name: s("name"),
            note: s("note"),
            address: s("address"),
        };
        let Ok((_, short)) = check_address(net, &req.address) else {
            out.invalid += 1;
            continue;
        };
        if list.iter().any(|o| o.short == short) {
            out.known += 1;
            continue;
        }
        if list.iter().any(|o| same_name(&o.name, req.name.trim())) {
            out.names += 1;
            continue;
        }
        if list.len() >= MAX {
            out.full += 1;
            continue;
        }
        match save_in(list, net, &req, now) {
            Ok(_) => out.added += 1,
            Err(_) => out.invalid += 1,
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
pub struct ImportReq {
    data: String,
}

pub async fn import(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ImportReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        let net = a.network;
        with_wallet(&a, |w| {
            let mut l = load(w);
            let n = import_into(&mut l, net, &r.data, krypton_core::now())?;
            if n.added > 0 {
                store(w, &l)?;
            }
            Ok(json!({"added": n.added, "known": n.known, "names": n.names, "invalid": n.invalid, "full": n.full}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
pub struct ExportReq {
    #[serde(default)]
    password: String,
}

/// The list as a file for the page to save where the user chooses. It shows whom this
/// wallet pays, so it is given only with the wallet's password.
pub async fn export(
    axum::extract::State(app): S,
    h: HeaderMap,
    Json(r): Json<ExportReq>,
) -> Response {
    if let Err(x) = check_open(&app, &h) {
        return x;
    }
    let a = app.clone();
    match blocking(move || {
        crate::confirm_password(&a, &r.password)?;
        let net = a.network;
        with_wallet(&a, |w| {
            let mut l = load(w);
            ensure!(!l.is_empty(), "there are no contacts to export yet");
            l.sort_by_key(|c| c.name.to_lowercase());
            Ok(json!({"data": export_json(net, &l), "name": format!("genoryn-contacts-{}.json", net.as_str()), "count": l.len()}))
        })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use krypton_crypto::kdf::Argon2Params;
    use krypton_wallet_core::keys;

    fn addr(net: Network) -> Address {
        let m = keys::new_mnemonic();
        let d = std::env::temp_dir().join(format!("gk-contacts-{}", new_id()));
        std::fs::create_dir_all(&d).unwrap();
        let w = Wallet::create(
            &d.join("w.krypton"),
            "a long test password 1",
            &m,
            "",
            net,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        let a = w.address().clone();
        drop(w);
        let _ = std::fs::remove_dir_all(&d);
        a
    }

    fn req(name: &str, address: &str) -> SaveReq {
        SaveReq {
            id: String::new(),
            name: name.into(),
            note: String::new(),
            address: address.into(),
        }
    }

    #[test]
    fn addresses_are_checked_as_send_checks_them() {
        let a = addr(Network::Devnet);
        let full = a.encode();
        let (t, s) =
            check_address(Network::Devnet, &format!("  {}\n", full.to_uppercase())).unwrap();
        assert_eq!(
            (t.as_str(), s.as_str()),
            (full.as_str(), a.short().as_str())
        );
        let (t, s) = check_address(Network::Devnet, &a.short()).unwrap();
        assert_eq!(t, s);
        assert!(
            check_address(Network::Mainnet, &full).is_err(),
            "another network"
        );
        assert!(
            check_address(Network::Mainnet, &a.short()).is_err(),
            "another network"
        );
        let mut bad = full.clone();
        bad.pop();
        bad.push(if full.ends_with('a') { 'b' } else { 'a' });
        assert!(check_address(Network::Devnet, &bad).is_err(), "checksum");
        assert!(check_address(Network::Devnet, "").is_err());
        assert!(check_address(Network::Devnet, &"q".repeat(ADDR_MAX + 1)).is_err());
        assert!(check_address(Network::Devnet, "<img src=x onerror=alert(1)>").is_err());
    }

    #[test]
    fn names_notes_and_the_cap() {
        assert_eq!(clean_name("  Alice \t  Smith ").unwrap(), "Alice Smith");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(NAME_MAX + 1)).is_err());
        assert!(clean_name("bad\u{0}name").is_err());
        assert_eq!(
            clean_name("<b>Bob</b>").unwrap(),
            "<b>Bob</b>",
            "kept as text; the page escapes it"
        );
        assert!(clean_note(&"n".repeat(NOTE_MAX + 1)).is_err());
        assert_eq!(clean_note(" two\nlines ").unwrap(), "two\nlines");
        let a = addr(Network::Devnet);
        let mut l: Vec<Contact> = (0..MAX)
            .map(|i| Contact {
                id: format!("{i:016x}"),
                name: format!("n{i}"),
                note: String::new(),
                address: format!("s{i}"),
                short: format!("s{i}"),
                added: 0,
                updated: 0,
            })
            .collect();
        assert!(
            save_in(&mut l, Network::Devnet, &req("one more", &a.short()), 1).is_err(),
            "full"
        );
    }

    #[test]
    fn an_address_and_a_name_are_saved_once() {
        let (a, b) = (addr(Network::Devnet), addr(Network::Devnet));
        let mut l = Vec::new();
        let c = save_in(&mut l, Network::Devnet, &req("Alice", &a.encode()), 5).unwrap();
        assert_eq!((c.short.as_str(), c.added), (a.short().as_str(), 5));
        // The same address again, in its short form: refused.
        assert!(save_in(&mut l, Network::Devnet, &req("Alice 2", &a.short()), 6).is_err());
        // Another address under the same name, in other capitals: refused.
        assert!(save_in(&mut l, Network::Devnet, &req("ALICE", &b.short()), 6).is_err());
        let d = save_in(&mut l, Network::Devnet, &req("Bob", &b.short()), 6).unwrap();
        // An edit keeps its id and when it was added.
        let e = save_in(
            &mut l,
            Network::Devnet,
            &SaveReq {
                id: d.id.clone(),
                name: "Bob B".into(),
                note: "rent".into(),
                address: b.encode(),
            },
            9,
        )
        .unwrap();
        assert_eq!(
            (e.id.as_str(), e.added, e.updated, l.len()),
            (d.id.as_str(), 6, 9, 2)
        );
        assert!(
            save_in(
                &mut l,
                Network::Devnet,
                &SaveReq {
                    id: "ffffffffffffffff".into(),
                    name: "X".into(),
                    note: String::new(),
                    address: b.short()
                },
                9
            )
            .is_err(),
            "unknown id"
        );
    }

    #[test]
    fn a_name_that_only_looks_like_another_is_refused() {
        let (a, b) = (addr(Network::Devnet), addr(Network::Devnet));
        let mut l = Vec::new();
        save_in(&mut l, Network::Devnet, &req("Alice", &a.short()), 1).unwrap();
        for fake in [
            "Alice\u{200B}",
            "Al\u{2060}ice",
            "\u{202E}ecilA",
            "Аlice",
            "Ａｌｉｃｅ",
            "Alíce",
            "A1ice",
            "AIice",
            "alice ",
            "Al\u{00AD}ice",
        ] {
            assert!(
                save_in(&mut l, Network::Devnet, &req(fake, &b.short()), 2).is_err(),
                "{fake:?}"
            );
            let rows = json!([{"name": fake, "address": b.short()}]).to_string();
            let n = import_into(&mut l, Network::Devnet, &rows, 2).unwrap();
            assert_eq!(n.added, 0, "imported {fake:?}");
        }
        assert_eq!(l.len(), 1);
        assert_eq!(clean_name("Ｂｏｂ").unwrap(), "Bob", "kept in NFKC form");
        assert!(clean_note("pay \u{202E}later").is_err());
        save_in(&mut l, Network::Devnet, &req("Alicia", &b.short()), 3).unwrap();
    }

    #[test]
    fn a_file_goes_out_and_comes_back_without_doubles() {
        let (a, b, c) = (
            addr(Network::Devnet),
            addr(Network::Devnet),
            addr(Network::Devnet),
        );
        let mut l = Vec::new();
        save_in(&mut l, Network::Devnet, &req("Alice", &a.encode()), 1).unwrap();
        save_in(&mut l, Network::Devnet, &req("Bob", &b.short()), 1).unwrap();
        let file = export_json(Network::Devnet, &l);
        let mut fresh = Vec::new();
        let n = import_into(&mut fresh, Network::Devnet, &file, 2).unwrap();
        assert_eq!(n.added, 2);
        assert_eq!(
            fresh
                .iter()
                .map(|x| (x.name.clone(), x.address.clone()))
                .collect::<Vec<_>>(),
            l.iter()
                .map(|x| (x.name.clone(), x.address.clone()))
                .collect::<Vec<_>>()
        );
        // Again: nothing new. A row with a name already used for another address is left out.
        let rows = json!([{"name": "alice", "address": c.short()}, {"name": "Carol", "address": c.short()}, {"name": "Dan", "address": "nonsense"}, {"name": "", "address": c.encode()}]).to_string();
        let n = import_into(&mut fresh, Network::Devnet, &file, 3).unwrap();
        assert_eq!((n.added, n.known), (0, 2));
        let n = import_into(&mut fresh, Network::Devnet, &rows, 3).unwrap();
        assert_eq!(
            n,
            Imported {
                added: 1,
                known: 1,
                names: 1,
                invalid: 1,
                full: 0
            }
        );
        assert!(
            import_into(&mut fresh, Network::Mainnet, &file, 3).is_err(),
            "another network"
        );
        assert!(import_into(&mut fresh, Network::Devnet, "{not json", 3).is_err());
    }

    #[test]
    fn the_list_lives_in_the_encrypted_wallet_file() {
        let d = std::env::temp_dir().join(format!("gk-contacts-{}", new_id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("w.krypton");
        let mut w = Wallet::create(
            &path,
            "a long test password 1",
            &keys::new_mnemonic(),
            "",
            Network::Devnet,
            0,
            Argon2Params::TEST,
        )
        .unwrap();
        let b = addr(Network::Devnet);
        let mut l = load(&w);
        save_in(
            &mut l,
            Network::Devnet,
            &req("Secret friend", &b.short()),
            1,
        )
        .unwrap();
        store(&mut w, &l).unwrap();
        drop(w);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(
            !raw.contains("Secret friend") && !raw.contains(&b.short()),
            "kept encrypted"
        );
        let w = Wallet::open(&path, "a long test password 1").unwrap();
        assert_eq!(load(&w)[0].name, "Secret friend");
        let _ = std::fs::remove_dir_all(&d);
    }
}
