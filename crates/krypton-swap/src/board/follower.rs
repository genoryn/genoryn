//! Wallet-side price calculations. Board offers still carry the original integer amounts.

use super::{MAX_OFFER_SATS, MIN_PART_SATS, RESERVE_FEE, Side};
use krypton_core::emission::{COIN, MAX_SUPPLY};

/// Existing clients store sat/GNR as f64. Interpret its shortest round-trip decimal
/// once, then use an exact ratio of satoshis to GNR atoms. A binary approximation of
/// an integral payment must not add a satoshi when we round a receipt up.
fn ratio(price: f64) -> Option<(u128, u128)> {
    if !price.is_finite() || price <= 0.0 {
        return None;
    }
    let text = price.to_string();
    let places = text.split_once('.').map_or(0, |(_, frac)| frac.len());
    let num = text.replace('.', "").parse::<u128>().ok()?;
    let scale = 10u128.checked_pow(u32::try_from(places).ok()?)?;
    Some((num, u128::from(COIN).checked_mul(scale)?))
}

/// Compare a rounded payment with the buyer's cap or seller's floor in sat/GNR.
/// Invalid amounts, unsupported precision and overflow all fail closed.
pub fn within_price_limit(buying: bool, gnr: u64, sats: u64, limit: f64) -> bool {
    if gnr == 0 || sats == 0 {
        return false;
    }
    let Some((num, den)) = ratio(limit) else {
        return false;
    };
    match (
        u128::from(sats).checked_mul(den),
        u128::from(gnr).checked_mul(num),
    ) {
        (Some(paid), Some(bound)) if buying => paid <= bound,
        (Some(paid), Some(bound)) => paid >= bound,
        _ => false,
    }
}

/// The caller has clamped the target to the owner's limit. Keep the maker's
/// spend fixed and round only their receipt up to the next atomic unit.
pub fn follow_amounts(side: Side, gnr: u64, sats: u64, price: f64) -> Option<(u64, u64)> {
    let (num, den) = ratio(price)?;
    let receipt =
        |spend: u64, n, d| u64::try_from(u128::from(spend).checked_mul(n)?.div_ceil(d)).ok();
    let (g, s) = match side {
        Side::SellGnr => (gnr, receipt(gnr, num, den)?),
        Side::BuyGnr => (receipt(sats, den, num)?, sats),
    };
    (g > 2 * RESERVE_FEE && g < MAX_SUPPLY && (MIN_PART_SATS..=MAX_OFFER_SATS).contains(&s))
        .then_some((g, s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Side::{BuyGnr, SellGnr};

    #[test]
    fn fractional_receipts_round_toward_the_maker() {
        let price = 300.004;
        let g = 100 * COIN;
        assert_eq!(follow_amounts(SellGnr, g, 0, price), Some((g, 30_001)));
        assert!(within_price_limit(false, g, 30_001, price));
        assert!(!within_price_limit(false, g, 30_000, price));
        assert_eq!(
            follow_amounts(BuyGnr, 0, 30_000, price),
            Some((9_999_866_669, 30_000))
        );
        assert!(within_price_limit(true, 9_999_866_669, 30_000, price));
        assert!(!within_price_limit(true, 9_999_866_668, 30_000, price));
    }

    #[test]
    fn exact_decimal_equality_never_costs_an_extra_unit() {
        for (coins, price, sats) in [(100_000, 0.29, 29_000), (1_000, 300.004, 300_004)] {
            let g = coins * COIN;
            assert_eq!(follow_amounts(SellGnr, g, 0, price), Some((g, sats)));
            assert_eq!(follow_amounts(BuyGnr, 0, sats, price), Some((g, sats)));
            assert!(within_price_limit(true, g, sats, price));
            assert!(within_price_limit(false, g, sats, price));
        }
    }

    #[test]
    fn follower_checks_the_final_amounts_at_both_edges() {
        let min = 2 * RESERVE_FEE;
        assert_eq!(follow_amounts(SellGnr, min, 0, 1e9), None);
        assert_eq!(
            follow_amounts(SellGnr, min + 1, 0, 1e9),
            Some((min + 1, (min + 1) * 10))
        );
        assert_eq!(
            follow_amounts(SellGnr, MAX_SUPPLY - 1, 0, 0.0005),
            Some((MAX_SUPPLY - 1, 10_500))
        );
        assert_eq!(follow_amounts(SellGnr, MAX_SUPPLY, 0, 0.0005), None);
        assert_eq!(follow_amounts(BuyGnr, 0, 21_000, 0.001), None);
        assert_eq!(follow_amounts(SellGnr, COIN, 0, 9_999.0), None);
        assert_eq!(
            follow_amounts(SellGnr, COIN, 0, 9_999.01),
            Some((COIN, MIN_PART_SATS))
        );
        assert_eq!(
            follow_amounts(SellGnr, 1_000 * COIN, 0, 1e8),
            Some((1_000 * COIN, MAX_OFFER_SATS))
        );
        assert_eq!(
            follow_amounts(SellGnr, 1_000 * COIN, 0, 100_000_000.000_001),
            None
        );
        assert_eq!(follow_amounts(BuyGnr, 0, MIN_PART_SATS - 1, 1.0), None);
        assert_eq!(follow_amounts(BuyGnr, 0, MAX_OFFER_SATS + 1, 1e8), None);
    }

    #[test]
    fn invalid_inputs_cannot_generate_a_quote_or_pass_a_limit() {
        for p in [
            0.0,
            -1.0,
            f64::INFINITY,
            f64::NAN,
            f64::MIN_POSITIVE,
            f64::MAX,
        ] {
            assert_eq!(follow_amounts(SellGnr, COIN, 0, p), None);
            assert_eq!(follow_amounts(BuyGnr, 0, MIN_PART_SATS, p), None);
            assert!(!within_price_limit(true, COIN, MIN_PART_SATS, p));
            assert!(!within_price_limit(false, COIN, MIN_PART_SATS, p));
        }
        assert!(!within_price_limit(true, COIN, 0, 1.0));
        assert!(!within_price_limit(false, 0, MIN_PART_SATS, 1.0));
        assert_eq!(follow_amounts(BuyGnr, 0, u64::MAX, 1e-20), None);
        assert_eq!(follow_amounts(SellGnr, u64::MAX, 0, 1e30), None);
    }
}
