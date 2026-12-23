//! One match being played: builds events, checks them against the rules,
//! stores them durably and only then applies them.
//!
//! Order for every action: build the event, `MatchState::check`, append to
//! the log (committed to disk), apply to the in-memory state. An event that
//! could not be stored is not applied, so the screen never shows something a
//! crash would lose.

use std::time::{SystemTime, UNIX_EPOCH};

use darts_core::event::{
    Event, EventId, EventKind, FORMAT_VERSION, MatchConfig, MatchEnd, MatchId, Timestamp, Visit,
};
use darts_core::x01::{MatchState, RuleError};
use darts_storage::Store;

/// Where events are stored.
pub trait EventLog {
    fn append(&self, event: &Event) -> anyhow::Result<()>;
}

impl EventLog for Store {
    fn append(&self, event: &Event) -> anyhow::Result<()> {
        self.append_event(event)
    }
}

/// IDs and time come from outside, so tests are repeatable.
pub trait Source {
    fn new_id(&mut self) -> u128;
    fn now(&mut self) -> Timestamp;
}

/// UUID v7 IDs and the system clock.
#[derive(Debug, Default)]
pub struct SystemSource;

impl Source for SystemSource {
    fn new_id(&mut self) -> u128 {
        uuid::Uuid::now_v7().as_u128()
    }

    fn now(&mut self) -> Timestamp {
        now()
    }
}

/// The current time in milliseconds since the epoch.
pub fn now() -> Timestamp {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Timestamp(ms)
}

#[derive(Debug)]
pub enum SessionError {
    /// The rules refused the event. Nothing was stored.
    Rule(RuleError),
    /// The event could not be stored, so it was not applied.
    Storage(anyhow::Error),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Rule(e) => write!(f, "refused by the rules: {e}"),
            SessionError::Storage(e) => write!(f, "could not be saved: {e:#}"),
        }
    }
}

impl std::error::Error for SessionError {}

#[derive(Debug, Clone)]
pub struct Session {
    state: MatchState,
}

impl Session {
    /// Starts a new match and stores its first event.
    pub fn start(
        log: &dyn EventLog,
        src: &mut dyn Source,
        config: MatchConfig,
    ) -> Result<Self, SessionError> {
        let event = Event {
            id: EventId(src.new_id()),
            match_id: MatchId(src.new_id()),
            seq: 0,
            timestamp: src.now(),
            version: FORMAT_VERSION,
            kind: EventKind::MatchStarted(config),
        };
        let state = MatchState::start(&event).map_err(SessionError::Rule)?;
        log.append(&event).map_err(SessionError::Storage)?;
        Ok(Self { state })
    }

    /// Rebuilds a match from its stored events (crash resume).
    pub fn resume(events: &[Event]) -> Result<Self, RuleError> {
        Ok(Self {
            state: MatchState::replay(events)?,
        })
    }

    pub fn state(&self) -> &MatchState {
        &self.state
    }

    /// Builds the next event of this match.
    pub fn next_event(&self, src: &mut dyn Source, kind: EventKind) -> Event {
        Event {
            id: EventId(src.new_id()),
            match_id: self.state.match_id(),
            seq: self.state.events().len() as u64,
            timestamp: src.now(),
            version: FORMAT_VERSION,
            kind,
        }
    }

    fn commit(
        &mut self,
        log: &dyn EventLog,
        src: &mut dyn Source,
        kind: EventKind,
    ) -> Result<(), SessionError> {
        let event = self.next_event(src, kind);
        self.state.check(&event).map_err(SessionError::Rule)?;
        log.append(&event).map_err(SessionError::Storage)?;
        self.state
            .apply(&event)
            .expect("checked just before, so applying cannot fail");
        Ok(())
    }

    pub fn record(
        &mut self,
        log: &dyn EventLog,
        src: &mut dyn Source,
        visit: Visit,
    ) -> Result<(), SessionError> {
        self.commit(log, src, EventKind::VisitRecorded(visit))
    }

    /// Voids the last human visit and the bot visits after it, newest first.
    /// Returns how many visits were voided (0 when there is nothing to undo).
    pub fn undo(
        &mut self,
        log: &dyn EventLog,
        src: &mut dyn Source,
    ) -> Result<usize, SessionError> {
        let targets = self.state.undo_targets();
        for (i, visit) in targets.iter().enumerate() {
            if let Err(e) = self.commit(log, src, EventKind::VisitVoided { visit: *visit }) {
                return if i == 0 { Err(e) } else { Ok(i) };
            }
        }
        Ok(targets.len())
    }

    pub fn end(
        &mut self,
        log: &dyn EventLog,
        src: &mut dyn Source,
        end: MatchEnd,
    ) -> Result<(), SessionError> {
        self.commit(log, src, EventKind::MatchEnded(end))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    use darts_core::event::{Game, MatchFormat, PlayerEntry, PlayerId, PlayerKind};

    /// Counting IDs and a clock that ticks 1 s per call.
    #[derive(Debug, Default)]
    pub struct TestSource {
        pub next: u128,
        pub t: i64,
    }

    impl Source for TestSource {
        fn new_id(&mut self) -> u128 {
            self.next += 1;
            self.next
        }
        fn now(&mut self) -> Timestamp {
            self.t += 1000;
            Timestamp(self.t)
        }
    }

    #[derive(Default)]
    struct MemLog {
        events: RefCell<Vec<Event>>,
        fail: Cell<bool>,
    }

    impl EventLog for MemLog {
        fn append(&self, event: &Event) -> anyhow::Result<()> {
            if self.fail.get() {
                anyhow::bail!("disk full");
            }
            self.events.borrow_mut().push(event.clone());
            Ok(())
        }
    }

    pub fn config(players: usize, start: u16, legs: u8) -> MatchConfig {
        MatchConfig {
            game: Game::X01 { start },
            players: (0..players)
                .map(|i| PlayerEntry {
                    id: PlayerId(100 + i as u128),
                    name: format!("Player {}", i + 1),
                    kind: PlayerKind::Human,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: legs,
                sets_to_win: None,
            },
            first_player: 0,
        }
    }

    fn visit(player: usize, points: u16) -> Visit {
        Visit {
            player,
            points: Some(points),
            darts_thrown: 3,
            bust: false,
            darts: None,
            darts_at_double: Some(0),
            source: None,
        }
    }

    #[test]
    fn events_are_numbered_stored_then_applied() {
        let log = MemLog::default();
        let mut src = TestSource::default();
        let mut s = Session::start(&log, &mut src, config(2, 501, 1)).unwrap();
        s.record(&log, &mut src, visit(0, 60)).unwrap();
        s.record(&log, &mut src, visit(1, 100)).unwrap();
        let stored = log.events.borrow().clone();
        assert_eq!(stored.len(), 3);
        assert_eq!(
            stored.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(stored.iter().all(|e| e.match_id == s.state().match_id()));
        assert!(stored.windows(2).all(|w| w[0].timestamp < w[1].timestamp));
        assert_eq!(s.state().remaining(0), 441);
        assert_eq!(s.state().remaining(1), 401);
        // Replaying what was stored gives the same state.
        assert_eq!(Session::resume(&stored).unwrap().state(), s.state());
    }

    #[test]
    fn refused_event_is_not_stored() {
        let log = MemLog::default();
        let mut src = TestSource::default();
        let mut s = Session::start(&log, &mut src, config(2, 501, 1)).unwrap();
        let err = s.record(&log, &mut src, visit(1, 60)).unwrap_err();
        assert!(matches!(
            err,
            SessionError::Rule(RuleError::NotPlayersTurn { .. })
        ));
        assert_eq!(log.events.borrow().len(), 1);
    }

    #[test]
    fn unstored_event_is_not_applied() {
        let log = MemLog::default();
        let mut src = TestSource::default();
        let mut s = Session::start(&log, &mut src, config(2, 501, 1)).unwrap();
        log.fail.set(true);
        let before = s.state().clone();
        assert!(matches!(
            s.record(&log, &mut src, visit(0, 60)),
            Err(SessionError::Storage(_))
        ));
        assert_eq!(s.state(), &before);
        log.fail.set(false);
        s.record(&log, &mut src, visit(0, 60)).unwrap();
        assert_eq!(s.state().events().len(), 2);
    }

    #[test]
    fn undo_voids_newest_first_and_crosses_a_leg() {
        let log = MemLog::default();
        let mut src = TestSource::default();
        let mut s = Session::start(&log, &mut src, config(2, 301, 2)).unwrap();
        for (p, pts) in [(0, 180), (1, 60), (0, 81), (1, 60)] {
            s.record(&log, &mut src, visit(p, pts)).unwrap();
        }
        // 40 left: checkout with the third dart.
        let co = Visit {
            darts_at_double: Some(1),
            ..visit(0, 40)
        };
        s.record(&log, &mut src, co).unwrap();
        assert_eq!(s.state().legs().len(), 2);
        assert_eq!(s.undo(&log, &mut src).unwrap(), 1);
        assert_eq!(s.state().legs().len(), 1);
        assert_eq!(s.state().remaining(0), 40);
        assert_eq!(s.state().current_player(), Some(0));
        assert_eq!(s.state().remaining(1), 181);
        let stored = log.events.borrow().clone();
        assert!(matches!(
            stored.last().unwrap().kind,
            EventKind::VisitVoided { .. }
        ));
        assert_eq!(Session::resume(&stored).unwrap().state(), s.state());
    }

    #[test]
    fn nothing_to_undo_is_zero() {
        let log = MemLog::default();
        let mut src = TestSource::default();
        let mut s = Session::start(&log, &mut src, config(1, 501, 1)).unwrap();
        assert_eq!(s.undo(&log, &mut src).unwrap(), 0);
    }

    #[test]
    fn crash_resume_with_the_real_store() {
        let dir = std::env::temp_dir().join(format!("rusty-darts-test-{}", std::process::id()));
        let path = dir.join("darts.db");
        let _ = std::fs::remove_dir_all(&dir);
        let mut src = SystemSource;
        let expected;
        {
            let store = Store::open(&path).unwrap();
            let mut s = Session::start(&store, &mut src, config(2, 501, 1)).unwrap();
            s.record(&store, &mut src, visit(0, 100)).unwrap();
            s.record(&store, &mut src, visit(1, 45)).unwrap();
            expected = s.state().clone();
            // Dropped without ending: a crash.
        }
        let store = Store::open(&path).unwrap();
        let id = store
            .unfinished_match()
            .unwrap()
            .expect("match is unfinished");
        let resumed = Session::resume(&store.match_events(id).unwrap()).unwrap();
        assert_eq!(resumed.state(), &expected);
        let mut resumed = resumed;
        resumed.end(&store, &mut src, MatchEnd::Abandoned).unwrap();
        assert_eq!(store.unfinished_match().unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
