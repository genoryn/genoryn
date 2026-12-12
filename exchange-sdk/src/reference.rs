//! Deposit references.
//!
//! The exchange gives each customer account one reference, e.g. `GX7K3M9Q2R8T4V`: the
//! prefix (`deposits.reference_prefix`) and 12 random Crockford base32 characters (60 bits).
//! The customer writes it as the memo of the payment; the memo travels encrypted, so only
//! the exchange's wallet reads it. References are random, not derived from the account, so
//! a reference says nothing about the account to anyone who sees it.
//!
//! A memo matches only if, after trimming spaces and ignoring case and the look-alike
//! letters O, I and L (read as 0, 1, 1), it is exactly a reference the exchange issued.
//! Anything else goes to the manual queue and is never credited automatically.

use rand::Rng;

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const RANDOM_LEN: usize = 12;

pub fn generate(prefix: &str) -> String {
    let mut rng = rand::rngs::OsRng;
    let mut s = String::with_capacity(prefix.len() + RANDOM_LEN);
    s.push_str(prefix);
    for _ in 0..RANDOM_LEN {
        s.push(ALPHABET[rng.gen_range(0..32)] as char);
    }
    s
}

/// The reference a memo names, in canonical form, if it is shaped like one.
pub fn normalize(memo: &str, prefix: &str) -> Option<String> {
    let m = memo.trim();
    if m.len() != prefix.len() + RANDOM_LEN || !m.is_ascii() {
        return None;
    }
    let (p, rest) = m.split_at(prefix.len());
    if !p.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let mut out = String::with_capacity(m.len());
    out.push_str(prefix);
    for c in rest.chars() {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !ALPHABET.contains(&(c as u8)) {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// Account ids are the exchange's own: 1 to 64 characters of letters, digits and `_.:@-`.
pub fn valid_account(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 64
        && a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:@-".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_references_normalize_to_themselves() {
        for _ in 0..200 {
            let r = generate("GX");
            assert_eq!(r.len(), 14);
            assert_eq!(normalize(&r, "GX").as_deref(), Some(r.as_str()));
            assert_eq!(
                normalize(&format!("  {}\n", r.to_lowercase()), "GX").as_deref(),
                Some(r.as_str())
            );
        }
        assert_ne!(generate("GX"), generate("GX"));
    }

    #[test]
    fn look_alikes_and_garbage() {
        assert_eq!(
            normalize("gxO1IL23456789", "GX").as_deref(),
            Some("GX011123456789")
        );
        assert_eq!(
            normalize("GX0111234567U9", "GX"),
            None,
            "U is not in the alphabet"
        );
        assert_eq!(normalize("GX011123456", "GX"), None, "too short");
        assert_eq!(normalize("XX0111234567890", "GX"), None);
        assert_eq!(normalize("hello world!!!", "GX"), None);
        assert_eq!(normalize("GX01112345678é", "GX"), None);
        assert_eq!(normalize("", "GX"), None);
    }

    #[test]
    fn accounts() {
        assert!(valid_account("alice"));
        assert!(valid_account("user:42@eu-1"));
        assert!(!valid_account(""));
        assert!(!valid_account("a b"));
        assert!(!valid_account(&"x".repeat(65)));
    }
}
