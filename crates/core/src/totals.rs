//! Which three-dart totals can be scored at all.

/// Three-dart totals between 0 and 180 that no combination of darts can make.
pub const IMPOSSIBLE_TOTALS: [u16; 9] = [163, 166, 169, 172, 173, 175, 176, 178, 179];

/// The highest total one visit can score.
pub const MAX_VISIT_TOTAL: u16 = 180;

/// Every score a single dart can make: 0 (miss), singles, doubles and trebles
/// 1–20, outer bull 25 and inner bull 50.
pub fn single_dart_scores() -> Vec<u16> {
    let mut scores = vec![0, 25, 50];
    for n in 1..=20 {
        scores.extend([n, 2 * n, 3 * n]);
    }
    scores.sort_unstable();
    scores.dedup();
    scores
}

/// Returns true if three darts or fewer can score exactly `total`.
pub fn is_possible_total(total: u16) -> bool {
    total <= MAX_VISIT_TOTAL && !IMPOSSIBLE_TOTALS.contains(&total)
}

/// Remaining scores of 170 or less that cannot be finished in one visit.
pub const NO_CHECKOUT: [u16; 7] = [159, 162, 163, 165, 166, 168, 169];

/// The highest score that can be finished in one visit.
pub const MAX_CHECKOUT: u16 = 170;

/// Returns true if `remaining` can be finished with at most three darts, the
/// last one a double (inner bull counts as a double).
pub fn is_checkout(remaining: u16) -> bool {
    (2..=MAX_CHECKOUT).contains(&remaining) && !NO_CHECKOUT.contains(&remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_totals_match_enumeration() {
        let darts = single_dart_scores();
        let mut reachable = [false; 181];
        for &a in &darts {
            for &b in &darts {
                for &c in &darts {
                    reachable[usize::from(a + b + c)] = true;
                }
            }
        }
        let impossible: Vec<u16> = (0..=180).filter(|&t| !reachable[usize::from(t)]).collect();
        assert_eq!(impossible, IMPOSSIBLE_TOTALS);
        for t in 0..=200 {
            assert_eq!(
                is_possible_total(t),
                t <= 180 && reachable[usize::from(t)],
                "{t}"
            );
        }
    }

    #[test]
    fn no_checkout_list_matches_enumeration() {
        let darts = single_dart_scores();
        let doubles: Vec<u16> = (1..=20u16).map(|n| 2 * n).chain([50]).collect();
        let mut finishable = [false; 181];
        for &a in &darts {
            for &b in &darts {
                for &d in &doubles {
                    finishable[usize::from(a + b + d)] = true;
                }
            }
        }
        for r in 0..=200u16 {
            let expected = r <= 180 && finishable[usize::from(r)];
            assert_eq!(is_checkout(r), expected, "{r}");
        }
        let missing: Vec<u16> = (2..=170).filter(|&r| !finishable[usize::from(r)]).collect();
        assert_eq!(missing, NO_CHECKOUT);
        assert!(!(171..=180u16).any(|r| finishable[usize::from(r)]));
    }
}
