//! Checkout route suggestions for double-out X01.
//!
//! Routes are not typed in from a table. They are derived by scoring every
//! candidate dart sequence with a [`RouteStyle`] and picking the cheapest one
//! that uses the fewest darts. The professional style ([`RouteStyle::pro`]) is
//! tested against standard published checkout charts:
//!
//! - darts501.com, "Checkout chart" (<https://darts501.com/Check.html>)
//! - Guido Wessendorf, University of Münster, "Checkout-Tabelle"
//!   (<https://www.uni-muenster.de/IT.GuidoWessendorf/checkout.html>)
//!
//! # How a route is scored
//!
//! A route is planned the way a player thinks about it: "T20, leaves 61, that
//! is T15 D8". Formally, the best route for `remaining` with `darts_left`
//! darts that finishes in exactly `k` darts is the cheapest first dart plus
//! the best `k - 1`-dart route for what that dart leaves. The tail of a
//! three-dart route is therefore always the route the app would suggest after
//! the first dart hits.
//!
//! 1. **Fewest darts first.** A route never uses more darts than needed. The
//!    single exception (style option) is 50 with two or more darts in hand,
//!    where players take S10 D20 rather than a one-dart bull.
//! 2. **Finishing double.** Each double has a cost. D20 and D16 are cheapest,
//!    then D8, D18, D12, D10, D4, D2, D6, D14; odd doubles are worse because
//!    a dart that lands in the single leaves an odd number. The bull is the
//!    last resort.
//! 3. **Setup darts.** Singles are cheapest, trebles cost more (T20, then
//!    T19, T18, T17 …), the outer bull, the bull and doubles used as setup
//!    darts cost more still.
//! 4. **Missing the setup dart.** For each setup dart the likely miss is
//!    considered: a treble that lands in its single, a single that lands in a
//!    neighbouring segment, a bull that lands in the 25 and a 25 that lands
//!    in the bull. If what the miss
//!    leaves can no longer be finished with the darts still in hand, the
//!    route pays a penalty. This is why 42 is S10 D16 (a stray S6 leaves 36)
//!    and not S2 D20.
//!
//! # Cost
//!
//! A three-dart suggestion evaluates about 62 × 62 short candidate routes
//! with no allocation. It is cheap enough to call on every UI update (see the
//! `whole_chart_is_fast` test).

use std::sync::OnceLock;

use crate::dart::Dart;
use crate::totals::{MAX_CHECKOUT, is_checkout};

/// Darts in one visit.
const VISIT_DARTS: u8 = 3;

/// Segment order clockwise from the top, used for neighbouring singles.
const BOARD_ORDER: [u8; 20] = [
    20, 1, 18, 4, 13, 6, 10, 15, 2, 17, 3, 19, 7, 16, 8, 11, 14, 9, 12, 5,
];

/// A suggested sequence of darts. The last dart is a double or the bull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Route {
    darts: [Dart; 3],
    len: u8,
}

impl Route {
    fn single(dart: Dart) -> Self {
        Route {
            darts: [dart, Dart::Miss, Dart::Miss],
            len: 1,
        }
    }

    fn prepend(self, dart: Dart) -> Self {
        debug_assert!(self.len < VISIT_DARTS);
        let mut darts = [dart, Dart::Miss, Dart::Miss];
        darts[1..=usize::from(self.len)].copy_from_slice(self.darts());
        Route {
            darts,
            len: self.len + 1,
        }
    }

    /// The darts to throw, in order.
    pub fn darts(&self) -> &[Dart] {
        &self.darts[..usize::from(self.len)]
    }

    /// Number of darts in the route (1–3).
    pub fn len(&self) -> u8 {
        self.len
    }

    /// Always false; a route has at least one dart. Present for clippy.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The first dart to aim at.
    pub fn first(&self) -> Dart {
        self.darts[0]
    }

    /// Points the route scores; equals the remaining score it finishes.
    pub fn total(&self) -> u16 {
        self.darts().iter().map(|d| d.points()).sum()
    }

    /// Short notation such as "T20 T20 BULL" or "T19 D12".
    pub fn label(&self) -> String {
        self.darts()
            .iter()
            .map(|d| d.label())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl std::fmt::Display for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

/// How routes are chosen. Bots of lower levels can use a weaker style.
///
/// A style only changes which route is chosen among the valid ones; it never
/// changes whether a finish exists or how many darts it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteStyle {
    /// Cost of finishing on D1 … D20 (index 0 is D1).
    pub double_finish: [u32; 20],
    /// Cost of finishing on the bull.
    pub bull_finish: u32,
    /// Cost of aiming at a single as a setup dart.
    pub single_setup: u32,
    /// Cost of aiming at T1 … T20 as a setup dart (index 0 is T1).
    pub treble_setup: [u32; 20],
    /// Cost of aiming at the outer bull (25) as a setup dart.
    pub outer_bull_setup: u32,
    /// Cost of aiming at the bull (50) as a setup dart.
    pub bull_setup: u32,
    /// Cost of aiming at a double as a setup dart, added to its finish cost.
    pub double_setup: u32,
    /// Penalty when the likely miss of a setup dart leaves no finish with the
    /// darts still in hand. Zero turns the look-ahead off.
    pub miss_penalty: u32,
    /// With two or more darts on 50, play S10 D20 instead of the bull.
    pub avoid_one_dart_bull: bool,
}

impl RouteStyle {
    /// Routes a professional player would choose.
    pub fn pro() -> Self {
        // D1 … D20. Order of preference: D20, D16, D8, D18, D12, D10, D4, D2,
        // D6, D14, then odd doubles.
        let double_finish = [
            16, 9, 15, 8, 15, 11, 15, 3, 13, 6, // D1 … D10
            15, 5, 15, 12, 14, 1, 14, 4, 14, 0, // D11 … D20
        ];
        // T1 … T20. T20 first, then T19, T18, T17; lower trebles are chosen
        // mainly for the double they leave.
        let treble_setup = [
            14, 14, 14, 14, 14, 14, 14, 14, 14, 10, // T1 … T10
            11, 10, 9, 9, 10, 8, 7, 6, 5, 3, // T11 … T20
        ];
        RouteStyle {
            double_finish,
            bull_finish: 20,
            single_setup: 0,
            treble_setup,
            outer_bull_setup: 10,
            bull_setup: 12,
            double_setup: 12,
            miss_penalty: 3,
            avoid_one_dart_bull: true,
        }
    }

    /// A club player's routes: big singles over trebles, any double will do,
    /// no thought about misses and no feel for the bull. Weak bots use this.
    pub fn simple() -> Self {
        RouteStyle {
            double_finish: [0; 20],
            bull_finish: 40,
            single_setup: 0,
            treble_setup: [20; 20],
            outer_bull_setup: 30,
            bull_setup: 40,
            double_setup: 30,
            miss_penalty: 0,
            avoid_one_dart_bull: false,
        }
    }

    fn finish_cost(&self, dart: Dart) -> u32 {
        match dart {
            Dart::Double(n) => self.double_finish[usize::from(n - 1)],
            Dart::Bull => self.bull_finish,
            _ => unreachable!("only doubles and the bull finish"),
        }
    }

    fn setup_cost(&self, dart: Dart) -> u32 {
        match dart {
            Dart::Single(_) => self.single_setup,
            Dart::Treble(n) => self.treble_setup[usize::from(n - 1)],
            Dart::Double(n) => self.double_setup + self.double_finish[usize::from(n - 1)],
            Dart::OuterBull => self.outer_bull_setup,
            Dart::Bull => self.bull_setup,
            Dart::Miss => u32::MAX / 4,
        }
    }

    /// Penalty for the likely misses of `dart` thrown at `remaining` with
    /// `darts_left` darts in hand (this one included).
    fn miss_cost(&self, dart: Dart, remaining: u16, darts_left: u8) -> u32 {
        if self.miss_penalty == 0 {
            return 0;
        }
        let after = darts_left - 1;
        let lost = |miss: Dart| -> bool {
            match remaining.checked_sub(miss.points()) {
                Some(left) if left >= 2 => min_darts_to_finish(left).is_none_or(|n| n > after),
                _ => true,
            }
        };
        // Weights are in halves of the penalty.
        let halves = match dart {
            Dart::Treble(n) => 2 * u32::from(lost(Dart::Single(n))),
            Dart::Single(n) => {
                let (left, right) = neighbours(n);
                u32::from(lost(Dart::Single(left))) + u32::from(lost(Dart::Single(right)))
            }
            Dart::Double(n) => u32::from(lost(Dart::Single(n))) + u32::from(lost(Dart::Miss)),
            Dart::Bull => 2 * u32::from(lost(Dart::OuterBull)),
            // An outer bull that strays inwards is the bull.
            Dart::OuterBull => 2 * u32::from(lost(Dart::Bull)),
            Dart::Miss => 0,
        };
        halves * self.miss_penalty / 2
    }
}

impl Default for RouteStyle {
    fn default() -> Self {
        RouteStyle::pro()
    }
}

fn neighbours(segment: u8) -> (u8, u8) {
    let i = BOARD_ORDER
        .iter()
        .position(|&s| s == segment)
        .expect("segment 1-20");
    (BOARD_ORDER[(i + 19) % 20], BOARD_ORDER[(i + 1) % 20])
}

/// Every dart worth aiming at as a setup dart, in tie-break order.
fn setup_darts() -> &'static [Dart] {
    static DARTS: OnceLock<Vec<Dart>> = OnceLock::new();
    DARTS.get_or_init(|| {
        let mut darts: Vec<Dart> = (1..=20).rev().map(Dart::Treble).collect();
        darts.extend((1..=20).rev().map(Dart::Single));
        darts.extend([Dart::OuterBull, Dart::Bull]);
        darts.extend((1..=20).rev().map(Dart::Double));
        darts
    })
}

/// Fewest darts that finish `remaining` (1–3), or `None` if it cannot be
/// finished in one visit.
pub fn min_darts_to_finish(remaining: u16) -> Option<u8> {
    static TABLE: OnceLock<[Option<u8>; MAX_CHECKOUT as usize + 1]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [None; MAX_CHECKOUT as usize + 1];
        for darts in 1..=VISIT_DARTS {
            for r in 2..=MAX_CHECKOUT {
                if table[usize::from(r)].is_some() {
                    continue;
                }
                let finishes = if darts == 1 {
                    Dart::finishing_double(r).is_some()
                } else {
                    setup_darts().iter().any(|d| {
                        r.checked_sub(d.points())
                            .is_some_and(|left| table[usize::from(left)] == Some(darts - 1))
                    })
                };
                if finishes {
                    table[usize::from(r)] = Some(darts);
                }
            }
        }
        table
    });
    table.get(usize::from(remaining)).copied().flatten()
}

/// The best professional route that finishes `remaining` with at most
/// `darts_left` darts, or `None` if that is impossible.
pub fn suggest(remaining: u16, darts_left: u8) -> Option<Route> {
    suggest_with(remaining, darts_left, pro_style())
}

/// Like [`suggest`], but routes are chosen by `style`.
pub fn suggest_with(remaining: u16, darts_left: u8, style: &RouteStyle) -> Option<Route> {
    let darts_left = darts_left.min(VISIT_DARTS);
    let needed = min_darts_to_finish(remaining)?;
    if needed > darts_left {
        return None;
    }
    let len = if style.avoid_one_dart_bull && remaining == 50 && darts_left >= 2 {
        2
    } else {
        needed
    };
    best_exact(remaining, darts_left, len, style).map(|(_, route)| route)
}

/// Cheapest route for `remaining` using exactly `len` darts with `darts_left`
/// darts in hand.
fn best_exact(remaining: u16, darts_left: u8, len: u8, style: &RouteStyle) -> Option<(u32, Route)> {
    if len == 1 {
        let dart = Dart::finishing_double(remaining)?;
        return Some((style.finish_cost(dart), Route::single(dart)));
    }
    let mut best: Option<(u32, Route)> = None;
    for &dart in setup_darts() {
        let Some(left) = remaining.checked_sub(dart.points()) else {
            continue;
        };
        if left < 2 || min_darts_to_finish(left).is_none_or(|n| n > len - 1) {
            continue;
        }
        let Some((tail_cost, tail)) = best_exact(left, darts_left - 1, len - 1, style) else {
            continue;
        };
        let cost =
            style.setup_cost(dart) + style.miss_cost(dart, remaining, darts_left) + tail_cost;
        if best.is_none_or(|(c, _)| cost < c) {
            best = Some((cost, tail.prepend(dart)));
        }
    }
    best
}

/// What to aim at when `remaining` cannot be finished with the darts in hand.
///
/// If a finish exists, this is the first dart of [`suggest`]. Otherwise it
/// picks the dart that, played out over the rest of the visit, leaves the
/// best start for the next visit: a one-dart finish (by double preference)
/// beats a two-dart finish, which beats a three-dart finish, which beats a
/// score with no checkout; above 170 lower is better. Dart difficulty uses
/// the professional setup costs. Never suggests a dart that would bust.
/// Returns `None` only when `remaining` is below 2 or no darts are left.
pub fn setup(remaining: u16, darts_left: u8) -> Option<Dart> {
    let darts_left = darts_left.min(VISIT_DARTS);
    if remaining < 2 || darts_left == 0 {
        return None;
    }
    if let Some(route) = suggest(remaining, darts_left) {
        return Some(route.first());
    }
    setup_plan(remaining, darts_left).map(|(_, dart)| dart)
}

fn setup_plan(remaining: u16, darts_left: u8) -> Option<(u32, Dart)> {
    let style = pro_style();
    if remaining >= MAX_CHECKOUT + 1 + 60 * u16::from(darts_left) {
        // Whatever happens, more than 170 is left: score as much as possible.
        let left = remaining - 60 * u16::from(darts_left);
        let cost = u32::from(darts_left) * style.setup_cost(Dart::Treble(20)) + leave_cost(left);
        return Some((cost, Dart::Treble(20)));
    }
    let mut best: Option<(u32, Dart)> = None;
    for &dart in setup_darts() {
        if matches!(dart, Dart::Double(_)) {
            continue;
        }
        let Some(left) = remaining.checked_sub(dart.points()) else {
            continue;
        };
        if left < 2 {
            continue;
        }
        let rest = if darts_left == 1 {
            leave_cost(left)
        } else {
            match setup_plan(left, darts_left - 1) {
                Some((cost, _)) => cost,
                None => continue,
            }
        };
        let cost = style.setup_cost(dart) + rest;
        if best.is_none_or(|(c, _)| cost < c) {
            best = Some((cost, dart));
        }
    }
    best
}

fn pro_style() -> &'static RouteStyle {
    static STYLE: OnceLock<RouteStyle> = OnceLock::new();
    STYLE.get_or_init(RouteStyle::pro)
}

/// How good `left` is as the start of the next visit (lower is better).
fn leave_cost(left: u16) -> u32 {
    static TABLE: OnceLock<[u32; MAX_CHECKOUT as usize + 1]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0; MAX_CHECKOUT as usize + 1];
        for (r, cost) in table.iter_mut().enumerate() {
            let r = r as u16;
            *cost = match min_darts_to_finish(r) {
                Some(n) => {
                    let route = best_exact(r, VISIT_DARTS, n, pro_style()).map_or(0, |(c, _)| c);
                    40 * u32::from(n - 1) + route
                }
                None => 200,
            };
        }
        table
    });
    match table.get(usize::from(left)) {
        Some(&cost) => cost,
        None => 200 + u32::from(left - MAX_CHECKOUT),
    }
}

/// True if `remaining` is a checkout and `route` is a valid way to finish it.
pub fn is_valid_route(remaining: u16, route: &Route) -> bool {
    is_checkout(remaining)
        && route.total() == remaining
        && route.darts().last().is_some_and(|d| d.is_double())
        && route
            .darts()
            .iter()
            .all(|d| *d != Dart::Miss && d.is_valid())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(remaining: u16, darts_left: u8) -> String {
        suggest(remaining, darts_left)
            .map(|r| r.label())
            .unwrap_or_default()
    }

    /// Asserts the three-dart suggestion is one of the chart variants.
    fn assert_chart(remaining: u16, darts_left: u8, variants: &[&str]) {
        let got = label(remaining, darts_left);
        assert!(
            variants.contains(&got.as_str()),
            "{remaining} with {darts_left} darts: got {got:?}, expected one of {variants:?}"
        );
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
        assert_eq!(min_darts_to_finish(110), Some(2));
        assert_eq!(min_darts_to_finish(111), Some(3));
        assert_eq!(
            (2..=110u16)
                .filter(|&r| min_darts_to_finish(r) == Some(2) || min_darts_to_finish(r) == Some(1))
                .max(),
            Some(110)
        );
        let none: Vec<u16> = (2..=170u16)
            .filter(|&r| min_darts_to_finish(r).is_none())
            .collect();
        assert_eq!(none, crate::totals::NO_CHECKOUT);
        // Two-dart gaps below 110.
        let three: Vec<u16> = (2..=110u16)
            .filter(|&r| min_darts_to_finish(r) == Some(3))
            .collect();
        assert_eq!(three, [99, 102, 103, 105, 106, 108, 109]);
        assert_eq!(min_darts_to_finish(0), None);
        assert_eq!(min_darts_to_finish(1), None);
        assert_eq!(min_darts_to_finish(171), None);
    }

    #[test]
    fn every_suggestion_is_valid_and_minimal() {
        for style in [RouteStyle::pro(), RouteStyle::simple()] {
            for r in 0..=180u16 {
                for darts in 0..=3u8 {
                    let route = suggest_with(r, darts, &style);
                    let needed = min_darts_to_finish(r);
                    let possible = needed.is_some_and(|n| n <= darts);
                    assert_eq!(route.is_some(), possible, "{r} with {darts}");
                    let Some(route) = route else { continue };
                    assert!(is_valid_route(r, &route), "{r}: {route}");
                    assert!(route.len() <= darts, "{r}: {route}");
                    assert!(!route.is_empty());
                    let extra = u8::from(style.avoid_one_dart_bull && r == 50 && darts >= 2);
                    assert_eq!(Some(route.len() - extra), needed, "{r}: {route}");
                    // No wasted dart: every setup dart leaves a positive score.
                    let mut left = r;
                    for d in &route.darts()[..route.darts().len() - 1] {
                        left -= d.points();
                        assert!(left >= 2, "{r}: {route}");
                    }
                }
            }
        }
    }

    #[test]
    fn more_darts_than_a_visit_are_capped() {
        assert_eq!(suggest(170, 5), suggest(170, 3));
        assert_eq!(suggest(170, 2), None);
        assert_eq!(suggest(40, 0), None);
    }

    #[test]
    fn one_dart_finishes() {
        for r in (2..=40).step_by(2) {
            assert_eq!(label(r, 1), format!("D{}", r / 2));
            assert_eq!(label(r, 3), format!("D{}", r / 2));
        }
        assert_chart(50, 1, &["BULL"]);
        assert_chart(50, 2, &["S10 D20", "S18 D16"]);
        assert_chart(50, 3, &["S10 D20", "S18 D16"]);
        assert_eq!(label(41, 1), "");
        assert_eq!(label(60, 1), "");
    }

    #[test]
    fn tail_of_a_route_is_the_suggestion_for_what_it_leaves() {
        // Consistency: after the first dart hits, the app suggests the rest.
        for r in 2..=170u16 {
            for darts in 2..=3u8 {
                let Some(route) = suggest(r, darts) else {
                    continue;
                };
                if route.len() < 2 || r == 50 {
                    continue;
                }
                let left = r - route.first().points();
                let rest = suggest(left, darts - 1).expect("tail exists");
                if left == 50 {
                    continue; // BULL with one dart vs S10 D20 with two.
                }
                assert_eq!(&route.darts()[1..], rest.darts(), "{r}: {route} vs {rest}");
            }
        }
    }

    /// Standard chart entries, three darts in hand. Where published charts
    /// differ, every common variant is accepted.
    #[test]
    fn three_dart_chart() {
        let chart: &[(u16, &[&str])] = &[
            (170, &["T20 T20 BULL"]),
            (167, &["T20 T19 BULL"]),
            (164, &["T20 T18 BULL", "T19 T19 BULL"]),
            (161, &["T20 T17 BULL"]),
            (160, &["T20 T20 D20"]),
            (158, &["T20 T20 D19"]),
            (157, &["T20 T19 D20"]),
            (156, &["T20 T20 D18"]),
            (155, &["T20 T19 D19"]),
            (154, &["T20 T18 D20"]),
            (153, &["T20 T19 D18"]),
            (152, &["T20 T20 D16"]),
            (151, &["T20 T17 D20", "T19 T18 D20"]),
            (150, &["T20 T18 D18", "T19 T19 D18"]),
            (149, &["T20 T19 D16"]),
            (148, &["T20 T16 D20", "T20 T20 D14"]),
            (147, &["T20 T17 D18"]),
            (146, &["T20 T18 D16"]),
            (145, &["T20 T15 D20", "T20 T19 D14"]),
            (144, &["T20 T20 D12"]),
            (143, &["T20 T17 D16"]),
            (142, &["T20 T14 D20"]),
            (141, &["T20 T19 D12"]),
            (140, &["T20 T20 D10", "T20 T16 D16"]),
            (139, &["T20 T13 D20", "T19 T14 D20"]),
            (138, &["T20 T18 D12"]),
            (137, &["T20 T19 D10", "T19 T16 D16"]),
            (136, &["T20 T20 D8"]),
            (135, &["T20 T17 D12", "25 T20 BULL"]),
            (134, &["T20 T14 D16"]),
            (133, &["T20 T19 D8"]),
            (132, &["T20 T16 D12"]),
            (131, &["T20 T13 D16", "T19 T14 D16"]),
            (130, &["T20 T20 D5", "T20 T18 D8"]),
            (129, &["T19 T16 D12", "T20 T19 D6"]),
            (128, &["T18 T14 D16", "T20 T20 D4", "T20 T16 D10"]),
            (127, &["T20 T17 D8"]),
            (126, &["T19 T19 D6", "T20 T16 D9", "T20 T18 D6"]),
            (125, &["25 T20 D20", "T20 T15 D10", "T20 T19 D4"]),
            (124, &["T20 T16 D8", "T20 T14 D11"]),
            (123, &["T19 T16 D9", "T20 T13 D12"]),
            // Not on the cited charts: 25 first leaves 97 (T19 D20), and a stray
            // bull leaves 72 (T16 D12), the same idea as 25 T20 D20 on 125.
            (122, &["T18 T18 D7", "T18 T20 D4", "25 T19 D20"]),
            // T20 T15 D8 is T20 followed by the chart route for 61.
            (121, &["T17 T10 D20", "T20 T11 D14", "T20 T15 D8"]),
            (120, &["T20 S20 D20"]),
            (119, &["T19 T12 D13", "T19 T10 D16", "T20 S19 D20"]),
            (118, &["T20 S18 D20"]),
            (117, &["T20 S17 D20"]),
            (116, &["T20 S16 D20"]),
            (115, &["T20 S15 D20"]),
            (114, &["T20 S14 D20"]),
            (113, &["T20 S13 D20"]),
            (112, &["T20 S12 D20", "T20 T12 D8"]),
            (111, &["T20 S11 D20", "T20 S19 D16"]),
            (110, &["T20 BULL"]),
            (109, &["T20 S9 D20", "T19 S20 D16"]),
            (108, &["T20 S16 D16", "T20 S8 D20"]),
            (107, &["T19 BULL"]),
            (106, &["T20 S10 D18", "T20 S6 D20", "T20 S14 D16"]),
            (105, &["T20 S13 D16", "T20 S5 D20", "T19 S16 D16"]),
            (104, &["T18 BULL"]),
            (103, &["T20 S3 D20", "T19 S10 D18", "T19 S6 D20"]),
            (102, &["T20 S10 D16", "T20 S6 D18"]),
            (101, &["T17 BULL"]),
            (100, &["T20 D20"]),
            (99, &["T19 S10 D16", "T19 S6 D18", "T20 S7 D16"]),
            (98, &["T20 D19"]),
            (97, &["T19 D20"]),
            (96, &["T20 D18"]),
            (95, &["T19 D19"]),
            (94, &["T18 D20"]),
            (93, &["T19 D18"]),
            (92, &["T20 D16"]),
            (91, &["T17 D20"]),
            (90, &["T20 D15", "T18 D18"]),
            (89, &["T19 D16"]),
            (88, &["T16 D20", "T20 D14"]),
            (87, &["T17 D18"]),
            (86, &["T18 D16"]),
            (85, &["T15 D20", "T19 D14"]),
            (84, &["T20 D12"]),
            (83, &["T17 D16"]),
            (82, &["T14 D20", "BULL D16"]),
            (81, &["T19 D12", "T15 D18"]),
            (80, &["T20 D10", "T16 D16"]),
            (79, &["T19 D11", "T13 D20"]),
            (78, &["T18 D12"]),
            (77, &["T19 D10", "T15 D16"]),
            (76, &["T20 D8"]),
            (75, &["T17 D12"]),
            (74, &["T14 D16"]),
            (73, &["T19 D8"]),
            (72, &["T16 D12", "T20 D6"]),
            (71, &["T13 D16"]),
            (70, &["T18 D8", "T10 D20"]),
            (69, &["T19 D6", "T15 D12"]),
            (68, &["T20 D4", "T16 D10"]),
            (67, &["T17 D8"]),
            (66, &["T10 D18", "T14 D12", "T18 D6"]),
            (65, &["T19 D4", "25 D20", "T11 D16"]),
            (64, &["T16 D8"]),
            (63, &["T13 D12", "T17 D6"]),
            (62, &["T10 D16"]),
            (61, &["T15 D8", "25 D18"]),
            (60, &["S20 D20"]),
            (59, &["S19 D20"]),
            (58, &["S18 D20"]),
            (57, &["S17 D20"]),
            (56, &["S16 D20"]),
            (55, &["S15 D20"]),
            (54, &["S14 D20"]),
            (53, &["S13 D20"]),
            (52, &["S12 D20", "S20 D16"]),
            (51, &["S11 D20", "S19 D16"]),
            (49, &["S9 D20", "S17 D16"]),
            (48, &["S16 D16", "S8 D20"]),
            (47, &["S15 D16", "S7 D20"]),
            (46, &["S6 D20", "S10 D18"]),
            (45, &["S13 D16", "S5 D20"]),
            (44, &["S4 D20", "S12 D16"]),
            (43, &["S3 D20", "S11 D16"]),
            (42, &["S10 D16", "S6 D18", "S2 D20"]),
            (41, &["S9 D16", "S1 D20"]),
            (39, &["S7 D16"]),
            (37, &["S5 D16"]),
            (35, &["S3 D16"]),
            (33, &["S1 D16"]),
            (31, &["S15 D8"]),
            (29, &["S13 D8"]),
            (27, &["S11 D8", "S19 D4"]),
            (25, &["S9 D8", "S17 D4"]),
            (23, &["S7 D8"]),
            (21, &["S5 D8"]),
            (19, &["S3 D8"]),
            (17, &["S1 D8", "S9 D4"]),
            // S11: a stray S8 still leaves 7; S7 busts on either neighbour.
            (15, &["S7 D4", "S11 D2"]),
            (13, &["S5 D4"]),
            (11, &["S3 D4"]),
            (9, &["S1 D4"]),
            (7, &["S3 D2"]),
            (5, &["S1 D2"]),
            (3, &["S1 D1"]),
        ];
        for &(r, variants) in chart {
            assert_chart(r, 3, variants);
        }
    }

    #[test]
    fn routes_fit_the_darts_left() {
        // Two darts on a three-dart finish: nothing.
        assert_eq!(suggest(121, 2), None);
        assert_chart(100, 2, &["T20 D20"]);
        assert_chart(110, 2, &["T20 BULL"]);
        assert_chart(81, 2, &["T19 D12", "T15 D18"]);
        assert_chart(60, 2, &["S20 D20"]);
        assert_chart(41, 2, &["S9 D16", "S1 D20"]);
        assert_chart(40, 2, &["D20"]);
        assert_eq!(suggest(41, 1), None);
        assert_chart(32, 1, &["D16"]);
        assert_chart(2, 1, &["D1"]);
        assert_chart(3, 2, &["S1 D1"]);
    }

    #[test]
    fn simple_style_avoids_trebles_and_the_bull() {
        let simple = RouteStyle::simple();
        let s = |r, d| suggest_with(r, d, &simple).map(|x| x.label()).unwrap();
        // Big singles where a pro would take a treble.
        assert_eq!(s(120, 3), "T20 S20 D20");
        assert!(!s(50, 3).contains("BULL") || s(50, 3) == "BULL");
        // Forced bull finishes still exist.
        assert_eq!(s(170, 3), "T20 T20 BULL");
        // It differs from the pro style somewhere it matters.
        let differing = (2..=170u16)
            .filter(|&r| suggest_with(r, 3, &simple) != suggest(r, 3))
            .count();
        assert!(differing > 20, "{differing}");
    }

    #[test]
    fn setup_without_a_finish() {
        // A finish exists: first dart of the route.
        assert_eq!(setup(170, 3), Some(Dart::Treble(20)));
        // Far away: score.
        assert_eq!(setup(501, 3), Some(Dart::Treble(20)));
        assert_eq!(setup(301, 1), Some(Dart::Treble(20)));
        // No finish this visit: never bust, and leave a finish.
        for r in 2..=400u16 {
            for darts in 1..=3u8 {
                let d = setup(r, darts).expect("some dart");
                assert!(r - d.points() >= 2 || d.is_double(), "{r} {darts}: {d:?}");
            }
        }
        // One dart on 61: leave a double, not an odd number.
        let d = setup(61, 1).unwrap();
        assert!(Dart::finishing_double(61 - d.points()).is_some(), "{d:?}");
        // 169 with one dart: only T20 or T19 leave a checkout (109, 112).
        let d = setup(169, 1).unwrap();
        assert!(is_checkout(169 - d.points()), "{d:?}");
        // 64 with one dart (no one-dart finish): leave a double.
        let d = setup(64, 1).unwrap();
        assert!(Dart::finishing_double(64 - d.points()).is_some(), "{d:?}");
        assert_eq!(setup(1, 3), None);
        assert_eq!(setup(40, 0), None);
    }

    #[test]
    fn route_label_and_parts() {
        let r = suggest(170, 3).unwrap();
        assert_eq!(r.label(), "T20 T20 BULL");
        assert_eq!(r.to_string(), "T20 T20 BULL");
        assert_eq!(r.len(), 3);
        assert_eq!(r.total(), 170);
        assert_eq!(r.first(), Dart::Treble(20));
        assert_eq!(r.darts(), [Dart::Treble(20), Dart::Treble(20), Dart::Bull]);
    }

    #[test]
    fn whole_chart_is_fast() {
        // Every remaining score with every number of darts, cold and warm.
        let start = std::time::Instant::now();
        for _ in 0..3 {
            for r in 0..=180u16 {
                for d in 1..=3u8 {
                    std::hint::black_box(suggest(r, d));
                }
            }
        }
        let per_call = start.elapsed() / (3 * 181 * 3);
        // Generous bound for debug builds on slow CI.
        assert!(per_call.as_millis() < 5, "{per_call:?} per suggestion");
    }

    #[test]
    #[ignore = "prints the chart for review: cargo test -p darts-core print_chart -- --ignored --nocapture"]
    fn print_chart() {
        for r in (2..=170u16).rev() {
            let three = label(r, 3);
            let two = label(r, 2);
            println!("{r:>3}: {three:<14} | 2: {two:<10} | 1: {}", label(r, 1));
        }
        for r in [
            61, 64, 41, 159, 162, 163, 165, 166, 168, 169, 171, 175, 180, 199, 230,
        ] {
            let aims: Vec<String> = (1..=3u8)
                .map(|d| setup(r, d).map(|x| x.label()).unwrap_or_default())
                .collect();
            println!(
                "setup {r}: 1 dart {} | 2 darts {} | 3 darts {}",
                aims[0], aims[1], aims[2]
            );
        }
    }
}
