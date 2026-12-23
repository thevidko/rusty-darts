use super::*;
use crate::event::{
    EventKind, InputSource, MatchFormat, PlayerEntry, PlayerId, PlayerKind, Timestamp,
};

/// Builds events for one match with consecutive IDs and sequence numbers.
struct Script {
    events: Vec<Event>,
}

const MATCH: MatchId = MatchId(7);

impl Script {
    fn new(start: u16, players: &[PlayerKind], legs: u8, sets: Option<u8>) -> Self {
        let config = MatchConfig {
            game: Game::X01 { start },
            players: players
                .iter()
                .enumerate()
                .map(|(i, kind)| PlayerEntry {
                    id: PlayerId(100 + i as u128),
                    name: format!("P{i}"),
                    kind: *kind,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: legs,
                sets_to_win: sets,
            },
            first_player: 0,
        };
        let mut s = Self { events: Vec::new() };
        s.push(EventKind::MatchStarted(config));
        s
    }

    fn humans(start: u16, n: usize, legs: u8) -> Self {
        Self::new(start, &vec![PlayerKind::Human; n], legs, None)
    }

    fn push(&mut self, kind: EventKind) -> EventId {
        let seq = self.events.len() as u64;
        let id = EventId(1000 + u128::from(seq));
        self.events.push(Event {
            id,
            match_id: MATCH,
            seq,
            timestamp: Timestamp(1_700_000_000_000 + seq as i64 * 1000),
            version: FORMAT_VERSION,
            kind,
        });
        id
    }

    fn next_event(&self, kind: EventKind) -> Event {
        let seq = self.events.len() as u64;
        Event {
            id: EventId(1000 + u128::from(seq)),
            match_id: MATCH,
            seq,
            timestamp: Timestamp(0),
            version: FORMAT_VERSION,
            kind,
        }
    }

    fn state(&self) -> MatchState {
        MatchState::replay(&self.events).expect("valid script")
    }

    /// Records a total for whoever's turn it is; bust worked out by rules.
    fn total(&mut self, points: u16) -> EventId {
        let st = self.state();
        let player = st.current_player().expect("match running");
        let rem = st.remaining(player);
        let bust = is_bust(rem, points);
        let checkout = !bust && points == rem;
        let darts = if checkout {
            min_darts_to_finish(rem).unwrap()
        } else {
            3
        };
        self.push(EventKind::VisitRecorded(Visit {
            player,
            points: Some(points),
            darts_thrown: darts,
            bust,
            darts: None,
            darts_at_double: None,
            source: Some(InputSource::Keyboard),
        }))
    }

    fn try_visit(&self, visit: Visit) -> Result<(), RuleError> {
        self.state()
            .check(&self.next_event(EventKind::VisitRecorded(visit)))
    }

    fn void(&mut self, id: EventId) -> EventId {
        self.push(EventKind::VisitVoided { visit: id })
    }
}

fn visit(player: usize, points: Option<u16>, darts_thrown: u8, bust: bool) -> Visit {
    Visit {
        player,
        points,
        darts_thrown,
        bust,
        darts: None,
        darts_at_double: None,
        source: None,
    }
}

fn darts_visit(player: usize, darts: &[Dart], bust: bool) -> Visit {
    Visit {
        player,
        points: None,
        darts_thrown: darts.len() as u8,
        bust,
        darts: Some(darts.to_vec()),
        darts_at_double: None,
        source: None,
    }
}

#[test]
fn scores_count_down_and_turns_alternate() {
    let mut s = Script::humans(501, 2, 1);
    s.total(60);
    s.total(100);
    s.total(140);
    let st = s.state();
    assert_eq!(st.remaining(0), 301);
    assert_eq!(st.remaining(1), 401);
    assert_eq!(st.current_player(), Some(1));
}

#[test]
fn wrong_player_is_refused() {
    let s = Script::humans(501, 2, 1);
    assert_eq!(
        s.try_visit(visit(1, Some(60), 3, false)),
        Err(RuleError::NotPlayersTurn {
            expected: 0,
            got: 1
        })
    );
}

#[test]
fn impossible_totals_are_refused() {
    let s = Script::humans(501, 1, 1);
    for t in totals::IMPOSSIBLE_TOTALS {
        assert_eq!(
            s.try_visit(visit(0, Some(t), 3, false)),
            Err(RuleError::ImpossibleTotal(t))
        );
    }
    assert_eq!(
        s.try_visit(visit(0, Some(181), 3, false)),
        Err(RuleError::ImpossibleTotal(181))
    );
}

#[test]
fn bust_over_zero_keeps_score() {
    let mut s = Script::humans(301, 1, 1);
    for _ in 0..2 {
        s.total(140);
    }
    assert_eq!(s.state().remaining(0), 21);
    s.total(40);
    let st = s.state();
    assert_eq!(
        st.remaining(0),
        21,
        "bust returns to the score before the visit"
    );
    let last = st.current_leg().visits.last().unwrap();
    assert!(last.visit.bust);
    assert_eq!(last.scored, 0);
}

#[test]
fn leaving_one_is_a_bust() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(140); // 21 left
    assert_eq!(
        s.try_visit(visit(0, Some(20), 3, false)),
        Err(RuleError::BustMismatch),
        "20 from 21 leaves 1"
    );
    s.total(20);
    assert_eq!(s.state().remaining(0), 21);
}

#[test]
fn zero_without_a_double_is_a_bust_in_dart_entry() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(140); // 21 left
    assert_eq!(
        s.try_visit(darts_visit(0, &[Dart::Single(1), Dart::Single(20)], false)),
        Err(RuleError::BustMismatch)
    );
    s.push(EventKind::VisitRecorded(darts_visit(
        0,
        &[Dart::Single(1), Dart::Single(20)],
        true,
    )));
    assert_eq!(s.state().remaining(0), 21);
    // A correct finish: S1 then D10.
    s.push(EventKind::VisitRecorded(darts_visit(
        0,
        &[Dart::Single(1), Dart::Double(10)],
        false,
    )));
    assert_eq!(s.state().winner(), Some(0));
}

#[test]
fn bust_without_points_is_allowed_but_points_are_otherwise_required() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(140);
    assert!(s.try_visit(visit(0, None, 3, true)).is_ok());
    assert!(matches!(
        s.try_visit(visit(0, None, 3, false)),
        Err(RuleError::InvalidVisit(_))
    ));
}

#[test]
fn bull_finish_wins_the_leg() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(111); // 50 left
    assert_eq!(min_darts_to_finish(50), Some(1));
    s.push(EventKind::VisitRecorded(darts_visit(
        0,
        &[Dart::Bull],
        false,
    )));
    let st = s.state();
    assert_eq!(st.winner(), Some(0));
    assert!(st.legs()[0].visits.last().unwrap().checkout);
}

#[test]
fn outer_bull_cannot_finish() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(136); // 25 left
    assert_eq!(
        s.try_visit(darts_visit(0, &[Dart::OuterBull], false)),
        Err(RuleError::BustMismatch)
    );
}

#[test]
fn checkout_must_be_possible_with_darts_thrown() {
    let mut s = Script::humans(301, 1, 1);
    s.total(140);
    s.total(60); // 101 left: needs 2 darts (T17 BULL)
    assert_eq!(
        s.try_visit(visit(0, Some(101), 1, false)),
        Err(RuleError::ImpossibleTotal(101))
    );
    assert!(s.try_visit(visit(0, Some(101), 2, false)).is_ok());
}

#[test]
fn no_checkout_scores_cannot_be_finished() {
    let mut s = Script::humans(301, 1, 1);
    s.total(142); // 159 left
    assert_eq!(
        s.try_visit(visit(0, Some(159), 3, false)),
        Err(RuleError::ImpossibleTotal(159))
    );
}

#[test]
fn short_visit_only_on_checkout_or_bust() {
    let s = Script::humans(501, 1, 1);
    assert!(matches!(
        s.try_visit(visit(0, Some(60), 2, false)),
        Err(RuleError::InvalidVisit(_))
    ));
}

#[test]
fn starting_player_alternates_each_leg() {
    let mut s = Script::humans(301, 3, 3);
    let starters =
        |s: &Script| -> Vec<usize> { s.state().legs().iter().map(|l| l.starter).collect() };
    // Leg 1: P0 starts and wins.
    s.total(180);
    s.total(0);
    s.total(0);
    s.total(121);
    assert_eq!(starters(&s), [0, 1]);
    assert_eq!(s.state().current_player(), Some(1));
    // Leg 2: P1 starts and wins.
    s.total(180);
    s.total(0);
    s.total(0);
    s.total(121);
    assert_eq!(starters(&s), [0, 1, 2]);
    assert_eq!(s.state().legs_won_in_set(), [1, 1, 0]);
}

#[test]
fn sets_alternate_first_throw_and_count() {
    // First to 2 sets, each first to 2 legs, two players.
    let mut s = Script::new(301, &[PlayerKind::Human; 2], 2, Some(2));
    let win_leg = |s: &mut Script| {
        // Whoever starts wins: 180, 0, 121.
        s.total(180);
        s.total(0);
        s.total(121);
    };
    win_leg(&mut s); // set 0 leg 0: P0 starts, wins
    win_leg(&mut s); // set 0 leg 1: P1 starts, wins
    win_leg(&mut s); // set 0 leg 2: P0 wins → set to P0
    let st = s.state();
    assert_eq!(st.sets_won(), [1, 0]);
    assert_eq!(st.legs_won_in_set(), [0, 0]);
    let leg = st.current_leg();
    assert_eq!(
        (leg.set, leg.leg_in_set, leg.starter),
        (1, 0, 1),
        "set 2 starts with P1"
    );
    win_leg(&mut s); // P1
    win_leg(&mut s); // P0
    win_leg(&mut s); // P1 → set to P1
    assert_eq!(s.state().sets_won(), [1, 1]);
    assert_eq!(s.state().current_leg().starter, 0, "set 3 starts with P0");
    win_leg(&mut s);
    win_leg(&mut s);
    win_leg(&mut s);
    assert_eq!(s.state().winner(), Some(0));
    assert_eq!(s.state().current_player(), None);
}

#[test]
fn no_visits_after_the_match_is_won() {
    let mut s = Script::humans(301, 1, 1);
    s.total(180);
    s.total(121);
    assert_eq!(s.state().winner(), Some(0));
    assert_eq!(
        s.try_visit(visit(0, Some(60), 3, false)),
        Err(RuleError::MatchOver)
    );
}

#[test]
fn void_restores_the_previous_state() {
    let mut s = Script::humans(501, 2, 1);
    s.total(60);
    let v = s.total(100);
    s.void(v);
    let st = s.state();
    assert_eq!(st.remaining(1), 501);
    assert_eq!(st.current_player(), Some(1));
    // The voided visit is still in the event list.
    assert_eq!(st.events().len(), 4);
}

#[test]
fn undo_across_the_end_of_a_leg_reopens_it() {
    let mut s = Script::humans(301, 2, 2);
    s.total(180);
    s.total(60);
    let winning = s.total(121);
    let st = s.state();
    assert_eq!(st.legs().len(), 2);
    assert_eq!(st.legs_won_in_set(), [1, 0]);
    assert_eq!(st.current_player(), Some(1), "P1 starts leg 2");

    s.void(winning);
    let st = s.state();
    assert_eq!(st.legs().len(), 1, "the leg is open again");
    assert_eq!(st.legs_won_in_set(), [0, 0]);
    assert_eq!(st.current_player(), Some(0));
    assert_eq!(st.remaining(0), 121);
    // Re-enter as a miss and play on.
    s.total(0);
    assert_eq!(s.state().current_player(), Some(1));
}

#[test]
fn undo_of_the_match_winning_visit_reopens_the_match() {
    let mut s = Script::humans(301, 1, 1);
    s.total(180);
    let w = s.total(121);
    assert_eq!(s.state().winner(), Some(0));
    s.void(w);
    assert_eq!(s.state().winner(), None);
    assert_eq!(s.state().remaining(0), 121);
}

#[test]
fn void_that_breaks_later_visits_is_refused() {
    let mut s = Script::humans(501, 2, 1);
    let first = s.total(60);
    s.total(60);
    let ev = s.next_event(EventKind::VisitVoided { visit: first });
    assert_eq!(
        s.state().check(&ev),
        Err(RuleError::VoidBreaksLaterVisits(first))
    );
}

#[test]
fn double_void_and_unknown_void_are_refused() {
    let mut s = Script::humans(501, 1, 1);
    let v = s.total(60);
    s.void(v);
    let again = s.next_event(EventKind::VisitVoided { visit: v });
    assert_eq!(s.state().check(&again), Err(RuleError::AlreadyVoided(v)));
    let unknown = s.next_event(EventKind::VisitVoided {
        visit: EventId(999_999),
    });
    assert_eq!(
        s.state().check(&unknown),
        Err(RuleError::UnknownVisit(EventId(999_999)))
    );
}

#[test]
fn undo_voids_last_human_visit_and_bot_visits_after_it() {
    let mut s = Script::new(
        501,
        &[
            PlayerKind::Human,
            PlayerKind::Bot { level: 60 },
            PlayerKind::Bot { level: 45 },
        ],
        1,
        None,
    );
    let h = s.total(60);
    let b1 = s.total(45);
    let b2 = s.total(26);
    let targets = s.state().undo_targets();
    assert_eq!(targets, vec![b2, b1, h]);
    for t in targets {
        s.void(t);
    }
    let st = s.state();
    assert_eq!(st.current_player(), Some(0));
    assert_eq!(st.remaining(0), 501);
}

#[test]
fn replay_is_deterministic_and_matches_incremental_apply() {
    let mut s = Script::humans(501, 2, 2);
    for t in [100, 60, 140, 45, 180, 85, 81, 0, 0, 41, 0, 30] {
        s.total(t);
    }
    let v = s.total(26);
    s.void(v);
    s.total(26);
    let a = MatchState::replay(&s.events).unwrap();
    let b = MatchState::replay(&s.events).unwrap();
    assert_eq!(a, b);
    // Incremental application gives the same state.
    let mut inc = MatchState::start(&s.events[0]).unwrap();
    for e in &s.events[1..] {
        inc.apply(e).unwrap();
    }
    assert_eq!(inc, a);
    // Through JSON and back as well.
    let json = serde_json::to_string(&s.events).unwrap();
    let back: Vec<Event> = serde_json::from_str(&json).unwrap();
    assert_eq!(MatchState::replay(&back).unwrap(), a);
}

#[test]
fn refused_event_leaves_state_unchanged() {
    let mut s = Script::humans(501, 2, 1);
    s.total(60);
    let mut st = s.state();
    let before = st.clone();
    let bad = s.next_event(EventKind::VisitRecorded(visit(0, Some(60), 3, false)));
    assert!(st.apply(&bad).is_err());
    assert_eq!(st, before);
}

#[test]
fn sequence_match_and_version_are_checked() {
    let s = Script::humans(501, 1, 1);
    let mut st = s.state();
    let mut e = s.next_event(EventKind::VisitRecorded(visit(0, Some(60), 3, false)));
    e.seq = 5;
    assert_eq!(
        st.apply(&e),
        Err(RuleError::WrongSequence {
            expected: 1,
            got: 5
        })
    );
    e.seq = 1;
    e.match_id = MatchId(8);
    assert_eq!(st.apply(&e), Err(RuleError::WrongMatch));
    e.match_id = MATCH;
    e.version = FORMAT_VERSION + 1;
    assert_eq!(
        st.apply(&e),
        Err(RuleError::UnsupportedVersion(FORMAT_VERSION + 1))
    );
}

#[test]
fn match_end_rules() {
    let mut s = Script::humans(301, 1, 1);
    let early = s.next_event(EventKind::MatchEnded(MatchEnd::Completed));
    assert_eq!(s.state().check(&early), Err(RuleError::NothingToEnd));
    s.total(180);
    s.total(121);
    s.push(EventKind::MatchEnded(MatchEnd::Completed));
    let st = s.state();
    assert_eq!(st.closed(), Some(MatchEnd::Completed));
    let after = s.next_event(EventKind::MatchEnded(MatchEnd::Completed));
    assert_eq!(st.check(&after), Err(RuleError::MatchClosed));
}

#[test]
fn a_match_can_be_abandoned_mid_leg_but_not_after_a_win() {
    // Two players, first to 2: P0 wins leg 1, then leg 2 is under way.
    let mut s = Script::humans(301, 2, 2);
    s.total(180);
    s.total(60);
    s.total(121);
    s.total(100);
    let st = s.state();
    assert_eq!(st.legs().len(), 2);
    assert_eq!(st.current_player(), Some(0));
    s.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    let st = s.state();
    assert_eq!(st.closed(), Some(MatchEnd::Abandoned));
    assert_eq!(st.winner(), None);
    assert_eq!(st.legs_won_in_set(), [1, 0]);
    // Nothing more can be recorded, voided or ended.
    let more = s.next_event(EventKind::MatchEnded(MatchEnd::Abandoned));
    assert_eq!(st.check(&more), Err(RuleError::MatchClosed));
    // Once someone has won, abandoning is refused: it is completed.
    let mut won = Script::humans(301, 1, 1);
    won.total(180);
    won.total(121);
    let quit = won.next_event(EventKind::MatchEnded(MatchEnd::Abandoned));
    assert_eq!(won.state().check(&quit), Err(RuleError::MatchOver));
}

#[test]
fn invalid_configs_are_refused() {
    let mut s = Script::humans(500, 1, 1);
    s.events.truncate(1);
    assert!(matches!(
        MatchState::replay(&s.events),
        Err(RuleError::InvalidConfig(_))
    ));
    let s = Script::new(501, &[PlayerKind::Human; 9], 1, None);
    assert!(matches!(
        MatchState::replay(&s.events),
        Err(RuleError::InvalidConfig(_))
    ));
}

#[test]
fn min_darts_to_finish_matches_enumeration() {
    let all = Dart::all();
    let mut best = [None::<u8>; 171];
    for &a in &all {
        if a.is_double() {
            let r = a.points() as usize;
            best[r] = Some(1);
        }
    }
    for &a in &all {
        for &b in &all {
            if b.is_double() {
                let r = (a.points() + b.points()) as usize;
                if r <= 170 && best[r].is_none() {
                    best[r] = Some(2);
                }
            }
        }
    }
    for &a in &all {
        for &b in &all {
            for &c in &all {
                if c.is_double() {
                    let r = (a.points() + b.points() + c.points()) as usize;
                    if r <= 170 && best[r].is_none() {
                        best[r] = Some(3);
                    }
                }
            }
        }
    }
    for r in 0..=170u16 {
        let expected = if r < 2 { None } else { best[r as usize] };
        assert_eq!(min_darts_to_finish(r), expected, "{r}");
        assert_eq!(
            min_darts_to_finish(r).is_some(),
            totals::is_checkout(r),
            "{r}"
        );
    }
    assert_eq!(min_darts_to_finish(171), None);
    assert_eq!(
        (2..=170)
            .filter(|&r| min_darts_to_finish(r) == Some(2))
            .max(),
        Some(110)
    );
}

#[test]
fn reachable_with_fewer_darts() {
    assert!(reachable(60, 1));
    assert!(!reachable(61, 1));
    assert!(reachable(120, 2));
    assert!(!reachable(121, 2));
    assert!(!reachable(119, 2), "two darts cannot make 119");
}

#[test]
fn questions_only_ask_what_cannot_be_inferred() {
    // 170 can only be finished with three darts: nothing to ask.
    assert_eq!(questions(170, Some(170), false).checkout_dart, None);
    // 40 can be finished with 1, 2 or 3 darts.
    assert_eq!(questions(40, Some(40), false).checkout_dart, Some(1..=3));
    // 100 needs at least 2.
    assert_eq!(questions(100, Some(100), false).checkout_dart, Some(2..=3));
    // Not a checkout: no question.
    assert_eq!(questions(100, Some(60), false).checkout_dart, None);
}

#[test]
fn darts_at_double_range_is_inferred() {
    // 501, scored 60: no dart could have been at a double.
    assert_eq!(darts_at_double_range(501, Some(60), 3, false), 0..=0);
    // 170 checkout in three: only the last dart at a double.
    assert_eq!(darts_at_double_range(170, Some(170), 3, false), 1..=1);
    // 32 finished with the third dart: 1 to 3 darts at the double.
    assert_eq!(darts_at_double_range(32, Some(32), 3, false), 1..=3);
    // 32 finished with the first dart: exactly one.
    assert_eq!(darts_at_double_range(32, Some(32), 1, false), 1..=1);
    // 100 left, scored 60 (e.g. T20 then two misses at D20): 0 to 2.
    assert_eq!(darts_at_double_range(100, Some(60), 3, false), 0..=2);
    // 32 left, scored 0: 0 to 3 (missed three times, or threw elsewhere).
    assert_eq!(darts_at_double_range(32, Some(0), 3, false), 0..=3);
    // Bust from 32 without a total: up to three darts at a double.
    assert_eq!(darts_at_double_range(32, None, 3, true), 0..=3);
}

#[test]
fn darts_at_double_out_of_range_is_refused() {
    let s = Script::humans(501, 1, 1);
    let mut v = visit(0, Some(60), 3, false);
    v.darts_at_double = Some(1);
    assert!(matches!(s.try_visit(v), Err(RuleError::InvalidVisit(_))));
    let mut v = visit(0, Some(60), 3, false);
    v.darts_at_double = Some(0);
    assert!(s.try_visit(v).is_ok());
}
