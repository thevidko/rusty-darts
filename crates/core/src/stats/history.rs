//! One player's statistics across matches: filters, progress over time and
//! personal bests.
//!
//! Everything is recomputed from [`MatchState`]s (that is, from events).
//! Time comes in from outside: a period filter is a pair of timestamps.
//!
//! Which matches count: those that were closed (completed or stopped) and
//! those already won whose summary was never left. A match still being
//! played does not count until it ends.

use crate::event::{Game, MatchId, PlayerId, PlayerKind, Timestamp};
use crate::x01::MatchState;

use super::{MatchSummary, OpponentFilter, Opponents, PlayerTotals, Ratio, three_dart_average};

/// Which matches to include.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatsFilter {
    /// Matches started at or after this time.
    pub since: Option<Timestamp>,
    /// Matches started before this time.
    pub until: Option<Timestamp>,
    /// X01 starting score (301, 501, 701); `None` for every game.
    pub start: Option<u16>,
    pub opponents: OpponentFilter,
}

impl Default for StatsFilter {
    fn default() -> Self {
        Self {
            since: None,
            until: None,
            start: None,
            opponents: OpponentFilter::Any,
        }
    }
}

/// How a match ended for one player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchOutcome {
    Won,
    Lost,
    /// Stopped before anyone won.
    Stopped,
    /// Played alone to the end.
    Finished,
}

/// One match of a player's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchEntry {
    pub match_id: MatchId,
    /// Time of `MatchStarted`.
    pub started: Timestamp,
    /// X01 starting score.
    pub start: u16,
    /// The player's index in the match.
    pub index: usize,
    pub kind: PlayerKind,
    pub opponents: Opponents,
    pub outcome: MatchOutcome,
    pub totals: PlayerTotals,
}

impl MatchEntry {
    /// True when at least one leg of the match was finished, so its average
    /// stands for real play (a match stopped after one visit does not).
    pub fn has_finished_leg(&self) -> bool {
        self.totals.legs.played() > 0 || self.totals.legs_finished > 0
    }
}

/// True for a match whose statistics count (see the module docs).
pub fn counts_for_statistics(state: &MatchState) -> bool {
    state.closed().is_some() || state.winner().is_some()
}

/// One player's matches that pass a filter, oldest first, with their
/// combined totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerHistory {
    pub player: PlayerId,
    pub matches: Vec<MatchEntry>,
    /// All of `matches` merged from raw totals.
    pub totals: PlayerTotals,
}

impl PlayerHistory {
    /// Collects `player`'s part of every counting match in `states` that
    /// passes `filter`. Matches the player did not take part in are skipped,
    /// so a bot's numbers never reach a human's history. Sorted by start
    /// time; equal times keep the input order.
    pub fn build<'a>(
        player: PlayerId,
        states: impl IntoIterator<Item = &'a MatchState>,
        filter: &StatsFilter,
    ) -> Self {
        let mut matches = Vec::new();
        for state in states {
            if !counts_for_statistics(state) {
                continue;
            }
            let started = state.events()[0].timestamp;
            let Game::X01 { start } = state.config().game;
            if filter.since.is_some_and(|t| started < t)
                || filter.until.is_some_and(|t| started >= t)
                || filter.start.is_some_and(|s| s != start)
            {
                continue;
            }
            let summary = MatchSummary::of(state);
            for p in summary.players {
                if p.player != player || !filter.opponents.accepts(p.opponents) {
                    continue;
                }
                let outcome = match state.winner() {
                    Some(w) if p.opponents == Opponents::None => {
                        debug_assert_eq!(w, p.index);
                        MatchOutcome::Finished
                    }
                    Some(w) if w == p.index => MatchOutcome::Won,
                    Some(_) => MatchOutcome::Lost,
                    None => MatchOutcome::Stopped,
                };
                matches.push(MatchEntry {
                    match_id: state.match_id(),
                    started,
                    start,
                    index: p.index,
                    kind: p.kind,
                    opponents: p.opponents,
                    outcome,
                    totals: p.totals,
                });
            }
        }
        matches.sort_by_key(|m| m.started);
        let mut totals = PlayerTotals::default();
        for m in &matches {
            totals.merge(&m.totals);
        }
        Self {
            player,
            matches,
            totals,
        }
    }

    /// Per match: its own average, first 9 and checkout %, and the same
    /// over the last `window` matches up to and including it (fewer at the
    /// start). Rolling values come from summed raw totals, never from
    /// averaging the per-match values.
    pub fn progress(&self, window: usize) -> Vec<ProgressPoint> {
        let window = window.max(1);
        (0..self.matches.len())
            .map(|i| {
                let m = &self.matches[i];
                let mut rolling = PlayerTotals::default();
                for earlier in &self.matches[(i + 1).saturating_sub(window)..=i] {
                    rolling.merge(&earlier.totals);
                }
                ProgressPoint {
                    match_id: m.match_id,
                    started: m.started,
                    average: m.totals.three_dart_average(),
                    first9: m.totals.first9_average(),
                    checkout: m.totals.checkout_percentage(),
                    rolling_average: rolling.three_dart_average(),
                    rolling_first9: rolling.first9_average(),
                    rolling_checkout: rolling.checkout_percentage(),
                }
            })
            .collect()
    }

    /// Best values over the history. Ties go to the earliest match, when
    /// the best was first reached.
    pub fn bests(&self) -> PersonalBests {
        let mut b = PersonalBests::default();
        for m in &self.matches {
            let t = &m.totals;
            fn at<T>(m: &MatchEntry, value: T) -> Best<T> {
                Best {
                    value,
                    match_id: m.match_id,
                    started: m.started,
                }
            }
            if m.has_finished_leg()
                && let Some(avg) = three_dart_average(t.points, t.darts)
                && b.average.is_none_or(|best| avg > best.value)
            {
                b.average = Some(at(m, avg));
            }
            if let Some(leg) = t.best_leg
                && b.best_leg.is_none_or(|best| leg < best.value)
            {
                b.best_leg = Some(at(m, leg));
            }
            if let Some(c) = t.highest_checkout
                && b.highest_checkout.is_none_or(|best| c > best.value)
            {
                b.highest_checkout = Some(at(m, c));
            }
            if t.scores_180 > 0 && b.most_180s.is_none_or(|best| t.scores_180 > best.value) {
                b.most_180s = Some(at(m, t.scores_180));
            }
        }
        b
    }
}

/// One match on the progress chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressPoint {
    pub match_id: MatchId,
    pub started: Timestamp,
    pub average: Option<f64>,
    pub first9: Option<f64>,
    pub checkout: Ratio,
    pub rolling_average: Option<f64>,
    pub rolling_first9: Option<f64>,
    pub rolling_checkout: Ratio,
}

/// A best value and the match it came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Best<T> {
    pub value: T,
    pub match_id: MatchId,
    pub started: Timestamp,
}

/// Personal bests. `None` when nothing qualifies yet.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PersonalBests {
    /// Highest 3-dart average in a match with at least one finished leg.
    pub average: Option<Best<f64>>,
    /// Fewest darts in a won leg.
    pub best_leg: Option<Best<u32>>,
    pub highest_checkout: Option<Best<u16>>,
    /// Most 180s in one match (at least one).
    pub most_180s: Option<Best<u32>>,
}
