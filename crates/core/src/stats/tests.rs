//! Every statistic is checked against a small match whose numbers are worked
//! out by hand in the comments.

use super::*;
use crate::event::{
    Event, EventId, EventKind, FORMAT_VERSION, Game, InputSource, MatchConfig, MatchFormat,
    MatchId, PlayerEntry, PlayerId, PlayerKind, Timestamp, Visit,
};
use crate::x01::MatchState;

const MATCH: MatchId = MatchId(9);
const HUMAN: PlayerKind = PlayerKind::Human;

/// Builds events for one match with consecutive IDs and sequence numbers.
/// Every visit goes to whoever's turn it is and is checked by the rules.
struct Script {
    events: Vec<Event>,
}

impl Script {
    fn new(start: u16, players: &[PlayerKind], legs_to_win: u8) -> Self {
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
                legs_to_win,
                sets_to_win: None,
            },
            first_player: 0,
        };
        let mut s = Self { events: Vec::new() };
        s.push(EventKind::MatchStarted(config));
        s
    }

    /// Like `new`, with the given player IDs (for filtering across matches).
    fn with_ids(players: &[(u128, PlayerKind)]) -> Self {
        let kinds: Vec<PlayerKind> = players.iter().map(|p| p.1).collect();
        let mut s = Self::new(501, &kinds, 1);
        let EventKind::MatchStarted(config) = &mut s.events[0].kind else {
            unreachable!()
        };
        for (entry, (id, _)) in config.players.iter_mut().zip(players) {
            entry.id = PlayerId(*id);
        }
        s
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
        MatchState::replay(&self.events).expect("valid script");
        id
    }

    fn state(&self) -> MatchState {
        MatchState::replay(&self.events).expect("valid script")
    }

    fn record(&mut self, mut visit: Visit) -> EventId {
        visit.player = self.state().current_player().expect("match running");
        self.push(EventKind::VisitRecorded(visit))
    }

    fn visit(
        &mut self,
        points: Option<u16>,
        darts_thrown: u8,
        bust: bool,
        darts_at_double: Option<u8>,
    ) -> EventId {
        self.record(Visit {
            player: 0,
            points,
            darts_thrown,
            bust,
            darts: None,
            darts_at_double,
            source: Some(InputSource::Keyboard),
        })
    }

    /// Three darts, no checkout, darts at a double not entered.
    fn score(&mut self, points: u16) -> EventId {
        self.visit(Some(points), 3, false, None)
    }

    fn checkout(&mut self, points: u16, darts_thrown: u8, at_double: Option<u8>) -> EventId {
        self.visit(Some(points), darts_thrown, false, at_double)
    }

    fn darts(&mut self, darts: &[Dart]) -> EventId {
        let state = self.state();
        let player = state.current_player().unwrap();
        let rem = state.remaining(player);
        let total: u16 = darts.iter().map(|d| d.points()).sum();
        let last = *darts.last().unwrap();
        let bust = total > rem || rem - total == 1 || (total == rem && !last.is_double());
        self.record(Visit {
            player,
            points: None,
            darts_thrown: darts.len() as u8,
            bust,
            darts: Some(darts.to_vec()),
            darts_at_double: None,
            source: Some(InputSource::Keyboard),
        })
    }

    fn void(&mut self, id: EventId) -> EventId {
        self.push(EventKind::VisitVoided { visit: id })
    }
}

fn assert_close(actual: Option<f64>, expected: f64) {
    let a = actual.expect("a value");
    assert!((a - expected).abs() < 1e-9, "expected {expected}, got {a}");
}

/// Solo 301, total entry:
///
/// | visit | points | darts | counted | at double | remaining |
/// |---|---|---|---|---|---|
/// | 1 | 180 | 3 | 3 | — (cannot be at a double from 301) | 121 |
/// | 2 | 60 | 3 | 3 | — (leaves 61, never on a double) | 61 |
/// | 3 | 60 bust | 2 | 3 | 0 | 61 |
/// | 4 | 21 | 3 | 3 | 0 | 40 |
/// | 5 | 40 out | 3 | 3 | 3 | 0 |
fn solo_301() -> Script {
    let mut s = Script::new(301, &[HUMAN], 1);
    s.score(180);
    s.score(60);
    s.visit(Some(60), 2, true, Some(0));
    s.visit(Some(21), 3, false, Some(0));
    s.checkout(40, 3, Some(3));
    s
}

#[test]
fn three_dart_average_counts_a_bust_as_three_darts_and_zero_points() {
    // Valid points 180 + 60 + 0 + 21 + 40 = 301. The bust threw 2 darts but
    // counts 3: 3 + 3 + 3 + 3 + 3 = 15 darts. 301 / 15 × 3 = 60.2.
    let t = PlayerTotals::from_match(&solo_301().state(), 0);
    assert_eq!((t.points, t.darts, t.visits), (301, 15, 5));
    assert_close(t.three_dart_average(), 60.2);
}

#[test]
fn first_nine_uses_the_first_three_visits_of_each_leg() {
    // Solo 301: 180 + 60 + 0 (bust) = 240 in 9 darts. 240 / 9 × 3 = 80.
    let t = PlayerTotals::from_match(&solo_301().state(), 0);
    assert_eq!((t.first9_points, t.first9_darts), (240, 9));
    assert_close(t.first9_average(), 80.0);
}

#[test]
fn checkout_percentage_busts_and_bands_in_a_solo_leg() {
    // Darts at a double: 0 + 0 + 0 + 0 + 3 = 3, one double hit: 33% (1/3).
    // Busts: 1 of 5 visits: 20% (1/5). 180s: 1. 60–99: the 60 (the 60 that
    // bust does not count). Highest checkout 40, no 100+ checkouts.
    // Best leg = darts per leg = 15. Solo: no win/loss record, no breaks.
    let t = PlayerTotals::from_match(&solo_301().state(), 0);
    assert_eq!(t.checkout_percentage(), Ratio::new(1, 3));
    assert_eq!(t.checkout_percentage().to_string(), "33% (1/3)");
    assert_eq!(t.bust_rate(), Ratio::new(1, 5));
    assert_eq!(t.bust_rate().to_string(), "20% (1/5)");
    assert_eq!(
        (
            t.scores_180,
            t.scores_140_plus,
            t.scores_100_plus,
            t.scores_60_plus
        ),
        (1, 0, 0, 1)
    );
    assert_eq!(t.highest_checkout, Some(40));
    assert_eq!(t.checkouts_100_plus, 0);
    assert_eq!(t.checkouts, 1);
    assert_eq!(t.best_leg, Some(15));
    assert_close(t.darts_per_leg(), 15.0);
    assert_eq!(t.legs, Record::default());
    assert_eq!(t.matches, Record::default());
    assert_eq!(t.breaks, Ratio::default());
    assert_eq!(t.breaks.to_string(), "—");
    assert_eq!(t.matches_played, 1);
}

/// Two players, 501, first to 2 legs. P0 starts legs 1 and 3, P1 leg 2.
///
/// Leg 1 (P0 starts, P0 wins in 12 darts):
///   P0 140 (361), P1 100 (401), P0 180 (181), P1 100 (301),
///   P0 60 (121), P1 99 (202), P0 121 out in 3 darts, 1 at a double.
/// Leg 2 (P1 starts, P1 wins with a nine-darter):
///   P1 180 (321), P0 45 (456), P1 180 (141), P0 45 (411),
///   P1 141 out in 3 darts, 1 at a double.
/// Leg 3 (P0 starts, P1 breaks and wins the match 2–1):
///   P0 100 (401), P1 140 (361), P0 100 (301), P1 140 (221),
///   P0 100 (201), P1 121 (100), P0 101 (100), P1 100 out in 2 darts,
///   1 at a double.
///
/// Every visit not marked is from above 170, so no dart was at a double.
fn two_player_match() -> Script {
    let mut s = Script::new(501, &[HUMAN, HUMAN], 2);
    for p in [140, 100, 180, 100, 60, 99] {
        s.score(p);
    }
    s.checkout(121, 3, Some(1));
    for p in [180, 45, 180, 45] {
        s.score(p);
    }
    s.checkout(141, 3, Some(1));
    for p in [100, 140, 100, 140, 100, 121, 101] {
        s.score(p);
    }
    s.checkout(100, 2, Some(1));
    s
}

/// Ended early: leg 1 as in `two_player_match`, then leg 2 (P1 starts)
/// P1 180 (321), P0 45 (456), and the match is abandoned mid-leg.
fn abandoned_match() -> Script {
    let mut s = Script::new(501, &[HUMAN, HUMAN], 2);
    for p in [140, 100, 180, 100, 60, 99] {
        s.score(p);
    }
    s.checkout(121, 3, Some(1));
    s.score(180);
    s.score(45);
    s.push(EventKind::MatchEnded(crate::event::MatchEnd::Abandoned));
    s
}

#[test]
fn an_abandoned_match_counts_every_visit_and_has_no_winner() {
    let state = abandoned_match().state();
    assert_eq!(state.closed(), Some(crate::event::MatchEnd::Abandoned));
    assert_eq!(state.winner(), None);
    // P0: leg 1 501 in 12 darts, unfinished leg 45 in 3: 546 / 15 × 3 =
    // 109.2. Legs 1–0 (the unfinished leg is neither won nor lost). No
    // match result.
    let p0 = PlayerTotals::from_match(&state, 0);
    assert_eq!((p0.points, p0.darts), (546, 15));
    assert_close(p0.three_dart_average(), 109.2);
    assert_eq!(p0.legs, Record { won: 1, lost: 0 });
    assert_eq!(p0.matches, Record::default());
    // P1: leg 1 100+100+99 = 299 in 9, unfinished leg 180 in 3: 479 / 12
    // × 3 = 119.75. The 180 counts. Legs 0–1.
    let p1 = PlayerTotals::from_match(&state, 1);
    assert_eq!((p1.points, p1.darts), (479, 12));
    assert_close(p1.three_dart_average(), 119.75);
    assert_eq!(p1.scores_180, 1);
    assert_eq!(p1.legs, Record { won: 0, lost: 1 });
    assert_eq!(p1.matches, Record::default());
    // The summary lists the unfinished leg without a winner.
    let summary = MatchSummary::of(&state);
    assert_eq!(summary.winner, None);
    assert_eq!(summary.legs.len(), 2);
    assert_eq!(summary.legs[1].winner, None);
    assert_eq!(summary.legs[1].players[1].points, 180);
}

#[test]
fn match_totals_for_the_loser() {
    // P0 points: leg 1 140+180+60+121 = 501 (12 darts), leg 2 45+45 = 90
    // (6), leg 3 100+100+100+101 = 401 (12). 992 / 30 × 3 = 99.2.
    // First 9: 380 (9) + 90 (6, a shorter leg counts in full) + 300 (9) =
    // 770 / 24 × 3 = 96.25.
    // Checkout: 1 of 1. Highest checkout 121, one 100+ checkout.
    // Bands: 180 ×1; 140–179: 140; 100–139: 121, 100, 100, 100, 101 = 5;
    // 60–99: 60. Busts 0 of 10 visits.
    // Legs: won leg 1 (12 darts), lost 2 and 3: 1–2. Match lost: 0–1.
    // Breaks: P1 started only leg 2, P0 lost it: 0 of 1.
    let t = PlayerTotals::from_match(&two_player_match().state(), 0);
    assert_eq!((t.points, t.darts), (992, 30));
    assert_close(t.three_dart_average(), 99.2);
    assert_eq!((t.first9_points, t.first9_darts), (770, 24));
    assert_close(t.first9_average(), 96.25);
    assert_eq!(t.checkout_percentage().to_string(), "100% (1/1)");
    assert_eq!((t.highest_checkout, t.checkouts_100_plus), (Some(121), 1));
    assert_eq!(
        (
            t.scores_180,
            t.scores_140_plus,
            t.scores_100_plus,
            t.scores_60_plus
        ),
        (1, 1, 5, 1)
    );
    assert_eq!(t.bust_rate().to_string(), "0% (0/10)");
    assert_eq!((t.legs_finished, t.best_leg), (1, Some(12)));
    assert_close(t.darts_per_leg(), 12.0);
    assert_eq!(t.legs, Record { won: 1, lost: 2 });
    assert_eq!(t.legs.win_ratio().to_string(), "33% (1/3)");
    assert_eq!(t.matches, Record { won: 0, lost: 1 });
    assert_eq!(t.breaks, Ratio::new(0, 1));
}

#[test]
fn match_totals_for_the_winner() {
    // P1 points: leg 1 100+100+99 = 299 (9 darts), leg 2 501 (9), leg 3
    // 140+140+121+100 = 501 (3+3+3+2 = 11). 1301 / 29 × 3 = 134.5862…
    // First 9: 299 + 501 + 401 = 1201 / 27 × 3 = 133.444…
    // Checkout 2 of 2; highest 141; two 100+ checkouts.
    // Bands: 180 ×2; 140–179: 140, 140, 141; 100–139: 100, 100, 121, 100;
    // 60–99: 99.
    // Legs finished 2: best 9, darts per leg (9 + 11) / 2 = 10.
    // Legs 2–1, match 1–0. Breaks: P0 started legs 1 and 3, P1 won leg 3.
    let t = PlayerTotals::from_match(&two_player_match().state(), 1);
    assert_eq!((t.points, t.darts), (1301, 29));
    assert_close(t.three_dart_average(), 1301.0 * 3.0 / 29.0);
    assert_close(t.first9_average(), 1201.0 * 3.0 / 27.0);
    assert_eq!(t.checkout_percentage(), Ratio::new(2, 2));
    assert_eq!((t.highest_checkout, t.checkouts_100_plus), (Some(141), 2));
    assert_eq!(
        (
            t.scores_180,
            t.scores_140_plus,
            t.scores_100_plus,
            t.scores_60_plus
        ),
        (2, 3, 4, 1)
    );
    assert_eq!((t.legs_finished, t.legs_finished_darts), (2, 20));
    assert_eq!(t.best_leg, Some(9));
    assert_close(t.darts_per_leg(), 10.0);
    assert_eq!(t.legs, Record { won: 2, lost: 1 });
    assert_eq!(t.matches, Record { won: 1, lost: 0 });
    assert_eq!(t.matches.win_ratio().to_string(), "100% (1/1)");
    assert_eq!(t.breaks.to_string(), "50% (1/2)");
}

#[test]
fn breaks_only_count_in_two_player_matches() {
    // Three players, 501, one leg. P2 wins a leg P0 started, which would be
    // a break with two players; with three it is not counted at all.
    // P0 60, P1 60, P2 180 (321), P0 60, P1 60, P2 180 (141), P0 60, P1 60,
    // P2 141 out in 3 darts.
    let mut s = Script::new(501, &[HUMAN, HUMAN, HUMAN], 1);
    for _ in 0..2 {
        s.score(60);
        s.score(60);
        s.score(180);
    }
    s.score(60);
    s.score(60);
    s.checkout(141, 3, Some(1));
    let t = PlayerTotals::from_match(&s.state(), 2);
    assert_eq!(t.breaks, Ratio::default());
    assert_eq!(t.legs, Record { won: 1, lost: 0 });
    assert_eq!(t.matches, Record { won: 1, lost: 0 });
    let loser = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(loser.legs, Record { won: 0, lost: 1 });
    assert_eq!(loser.matches, Record { won: 0, lost: 1 });
}

#[test]
fn unknown_darts_at_double_leave_the_leg_out_of_checkout_percentage() {
    // Solo 301 with double prompts off: 180 (121), 81 (40), 40 out in one
    // dart. The 81 (121 → 40) may have had darts at a double (S11 leaves
    // 50, a bull attempt) and the count was not entered, so the leg's
    // misses are unknown. Counting only the known checkout dart would claim
    // 100%; the whole leg is left out instead: "—", one unknown leg.
    let mut s = Script::new(301, &[HUMAN], 1);
    s.score(180);
    s.score(81);
    s.checkout(40, 1, None);
    let t = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(t.checkout_percentage(), Ratio::default());
    assert_eq!(t.checkout_percentage().to_string(), "—");
    assert_eq!(t.checkout_unknown_legs, 1);
    // The checkout itself still counts where darts at a double do not matter.
    assert_eq!((t.checkouts, t.highest_checkout), (1, Some(40)));

    // Same leg with the 81 entered as 0 at a double: the one-dart checkout
    // is known to be one dart at a double, so 1 of 1.
    let mut s = Script::new(301, &[HUMAN], 1);
    s.score(180);
    s.visit(Some(81), 3, false, Some(0));
    s.checkout(40, 1, None);
    let t = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(t.checkout_percentage().to_string(), "100% (1/1)");
    assert_eq!(t.checkout_unknown_legs, 0);
}

#[test]
fn rules_fix_darts_at_double_without_asking() {
    // Solo 501 with double prompts off: 180 (321 left), 161 (160 left),
    // 160 out in 3 darts. The 161 starts at 321, beyond reach of a one-dart
    // finish: 0 darts at a double. Finishing 160 takes T20 T20 D20: after
    // one dart at least 100 is left, so only the last dart stood on a
    // double: exactly 1. (110 would not do: T20, a miss at the bull into
    // S10, then D20 is 2 darts at a double.) Known without asking: 1/1.
    let mut s = Script::new(501, &[HUMAN], 1);
    s.score(180);
    s.score(161);
    s.checkout(160, 3, None);
    let t = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(t.checkout_percentage().to_string(), "100% (1/1)");
    assert_eq!(t.checkout_coverage().to_string(), "100% (1/1)");
}

#[test]
fn checkout_chances_need_no_double_data() {
    // Two solo 301 legs (first to 2), prompts off.
    // Leg 1: 180 (121 left, a finishable score), 81 (40), 40 out.
    //   Visits starting on a finishable score: 121 and 40 → 2 chances, 1 out.
    // Leg 2: 140 (161, finishable), 0 (161), 141 (20), 20 out.
    //   Chances: 161, 161, 20 → 3 chances, 1 out. (301 itself is not.)
    // Checkout chances: 2 / 5 = "40% (2/5)".
    // Coverage: leg 1 unknown (the 81 from 121 may have aimed at the bull),
    // leg 2 unknown too (the 0 from 161 is fixed at 0 — no dart can reach
    // a one-dart finish from 161 — but the 141 from 161 could pass 50 → 40%
    // stays unknown) → "—" with coverage 0 of 2 legs.
    let mut s = Script::new(301, &[HUMAN], 2);
    s.score(180);
    s.score(81);
    s.checkout(40, 1, None);
    s.score(140);
    s.score(0);
    s.score(141);
    s.checkout(20, 1, None);
    let t = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(t.checkout_chances().to_string(), "40% (2/5)");
    assert_eq!(t.checkout_percentage().to_string(), "—");
    assert_eq!(t.checkout_coverage().to_string(), "0% (0/2)");
}

#[test]
fn voided_visits_do_not_count() {
    // Solo 301: 180, then 100 voided, then the solo_301 visits continue.
    // Statistics equal solo_301 exactly: 301 / 15 × 3 = 60.2.
    let mut s = Script::new(301, &[HUMAN], 1);
    s.score(180);
    let wrong = s.score(100);
    s.void(wrong);
    s.score(60);
    s.visit(Some(60), 2, true, Some(0));
    s.visit(Some(21), 3, false, Some(0));
    s.checkout(40, 3, Some(3));
    let with_void = PlayerTotals::from_match(&s.state(), 0);
    assert_eq!(with_void, PlayerTotals::from_match(&solo_301().state(), 0));
}

/// Solo 301, first to 2 legs, entered dart by dart.
///
/// Leg 1: T20 T20 T20 (121); 25 MISS T12 (60); S10 (50) BULL out.
///   Remaining before each dart of the last visit: 60, 50 — one dart at a
///   double (the bull, hit).
/// Leg 2: T20 T20 T20 (121); T19 S20 S10 (34); S17 S1 D8 out.
///   Remaining before the last visit's darts: 34 (at D17, hit S17), 17 (no
///   one-dart finish), 16 (at D8, hit). Two darts at a double.
fn dart_entry_match() -> Script {
    use Dart::*;
    let mut s = Script::new(301, &[HUMAN], 2);
    s.darts(&[Treble(20); 3]);
    s.darts(&[OuterBull, Miss, Treble(12)]);
    s.darts(&[Single(10), Bull]);
    s.darts(&[Treble(20); 3]);
    s.darts(&[Treble(19), Single(20), Single(10)]);
    s.darts(&[Single(17), Single(1), Double(8)]);
    s
}

#[test]
fn dart_entry_statistics() {
    // Darts: 8 + 9 = 17, points 602: 602 / 17 × 3 = 106.235…
    // Trebles: T20 ×6, T12, T19 = 8 of 17: 47% (8/17).
    // Darts at a double: 1 + 2 = 3, doubles hit 2: 67% (2/3).
    // Per double: BULL 1/1, D17 0/1, D8 1/1.
    // Hits by segment: 20 = 6 T20 + 1 S20 = 7; 10 = 2 (S10 twice);
    // 25 = outer bull + bull = 2; 1, 8, 12, 17, 19 once each. One miss.
    let t = PlayerTotals::from_match(&dart_entry_match().state(), 0);
    assert_eq!((t.points, t.darts), (602, 17));
    assert_close(t.three_dart_average(), 602.0 * 3.0 / 17.0);
    let d = &t.dart_detail;
    assert_eq!(d.treble_rate().to_string(), "47% (8/17)");
    assert_eq!(t.checkout_percentage().to_string(), "67% (2/3)");
    assert_eq!(d.doubles.get(&Dart::Bull), Some(&Ratio::new(1, 1)));
    assert_eq!(d.doubles.get(&Dart::Double(17)), Some(&Ratio::new(0, 1)));
    assert_eq!(d.doubles.get(&Dart::Double(8)), Some(&Ratio::new(1, 1)));
    assert_eq!(d.doubles.len(), 3);
    assert_eq!(d.hits.get(&Dart::Treble(20)), Some(&6));
    assert_eq!(d.hits.get(&Dart::Miss), Some(&1));
    assert_eq!(d.hits.values().sum::<u32>(), 17);
    assert_eq!(
        d.most_hit_segments(),
        vec![
            (20, 7),
            (10, 2),
            (25, 2),
            (1, 1),
            (8, 1),
            (12, 1),
            (17, 1),
            (19, 1)
        ]
    );
    assert_eq!(t.highest_checkout, Some(60));
    assert_eq!((t.legs_finished, t.best_leg), (2, Some(8)));
    assert_close(t.darts_per_leg(), 8.5);
}

#[test]
fn total_entry_has_no_dart_detail() {
    let t = PlayerTotals::from_match(&solo_301().state(), 0);
    assert_eq!(t.dart_detail, DartTotals::default());
    assert_eq!(t.dart_detail.treble_rate().to_string(), "—");
}

#[test]
fn score_bands_do_not_overlap() {
    use ScoreBand::*;
    let cases = [
        (0, None),
        (59, None),
        (60, Some(Sixty)),
        (99, Some(Sixty)),
        (100, Some(Ton)),
        (139, Some(Ton)),
        (140, Some(TonForty)),
        (179, Some(TonForty)),
        (180, Some(OneEighty)),
    ];
    for (points, band) in cases {
        assert_eq!(ScoreBand::of(points), band, "{points}");
    }
}

#[test]
fn ratio_display_shows_counts_beside_the_percentage() {
    assert_eq!(Ratio::new(4, 12).to_string(), "33% (4/12)");
    assert_eq!(Ratio::new(2, 3).to_string(), "67% (2/3)");
    assert_eq!(Ratio::new(1, 8).to_string(), "13% (1/8)"); // 12.5 rounds up
    assert_eq!(Ratio::new(0, 0).to_string(), "—");
    assert_eq!(Ratio::new(0, 0).percent(), None);
    assert_eq!(Ratio::new(1, 4).percent(), Some(25.0));
}

#[test]
fn merging_sums_raw_totals_instead_of_averaging_averages() {
    // Two-player P0 (992 points, 30 darts, avg 99.2) + solo 301 (301 points,
    // 15 darts, avg 60.2): 1293 / 45 × 3 = 86.2, not (99.2 + 60.2) / 2 = 79.7.
    // Checkout 1/1 + 1/3 = 2/4. Highest checkout max(121, 40) = 121. Best
    // leg min(12, 15) = 12; darts per leg (12 + 15) / 2 = 13.5.
    let mut t = PlayerTotals::from_match(&two_player_match().state(), 0);
    t.merge(&PlayerTotals::from_match(&solo_301().state(), 0));
    assert_eq!((t.points, t.darts), (1293, 45));
    assert_close(t.three_dart_average(), 86.2);
    assert_eq!(t.checkout_percentage(), Ratio::new(2, 4));
    assert_eq!(t.highest_checkout, Some(121));
    assert_eq!(t.best_leg, Some(12));
    assert_close(t.darts_per_leg(), 13.5);
    assert_eq!(t.matches_played, 2);
    assert_eq!(t.matches, Record { won: 0, lost: 1 });
    assert_eq!(t.bust_rate(), Ratio::new(1, 15));
}

#[test]
fn empty_totals_have_no_averages() {
    let t = PlayerTotals::default();
    assert_eq!(t.three_dart_average(), None);
    assert_eq!(t.first9_average(), None);
    assert_eq!(t.darts_per_leg(), None);
    assert_eq!(t.checkout_percentage().to_string(), "—");
}

#[test]
fn live_stats_during_play() {
    // 501, first to 2. Leg 1: P0 180, P1 60, P0 180 (141), P1 60, P0 141 out
    // in 3 darts. Leg 2 (P1 starts): P1 45, P0 81.
    // P0: match (501 + 81) / 12 × 3 = 145.5, leg 81 / 3 × 3 = 81, last 81,
    // leg darts 3, match darts 12.
    // P1: match (60 + 60 + 45) / 9 × 3 = 55, leg 45, last 45.
    let mut s = Script::new(501, &[HUMAN, HUMAN], 2);
    for p in [180, 60, 180, 60] {
        s.score(p);
    }
    s.checkout(141, 3, Some(1));
    s.score(45);
    s.score(81);
    let st = s.state();
    let p0 = LiveStats::of(&st, 0);
    assert_close(p0.match_average, 145.5);
    assert_close(p0.leg_average, 81.0);
    assert_eq!((p0.leg_darts, p0.match_darts), (3, 12));
    assert_eq!(
        p0.last_visit,
        Some(LastVisit {
            scored: 81,
            bust: false,
            darts_thrown: 3,
            checkout: false
        })
    );
    let p1 = LiveStats::of(&st, 1);
    assert_close(p1.match_average, 55.0);
    assert_close(p1.leg_average, 45.0);
    assert_eq!(p1.last_visit.map(|v| v.scored), Some(45));
}

#[test]
fn live_stats_before_the_first_visit() {
    let s = Script::new(501, &[HUMAN, HUMAN], 1);
    let live = LiveStats::of(&s.state(), 1);
    assert_eq!(live.match_average, None);
    assert_eq!(live.leg_average, None);
    assert_eq!(live.last_visit, None);
    assert_eq!((live.leg_darts, live.match_darts), (0, 0));
}

#[test]
fn match_summary_compares_players_leg_by_leg() {
    // Same match as two_player_match. Leg 1: P0 12 darts 501 → 125.25,
    // P1 9 darts 299 → 99.666…, won by P0 with 121. Leg 2: P1 9 darts 501
    // → 167, P0 6 darts 90 → 45, won by P1 with 141. Leg 3: P0 12 darts
    // 401 → 100.25, P1 11 darts 501 → 136.636…, won by P1 with 100.
    let summary = MatchSummary::of(&two_player_match().state());
    assert_eq!(summary.winner, Some(1));
    assert_eq!(summary.players.len(), 2);
    assert_eq!(summary.players[0].player, PlayerId(100));
    assert_eq!(summary.players[0].opponents, Opponents::Humans);
    assert_close(summary.players[0].totals.three_dart_average(), 99.2);

    let legs = &summary.legs;
    assert_eq!(legs.len(), 3);
    let starters: Vec<usize> = legs.iter().map(|l| l.starter).collect();
    let winners: Vec<Option<usize>> = legs.iter().map(|l| l.winner).collect();
    let checkouts: Vec<Option<u16>> = legs.iter().map(|l| l.checkout).collect();
    assert_eq!(starters, [0, 1, 0]);
    assert_eq!(winners, [Some(0), Some(1), Some(1)]);
    assert_eq!(checkouts, [Some(121), Some(141), Some(100)]);
    let p = |leg: usize, player: usize| &legs[leg].players[player];
    assert_eq!((p(0, 0).points, p(0, 0).darts), (501, 12));
    assert_close(p(0, 0).average(), 125.25);
    assert_close(p(0, 1).average(), 299.0 / 3.0);
    assert_close(p(1, 1).average(), 167.0);
    assert_close(p(1, 0).average(), 45.0);
    assert_close(p(2, 0).average(), 100.25);
    assert_eq!((p(2, 1).points, p(2, 1).darts), (501, 11));
}

#[test]
fn opponents_and_filters_keep_bot_numbers_apart() {
    // Match A: human 1 vs bot 2; human 1 throws 180, the bot 60.
    // Match B: human 1 vs human 3; human 1 throws 60, human 3 100.
    let bot = PlayerKind::Bot { level: 60 };
    let mut a = Script::with_ids(&[(1, HUMAN), (2, bot)]);
    a.score(180);
    a.score(60);
    let mut b = Script::with_ids(&[(1, HUMAN), (3, HUMAN)]);
    b.score(60);
    b.score(100);
    let mut all = MatchSummary::of(&a.state()).players;
    all.extend(MatchSummary::of(&b.state()).players);
    assert_eq!(all[0].opponents, Opponents::Bots);
    assert_eq!(all[1].opponents, Opponents::Humans);
    assert_eq!(all[1].kind, bot);

    // Human 1 against anyone: 180 + 60 in 6 darts = 120.
    let any = totals_for(PlayerId(1), &all, OpponentFilter::Any);
    assert_eq!((any.points, any.darts), (240, 6));
    // Against bots only: 180. Against humans only: 60.
    assert_eq!(
        totals_for(PlayerId(1), &all, OpponentFilter::Bots).points,
        180
    );
    assert_eq!(
        totals_for(PlayerId(1), &all, OpponentFilter::Humans).points,
        60
    );
    // The bot's own numbers stay with the bot.
    assert_eq!(
        totals_for(PlayerId(2), &all, OpponentFilter::Any).points,
        60
    );
    assert_eq!(
        totals_for(PlayerId(1), &all, OpponentFilter::Solo),
        PlayerTotals::default()
    );
}

#[test]
fn abandoned_matches_are_counted_apart_from_wins_and_losses() {
    // abandoned_match: stopped in leg 2 with no winner. Both players get one
    // abandoned match and no win or loss. two_player_match is won, so it
    // adds no abandoned match; merging gives 1 abandoned, P0 0–1 in matches.
    let state = abandoned_match().state();
    for p in 0..2 {
        let t = PlayerTotals::from_match(&state, p);
        assert_eq!(t.matches_abandoned, 1);
        assert_eq!(t.matches, Record::default());
    }
    let mut t = PlayerTotals::from_match(&two_player_match().state(), 0);
    assert_eq!(t.matches_abandoned, 0);
    t.merge(&PlayerTotals::from_match(&state, 0));
    assert_eq!(t.matches_abandoned, 1);
    assert_eq!(t.matches, Record { won: 0, lost: 1 });
    assert_eq!(t.matches_played, 2);
}

#[test]
fn totals_for_one_leg() {
    // two_player_match, leg 3 for P1: 140 + 140 + 121 + 100 = 501 in
    // 3 + 3 + 3 + 2 = 11 darts: 501 / 11 × 3 = 136.636…; first 9: 401 / 9 × 3
    // = 133.666…; checkout 1/1 from 100; won the leg P0 started: a break.
    let state = two_player_match().state();
    let t = PlayerTotals::from_leg(&state.legs()[2], 1, 2);
    assert_eq!(t.matches_played, 0);
    assert_eq!((t.points, t.darts), (501, 11));
    assert_close(t.three_dart_average(), 501.0 * 3.0 / 11.0);
    assert_close(t.first9_average(), 401.0 / 3.0);
    assert_eq!(t.checkout_percentage().to_string(), "100% (1/1)");
    assert_eq!(t.highest_checkout, Some(100));
    assert_eq!(t.best_leg, Some(11));
    assert_eq!(t.legs, Record { won: 1, lost: 0 });
    assert_eq!(t.breaks, Ratio::new(1, 1));
}

#[test]
fn hit_map_by_segment_and_ring() {
    // dart_entry_match: T20 ×6 and S20 once; S10 twice; outer bull and bull
    // once each; T12, T19, S17, S1 and D8 once; one miss. 17 darts.
    let t = PlayerTotals::from_match(&dart_entry_match().state(), 0);
    let map = t.dart_detail.hit_map();
    assert_eq!(map.len(), 21, "20 segments and the bull");
    let order: Vec<u8> = map.iter().map(|s| s.segment).collect();
    assert_eq!(
        order,
        [
            20, 1, 18, 4, 13, 6, 10, 15, 2, 17, 3, 19, 7, 16, 8, 11, 14, 9, 12, 5, 25
        ]
    );
    let seg = |n: u8| *map.iter().find(|s| s.segment == n).unwrap();
    let hits = |s: SegmentHits| (s.single, s.double, s.treble);
    assert_eq!(hits(seg(20)), (1, 0, 6));
    assert_eq!(hits(seg(10)), (2, 0, 0));
    assert_eq!(hits(seg(25)), (1, 1, 0));
    assert_eq!(hits(seg(8)), (0, 1, 0));
    assert_eq!(hits(seg(12)), (0, 0, 1));
    assert_eq!(hits(seg(18)), (0, 0, 0));
    assert_eq!(seg(20).total(), 7);
    assert_eq!(t.dart_detail.misses(), 1);
    // Every dart is on the map or a miss: 16 + 1 = 17.
    assert_eq!(map.iter().map(SegmentHits::total).sum::<u32>(), 16);
    assert!(t.dart_detail.has_data());
    assert!(
        !PlayerTotals::from_match(&solo_301().state(), 0)
            .dart_detail
            .has_data()
    );
}

// ---------------------------------------------------------------------------
// History: filters, progress over time and personal bests.

use super::history::{MatchOutcome, PlayerHistory, StatsFilter};

const DAY: i64 = 86_400_000;
const DAY0: i64 = 1_766_000_000_000;
const H: PlayerId = PlayerId(100);

/// The script's events as match `id`, started on day `day`.
fn on_day(script: Script, id: u128, day: i64) -> MatchState {
    let events: Vec<Event> = script
        .events
        .into_iter()
        .enumerate()
        .map(|(i, mut e)| {
            e.match_id = MatchId(id);
            e.timestamp = Timestamp(DAY0 + day * DAY + i as i64 * 1000);
            e
        })
        .collect();
    MatchState::replay(&events).expect("valid")
}

/// H (player 100) plays, in this order of days:
///
/// | match | day | what | H points / darts | first 9 | checkout | 180s | best leg | highest out |
/// |---|---|---|---|---|---|---|---|---|
/// | 1 | 1 | two_player_match, lost | 992 / 30 | 770 / 24 | 1/1 | 1 | 12 | 121 |
/// | 2 | 2 | solo_301 (301), finished | 301 / 15 | 240 / 9 | 1/3 | 1 | 15 | 40 |
/// | 3 | 3 | abandoned_match, stopped | 546 / 15 | 425 / 12 | 1/1 | 1 | 12 | 121 |
/// | 4 | 4 | still being played: left out | — | | | | | |
/// | 5 | 5 | 180, then stopped: no leg finished | 180 / 3 | 180 / 3 | 0/0 | 1 | — | — |
///
/// Match 3, first 9: leg 1 140 + 180 + 60 = 380 in 9, the unfinished leg
/// 45 in 3: 425 / 12. Its leg 1 visits before the checkout start above 170
/// (no dart at a double), the 45 starts at 501: checkout 1/1.
/// Match 2 is passed in first to check the sort by start time.
fn history_matches() -> Vec<MatchState> {
    let mut in_play = Script::new(501, &[HUMAN, HUMAN], 1);
    in_play.score(180);
    let mut short = Script::new(501, &[HUMAN, HUMAN], 1);
    short.score(180);
    short.score(60);
    short.push(EventKind::MatchEnded(crate::event::MatchEnd::Abandoned));
    vec![
        on_day(solo_301(), 2, 2),
        on_day(two_player_match(), 1, 1),
        on_day(abandoned_match(), 3, 3),
        on_day(in_play, 4, 4),
        on_day(short, 5, 5),
    ]
}

#[test]
fn history_keeps_finished_and_stopped_matches_in_time_order() {
    let states = history_matches();
    let h = PlayerHistory::build(H, &states, &StatsFilter::default());
    let ids: Vec<u128> = h.matches.iter().map(|m| m.match_id.0).collect();
    assert_eq!(ids, [1, 2, 3, 5], "the match in play is left out");
    let outcomes: Vec<MatchOutcome> = h.matches.iter().map(|m| m.outcome).collect();
    use MatchOutcome::*;
    assert_eq!(outcomes, [Lost, Finished, Stopped, Stopped]);
    // Totals: 992 + 301 + 546 + 180 = 2019 points in 30 + 15 + 15 + 3 = 63
    // darts: 2019 / 63 × 3 = 96.142857…
    let t = &h.totals;
    assert_eq!((t.points, t.darts), (2019, 63));
    assert_close(t.three_dart_average(), 2019.0 / 21.0);
    // Won 0, lost 1 (match 1), stopped 2 (matches 3 and 5); 4 played.
    assert_eq!(t.matches, Record { won: 0, lost: 1 });
    assert_eq!(t.matches_abandoned, 2);
    assert_eq!(t.matches_played, 4);
    assert_eq!(t.scores_180, 4);
}

#[test]
fn progress_rolls_over_raw_totals() {
    // Window 2:
    // match 1: 99.2 | rolling 99.2 | first 9 96.25 / 96.25 | 1/1 and 1/1
    // match 2: 60.2 | (992 + 301) / (30 + 15) × 3 = 86.2
    //          first 9 80 | (770 + 240) / (24 + 9) × 3 = 91.8181…
    //          checkout 1/3 | 2/4
    // match 3: 109.2 | (301 + 546) / (15 + 15) × 3 = 84.7
    //          first 9 106.25 | (240 + 425) / (9 + 12) × 3 = 95
    //          checkout 1/1 | 2/4
    // match 5: 180 | (546 + 180) / (15 + 3) × 3 = 121; checkout 0/0 "—" |
    //          1/1
    // An average of the two match averages would give (99.2 + 60.2) / 2 =
    // 79.7 for match 2, not 86.2.
    let states = history_matches();
    let p = PlayerHistory::build(H, &states, &StatsFilter::default()).progress(2);
    assert_eq!(p.len(), 4);
    assert_eq!(p[0].started, Timestamp(DAY0 + DAY));
    assert_close(p[0].average, 99.2);
    assert_close(p[0].rolling_average, 99.2);
    assert_close(p[0].first9, 96.25);
    assert_close(p[0].rolling_first9, 96.25);
    assert_close(p[1].average, 60.2);
    assert_close(p[1].rolling_average, 86.2);
    assert_close(p[1].first9, 80.0);
    assert_close(p[1].rolling_first9, 1010.0 / 11.0);
    assert_eq!(p[1].checkout, Ratio::new(1, 3));
    assert_eq!(p[1].rolling_checkout, Ratio::new(2, 4));
    assert_close(p[2].average, 109.2);
    assert_close(p[2].rolling_average, 84.7);
    assert_close(p[2].first9, 106.25);
    assert_close(p[2].rolling_first9, 95.0);
    assert_eq!(p[2].rolling_checkout, Ratio::new(2, 4));
    assert_close(p[3].average, 180.0);
    assert_close(p[3].rolling_average, 121.0);
    assert_eq!(p[3].checkout.to_string(), "—");
    assert_eq!(p[3].rolling_checkout, Ratio::new(1, 1));
}

#[test]
fn personal_bests_take_the_earliest_of_equal_values() {
    // Best average: match 3, 109.2. Match 5 has 180 but no finished leg, so
    // it does not qualify. Best leg 12 (matches 1 and 3: match 1 first).
    // Highest checkout 121 (matches 1 and 3: match 1). Most 180s: 1 in
    // every match: match 1.
    let states = history_matches();
    let b = PlayerHistory::build(H, &states, &StatsFilter::default()).bests();
    let avg = b.average.unwrap();
    assert_eq!(avg.match_id, MatchId(3));
    assert_close(Some(avg.value), 109.2);
    assert_eq!(avg.started, Timestamp(DAY0 + 3 * DAY));
    let leg = b.best_leg.unwrap();
    assert_eq!((leg.value, leg.match_id), (12, MatchId(1)));
    let out = b.highest_checkout.unwrap();
    assert_eq!((out.value, out.match_id), (121, MatchId(1)));
    let tons = b.most_180s.unwrap();
    assert_eq!((tons.value, tons.match_id), (1, MatchId(1)));
}

#[test]
fn history_filters_by_period_game_and_opponents() {
    let states = history_matches();
    let ids = |f: StatsFilter| -> Vec<u128> {
        PlayerHistory::build(H, &states, &f)
            .matches
            .iter()
            .map(|m| m.match_id.0)
            .collect()
    };
    // Period: from the start of day 2 to the start of day 5 (exclusive).
    let period = StatsFilter {
        since: Some(Timestamp(DAY0 + 2 * DAY)),
        until: Some(Timestamp(DAY0 + 5 * DAY)),
        ..StatsFilter::default()
    };
    assert_eq!(ids(period), [2, 3]);
    // In that period the best leg and highest checkout come from match 3.
    let b = PlayerHistory::build(H, &states, &period).bests();
    assert_eq!(b.best_leg.unwrap().match_id, MatchId(3));
    assert_eq!(b.highest_checkout.unwrap().match_id, MatchId(3));
    // Game: only match 2 is 301; 701 has nothing.
    let game = |start| StatsFilter {
        start: Some(start),
        ..StatsFilter::default()
    };
    assert_eq!(ids(game(301)), [2]);
    assert_eq!(ids(game(501)), [1, 3, 5]);
    assert!(ids(game(701)).is_empty());
    // Opponents.
    let opp = |opponents| StatsFilter {
        opponents,
        ..StatsFilter::default()
    };
    assert_eq!(ids(opp(OpponentFilter::Humans)), [1, 3, 5]);
    assert_eq!(ids(opp(OpponentFilter::Solo)), [2]);
    assert!(ids(opp(OpponentFilter::Bots)).is_empty());
    // An empty history has no averages and no bests.
    let none = PlayerHistory::build(H, &states, &game(701));
    assert_eq!(none.totals.three_dart_average(), None);
    assert_eq!(none.bests(), Default::default());
    assert!(none.progress(5).is_empty());
}

#[test]
fn history_of_a_bot_stays_apart_from_humans() {
    // Human 1 vs bot 2 (bot throws 60), then the match is stopped. The
    // human's history holds only the human's 180; the bot's only its 60.
    let bot = PlayerKind::Bot { level: 60 };
    let mut a = Script::with_ids(&[(1, HUMAN), (2, bot)]);
    a.score(180);
    a.score(60);
    a.push(EventKind::MatchEnded(crate::event::MatchEnd::Abandoned));
    let states = [a.state()];
    let human = PlayerHistory::build(PlayerId(1), &states, &StatsFilter::default());
    assert_eq!(human.totals.points, 180);
    assert_eq!(human.matches[0].opponents, Opponents::Bots);
    let b = PlayerHistory::build(PlayerId(2), &states, &StatsFilter::default());
    assert_eq!(b.totals.points, 60);
    assert_eq!(b.matches[0].kind, bot);
}
