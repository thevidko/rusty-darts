//! X01 rules: straight in, double out, legs and optional sets.
//!
//! [`MatchState`] is always the result of replaying the match's events, so
//! the same events give the same state. [`MatchState::apply`] checks a new
//! event against the rules and refuses it, leaving the state unchanged, if it
//! does not fit.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::{Mutex, OnceLock};

use crate::dart::Dart;
use crate::event::{
    Event, EventId, EventKind, FORMAT_VERSION, Game, MatchConfig, MatchEnd, MatchId, PlayerKind,
    Visit, X01_STARTS,
};
use crate::totals;

pub use crate::checkout::min_darts_to_finish;

/// Why an event was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    NoMatchStarted,
    AlreadyStarted,
    WrongMatch,
    /// Events must be numbered 0, 1, 2, … without gaps.
    WrongSequence {
        expected: u64,
        got: u64,
    },
    UnsupportedVersion(u16),
    InvalidConfig(&'static str),
    MatchClosed,
    /// The match has a winner; only undo or closing it is possible.
    MatchOver,
    NotPlayersTurn {
        expected: usize,
        got: usize,
    },
    InvalidVisit(&'static str),
    /// The total cannot be scored with the darts thrown.
    ImpossibleTotal(u16),
    /// Not a bust by the rules, but marked as one (or the other way round).
    BustMismatch,
    UnknownVisit(EventId),
    AlreadyVoided(EventId),
    /// Voiding this visit would break later visits; undo those first.
    VoidBreaksLaterVisits(EventId),
    NothingToEnd,
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RuleError {}

/// A visit as it counts in a leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegVisit {
    pub event: EventId,
    pub visit: Visit,
    pub remaining_before: u16,
    pub remaining_after: u16,
    /// Points that count: 0 for a bust.
    pub scored: u16,
    pub checkout: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leg {
    /// 0-based set number (always 0 without sets).
    pub set: u16,
    /// 0-based leg number within the set.
    pub leg_in_set: u16,
    /// 0-based leg number in the whole match.
    pub number: u16,
    pub starter: usize,
    pub visits: Vec<LegVisit>,
    pub winner: Option<usize>,
}

impl Leg {
    /// Remaining score of `player` in this leg.
    pub fn remaining(&self, player: usize, start: u16) -> u16 {
        self.visits
            .iter()
            .rev()
            .find(|v| v.visit.player == player)
            .map_or(start, |v| v.remaining_after)
    }
}

/// The state of a match, recomputed from its events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchState {
    match_id: MatchId,
    config: MatchConfig,
    events: Vec<Event>,
    legs: Vec<Leg>,
    legs_won_in_set: Vec<u8>,
    sets_won: Vec<u8>,
    winner: Option<usize>,
    closed: Option<MatchEnd>,
}

impl MatchState {
    /// Replays `events` from `MatchStarted` on.
    pub fn replay(events: &[Event]) -> Result<Self, RuleError> {
        let (first, rest) = events.split_first().ok_or(RuleError::NoMatchStarted)?;
        let mut state = Self::start(first)?;
        for event in rest {
            state.apply(event)?;
        }
        Ok(state)
    }

    /// Creates the state from a `MatchStarted` event.
    pub fn start(event: &Event) -> Result<Self, RuleError> {
        check_version(event)?;
        if event.seq != 0 {
            return Err(RuleError::WrongSequence {
                expected: 0,
                got: event.seq,
            });
        }
        let EventKind::MatchStarted(config) = &event.kind else {
            return Err(RuleError::NoMatchStarted);
        };
        validate_config(config)?;
        let n = config.players.len();
        let mut state = Self {
            match_id: event.match_id,
            config: config.clone(),
            events: vec![event.clone()],
            legs: Vec::new(),
            legs_won_in_set: vec![0; n],
            sets_won: vec![0; n],
            winner: None,
            closed: None,
        };
        state.open_leg();
        Ok(state)
    }

    /// Checks `event` and adds it. On error the state is unchanged.
    pub fn apply(&mut self, event: &Event) -> Result<(), RuleError> {
        check_version(event)?;
        if event.match_id != self.match_id {
            return Err(RuleError::WrongMatch);
        }
        let expected = self.events.len() as u64;
        if event.seq != expected {
            return Err(RuleError::WrongSequence {
                expected,
                got: event.seq,
            });
        }
        if self.closed.is_some() {
            return Err(RuleError::MatchClosed);
        }
        match &event.kind {
            EventKind::MatchStarted(_) => return Err(RuleError::AlreadyStarted),
            EventKind::VisitRecorded(visit) => {
                if self.winner.is_some() {
                    return Err(RuleError::MatchOver);
                }
                self.record(event.id, visit)?;
            }
            EventKind::VisitVoided { visit } => {
                let mut rebuilt = self.rebuild_without(*visit)?;
                rebuilt.events.push(event.clone());
                *self = rebuilt;
                return Ok(());
            }
            EventKind::MatchEnded(end) => {
                match end {
                    MatchEnd::Completed if self.winner.is_none() => {
                        return Err(RuleError::NothingToEnd);
                    }
                    MatchEnd::Abandoned if self.winner.is_some() => {
                        return Err(RuleError::MatchOver);
                    }
                    _ => {}
                }
                self.closed = Some(*end);
            }
        }
        self.events.push(event.clone());
        Ok(())
    }

    /// Checks `event` without adding it.
    pub fn check(&self, event: &Event) -> Result<(), RuleError> {
        self.clone().apply(event)
    }

    pub fn match_id(&self) -> MatchId {
        self.match_id
    }

    pub fn config(&self) -> &MatchConfig {
        &self.config
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The starting score.
    pub fn start_score(&self) -> u16 {
        match self.config.game {
            Game::X01 { start } => start,
        }
    }

    /// All legs, the current one last.
    pub fn legs(&self) -> &[Leg] {
        &self.legs
    }

    pub fn current_leg(&self) -> &Leg {
        self.legs.last().expect("a match always has a leg")
    }

    /// Remaining score of `player` in the current leg.
    pub fn remaining(&self, player: usize) -> u16 {
        self.current_leg().remaining(player, self.start_score())
    }

    /// Whose turn it is, or `None` once the match has a winner.
    pub fn current_player(&self) -> Option<usize> {
        if self.winner.is_some() {
            return None;
        }
        let leg = self.current_leg();
        let n = self.config.players.len();
        Some((leg.starter + leg.visits.len()) % n)
    }

    pub fn legs_won_in_set(&self) -> &[u8] {
        &self.legs_won_in_set
    }

    pub fn sets_won(&self) -> &[u8] {
        &self.sets_won
    }

    pub fn winner(&self) -> Option<usize> {
        self.winner
    }

    pub fn closed(&self) -> Option<MatchEnd> {
        self.closed
    }

    /// Visit events that count (not voided), oldest first.
    pub fn live_visits(&self) -> impl Iterator<Item = &LegVisit> {
        self.legs.iter().flat_map(|l| l.visits.iter())
    }

    /// The visits "undo" voids: the last human visit and every bot visit
    /// after it, newest first so each void is valid in turn. With no human
    /// visit, the last bot visit alone.
    pub fn undo_targets(&self) -> Vec<EventId> {
        let visits: Vec<&LegVisit> = self.live_visits().collect();
        let is_human =
            |v: &LegVisit| matches!(self.config.players[v.visit.player].kind, PlayerKind::Human);
        let mut targets = Vec::new();
        for v in visits.iter().rev() {
            targets.push(v.event);
            if is_human(v) {
                return targets;
            }
        }
        // Only bots have thrown: undo just the latest visit.
        targets.truncate(1);
        targets
    }

    fn record(&mut self, id: EventId, visit: &Visit) -> Result<(), RuleError> {
        let expected = self.current_player().ok_or(RuleError::MatchOver)?;
        if visit.player != expected {
            return Err(RuleError::NotPlayersTurn {
                expected,
                got: visit.player,
            });
        }
        let start = self.start_score();
        let remaining = self.current_leg().remaining(visit.player, start);
        let outcome = judge_visit(remaining, visit)?;
        let leg = self.legs.last_mut().expect("a match always has a leg");
        leg.visits.push(LegVisit {
            event: id,
            visit: visit.clone(),
            remaining_before: remaining,
            remaining_after: outcome.remaining_after,
            scored: outcome.scored,
            checkout: outcome.checkout,
        });
        if outcome.checkout {
            self.win_leg(visit.player);
        }
        Ok(())
    }

    fn win_leg(&mut self, player: usize) {
        let leg = self.legs.last_mut().expect("a match always has a leg");
        leg.winner = Some(player);
        self.legs_won_in_set[player] += 1;
        let format = self.config.format;
        if self.legs_won_in_set[player] < format.legs_to_win {
            self.open_leg();
            return;
        }
        match format.sets_to_win {
            None => self.winner = Some(player),
            Some(sets) => {
                self.sets_won[player] += 1;
                self.legs_won_in_set.iter_mut().for_each(|l| *l = 0);
                if self.sets_won[player] >= sets {
                    self.winner = Some(player);
                } else {
                    self.open_leg();
                }
            }
        }
    }

    /// Starts the next leg. The throw alternates every leg; with sets, the
    /// first throw of each set alternates too.
    fn open_leg(&mut self) {
        let n = self.config.players.len();
        let (set, leg_in_set) = match self.legs.last() {
            None => (0, 0),
            Some(prev) => {
                let set_finished = self.config.format.sets_to_win.is_some()
                    && self.legs_won_in_set.iter().all(|&l| l == 0);
                if set_finished {
                    (prev.set + 1, 0)
                } else {
                    (prev.set, prev.leg_in_set + 1)
                }
            }
        };
        let set_starter = (self.config.first_player + usize::from(set)) % n;
        let starter = (set_starter + usize::from(leg_in_set)) % n;
        self.legs.push(Leg {
            set,
            leg_in_set,
            number: self.legs.len() as u16,
            starter,
            visits: Vec::new(),
            winner: None,
        });
    }

    /// Replays everything except visit `target`, which must be live.
    fn rebuild_without(&self, target: EventId) -> Result<Self, RuleError> {
        let mut voided: HashSet<EventId> = HashSet::new();
        let mut found = false;
        for e in &self.events {
            match &e.kind {
                EventKind::VisitVoided { visit } => {
                    voided.insert(*visit);
                }
                EventKind::VisitRecorded(_) if e.id == target => found = true,
                _ => {}
            }
        }
        if !found {
            return Err(RuleError::UnknownVisit(target));
        }
        if voided.contains(&target) {
            return Err(RuleError::AlreadyVoided(target));
        }
        voided.insert(target);
        let mut state = Self::start(&self.events[0])?;
        for e in &self.events[1..] {
            match &e.kind {
                EventKind::VisitRecorded(v) if !voided.contains(&e.id) => {
                    state
                        .record(e.id, v)
                        .map_err(|_| RuleError::VoidBreaksLaterVisits(target))?;
                }
                _ => {}
            }
            state.events.push(e.clone());
        }
        Ok(state)
    }
}

fn check_version(event: &Event) -> Result<(), RuleError> {
    if event.version == 0 || event.version > FORMAT_VERSION {
        return Err(RuleError::UnsupportedVersion(event.version));
    }
    Ok(())
}

fn validate_config(config: &MatchConfig) -> Result<(), RuleError> {
    let Game::X01 { start } = config.game;
    if !X01_STARTS.contains(&start) {
        return Err(RuleError::InvalidConfig("start must be 301, 501 or 701"));
    }
    if !(1..=8).contains(&config.players.len()) {
        return Err(RuleError::InvalidConfig("1 to 8 players"));
    }
    if config.first_player >= config.players.len() {
        return Err(RuleError::InvalidConfig("first player out of range"));
    }
    if config.format.legs_to_win == 0 || config.format.sets_to_win == Some(0) {
        return Err(RuleError::InvalidConfig(
            "legs and sets to win must be at least 1",
        ));
    }
    Ok(())
}

/// The result of a visit by the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisitOutcome {
    pub remaining_after: u16,
    pub scored: u16,
    pub checkout: bool,
}

/// Returns true if a visit of `points` from `remaining` is a bust when the
/// leg would otherwise end on a double (always assumed in total entry).
pub fn is_bust(remaining: u16, points: u16) -> bool {
    points > remaining || remaining - points == 1
}

/// Judges one visit from `remaining`. Checks the visit is consistent and
/// possible, and works out what it scores.
pub fn judge_visit(remaining: u16, visit: &Visit) -> Result<VisitOutcome, RuleError> {
    let n = visit.darts_thrown;
    if !(1..=3).contains(&n) {
        return Err(RuleError::InvalidVisit("1 to 3 darts per visit"));
    }
    if let Some(k) = visit.darts_at_double
        && k > n
    {
        return Err(RuleError::InvalidVisit(
            "more darts at a double than thrown",
        ));
    }
    let bust_outcome = VisitOutcome {
        remaining_after: remaining,
        scored: 0,
        checkout: false,
    };

    if let Some(darts) = &visit.darts {
        return judge_darts(remaining, visit, darts, bust_outcome);
    }

    let Some(points) = visit.points else {
        return if visit.bust {
            check_double_attempts(remaining, visit, Kind::Bust(None))?;
            Ok(bust_outcome)
        } else {
            Err(RuleError::InvalidVisit(
                "points are required unless the visit is a bust",
            ))
        };
    };
    if !reachable(points, n) {
        return Err(RuleError::ImpossibleTotal(points));
    }
    let bust = is_bust(remaining, points);
    if bust != visit.bust {
        return Err(RuleError::BustMismatch);
    }
    if bust {
        check_double_attempts(remaining, visit, Kind::Bust(Some(points)))?;
        return Ok(bust_outcome);
    }
    if points == remaining {
        if min_darts_to_finish(remaining).is_none_or(|min| min > n) {
            return Err(RuleError::ImpossibleTotal(points));
        }
        check_double_attempts(remaining, visit, Kind::Checkout)?;
        return Ok(VisitOutcome {
            remaining_after: 0,
            scored: points,
            checkout: true,
        });
    }
    if n != 3 {
        return Err(RuleError::InvalidVisit(
            "a visit has 3 darts unless it ends in a checkout or bust",
        ));
    }
    check_double_attempts(remaining, visit, Kind::Normal(points))?;
    Ok(VisitOutcome {
        remaining_after: remaining - points,
        scored: points,
        checkout: false,
    })
}

fn judge_darts(
    remaining: u16,
    visit: &Visit,
    darts: &[Dart],
    bust_outcome: VisitOutcome,
) -> Result<VisitOutcome, RuleError> {
    if darts.len() != usize::from(visit.darts_thrown) {
        return Err(RuleError::InvalidVisit(
            "darts_thrown differs from the darts entered",
        ));
    }
    if darts.iter().any(|d| !d.is_valid()) {
        return Err(RuleError::InvalidVisit("segment out of range"));
    }
    let total: u16 = darts.iter().map(|d| d.points()).sum();
    if visit.points.is_some_and(|p| p != total) {
        return Err(RuleError::InvalidVisit(
            "points differ from the darts entered",
        ));
    }
    let mut left = remaining;
    for (i, dart) in darts.iter().enumerate() {
        let last = i + 1 == darts.len();
        match step(left, *dart) {
            Step::Continue(r) => left = r,
            Step::Bust if last => {
                if !visit.bust {
                    return Err(RuleError::BustMismatch);
                }
                if let Some(k) = visit.darts_at_double {
                    let range = attempts_along(remaining, darts);
                    if !range.contains(&k) {
                        return Err(RuleError::InvalidVisit("darts at a double out of range"));
                    }
                }
                return Ok(bust_outcome);
            }
            Step::Checkout if last => {
                if visit.bust {
                    return Err(RuleError::BustMismatch);
                }
                if let Some(k) = visit.darts_at_double {
                    let range = attempts_along(remaining, darts);
                    if !range.contains(&k) {
                        return Err(RuleError::InvalidVisit("darts at a double out of range"));
                    }
                }
                return Ok(VisitOutcome {
                    remaining_after: 0,
                    scored: remaining,
                    checkout: true,
                });
            }
            Step::Bust | Step::Checkout => {
                return Err(RuleError::InvalidVisit(
                    "darts entered after the leg or visit ended",
                ));
            }
        }
    }
    if visit.bust {
        return Err(RuleError::BustMismatch);
    }
    if darts.len() != 3 {
        return Err(RuleError::InvalidVisit(
            "a visit has 3 darts unless it ends in a checkout or bust",
        ));
    }
    if let Some(k) = visit.darts_at_double {
        let range = attempts_along(remaining, darts);
        if !range.contains(&k) {
            return Err(RuleError::InvalidVisit("darts at a double out of range"));
        }
    }
    Ok(VisitOutcome {
        remaining_after: left,
        scored: remaining - left,
        checkout: false,
    })
}

enum Step {
    Continue(u16),
    Bust,
    Checkout,
}

fn step(left: u16, dart: Dart) -> Step {
    let p = dart.points();
    if p > left || left - p == 1 {
        Step::Bust
    } else if p == left {
        if dart.is_double() {
            Step::Checkout
        } else {
            Step::Bust
        }
    } else {
        Step::Continue(left - p)
    }
}

/// Darts at a double along a known sequence: a dart counts as possibly
/// aimed at a double when the score before it was a one-dart finish; a
/// finishing dart certainly was.
fn attempts_along(remaining: u16, darts: &[Dart]) -> RangeInclusive<u8> {
    let mut left = remaining;
    let mut possible = 0u8;
    let mut certain = 0u8;
    for dart in darts {
        if Dart::finishing_double(left).is_some() {
            possible += 1;
            if dart.points() == left && dart.is_double() {
                certain += 1;
            }
        }
        left = left.saturating_sub(dart.points());
    }
    certain..=possible
}

/// Points that one dart can score.
fn single_dart_points() -> &'static [bool; 61] {
    static TABLE: OnceLock<[bool; 61]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [false; 61];
        for d in Dart::all() {
            t[usize::from(d.points())] = true;
        }
        t
    })
}

/// Returns true if `n` darts (1–3) can score exactly `points`.
pub fn reachable(points: u16, n: u8) -> bool {
    let one = |p: u16| p <= 60 && single_dart_points()[usize::from(p)];
    match n {
        1 => one(points),
        2 => (0..=points.min(60)).any(|a| one(a) && points - a <= 60 && one(points - a)),
        3 => totals::is_possible_total(points),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Checkout,
    Normal(u16),
    Bust(Option<u16>),
}

fn check_double_attempts(remaining: u16, visit: &Visit, kind: Kind) -> Result<(), RuleError> {
    if let Some(k) = visit.darts_at_double {
        let range = double_attempt_range(remaining, visit.darts_thrown, kind);
        if !range.contains(&k) {
            return Err(RuleError::InvalidVisit("darts at a double out of range"));
        }
    }
    Ok(())
}

/// The possible number of darts at a double for a visit entered as a total.
fn double_attempt_range(remaining: u16, darts_thrown: u8, kind: Kind) -> RangeInclusive<u8> {
    // No dart can stand on a one-dart finish (50 or less) when even the
    // earlier darts cannot bring the score that low: nothing to enumerate.
    let reach = 50 + 60 * u16::from(darts_thrown.saturating_sub(1));
    if remaining > reach && !matches!(kind, Kind::Checkout) {
        return 0..=0;
    }
    type Key = (u16, u8, Kind);
    static CACHE: OnceLock<Mutex<HashMap<Key, RangeInclusive<u8>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (remaining, darts_thrown, kind);
    if let Some(r) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return r;
    }
    let r = enumerate_attempt_range(remaining, darts_thrown, kind);
    if let Ok(mut c) = cache.lock() {
        c.insert(key, r.clone());
    }
    r
}

/// Enumerates every dart sequence consistent with the visit; see
/// [`double_attempt_range`].
fn enumerate_attempt_range(remaining: u16, darts_thrown: u8, kind: Kind) -> RangeInclusive<u8> {
    let mut lo = u8::MAX;
    let mut hi = 0u8;
    let all = Dart::all();
    let mut seq = Vec::with_capacity(3);
    enumerate(&all, usize::from(darts_thrown), &mut seq, &mut |darts| {
        let total: u16 = darts.iter().map(|d| d.points()).sum();
        let mut left = remaining;
        for (i, d) in darts.iter().enumerate() {
            let last = i + 1 == darts.len();
            match (step(left, *d), kind, last) {
                (Step::Continue(r), _, _) => left = r,
                (Step::Checkout, Kind::Checkout, true) => left = 0,
                (Step::Bust, Kind::Bust(_), true) => {}
                _ => return,
            }
        }
        let fits = match kind {
            Kind::Checkout => left == 0,
            Kind::Normal(p) => total == p && left >= 2,
            Kind::Bust(Some(p)) => total == p,
            Kind::Bust(None) => true,
        };
        if fits {
            let r = attempts_along(remaining, darts);
            lo = lo.min(*r.start());
            hi = hi.max(*r.end());
        }
    });
    if lo > hi { 0..=0 } else { lo..=hi }
}

fn enumerate(all: &[Dart], n: usize, seq: &mut Vec<Dart>, f: &mut impl FnMut(&[Dart])) {
    if seq.len() == n {
        f(seq);
        return;
    }
    for d in all {
        seq.push(*d);
        enumerate(all, n, seq, f);
        seq.pop();
    }
}

/// What to ask the player after a visit entered as a total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Questions {
    /// On a checkout: which dart (1–3) finished, if more than one is
    /// possible. `None` when it is known (only a 3-dart finish exists).
    pub checkout_dart: Option<RangeInclusive<u8>>,
}

/// What can be asked about a total-entry visit before darts at a double.
pub fn questions(remaining: u16, points: Option<u16>, bust: bool) -> Questions {
    let checkout_dart = match (points, bust) {
        (Some(p), false) if p == remaining => min_darts_to_finish(remaining)
            .filter(|&m| m < 3)
            .map(|m| m..=3),
        _ => None,
    };
    Questions { checkout_dart }
}

/// How many darts could have been thrown at a double in a total-entry
/// visit. Ask only if the range has more than one value; if it is a single
/// value, record that value without asking.
pub fn darts_at_double_range(
    remaining: u16,
    points: Option<u16>,
    darts_thrown: u8,
    bust: bool,
) -> RangeInclusive<u8> {
    let kind = match (points, bust) {
        (p, true) => Kind::Bust(p),
        (Some(p), false) if p == remaining => Kind::Checkout,
        (Some(p), false) => Kind::Normal(p),
        (None, false) => return 0..=0,
    };
    double_attempt_range(remaining, darts_thrown, kind)
}

#[cfg(test)]
mod tests;
