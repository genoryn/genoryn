//! Contacts, as the desktop wallet keeps them: in the active wallet's encrypted file, every
//! address checked as Send checks it, names unique (lookalike names count as the same).

use crate::Engine;
use crate::host::Host;
use crate::util::{address_text, s, secret};
use anyhow::{Context, Result, anyhow, ensure};
use krypton_core::Network;
use krypton_core::address::Address;
use krypton_wallet_core::Wallet;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const STORE_KEY: &str = "contacts";
pub const MAX: usize = 1000;
const NAME_MAX: usize = 60;
const NOTE_MAX: usize = 300;
const ADDR_MAX: usize = 6000;
pub const IMPORT_MAX: usize = 8 << 20;
const FORMAT: &str = "genoryn-contacts";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub address: String,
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

/// Characters that show nothing or turn the text around.
fn hidden(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{180E}')
}

fn invisible(c: char) -> bool {
    hidden(c)
        || matches!(
            c,
            '\u{00AD}' | '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}'
        )
}

/// A name folded the way lookalikes are compared: other scripts' lookalike letters,
/// accents, wide forms, digits for letters, invisible characters and case do not count.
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

/// Whether a name reads like an address (`^[a-z]*s?1[a-z2-7]{20,}$`, any case, white space
/// ignored, as the page checks it): a contact named so could pass for its own address and
/// make someone else's look like it. Lookalike letters count as what they look like.
pub fn address_like(name: &str) -> bool {
    use unicode_normalization::UnicodeNormalization;
    let looks = |s: &str| {
        let t: String = s
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        let Some(i) = t.find(|c: char| !c.is_ascii_lowercase()) else {
            return false;
        };
        let rest = &t[i..];
        rest.starts_with('1')
            && rest.len() > 20
            && rest[1..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c))
    };
    let compat: String = name.nfkc().collect();
    // Letters folded to the ones they look like; digits stay digits.
    let folded: String = compat
        .chars()
        .map(|c| {
            if c.is_ascii_digit() {
                c.to_string()
            } else {
                trust_fold(&c.to_string())
            }
        })
        .collect();
    looks(&compat) || looks(&folded) || Address::parse_short(&compat).is_ok()
}

fn clean_name(s: &str) -> Result<String> {
    use unicode_normalization::UnicodeNormalization;
    ensure!(
        !address_like(s),
        "a contact's name cannot look like an address"
    );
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

/// An address as Send reads it: a full address with a valid checksum, or a short one in
/// its form, both of `net`. Returns it and its short form.
pub fn check_address(net: Network, text: &str) -> Result<(String, String)> {
    let t = address_text(text);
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

fn same_name(a: &str, b: &str) -> bool {
    let look = |s: &str| {
        trust_fold(s)
            .replace('l', "i")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    look(a) == look(b)
}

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

struct SaveReq {
    id: String,
    name: String,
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

fn view(c: &Contact) -> Value {
    json!({
        "id": c.id, "name": c.name, "note": c.note, "address": c.address, "short": c.short,
        "full": c.address != c.short, "added": c.added, "updated": c.updated,
    })
}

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
    /// Named like an address (see [`address_like`]).
    address_names: usize,
}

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
        if address_like(&req.name) {
            out.address_names += 1;
            continue;
        }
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

impl<H: Host> Engine<H> {
    pub(crate) fn contacts_list(&self) -> Result<Value> {
        self.check_open()?;
        self.with_active(|w| {
            let mut l = load(w);
            l.sort_by_key(|c| c.name.to_lowercase());
            Ok(json!({"contacts": l.iter().map(view).collect::<Vec<_>>(), "max": MAX}))
        })
    }

    /// Adds a contact, or changes one. Payments to a contact go to its address: another
    /// address under a name already known takes the wallet's password; a new contact does
    /// not.
    pub(crate) async fn contacts_save(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        let r = SaveReq {
            id: s(b, "id"),
            name: s(b, "name"),
            note: s(b, "note"),
            address: s(b, "address"),
        };
        let (net, now) = (self.network, self.now());
        let moved = !r.id.is_empty() && {
            let (new, _) = check_address(net, &r.address)?;
            self.with_active(|w| {
                Ok(load(w)
                    .iter()
                    .find(|c| c.id == r.id)
                    .is_some_and(|c| c.address != new))
            })?
        };
        if moved {
            self.confirm_password(&secret(b, "password")).await?;
        }
        self.with_active(|w| {
            let mut l = load(w);
            let c = save_in(&mut l, net, &r, now)?;
            store(w, &l)?;
            Ok(json!({"contact": view(&c)}))
        })
    }

    pub(crate) async fn contacts_delete(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let id = s(b, "id");
        self.with_active(|w| {
            let mut l = load(w);
            let n = l.len();
            l.retain(|c| c.id != id);
            ensure!(l.len() < n, "this contact is gone already");
            store(w, &l)?;
            Ok(json!({"ok": true}))
        })
    }

    pub(crate) async fn contacts_import(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let data = s(b, "data");
        let (net, now) = (self.network, self.now());
        self.with_active(|w| {
            let mut l = load(w);
            let n = import_into(&mut l, net, &data, now)?;
            if n.added > 0 {
                store(w, &l)?;
            }
            Ok(
                json!({"added": n.added, "known": n.known, "names": n.names, "invalid": n.invalid, "full": n.full, "address_names": n.address_names}),
            )
        })
    }

    /// The list as a file; it shows whom this wallet pays, so it takes the password.
    pub(crate) async fn contacts_export(&self, b: &Value) -> Result<Value> {
        self.check_open()?;
        self.confirm_password(&secret(b, "password")).await?;
        let net = self.network;
        self.with_active(|w| {
            let mut l = load(w);
            ensure!(!l.is_empty(), "there are no contacts to export yet");
            l.sort_by_key(|c| c.name.to_lowercase());
            Ok(json!({"data": export_json(net, &l), "name": format!("genoryn-contacts-{}.json", net.as_str()), "count": l.len()}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookalike_names_are_the_same_name() {
        assert!(same_name("Alice", "ALICE"));
        assert!(same_name("Alice", "Аlice"), "Cyrillic A");
        assert!(same_name("Alice", "A1ice"));
        assert!(same_name("Bob  Smith", "Bob Smith"));
        assert!(!same_name("Alice", "Alicia"));
        assert!(clean_name("Al\u{202E}ice").is_err());
        assert!(clean_name("   ").is_err());
        assert_eq!(clean_name("  Ann   Lee ").unwrap(), "Ann Lee");
    }
}
