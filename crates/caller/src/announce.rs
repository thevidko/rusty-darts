//! What the caller says after a visit: a pure function of the outcome and
//! the announcement settings.

use darts_core::totals::is_checkout;
use serde::{Deserialize, Serialize};

use crate::phrase::{MAX_REMAINING, MIN_REMAINING, Phrase};

/// When to call the remaining score after a visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemainingMode {
    /// Whenever a call exists (2–170), checkout or not.
    Always,
    /// Only when the remaining score can be finished in one visit.
    #[default]
    CheckoutOnly,
    Never,
}

/// What is announced. Matches the caller settings in `AGENTS.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnnounceSettings {
    /// Call the visit total.
    pub score: bool,
    pub remaining: RemainingMode,
    /// Call busts and leg, set and match wins.
    pub busts_and_wins: bool,
    /// Call bot visits. Wins are still called (if `busts_and_wins`), since
    /// they are game events rather than visits.
    pub bot_visits: bool,
}

impl Default for AnnounceSettings {
    fn default() -> Self {
        AnnounceSettings {
            score: true,
            remaining: RemainingMode::CheckoutOnly,
            busts_and_wins: true,
            bot_visits: true,
        }
    }
}

/// What a won visit won. A set win implies the leg, a match win implies
/// both; give the biggest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win {
    Leg,
    Set,
    Match,
}

/// A recorded visit, as far as the caller is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisitOutcome {
    /// Points scored; ignored for a bust.
    pub points: u16,
    /// The player's remaining score after the visit (before it, for a bust).
    pub remaining: u16,
    pub bust: bool,
    pub won: Option<Win>,
    pub bot: bool,
}

/// The phrases to say after a visit, in order.
///
/// - A win: "game shot, and the leg/set/match". With wins off, the score.
/// - A bust: "bust" (or "no score" with busts off), then the remaining.
/// - Otherwise the score (the celebratory call for 180), then the
///   remaining as the settings allow.
pub fn announce(visit: &VisitOutcome, settings: &AnnounceSettings) -> Vec<Phrase> {
    let mut out = Vec::new();
    if let Some(win) = visit.won {
        if settings.busts_and_wins {
            out.push(match win {
                Win::Leg => Phrase::LegWon,
                Win::Set => Phrase::SetWon,
                Win::Match => Phrase::MatchWon,
            });
        } else if settings.score && (settings.bot_visits || !visit.bot) {
            out.push(score_phrase(visit.points));
        }
        return out;
    }
    if visit.bot && !settings.bot_visits {
        return out;
    }
    if visit.bust {
        if settings.busts_and_wins {
            out.push(Phrase::Bust);
        } else if settings.score {
            out.push(Phrase::Score(0));
        }
    } else if settings.score {
        out.push(score_phrase(visit.points));
    }
    if wants_remaining(visit.remaining, settings.remaining) {
        out.push(Phrase::Remaining(visit.remaining));
    }
    out
}

fn score_phrase(points: u16) -> Phrase {
    match u8::try_from(points) {
        Ok(180) => Phrase::TonEighty,
        Ok(n) => Phrase::Score(n),
        Err(_) => Phrase::Score(u8::MAX),
    }
}

/// Whether "you require `remaining`" is called in `mode`.
pub fn wants_remaining(remaining: u16, mode: RemainingMode) -> bool {
    match mode {
        RemainingMode::Always => (MIN_REMAINING..=MAX_REMAINING).contains(&remaining),
        RemainingMode::CheckoutOnly => is_checkout(remaining),
        RemainingMode::Never => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Phrase::*;

    fn visit(points: u16, remaining: u16) -> VisitOutcome {
        VisitOutcome {
            points,
            remaining,
            bust: false,
            won: None,
            bot: false,
        }
    }

    fn with_remaining(mode: RemainingMode) -> AnnounceSettings {
        AnnounceSettings {
            remaining: mode,
            ..AnnounceSettings::default()
        }
    }

    #[test]
    fn score_then_remaining_when_always() {
        let s = with_remaining(RemainingMode::Always);
        assert_eq!(announce(&visit(60, 141), &s), [Score(60), Remaining(141)]);
        // 169 has no checkout but still has a call.
        assert_eq!(announce(&visit(100, 169), &s), [Score(100), Remaining(169)]);
        // Above 170 there is no call.
        assert_eq!(announce(&visit(60, 441), &s), [Score(60)]);
    }

    #[test]
    fn remaining_only_on_a_checkout() {
        let s = with_remaining(RemainingMode::CheckoutOnly);
        assert_eq!(announce(&visit(60, 141), &s), [Score(60), Remaining(141)]);
        assert_eq!(announce(&visit(100, 169), &s), [Score(100)]);
        assert_eq!(announce(&visit(26, 159), &s), [Score(26)]);
        assert_eq!(announce(&visit(100, 170), &s), [Score(100), Remaining(170)]);
        assert_eq!(announce(&visit(60, 2), &s), [Score(60), Remaining(2)]);
        assert_eq!(announce(&visit(60, 441), &s), [Score(60)]);
    }

    #[test]
    fn remaining_never() {
        let s = with_remaining(RemainingMode::Never);
        assert_eq!(announce(&visit(60, 141), &s), [Score(60)]);
    }

    #[test]
    fn no_score_and_maximum() {
        let s = AnnounceSettings::default();
        assert_eq!(announce(&visit(0, 301), &s), [Score(0)]);
        assert_eq!(announce(&visit(180, 321), &s), [TonEighty]);
        assert_eq!(announce(&visit(180, 141), &s), [TonEighty, Remaining(141)]);
    }

    #[test]
    fn checkout_is_game_shot() {
        let s = with_remaining(RemainingMode::Always);
        let mut v = visit(121, 0);
        v.won = Some(Win::Leg);
        assert_eq!(announce(&v, &s), [LegWon]);
        v.won = Some(Win::Set);
        assert_eq!(announce(&v, &s), [SetWon]);
        v.won = Some(Win::Match);
        assert_eq!(announce(&v, &s), [MatchWon]);
    }

    #[test]
    fn checkout_with_wins_off_calls_the_score() {
        let s = AnnounceSettings {
            busts_and_wins: false,
            ..AnnounceSettings::default()
        };
        let mut v = visit(121, 0);
        v.won = Some(Win::Leg);
        assert_eq!(announce(&v, &s), [Score(121)]);
    }

    #[test]
    fn bust_then_remaining() {
        let s = AnnounceSettings::default();
        let mut v = visit(60, 40);
        v.bust = true;
        assert_eq!(announce(&v, &s), [Bust, Remaining(40)]);
        let quiet = AnnounceSettings {
            busts_and_wins: false,
            ..s
        };
        assert_eq!(announce(&v, &quiet), [Score(0), Remaining(40)]);
        let silent = AnnounceSettings {
            busts_and_wins: false,
            score: false,
            remaining: RemainingMode::Never,
            ..s
        };
        assert!(announce(&v, &silent).is_empty());
    }

    #[test]
    fn score_off_still_calls_remaining() {
        let s = AnnounceSettings {
            score: false,
            ..AnnounceSettings::default()
        };
        assert_eq!(announce(&visit(60, 141), &s), [Remaining(141)]);
    }

    #[test]
    fn bot_visits_can_be_silenced_but_wins_are_called() {
        let s = AnnounceSettings {
            bot_visits: false,
            ..AnnounceSettings::default()
        };
        let mut v = visit(60, 141);
        v.bot = true;
        assert!(announce(&v, &s).is_empty());
        v.bust = true;
        assert!(announce(&v, &s).is_empty());
        v.bust = false;
        v.won = Some(Win::Leg);
        assert_eq!(announce(&v, &s), [LegWon]);
        // Bots are announced like humans by default.
        assert_eq!(
            announce(&visit(60, 141), &AnnounceSettings::default()),
            announce(
                &VisitOutcome {
                    bot: true,
                    ..visit(60, 141)
                },
                &AnnounceSettings::default()
            )
        );
    }
}
