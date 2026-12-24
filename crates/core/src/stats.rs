//! Statistics, recomputed from a match's visits.
//!
//! The definitions follow the project brief and are binding:
//!
//! - **3-dart average**: valid points / darts × 3. A bust scores 0 and counts
//!   as 3 darts, however many were thrown. A checkout counts the darts it
//!   actually took.
//! - **First 9 average**: the same over each player's first three visits of
//!   every leg (9 darts, a bust counting 3). A shorter leg counts in full.
//! - **Checkout %**: doubles hit to win legs / darts thrown at a double. See
//!   [`PlayerTotals::checkout_percentage`] for how unknown counts are handled.
//! - **Score bands** ([`ScoreBand`]): 180, 140–179, 100–139 and 60–99, over
//!   visits that did not bust. Checkout visits count too.
//! - **Best leg / darts per leg**: darts the winner threw in a won leg (busts
//!   counting 3); darts per leg is the mean over won legs, from raw totals.
//!
//! Everything is kept as raw counts in [`PlayerTotals`], which can be built
//! for one match and [merged](PlayerTotals::merge) across matches, so an
//! average is never an average of averages. Totals belong to one player;
//! bots get their own totals and are never mixed into a human's.

use std::collections::BTreeMap;
use std::fmt;

use crate::dart::{BOARD_ORDER, Dart};
use crate::event::{MatchEnd, PlayerId, PlayerKind};
use crate::totals;
use crate::x01::{Leg, LegVisit, MatchState, darts_at_double_range};

pub mod history;

#[cfg(test)]
mod tests;

/// A count out of a total, such as doubles hit out of darts at a double.
///
/// Displays as `"33% (4/12)"`, or `"—"` when the total is 0, so a percentage
/// is always shown with its counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Ratio {
    pub hit: u32,
    pub of: u32,
}

impl Ratio {
    pub const fn new(hit: u32, of: u32) -> Self {
        Self { hit, of }
    }

    /// `hit / of`, or `None` when `of` is 0.
    pub fn fraction(self) -> Option<f64> {
        (self.of > 0).then(|| f64::from(self.hit) / f64::from(self.of))
    }

    /// The fraction as a percentage (0–100), or `None` when `of` is 0.
    pub fn percent(self) -> Option<f64> {
        self.fraction().map(|f| f * 100.0)
    }
}

impl std::ops::AddAssign for Ratio {
    fn add_assign(&mut self, other: Self) {
        self.hit += other.hit;
        self.of += other.of;
    }
}

impl fmt::Display for Ratio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.percent() {
            // Round half away from zero: 12.5% shows as 13%.
            Some(p) => write!(f, "{}% ({}/{})", p.round(), self.hit, self.of),
            None => f.write_str("—"),
        }
    }
}

/// Wins and losses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Record {
    pub won: u32,
    pub lost: u32,
}

impl Record {
    pub fn played(self) -> u32 {
        self.won + self.lost
    }

    /// Win share, shown as e.g. `"60% (3/5)"`.
    pub fn win_ratio(self) -> Ratio {
        Ratio::new(self.won, self.played())
    }

    fn merge(&mut self, other: Self) {
        self.won += other.won;
        self.lost += other.lost;
    }
}

/// Score bands for visit counts. They do not overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScoreBand {
    /// 60–99.
    Sixty,
    /// 100–139.
    Ton,
    /// 140–179.
    TonForty,
    /// 180.
    OneEighty,
}

impl ScoreBand {
    /// The band of a visit that scored `points` (and did not bust).
    pub fn of(points: u16) -> Option<Self> {
        match points {
            180.. => Some(Self::OneEighty),
            140..=179 => Some(Self::TonForty),
            100..=139 => Some(Self::Ton),
            60..=99 => Some(Self::Sixty),
            _ => None,
        }
    }
}

/// Darts a visit counts for averages: 3 for a bust, otherwise the darts
/// thrown.
pub fn counted_darts(visit: &LegVisit) -> u32 {
    if visit.visit.bust {
        3
    } else {
        u32::from(visit.visit.darts_thrown)
    }
}

/// `points / darts × 3`, or `None` when no darts were thrown.
pub fn three_dart_average(points: u32, darts: u32) -> Option<f64> {
    (darts > 0).then(|| f64::from(points) * 3.0 / f64::from(darts))
}

/// Statistics that need individual darts. Only visits entered dart by dart
/// contribute; total-entry visits leave this empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DartTotals {
    /// Darts entered individually (misses included, every dart of a bust).
    pub darts: u32,
    /// Trebles hit, any number.
    pub trebles: u32,
    /// Hits per exact segment and ring (`T20`, `S20`, `BULL`, `MISS`, …).
    pub hits: BTreeMap<Dart, u32>,
    /// Per double (`D1`–`D20`, `BULL`): hits out of attempts. A dart is an
    /// attempt at double D when the score before it was a one-dart finish on
    /// D ([`Dart::finishing_double`]); it succeeds only if it hit D.
    pub doubles: BTreeMap<Dart, Ratio>,
}

impl DartTotals {
    /// Trebles hit out of all individually entered darts.
    pub fn treble_rate(&self) -> Ratio {
        Ratio::new(self.trebles, self.darts)
    }

    /// Hits per segment number regardless of ring, most first (ties by
    /// number). The bull (outer and inner) is segment 25. Misses are left out.
    pub fn most_hit_segments(&self) -> Vec<(u8, u32)> {
        let mut by_segment: BTreeMap<u8, u32> = BTreeMap::new();
        for (dart, &n) in &self.hits {
            let segment = match *dart {
                Dart::Miss => continue,
                Dart::Single(s) | Dart::Double(s) | Dart::Treble(s) => s,
                Dart::OuterBull | Dart::Bull => 25,
            };
            *by_segment.entry(segment).or_default() += n;
        }
        let mut list: Vec<(u8, u32)> = by_segment.into_iter().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        list
    }

    /// Hits per segment and ring, in board order (20, 1, 18, … clockwise
    /// from the top) and then the bull as segment 25, whose outer bull
    /// counts as its single and the inner bull as its double. Every segment
    /// is listed, hit or not, so the map can be drawn as a board.
    pub fn hit_map(&self) -> Vec<SegmentHits> {
        let hits = |d: Dart| self.hits.get(&d).copied().unwrap_or(0);
        let mut map: Vec<SegmentHits> = BOARD_ORDER
            .iter()
            .map(|&n| SegmentHits {
                segment: n,
                single: hits(Dart::Single(n)),
                double: hits(Dart::Double(n)),
                treble: hits(Dart::Treble(n)),
            })
            .collect();
        map.push(SegmentHits {
            segment: 25,
            single: hits(Dart::OuterBull),
            double: hits(Dart::Bull),
            treble: 0,
        });
        map
    }

    /// Darts that missed the scoring area.
    pub fn misses(&self) -> u32 {
        self.hits.get(&Dart::Miss).copied().unwrap_or(0)
    }

    /// True when any dart was entered individually, so the dart-only
    /// statistics have something to show.
    pub fn has_data(&self) -> bool {
        self.darts > 0
    }

    /// Adds the darts of one visit thrown from `remaining`.
    fn add_visit(&mut self, remaining: u16, darts: &[Dart]) {
        let mut left = remaining;
        for &dart in darts {
            self.darts += 1;
            if matches!(dart, Dart::Treble(_)) {
                self.trebles += 1;
            }
            *self.hits.entry(dart).or_default() += 1;
            if let Some(target) = Dart::finishing_double(left) {
                *self.doubles.entry(target).or_default() +=
                    Ratio::new(u32::from(dart == target), 1);
            }
            left = left.saturating_sub(dart.points());
        }
    }

    fn merge(&mut self, other: &Self) {
        self.darts += other.darts;
        self.trebles += other.trebles;
        for (dart, n) in &other.hits {
            *self.hits.entry(*dart).or_default() += n;
        }
        for (dart, r) in &other.doubles {
            *self.doubles.entry(*dart).or_default() += *r;
        }
    }
}

/// Hits on one segment of the board, by ring. For the bull (segment 25)
/// `single` is the outer bull and `double` the inner bull.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SegmentHits {
    pub segment: u8,
    pub single: u32,
    pub double: u32,
    pub treble: u32,
}

impl SegmentHits {
    pub fn total(&self) -> u32 {
        self.single + self.double + self.treble
    }
}

/// Raw totals for one player, over one match or many merged.
///
/// All fields are sums, minimums or maximums, so merging is exact and every
/// rate is computed from the merged raw numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerTotals {
    pub matches_played: u32,
    /// Visits that count (voided visits are never included).
    pub visits: u32,
    /// Valid points: busts score 0.
    pub points: u32,
    /// Counted darts: a bust counts 3.
    pub darts: u32,
    pub first9_points: u32,
    pub first9_darts: u32,
    /// Doubles hit to win legs out of darts at a double, over legs where the
    /// darts at a double are fully known.
    pub checkout: Ratio,
    /// Legs left out of `checkout` because a visit's darts at a double were
    /// unknown.
    pub checkout_unknown_legs: u32,
    /// Legs that count towards `checkout` (all darts at a double known).
    pub checkout_known_legs: u32,
    /// Checkouts out of visits that started on a score finishable in one
    /// visit. Needs no darts-at-double data, so it is always available.
    pub checkout_chances: Ratio,
    /// Legs finished by this player (= legs won, solo legs included).
    pub checkouts: u32,
    /// Highest remaining score finished in one visit.
    pub highest_checkout: Option<u16>,
    pub checkouts_100_plus: u32,
    pub scores_180: u32,
    /// Visits of 140–179.
    pub scores_140_plus: u32,
    /// Visits of 100–139.
    pub scores_100_plus: u32,
    /// Visits of 60–99.
    pub scores_60_plus: u32,
    pub busts: u32,
    /// Legs won, solo legs included; the basis of best leg and darts per leg.
    pub legs_finished: u32,
    /// Counted darts thrown in `legs_finished`.
    pub legs_finished_darts: u32,
    /// Fewest counted darts in a won leg.
    pub best_leg: Option<u32>,
    /// Legs won and lost against others. Solo matches add nothing.
    pub legs: Record,
    /// Finished matches won and lost against others. Solo and abandoned
    /// matches add nothing.
    pub matches: Record,
    /// Matches stopped before anyone won (solo ones included).
    pub matches_abandoned: u32,
    /// Legs won when the opponent started, out of finished legs the opponent
    /// started. Two-player matches only; otherwise nothing is added.
    pub breaks: Ratio,
    pub dart_detail: DartTotals,
}

impl PlayerTotals {
    /// Totals for the player at index `player` in one match, finished or
    /// not.
    pub fn from_match(state: &MatchState, player: usize) -> Self {
        let players = state.config().players.len();
        let mut t = Self {
            matches_played: 1,
            ..Self::default()
        };
        for leg in state.legs() {
            t.add_leg(leg, player, players);
        }
        if players >= 2
            && let Some(winner) = state.winner()
        {
            if winner == player {
                t.matches.won += 1;
            } else {
                t.matches.lost += 1;
            }
        }
        if state.closed() == Some(MatchEnd::Abandoned) && state.winner().is_none() {
            t.matches_abandoned += 1;
        }
        t
    }

    /// Totals for the player at index `player` in one leg of a match with
    /// `players` players. `matches_played` stays 0.
    pub fn from_leg(leg: &Leg, player: usize, players: usize) -> Self {
        let mut t = Self::default();
        t.add_leg(leg, player, players);
        t
    }

    fn add_leg(&mut self, leg: &Leg, player: usize, players: usize) {
        let mine = leg.visits.iter().filter(|v| v.visit.player == player);
        let mut leg_darts = 0;
        let mut at_double = Some(0u32);
        let mut doubles_hit = 0;
        for (i, v) in mine.enumerate() {
            let darts = counted_darts(v);
            leg_darts += darts;
            self.visits += 1;
            self.points += u32::from(v.scored);
            self.darts += darts;
            if i < 3 {
                self.first9_points += u32::from(v.scored);
                self.first9_darts += darts;
            }
            if v.visit.bust {
                self.busts += 1;
            } else {
                match ScoreBand::of(v.scored) {
                    Some(ScoreBand::OneEighty) => self.scores_180 += 1,
                    Some(ScoreBand::TonForty) => self.scores_140_plus += 1,
                    Some(ScoreBand::Ton) => self.scores_100_plus += 1,
                    Some(ScoreBand::Sixty) => self.scores_60_plus += 1,
                    None => {}
                }
            }
            if totals::is_checkout(v.remaining_before) {
                self.checkout_chances += Ratio::new(u32::from(v.checkout), 1);
            }
            if v.checkout {
                doubles_hit += 1;
                self.checkouts += 1;
                self.highest_checkout = self.highest_checkout.max(Some(v.remaining_before));
                if v.remaining_before >= 100 {
                    self.checkouts_100_plus += 1;
                }
            }
            at_double = at_double
                .zip(known_darts_at_double(v))
                .map(|(sum, k)| sum + u32::from(k));
            if let Some(darts) = &v.visit.darts {
                self.dart_detail.add_visit(v.remaining_before, darts);
            }
        }
        match at_double {
            Some(attempts) => {
                self.checkout += Ratio::new(doubles_hit, attempts);
                self.checkout_known_legs += 1;
            }
            None => self.checkout_unknown_legs += 1,
        }

        let Some(winner) = leg.winner else { return };
        let won = winner == player;
        if won {
            self.legs_finished += 1;
            self.legs_finished_darts += leg_darts;
            self.best_leg = Some(self.best_leg.map_or(leg_darts, |b| b.min(leg_darts)));
        }
        if players >= 2 {
            if won {
                self.legs.won += 1;
            } else {
                self.legs.lost += 1;
            }
        }
        if players == 2 && leg.starter != player {
            self.breaks += Ratio::new(u32::from(won), 1);
        }
    }

    /// Adds another set of totals for the same player.
    pub fn merge(&mut self, other: &Self) {
        self.matches_played += other.matches_played;
        self.visits += other.visits;
        self.points += other.points;
        self.darts += other.darts;
        self.first9_points += other.first9_points;
        self.first9_darts += other.first9_darts;
        self.checkout += other.checkout;
        self.checkout_unknown_legs += other.checkout_unknown_legs;
        self.checkout_known_legs += other.checkout_known_legs;
        self.checkout_chances += other.checkout_chances;
        self.checkouts += other.checkouts;
        self.highest_checkout = self.highest_checkout.max(other.highest_checkout);
        self.checkouts_100_plus += other.checkouts_100_plus;
        self.scores_180 += other.scores_180;
        self.scores_140_plus += other.scores_140_plus;
        self.scores_100_plus += other.scores_100_plus;
        self.scores_60_plus += other.scores_60_plus;
        self.busts += other.busts;
        self.legs_finished += other.legs_finished;
        self.legs_finished_darts += other.legs_finished_darts;
        self.best_leg = match (self.best_leg, other.best_leg) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.legs.merge(other.legs);
        self.matches.merge(other.matches);
        self.matches_abandoned += other.matches_abandoned;
        self.breaks += other.breaks;
        self.dart_detail.merge(&other.dart_detail);
    }

    pub fn three_dart_average(&self) -> Option<f64> {
        three_dart_average(self.points, self.darts)
    }

    pub fn first9_average(&self) -> Option<f64> {
        three_dart_average(self.first9_points, self.first9_darts)
    }

    /// Doubles hit to win legs / darts thrown at a double.
    ///
    /// A visit's darts at a double are known when they were entered, when
    /// the darts were entered one by one, or when the rules fix the number
    /// (see `known_darts_at_double`). A leg counts for a player only if
    /// every one of their visits in it is known; otherwise the whole leg is
    /// left out (counted in `checkout_unknown_legs`). Counting the known
    /// checkout dart alone would inflate the rate, because the misses before
    /// it are exactly what is unknown. With no known leg the ratio is 0/0 and
    /// displays "—", as when double prompts are turned off.
    pub fn checkout_percentage(&self) -> Ratio {
        self.checkout
    }

    /// How much of the play `checkout_percentage` is based on: legs with
    /// complete darts-at-double data out of all legs played. Show it beside
    /// the percentage when not every leg is covered, e.g. "from 8 of 10
    /// legs".
    pub fn checkout_coverage(&self) -> Ratio {
        Ratio::new(
            self.checkout_known_legs,
            self.checkout_known_legs + self.checkout_unknown_legs,
        )
    }

    /// Checkouts per visit that began on a finishable score. Shown in place
    /// of the checkout percentage when darts at a double are unknown (double
    /// prompts off), labelled as checkout chances.
    pub fn checkout_chances(&self) -> Ratio {
        self.checkout_chances
    }

    /// Mean counted darts over won legs.
    pub fn darts_per_leg(&self) -> Option<f64> {
        (self.legs_finished > 0)
            .then(|| f64::from(self.legs_finished_darts) / f64::from(self.legs_finished))
    }

    /// Busts out of visits.
    pub fn bust_rate(&self) -> Ratio {
        Ratio::new(self.busts, self.visits)
    }
}

/// Darts thrown at a double in a visit, if known.
///
/// In order: the entered count; the count along individually entered darts
/// (every dart thrown while the score was a one-dart finish, the usual
/// convention); otherwise the number the rules fix for a total, when only
/// one value is possible (e.g. 0 for a visit that never reached a one-dart
/// finish, 1 for a 170 checkout). Anything else is unknown.
fn known_darts_at_double(v: &LegVisit) -> Option<u8> {
    if let Some(k) = v.visit.darts_at_double {
        return Some(k);
    }
    if let Some(darts) = &v.visit.darts {
        let mut left = v.remaining_before;
        let mut n = 0;
        for d in darts {
            if Dart::finishing_double(left).is_some() {
                n += 1;
            }
            left = left.saturating_sub(d.points());
        }
        return Some(n);
    }
    let range = darts_at_double_range(
        v.remaining_before,
        v.visit.points,
        v.visit.darts_thrown,
        v.visit.bust,
    );
    (range.start() == range.end()).then(|| *range.start())
}

/// Who a player faced in a match, for filtering statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Opponents {
    /// Played alone.
    None,
    Humans,
    Bots,
    /// Both humans and bots.
    Mixed,
}

/// Which matches to include when combining totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpponentFilter {
    Any,
    /// Only human opponents.
    Humans,
    /// Only bot opponents.
    Bots,
    /// Practice alone.
    Solo,
}

impl OpponentFilter {
    pub fn accepts(self, opponents: Opponents) -> bool {
        match self {
            Self::Any => true,
            Self::Humans => opponents == Opponents::Humans,
            Self::Bots => opponents == Opponents::Bots,
            Self::Solo => opponents == Opponents::None,
        }
    }
}

/// One player's part of a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerMatchStats {
    pub player: PlayerId,
    /// Index in the match's players.
    pub index: usize,
    pub kind: PlayerKind,
    pub opponents: Opponents,
    pub totals: PlayerTotals,
}

/// Combines one player's totals across matches whose opponents pass
/// `filter`. Entries of other players, bots included, are skipped, so a
/// bot's numbers never end up in a human's totals.
pub fn totals_for<'a>(
    player: PlayerId,
    matches: impl IntoIterator<Item = &'a PlayerMatchStats>,
    filter: OpponentFilter,
) -> PlayerTotals {
    let mut total = PlayerTotals::default();
    for m in matches {
        if m.player == player && filter.accepts(m.opponents) {
            total.merge(&m.totals);
        }
    }
    total
}

/// One player's numbers in one leg.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LegPlayer {
    pub points: u32,
    /// Counted darts (a bust counts 3).
    pub darts: u32,
}

impl LegPlayer {
    pub fn average(&self) -> Option<f64> {
        three_dart_average(self.points, self.darts)
    }
}

/// One leg of a match summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegSummary {
    /// 0-based leg number in the match.
    pub number: u16,
    /// 0-based set number (0 without sets).
    pub set: u16,
    pub starter: usize,
    pub winner: Option<usize>,
    /// Score the winner checked out from.
    pub checkout: Option<u16>,
    /// Indexed like the match's players.
    pub players: Vec<LegPlayer>,
}

/// Player comparison and leg-by-leg progress after (or during) a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchSummary {
    pub winner: Option<usize>,
    /// Indexed like the match's players.
    pub players: Vec<PlayerMatchStats>,
    /// Legs with at least one visit.
    pub legs: Vec<LegSummary>,
}

impl MatchSummary {
    pub fn of(state: &MatchState) -> Self {
        let entries = &state.config().players;
        let players = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let others = entries
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != index)
                    .map(|(_, e)| e.kind);
                PlayerMatchStats {
                    player: entry.id,
                    index,
                    kind: entry.kind,
                    opponents: opponents(others),
                    totals: PlayerTotals::from_match(state, index),
                }
            })
            .collect();
        let legs = state
            .legs()
            .iter()
            .filter(|leg| !leg.visits.is_empty())
            .map(|leg| {
                let mut per_player = vec![LegPlayer::default(); entries.len()];
                for v in &leg.visits {
                    let p = &mut per_player[v.visit.player];
                    p.points += u32::from(v.scored);
                    p.darts += counted_darts(v);
                }
                LegSummary {
                    number: leg.number,
                    set: leg.set,
                    starter: leg.starter,
                    winner: leg.winner,
                    checkout: leg
                        .visits
                        .iter()
                        .find(|v| v.checkout)
                        .map(|v| v.remaining_before),
                    players: per_player,
                }
            })
            .collect();
        Self {
            winner: state.winner(),
            players,
            legs,
        }
    }
}

fn opponents(kinds: impl Iterator<Item = PlayerKind>) -> Opponents {
    let (mut humans, mut bots) = (false, false);
    for kind in kinds {
        match kind {
            PlayerKind::Human => humans = true,
            PlayerKind::Bot { .. } => bots = true,
        }
    }
    match (humans, bots) {
        (false, false) => Opponents::None,
        (true, false) => Opponents::Humans,
        (false, true) => Opponents::Bots,
        (true, true) => Opponents::Mixed,
    }
}

/// The last visit of a player, for the game screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastVisit {
    /// Points that counted: 0 for a bust.
    pub scored: u16,
    pub bust: bool,
    pub darts_thrown: u8,
    pub checkout: bool,
}

/// Cheap numbers shown during play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveStats {
    pub match_average: Option<f64>,
    /// Average in the current leg.
    pub leg_average: Option<f64>,
    /// Last visit in the match, possibly in an earlier leg.
    pub last_visit: Option<LastVisit>,
    /// Counted darts (a bust counts 3) in the current leg.
    pub leg_darts: u32,
    pub match_darts: u32,
}

impl LiveStats {
    pub fn of(state: &MatchState, player: usize) -> Self {
        let sum = |visits: &mut dyn Iterator<Item = &LegVisit>| {
            visits
                .filter(|v| v.visit.player == player)
                .fold((0u32, 0u32), |(p, d), v| {
                    (p + u32::from(v.scored), d + counted_darts(v))
                })
        };
        let (match_points, match_darts) = sum(&mut state.live_visits());
        let (leg_points, leg_darts) = sum(&mut state.current_leg().visits.iter());
        let last_visit = state
            .live_visits()
            .filter(|v| v.visit.player == player)
            .last()
            .map(|v| LastVisit {
                scored: v.scored,
                bust: v.visit.bust,
                darts_thrown: v.visit.darts_thrown,
                checkout: v.checkout,
            });
        Self {
            match_average: three_dart_average(match_points, match_darts),
            leg_average: three_dart_average(leg_points, leg_darts),
            last_visit,
            leg_darts,
            match_darts,
        }
    }
}
