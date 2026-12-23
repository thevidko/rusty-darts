//! Checkout suggestions for double-out X01.
//!
//! Routes are not computed. They are the tables in `CHECKOUTS.md` at the
//! repository root, compiled in as data (see `checkout/data.rs`). The app never
//! reads the markdown; a test compares the two so they cannot drift apart.
//!
//! [`suggest`] implements "How to choose the next dart" from that file: look
//! up a new suggestion after every dart from the points left, the darts left
//! in the visit and whether an opponent could finish next visit.

mod data;

use std::sync::OnceLock;

use crate::dart::Dart;
use crate::totals::{MAX_CHECKOUT, is_checkout};

/// Darts in one visit.
const VISIT_DARTS: u8 = 3;

/// Highest score in the low table.
const LOW_MAX: u16 = 60;

/// Highest score the "2 darts" column covers.
const TWO_DART_MAX: u16 = 110;

/// Two darts left from 61 to this score: the opponent decides the play.
const OPPONENT_RULE_MAX: u16 = 70;

/// A suggested sequence of darts. The last dart is a double or the bull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Route {
    darts: [Dart; 3],
    len: u8,
}

impl Route {
    /// Builds a route from one to three darts. Panics (at compile time when
    /// used in a constant) on an empty or too long slice.
    const fn from_slice(darts: &[Dart]) -> Self {
        assert!(
            !darts.is_empty() && darts.len() <= 3,
            "a route has 1-3 darts"
        );
        let mut out = [Dart::Miss; 3];
        let mut i = 0;
        while i < darts.len() {
            out[i] = darts[i];
            i += 1;
        }
        Route {
            darts: out,
            len: darts.len() as u8,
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

/// What to show the player before the next dart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suggestion {
    /// "Show the whole remaining route only if it can be finished with the
    /// darts left." For example 81 with three darts: `T19 D12`.
    Finish(Route),
    /// 60 or less, not finishable with the darts left: "show only the next
    /// target and what it leaves, for example 45 with one dart:
    /// `S13, leaves 32`."
    Next { target: Dart, leaves: u16 },
    /// 61 or more with two darts left and no finish in this visit: "show the
    /// first target from the '3 darts' column, without a finishing double."
    /// For example 99 with two darts: `T19`.
    SetUp(Dart),
    /// "For bogey numbers, show nothing." Also 61 or more with one dart left,
    /// anything above 170, below 2, or no darts left.
    Nothing,
}

impl std::fmt::Display for Suggestion {
    /// The notation used in `CHECKOUTS.md`: "T19 D12", "S13, leaves 32",
    /// "T19", or an empty string for [`Suggestion::Nothing`]. For logs and
    /// tests; the UI formats suggestions with its own strings.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Suggestion::Finish(route) => write!(f, "{route}"),
            Suggestion::Next { target, leaves } => {
                write!(f, "{}, leaves {leaves}", target.label())
            }
            Suggestion::SetUp(dart) => f.write_str(&dart.label()),
            Suggestion::Nothing => Ok(()),
        }
    }
}

/// The suggestion for `remaining` points with `darts_left` darts in the visit.
///
/// `opponent_can_finish` is the result of [`opponent_can_finish`]: true if
/// any opponent could finish next visit, false in solo play. It only matters
/// for 61–70 with two darts and for 50 with one dart.
///
/// 1. **60 or less:** the low table. The first target is always the same,
///    except 50 with one dart: `BULL` under pressure, otherwise
///    `S18, leaves 32`.
/// 2. **61 to 170, three darts left:** the "3 darts" column.
/// 3. **61 to 110, two darts left:** the "2 darts" column; "—" means no
///    finish in this visit. From 61 to 70, when the opponent cannot finish,
///    the "3 darts" column is used instead ("it leaves better numbers for the
///    next visit").
/// 4. **61 or more, one dart left:** nothing.
pub fn suggest(remaining: u16, darts_left: u8, opponent_can_finish: bool) -> Suggestion {
    let darts_left = darts_left.min(VISIT_DARTS);
    if darts_left == 0 || !(2..=MAX_CHECKOUT).contains(&remaining) {
        return Suggestion::Nothing;
    }
    if remaining <= LOW_MAX {
        if remaining == 50 && darts_left == 1 {
            return if opponent_can_finish {
                Suggestion::Finish(Route::from_slice(&[Dart::Bull]))
            } else {
                Suggestion::Next {
                    target: Dart::Single(18),
                    leaves: 32,
                }
            };
        }
        let route = low_entry(remaining).1;
        return finish_or_next(remaining, route, darts_left);
    }
    let Some(three) = three_dart_route(remaining) else {
        return Suggestion::Nothing;
    };
    match darts_left {
        3 => Suggestion::Finish(three),
        2 => {
            let pressure_free = remaining <= OPPONENT_RULE_MAX && !opponent_can_finish;
            if pressure_free && three.len() <= 2 {
                return Suggestion::Finish(three);
            }
            match two_dart_route(remaining) {
                Some(route) if !pressure_free => Suggestion::Finish(route),
                _ => Suggestion::SetUp(three.first()),
            }
        }
        _ => Suggestion::Nothing,
    }
}

fn finish_or_next(remaining: u16, route: Route, darts_left: u8) -> Suggestion {
    if route.len() <= darts_left {
        Suggestion::Finish(route)
    } else {
        let target = route.first();
        Suggestion::Next {
            target,
            leaves: remaining - target.points(),
        }
    }
}

/// True if any opponent could finish next visit: 170 or less and not a bogey
/// number. Solo play (no scores) is false.
pub fn opponent_can_finish(scores: impl IntoIterator<Item = u16>) -> bool {
    scores.into_iter().any(is_checkout)
}

/// The main route for `remaining` with three darts: the low table up to 60,
/// the "3 darts" column above. `None` for bogey numbers and out of range.
pub fn three_dart_route(remaining: u16) -> Option<Route> {
    match remaining {
        2..=LOW_MAX => Some(low_entry(remaining).1),
        61..=MAX_CHECKOUT => high_entry(remaining).1,
        _ => None,
    }
}

/// The "2 darts" column for 61–110. `None` where the table shows "—" and
/// outside that range (use the low table up to 60).
pub fn two_dart_route(remaining: u16) -> Option<Route> {
    match remaining {
        61..=TWO_DART_MAX => high_entry(remaining).3,
        _ => None,
    }
}

/// The "Other published route" for `remaining`, if the tables list one.
///
/// Reference data, never the main suggestion. Intended for weaker bots.
pub fn alternative(remaining: u16) -> Option<Route> {
    match remaining {
        2..=LOW_MAX => low_entry(remaining).2,
        61..=MAX_CHECKOUT => high_entry(remaining).2,
        _ => None,
    }
}

fn low_entry(remaining: u16) -> (u16, Route, Option<Route>) {
    let (left, route, other) = data::LOW[usize::from(LOW_MAX - remaining)];
    debug_assert_eq!(left, remaining);
    (left, route.expect("every score 2-60 has a route"), other)
}

fn high_entry(remaining: u16) -> data::HighRow {
    let entry = data::HIGH[usize::from(MAX_CHECKOUT - remaining)];
    debug_assert_eq!(entry.0, remaining);
    entry
}

/// Every dart worth aiming at, in a fixed order. Used to enumerate finishes.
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

/// True if `remaining` is a checkout and `route` is a valid way to finish it:
/// it adds up, ends on a double or the bull, and never leaves 1 or less
/// before the last dart.
pub fn is_valid_route(remaining: u16, route: &Route) -> bool {
    let darts = route.darts();
    let mut left = remaining;
    for d in &darts[..darts.len().saturating_sub(1)] {
        match left.checked_sub(d.points()) {
            Some(l) if l >= 2 => left = l,
            _ => return false,
        }
    }
    is_checkout(remaining)
        && route.total() == remaining
        && darts.last().is_some_and(|d| d.is_double())
        && darts.iter().all(|d| *d != Dart::Miss && d.is_valid())
}

#[cfg(test)]
mod tests;
