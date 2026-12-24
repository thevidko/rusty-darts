//! Where a bot aims its next dart.
//!
//! The bot re-plans before every dart from the real remaining score and the
//! darts left in the visit. It sees what a player at the oche sees: its own
//! score and whether an opponent could finish next visit (the same input
//! the checkout guide uses). Its accuracy never depends on the match.
//!
//! Stronger bots follow the checkout guide (`darts_core::checkout`) exactly
//! and plan their set-up shots. Weaker bots choose worse routes, in three
//! independent ways set per level in [`crate::level::LEVELS`]:
//!
//! - [`Routes`]: which published route they follow,
//! - [`Leaves`]: how they set up a finish when none is possible this visit,
//! - `opponent_aware`: whether they react to an opponent who could finish.
//!
//! Every target keeps the visit legal: a bot never aims at a dart that would
//! bust it if it hit.

use darts_core::checkout::{self, Suggestion};
use darts_core::dart::Dart;
use darts_core::totals::{MAX_CHECKOUT, is_checkout};

/// Which checkout route a bot follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routes {
    /// The checkout guide's main route, as shown to players.
    Guide,
    /// The guide's "other published route" where it lists one (usually a
    /// less favoured double), otherwise the main route.
    Alternative,
    /// Above 60, the biggest first dart that still leaves a finish with the
    /// darts left (T20 first whenever possible), often leaving an awkward
    /// double. From 60 down, the guide.
    Greedy,
}

/// How a bot sets up a finish when it cannot finish this visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaves {
    /// With one dart left, aims to leave a favourite double (32, 40, 16 …),
    /// else a two-dart finish, else any finish.
    Preferred,
    /// Leaves any one-dart finish, then any finish; no favourite doubles.
    AnyFinish,
    /// No planning: the biggest score that cannot bust.
    None,
}

/// How a bot chooses its targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strategy {
    pub routes: Routes,
    pub leaves: Leaves,
    /// Reacts to an opponent who could finish next visit, as the guide
    /// does (bull on 50 with one dart, 61–70 with two darts). Without it
    /// the bot plays as if nobody could.
    pub opponent_aware: bool,
    /// Where it aims to score when no finish is near: T20, or the fat
    /// single 20 for a beginner who does not try for trebles.
    pub scoring: Dart,
}

/// The target for the next dart: `remaining` points left, `darts_left`
/// darts in the visit (1–3).
pub fn target(s: &Strategy, remaining: u16, darts_left: u8, opponent_can_finish: bool) -> Dart {
    let opponent = s.opponent_aware && opponent_can_finish;
    if s.routes == Routes::Greedy
        && remaining > 60
        && let Some(d) = greedy_first(remaining, darts_left)
    {
        return d;
    }
    if s.routes == Routes::Alternative
        && let Some(route) = checkout::alternative(remaining)
        && route.len() <= darts_left
        // The guide's pressure rules decide the play on 50 and 61-70.
        && !(opponent && (remaining == 50 || (61..=70).contains(&remaining)))
    {
        return route.first();
    }
    match checkout::suggest(remaining, darts_left, opponent) {
        Suggestion::Finish(route) => route.first(),
        Suggestion::Next { target, .. } => target,
        Suggestion::SetUp(d) => d,
        Suggestion::Nothing => set_up(s, remaining, darts_left),
    }
}

/// No finish and no guide suggestion: above 170, a bogey number, or 61 and
/// more with one dart left.
fn set_up(s: &Strategy, remaining: u16, darts_left: u8) -> Dart {
    let leaves = s.leaves;
    if darts_left >= 2 || leaves == Leaves::None {
        return if leave_ok(remaining, s.scoring) {
            s.scoring
        } else {
            biggest_safe(remaining)
        };
    }
    candidates()
        .filter(|d| leave_ok(remaining, *d))
        .max_by(|a, b| {
            let va = leave_value(leaves, remaining - a.points());
            let vb = leave_value(leaves, remaining - b.points());
            // Ties go to the bigger score, then to the earlier candidate.
            va.total_cmp(&vb)
                .then(a.points().cmp(&b.points()))
                .then(std::cmp::Ordering::Greater)
        })
        .unwrap_or(Dart::Treble(20))
}

/// Darts worth aiming at to score or set up: trebles, singles and the bulls,
/// biggest first. Doubles are only aimed at to finish.
fn candidates() -> impl Iterator<Item = Dart> {
    (1..=20)
        .rev()
        .map(Dart::Treble)
        .chain([Dart::Bull, Dart::OuterBull])
        .chain((1..=20).rev().map(Dart::Single))
}

/// Hitting `d` from `remaining` neither busts nor ends the leg on a
/// non-double. (Set-up targets are never doubles.)
fn leave_ok(remaining: u16, d: Dart) -> bool {
    remaining.checked_sub(d.points()).is_some_and(|l| l >= 2)
}

/// The biggest target that cannot bust: T20 nearly always.
fn biggest_safe(remaining: u16) -> Dart {
    candidates()
        .filter(|d| leave_ok(remaining, *d))
        .max_by(|a, b| {
            a.points()
                .cmp(&b.points())
                .then(std::cmp::Ordering::Greater)
        })
        .unwrap_or(Dart::Treble(20))
}

/// How good it is to start the next visit on `left`.
fn leave_value(leaves: Leaves, left: u16) -> f64 {
    let one_dart = Dart::finishing_double(left).is_some() && left != 50;
    let base = if one_dart {
        100.0
    } else if left == 50 {
        80.0
    } else if left <= 60 {
        70.0 - f64::from(left) / 10.0
    } else if is_checkout(left) {
        let darts = checkout::min_darts_to_finish(left).unwrap_or(3);
        60.0 - 10.0 * f64::from(darts - 1) - f64::from(left) / 20.0
    } else {
        // No finish next visit: score as much as possible.
        10.0 - f64::from(left.min(1000)) / 100.0
    };
    if leaves == Leaves::Preferred && one_dart {
        base + match left {
            32 => 10.0,
            40 => 9.0,
            16 => 8.0,
            24 | 36 => 7.0,
            20 => 6.0,
            8 => 5.0,
            _ => 0.0,
        }
    } else {
        base
    }
}

/// [`Routes::Greedy`]: the biggest non-double first dart that leaves a
/// finish with the darts left after it. With one dart left there is no
/// such dart (a finish needs a double), so the guide decides.
fn greedy_first(remaining: u16, darts_left: u8) -> Option<Dart> {
    if remaining > MAX_CHECKOUT || darts_left < 2 {
        return None;
    }
    candidates()
        .filter(|d| {
            leave_ok(remaining, *d)
                && checkout::min_darts_to_finish(remaining - d.points())
                    .is_some_and(|n| n < darts_left)
        })
        .max_by(|a, b| {
            a.points()
                .cmp(&b.points())
                .then(std::cmp::Ordering::Greater)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: Strategy = Strategy {
        routes: Routes::Guide,
        leaves: Leaves::Preferred,
        opponent_aware: true,
        scoring: Dart::Treble(20),
    };
    const CLUB: Strategy = Strategy {
        routes: Routes::Guide,
        leaves: Leaves::AnyFinish,
        opponent_aware: false,
        scoring: Dart::Treble(20),
    };
    const ALT: Strategy = Strategy {
        routes: Routes::Alternative,
        leaves: Leaves::AnyFinish,
        opponent_aware: false,
        scoring: Dart::Treble(20),
    };
    const GREEDY: Strategy = Strategy {
        routes: Routes::Greedy,
        leaves: Leaves::None,
        opponent_aware: false,
        scoring: Dart::Single(20),
    };
    const ALL: [Strategy; 4] = [GUIDE, CLUB, ALT, GREEDY];

    #[test]
    fn scoring_aims_at_the_scoring_target() {
        for s in ALL {
            for darts in 1..=3 {
                assert_eq!(target(&s, 501, darts, false), s.scoring);
                assert_eq!(target(&s, 301, darts, true), s.scoring);
            }
        }
        // Too close to aim at T20 without risking a bust: the biggest safe
        // score. 61 with one dart and no set-up planning: T19.
        let plain = Strategy {
            scoring: Dart::Treble(20),
            ..GREEDY
        };
        assert_eq!(target(&plain, 61, 1, false), Dart::Treble(19));
        assert_eq!(target(&GREEDY, 61, 1, false), Dart::Single(20));
    }

    #[test]
    fn guide_follows_the_checkout_suggestion() {
        assert_eq!(target(&GUIDE, 170, 3, false), Dart::Treble(20));
        assert_eq!(target(&GUIDE, 81, 3, false), Dart::Treble(19));
        assert_eq!(target(&GUIDE, 32, 1, false), Dart::Double(16));
        assert_eq!(target(&GUIDE, 50, 3, false), Dart::Single(18));
        // 50 with one dart: bull only under pressure.
        assert_eq!(target(&GUIDE, 50, 1, true), Dart::Bull);
        assert_eq!(target(&GUIDE, 50, 1, false), Dart::Single(18));
        // The club bot ignores the opponent.
        assert_eq!(target(&CLUB, 50, 1, true), Dart::Single(18));
    }

    #[test]
    fn guide_sets_up_a_favourite_double_with_one_dart() {
        // 62 with one dart: T10 leaves 32.
        assert_eq!(target(&GUIDE, 62, 1, false), Dart::Treble(10));
        // 100 with one dart: T20 leaves 40.
        assert_eq!(target(&GUIDE, 100, 1, false), Dart::Treble(20));
        // 61: T20 would leave 1; never aim at a bust.
        let t = target(&GUIDE, 61, 1, false);
        assert!(61 - t.points() >= 2, "{t:?}");
    }

    #[test]
    fn greedy_goes_big_first_and_still_leaves_a_finish() {
        // 81: T20 leaves 21 (S1 D10), where the guide says T19 D12.
        assert_eq!(target(&GREEDY, 81, 3, false), Dart::Treble(20));
        // 70 with two darts: T20 leaves D5.
        assert_eq!(target(&GREEDY, 70, 2, false), Dart::Treble(20));
        // 60 and less: the guide.
        assert_eq!(target(&GREEDY, 40, 3, false), Dart::Double(20));
        assert_eq!(target(&GREEDY, 60, 3, false), target(&GUIDE, 60, 3, false));
    }

    #[test]
    fn alternative_routes_where_published() {
        let mut differs = 0;
        for r in 2..=170 {
            let t = target(&ALT, r, 3, false);
            if let Some(alt) = checkout::alternative(r) {
                assert_eq!(t, alt.first(), "{r}");
                differs += usize::from(t != target(&CLUB, r, 3, false));
            }
        }
        assert!(differs > 10, "only {differs} scores play differently");
    }

    /// No strategy ever aims at a dart that busts it if it hits, or that
    /// ends the leg on anything but a double.
    #[test]
    fn targets_never_bust_when_hit() {
        for s in ALL {
            for remaining in 2..=501 {
                for darts in 1..=3 {
                    for opp in [false, true] {
                        let d = target(&s, remaining, darts, opp);
                        assert_ne!(d, Dart::Miss);
                        assert!(d.is_valid());
                        let p = d.points();
                        let legal = p < remaining - 1 || (p == remaining && d.is_double());
                        assert!(legal, "{s:?} aims {d:?} on {remaining} ({darts} darts)");
                    }
                }
            }
        }
    }

    /// Whenever a finish with the darts left exists, every strategy aims at
    /// a dart that keeps it possible.
    #[test]
    fn targets_keep_a_possible_finish_possible() {
        for s in ALL {
            for remaining in 2..=170 {
                for darts in 1..=3u8 {
                    let Some(need) = checkout::min_darts_to_finish(remaining) else {
                        continue;
                    };
                    if need > darts {
                        continue;
                    }
                    // Without an opponent who could finish, the guide plays
                    // 50 with one dart and 61-70 with two for a better leave.
                    let pressure_free = (remaining == 50 && darts == 1)
                        || ((61..=70).contains(&remaining) && darts == 2);
                    if pressure_free && !s.opponent_aware {
                        continue;
                    }
                    let d = target(&s, remaining, darts, true);
                    let left = remaining - d.points();
                    let ok =
                        left == 0 || checkout::min_darts_to_finish(left).is_some_and(|n| n < darts);
                    assert!(ok, "{s:?}: {d:?} on {remaining} with {darts} darts");
                }
            }
        }
    }
}
