//! Totals that are easy to mishear.
//!
//! "-teen" and "-ty" sound alike (thirteen/thirty … nineteen/ninety),
//! especially with a non-native accent. The same pairs repeat above 100
//! ("one thirteen" / "one thirty").

use crate::Utterance;

/// The partner of a high-risk total, e.g. 16 → 60, 60 → 16, 114 → 140.
/// Returns `None` if `total` is not part of a -teen/-ty pair, or if the
/// partner is not a possible total (119 ↔ 190).
pub fn confusable_partner(total: u16) -> Option<u16> {
    let (base, rest) = if total >= 100 {
        (100, total - 100)
    } else {
        (0, total)
    };
    let partner = match rest {
        13..=19 => (rest - 10) * 10,
        30 | 40 | 50 | 60 | 70 | 80 | 90 => rest / 10 + 10,
        _ => return None,
    };
    let partner = base + partner;
    darts_core::totals::is_possible_total(partner).then_some(partner)
}

/// True for totals that need higher confidence before they are recorded
/// without asking.
pub fn is_high_risk(meaning: Utterance) -> bool {
    match meaning {
        Utterance::Total(t) => confusable_partner(t).is_some(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teen_ty_pairs() {
        for (a, b) in [
            (13, 30),
            (14, 40),
            (15, 50),
            (16, 60),
            (17, 70),
            (18, 80),
            (19, 90),
        ] {
            assert_eq!(confusable_partner(a), Some(b));
            assert_eq!(confusable_partner(b), Some(a));
        }
        for (a, b) in [
            (113, 130),
            (114, 140),
            (115, 150),
            (116, 160),
            (117, 170),
            (118, 180),
        ] {
            assert_eq!(confusable_partner(a), Some(b));
            assert_eq!(confusable_partner(b), Some(a));
        }
        assert_eq!(confusable_partner(119), None);
        for t in [0, 1, 12, 20, 26, 100, 101, 112, 120, 125] {
            assert_eq!(confusable_partner(t), None, "{t}");
        }
        assert!(is_high_risk(Utterance::Total(60)));
        assert!(!is_high_risk(Utterance::Total(26)));
    }
}
