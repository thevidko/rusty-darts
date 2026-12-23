use super::*;
use crate::totals::NO_CHECKOUT;

/// The binding guide. Read only by tests, never by the app.
const CHECKOUTS_MD: &str = include_str!("../../../../CHECKOUTS.md");

fn show(remaining: u16, darts_left: u8, opponent: bool) -> String {
    suggest(remaining, darts_left, opponent).to_string()
}

fn label(route: Option<Route>) -> String {
    route.map(|r| r.label()).unwrap_or_default()
}

/// Asserts `route` is a valid finish of `remaining` in at most `darts` darts.
fn assert_valid(remaining: u16, route: Route, darts: u8, what: &str) {
    assert!(
        is_valid_route(remaining, &route),
        "{what} for {remaining}: {route} does not add up ({}), does not end on a \
         double or the bull, or leaves 1 or less before the last dart",
        route.total()
    );
    assert!(
        route.len() <= darts,
        "{what} for {remaining}: {route} needs more than {darts} darts"
    );
}

/// Table rows of CHECKOUTS.md whose first cell is a number, by column count.
fn md_rows(columns: usize) -> Vec<Vec<String>> {
    CHECKOUTS_MD
        .lines()
        .filter(|l| l.starts_with('|'))
        .map(|l| {
            l.trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect::<Vec<_>>()
        })
        .filter(|c| c.len() == columns && c[0].parse::<u16>().is_ok())
        .collect()
}

fn md_cell(cell: &str) -> String {
    match cell {
        "no finish" | "—" => String::new(),
        other => other.to_string(),
    }
}

#[test]
fn stored_data_matches_checkouts_md() {
    let low = md_rows(3);
    assert_eq!(
        low.len(),
        59,
        "low table in CHECKOUTS.md should cover 60 to 2"
    );
    for row in &low {
        let left: u16 = row[0].parse().unwrap();
        assert_eq!(
            label(three_dart_route(left)),
            row[1],
            "low table, route for {left}"
        );
        assert_eq!(
            label(alternative(left)),
            row[2],
            "low table, other route for {left}"
        );
    }
    let high = md_rows(5);
    assert_eq!(
        high.len(),
        110,
        "high table in CHECKOUTS.md should cover 170 to 61"
    );
    for row in &high {
        let left: u16 = row[0].parse().unwrap();
        assert_eq!(
            label(three_dart_route(left)),
            md_cell(&row[1]),
            "3 darts for {left}"
        );
        assert_eq!(
            label(alternative(left)),
            md_cell(&row[3]),
            "other route for {left}"
        );
        assert_eq!(
            label(two_dart_route(left)),
            md_cell(&row[4]),
            "2 darts for {left}"
        );
    }
}

#[test]
fn stored_tables_are_in_order() {
    for (i, entry) in data::LOW.iter().enumerate() {
        assert_eq!(entry.0, LOW_MAX - i as u16);
    }
    for (i, entry) in data::HIGH.iter().enumerate() {
        assert_eq!(entry.0, MAX_CHECKOUT - i as u16);
        if entry.0 > TWO_DART_MAX {
            assert_eq!(entry.3, None, "2 darts column above 110 for {}", entry.0);
        }
    }
}

#[test]
fn every_score_has_a_three_dart_route_except_bogeys() {
    let missing: Vec<u16> = (2..=MAX_CHECKOUT)
        .filter(|&r| three_dart_route(r).is_none())
        .collect();
    assert_eq!(missing, [159, 162, 163, 165, 166, 168, 169]);
    assert_eq!(missing, NO_CHECKOUT);
    assert_eq!(three_dart_route(0), None);
    assert_eq!(three_dart_route(1), None);
    assert_eq!(three_dart_route(171), None);
}

#[test]
fn every_main_route_is_valid() {
    for r in 2..=MAX_CHECKOUT {
        if let Some(route) = three_dart_route(r) {
            assert_valid(r, route, 3, "3 darts route");
        }
    }
    // The low table is used with one, two or three darts; its routes never
    // need more than two.
    for r in 2..=LOW_MAX {
        assert!(three_dart_route(r).unwrap().len() <= 2, "low route for {r}");
    }
}

#[test]
fn two_dart_column_is_valid_and_complete() {
    for r in 61..=TWO_DART_MAX {
        let possible = min_darts_to_finish(r).is_some_and(|n| n <= 2);
        match two_dart_route(r) {
            Some(route) => {
                assert_valid(r, route, 2, "2 darts route");
                assert!(possible, "2 darts column for {r} lists {route}");
            }
            None => assert!(
                !possible,
                "2 darts column shows \"—\" for {r}, but it can be finished with two darts"
            ),
        }
    }
}

#[test]
fn every_alternative_route_is_valid() {
    for r in 2..=MAX_CHECKOUT {
        if let Some(route) = alternative(r) {
            assert_valid(r, route, 3, "other published route");
            assert_ne!(
                Some(route),
                three_dart_route(r),
                "alternative equals main for {r}"
            );
        }
    }
}

#[test]
fn no_low_first_target_is_a_treble_or_a_setup_double() {
    for r in 2..=LOW_MAX {
        let route = three_dart_route(r).unwrap();
        let first = route.first();
        assert!(!matches!(first, Dart::Treble(_)), "{r}: {route}");
        assert!(
            !matches!(first, Dart::Bull | Dart::OuterBull),
            "{r}: {route}"
        );
        if first.is_double() {
            assert_eq!(route.len(), 1, "{r}: {route} sets up with a double");
        }
    }
    // The 50 rule is the only bull.
    assert_eq!(show(50, 1, true), "BULL");
}

#[test]
fn every_suggestion_fits_the_darts_left() {
    for r in 0..=200u16 {
        for darts in 0..=4u8 {
            for opponent in [false, true] {
                match suggest(r, darts, opponent) {
                    Suggestion::Finish(route) => {
                        assert_valid(r, route, darts.min(3), "suggestion");
                    }
                    Suggestion::Next { target, leaves } => {
                        assert!(r <= LOW_MAX, "{r}/{darts}");
                        assert_eq!(target.points() + leaves, r);
                        assert!(is_checkout(leaves));
                    }
                    Suggestion::SetUp(dart) => {
                        assert!(r > LOW_MAX && darts == 2, "{r}/{darts}");
                        assert!(!dart.is_double() || dart == Dart::Bull, "{r}: {dart:?}");
                    }
                    Suggestion::Nothing => {
                        let none = darts == 0 || !is_checkout(r) || (r > LOW_MAX && darts == 1);
                        assert!(none, "nothing for {r} with {darts}");
                    }
                }
            }
        }
    }
    assert_eq!(suggest(170, 5, false), suggest(170, 3, false));
}

#[test]
fn fixed_examples() {
    // (left, darts left, opponent can finish: None = any, suggestion)
    let rows: [(u16, u8, Option<bool>, &str); 16] = [
        (40, 3, None, "D20"),
        (32, 1, None, "D16"),
        (45, 2, None, "S13 D16"),
        (45, 1, None, "S13, leaves 32"),
        (52, 3, None, "S20 D16"),
        (25, 3, None, "S9 D8"),
        (7, 2, None, "S3 D2"),
        (3, 3, None, "S1 D1"),
        (50, 1, Some(true), "BULL"),
        (50, 1, Some(false), "S18, leaves 32"),
        (50, 2, None, "S18 D16"),
        (70, 2, Some(true), "T20 D5"),
        (70, 2, Some(false), "T18 D8"),
        (130, 3, None, "T20 T20 D5"),
        (99, 2, None, "T19"),
        (169, 3, None, ""),
    ];
    for (left, darts, opponent, expected) in rows {
        let cases = match opponent {
            Some(o) => vec![o],
            None => vec![false, true],
        };
        for o in cases {
            assert_eq!(
                show(left, darts, o),
                expected,
                "{left} with {darts}, opponent {o}"
            );
        }
    }
    assert_eq!(suggest(169, 3, false), Suggestion::Nothing);
    assert_eq!(suggest(99, 2, false), Suggestion::SetUp(Dart::Treble(19)));
    assert_eq!(
        suggest(45, 1, false),
        Suggestion::Next {
            target: Dart::Single(13),
            leaves: 32
        }
    );
}

#[test]
fn sequence_example() {
    for opponent in [false, true] {
        assert_eq!(show(81, 3, opponent), "T19 D12");
    }
    // S19 hit: 62 left with two darts.
    let left = 81 - Dart::Single(19).points();
    assert_eq!(show(left, 2, true), "T12 D13");
    assert_eq!(show(left, 2, false), "T10 D16");
    // S10 hit: 52 left with one dart.
    let left = left - Dart::Single(10).points();
    for opponent in [false, true] {
        assert_eq!(show(left, 1, opponent), "S20, leaves 32");
    }
}

#[test]
fn opponent_rule_only_from_61_to_70_and_on_50() {
    for r in 2..=MAX_CHECKOUT {
        for darts in 1..=3 {
            let differs = suggest(r, darts, true) != suggest(r, darts, false);
            let expected = (darts == 2 && (61..=70).contains(&r) && {
                two_dart_route(r) != three_dart_route(r)
            }) || (r == 50 && darts == 1);
            assert_eq!(differs, expected, "{r} with {darts}");
        }
    }
}

#[test]
fn opponent_can_finish_test() {
    assert!(!opponent_can_finish([]));
    assert!(opponent_can_finish([170]));
    assert!(!opponent_can_finish([169]));
    assert!(!opponent_can_finish([171, 501]));
    assert!(opponent_can_finish([501, 40]));
    assert!(!opponent_can_finish([1]));
    assert!(!opponent_can_finish([0]));
}

#[test]
fn high_one_dart_is_nothing_and_two_darts_sets_up() {
    for r in 61..=MAX_CHECKOUT {
        assert_eq!(suggest(r, 1, true), Suggestion::Nothing, "{r}");
    }
    assert_eq!(suggest(170, 2, true), Suggestion::SetUp(Dart::Treble(20)));
    assert_eq!(suggest(125, 2, true), Suggestion::SetUp(Dart::OuterBull));
    assert_eq!(
        suggest(82, 2, false),
        Suggestion::Finish(two_dart_route(82).unwrap())
    );
    assert_eq!(suggest(162, 2, true), Suggestion::Nothing);
}

#[test]
fn route_label_and_parts() {
    let route = three_dart_route(170).unwrap();
    assert_eq!(route.to_string(), "T20 T20 BULL");
    assert_eq!(route.len(), 3);
    assert!(!route.is_empty());
    assert_eq!(route.first(), Dart::Treble(20));
    assert_eq!(route.total(), 170);
    assert_eq!(three_dart_route(125).unwrap().label(), "25 T20 D20");
}

#[test]
fn min_darts_matches_enumeration() {
    let all: Vec<u16> = Dart::all().iter().map(|d| d.points()).collect();
    let doubles: Vec<u16> = Dart::all()
        .into_iter()
        .filter(|d| d.is_double())
        .map(|d| d.points())
        .collect();
    for r in 0..=200u16 {
        let one = doubles.contains(&r);
        let two = all
            .iter()
            .any(|&a| a != 0 && doubles.iter().any(|&d| a + d == r));
        let three = all.iter().any(|&a| {
            a != 0
                && all
                    .iter()
                    .any(|&b| b != 0 && doubles.iter().any(|&d| a + b + d == r))
        });
        let expected = if one {
            Some(1)
        } else if two {
            Some(2)
        } else if three {
            Some(3)
        } else {
            None
        };
        assert_eq!(min_darts_to_finish(r), expected, "{r}");
    }
    let none: Vec<u16> = (2..=170u16)
        .filter(|&r| min_darts_to_finish(r).is_none())
        .collect();
    assert_eq!(none, NO_CHECKOUT);
    let three: Vec<u16> = (2..=110u16)
        .filter(|&r| min_darts_to_finish(r) == Some(3))
        .collect();
    assert_eq!(three, [99, 102, 103, 105, 106, 108, 109]);
}
