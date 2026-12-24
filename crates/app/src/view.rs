//! Plain data for the game and summary screens, computed from the match
//! state. No Slint types here, so it can be tested; `ui.rs` converts it.

use darts_core::checkout::{self, Suggestion};
use darts_core::event::{MatchConfig, MatchEnd};
use darts_core::stats::{LiveStats, MatchSummary, PlayerTotals};
use darts_core::x01::MatchState;

use crate::prefs::PanelStat;
use crate::rust_edge;

/// Darts left at the start of a visit. In total entry, suggestions are
/// always for the start of the visit.
pub const DARTS_PER_VISIT: u8 = 3;

/// One part of the checkout route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteView {
    /// Targets in order, e.g. ["T19", "D12"]. The first is shown at full
    /// strength, the rest at 70 %.
    pub targets: Vec<String>,
    /// For "S13, leaves 32": the score left after the only target shown.
    pub leaves: Option<u16>,
}

impl RouteView {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }
}

/// The route to show for `remaining` with `darts_left` darts. Formats the
/// suggestion with the app's own notation (DESIGN.md: next dart, then later
/// darts; nothing when there is no route).
pub fn route_view(remaining: u16, darts_left: u8, opponent_can_finish: bool) -> RouteView {
    match checkout::suggest(remaining, darts_left, opponent_can_finish) {
        Suggestion::Finish(route) => RouteView {
            targets: route.darts().iter().map(|d| d.label()).collect(),
            leaves: None,
        },
        Suggestion::Next { target, leaves } => RouteView {
            targets: vec![target.label()],
            leaves: Some(leaves),
        },
        Suggestion::SetUp(dart) => RouteView {
            targets: vec![dart.label()],
            leaves: None,
        },
        Suggestion::Nothing => RouteView {
            targets: Vec::new(),
            leaves: None,
        },
    }
}

/// An average for display: "58.4", or "—" when unknown.
pub fn average_text(avg: Option<f64>) -> String {
    match avg {
        Some(a) => format!("{a:.1}"),
        None => "—".to_owned(),
    }
}

/// One quiet figure on a panel, ready to show after its label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatValue {
    pub kind: PanelStat,
    /// "83.7", "33% (4/12)", "9"; "—" when unknown.
    pub value: String,
    /// Last visit only: it was a bust.
    pub bust: bool,
}

/// The round the current leg is in: the next visit of the player to throw.
/// Once the match is won, the last round played.
pub fn leg_round(state: &MatchState) -> u32 {
    let leg = state.current_leg();
    let visits = |p: usize| leg.visits.iter().filter(|v| v.visit.player == p).count() as u32;
    match state.current_player() {
        Some(p) => visits(p) + 1,
        None => (0..state.config().players.len())
            .map(visits)
            .max()
            .unwrap_or(0)
            .max(1),
    }
}

/// The chosen figures for one player, in the order given.
pub fn panel_stats(state: &MatchState, player: usize, chosen: &[PanelStat]) -> Vec<StatValue> {
    let live = LiveStats::of(state, player);
    // Match totals are only built when a figure needs them.
    let totals = chosen
        .iter()
        .any(|k| matches!(k, PanelStat::First9 | PanelStat::Checkout))
        .then(|| PlayerTotals::from_match(state, player));
    chosen
        .iter()
        .map(|&kind| {
            let (value, bust) = match kind {
                PanelStat::LastVisit => match live.last_visit {
                    Some(v) => (v.scored.to_string(), v.bust),
                    None => ("—".to_owned(), false),
                },
                PanelStat::MatchAverage => (average_text(live.match_average), false),
                PanelStat::LegAverage => (average_text(live.leg_average), false),
                PanelStat::First9 => (
                    average_text(totals.as_ref().and_then(PlayerTotals::first9_average)),
                    false,
                ),
                PanelStat::Darts => (live.leg_darts.to_string(), false),
                PanelStat::Round => (leg_round(state).to_string(), false),
                PanelStat::Checkout => (
                    totals.as_ref().map_or_else(
                        || "—".to_owned(),
                        // Without darts at a double (prompts off), the
                        // share of finish chances taken stands in.
                        |t| match t.checkout_percentage() {
                            r if r.percent().is_some() => r.to_string(),
                            _ => t.checkout_chances().to_string(),
                        },
                    ),
                    false,
                ),
            };
            StatValue { kind, value, bust }
        })
        .collect()
}

/// One player panel.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelView {
    pub index: usize,
    pub name: String,
    pub remaining: u16,
    /// Rust level: (start − remaining) / start, 0 to 1.
    pub level: f32,
    /// Remaining score and rust level before this player's last visit in
    /// the current leg (the same as now when there is none): where a
    /// delayed count starts.
    pub before: u16,
    pub level_before: f32,
    /// At the start of a leg, before anyone has thrown in it: the
    /// remaining score the previous leg ended with (the same as now
    /// otherwise). The panel holds it while the won leg's moment plays.
    pub leg_before: u16,
    pub active: bool,
    pub route: RouteView,
    pub average: String,
    pub leg_average: String,
    /// Points that counted in the last visit, with `last_bust`.
    pub last: Option<u16>,
    pub last_bust: bool,
    pub legs: u8,
    pub sets: u8,
    pub darts_in_leg: u32,
    /// This player's visits in the current leg, oldest first: the points,
    /// or -1 for a bust.
    pub history: Vec<i32>,
    pub edge: rust_edge::Edge,
    /// The figures chosen in settings.
    pub stats: Vec<StatValue>,
    /// Flakes for a won leg on this panel.
    pub flakes: Vec<rust_edge::Flake>,
}

/// The whole game screen apart from transient messages.
#[derive(Debug, Clone, PartialEq)]
pub struct GameView {
    pub panels: Vec<PanelView>,
    /// Index of the active player, if the match has no winner yet.
    pub active: Option<usize>,
    /// Throwing order for the other panels: the players after the active
    /// one, in order.
    pub order: Vec<usize>,
    pub uses_sets: bool,
    pub legs_to_win: u8,
    pub sets_to_win: u8,
    pub start: u16,
    /// 1-based leg number in the match.
    pub leg_number: u16,
}

pub fn rust_level(start: u16, remaining: u16) -> f32 {
    if start == 0 {
        return 0.0;
    }
    (f32::from(start.saturating_sub(remaining)) / f32::from(start)).clamp(0.0, 1.0)
}

/// Whose turn it is, or the winner once the match is won (so the last
/// panel stays in place on the summary).
fn focus_player(state: &MatchState) -> usize {
    state.current_player().or(state.winner()).unwrap_or(0)
}

pub fn game_view(state: &MatchState, chosen: &[PanelStat]) -> GameView {
    let config: &MatchConfig = state.config();
    let n = config.players.len();
    let start = state.start_score();
    let active = state.current_player();
    let focus = focus_player(state);
    let leg = state.current_leg();
    let match_id = state.match_id().0;
    let panels = config
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let remaining = state.remaining(i);
            let before = leg
                .visits
                .iter()
                .rfind(|v| v.visit.player == i)
                .map_or(remaining, |v| v.remaining_before);
            let legs = state.legs();
            let leg_before = match legs {
                [.., prev, cur] if cur.visits.is_empty() => prev.remaining(i, start),
                _ => remaining,
            };
            let live = LiveStats::of(state, i);
            let route = if active == Some(i) {
                let others = (0..n).filter(|&j| j != i).map(|j| state.remaining(j));
                route_view(
                    remaining,
                    DARTS_PER_VISIT,
                    checkout::opponent_can_finish(others),
                )
            } else {
                route_view(0, 0, false)
            };
            PanelView {
                index: i,
                name: p.name.clone(),
                remaining,
                level: rust_level(start, remaining),
                before,
                level_before: rust_level(start, before),
                leg_before,
                active: active == Some(i),
                route,
                average: average_text(live.match_average),
                leg_average: average_text(live.leg_average),
                last: live.last_visit.map(|v| v.scored),
                last_bust: live.last_visit.is_some_and(|v| v.bust),
                legs: state.legs_won_in_set()[i],
                sets: state.sets_won()[i],
                darts_in_leg: live.leg_darts,
                history: leg
                    .visits
                    .iter()
                    .filter(|v| v.visit.player == i)
                    .map(|v| {
                        if v.visit.bust {
                            -1
                        } else {
                            i32::from(v.scored)
                        }
                    })
                    .collect(),
                edge: rust_edge::edge(match_id, leg.number, i),
                stats: panel_stats(state, i, chosen),
                // The leg just won is the one before the current leg.
                flakes: rust_edge::flakes(match_id, leg.number.saturating_sub(1), i),
            }
        })
        .collect();
    let order = (1..n).map(|k| (focus + k) % n).collect();
    GameView {
        panels,
        active,
        order,
        uses_sets: config.format.sets_to_win.is_some(),
        legs_to_win: config.format.legs_to_win,
        sets_to_win: config.format.sets_to_win.unwrap_or(0),
        start,
        leg_number: leg.number + 1,
    }
}

/// One row of the summary comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPlayer {
    pub name: String,
    pub won: bool,
    pub legs_won: u32,
    pub sets_won: u8,
    pub average: String,
    pub first9: String,
    pub checkout: String,
    pub highest_checkout: String,
    pub scores_180: u32,
    pub scores_140: u32,
    pub scores_100: u32,
    /// Fewest darts in a won leg, or "—".
    pub best_leg: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLeg {
    /// 1-based leg number in the match.
    pub number: u16,
    pub winner: Option<String>,
    pub checkout: Option<u16>,
    /// Darts thrown by the winner, if any.
    pub winner_darts: Option<u32>,
    /// Average per player, in player order.
    pub averages: Vec<String>,
    /// Per player, the leg average as a share of the best leg average in
    /// the match, in thousandths (0 when unknown): the length of its bar.
    pub bars: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryView {
    pub winner: Option<String>,
    pub players: Vec<SummaryPlayer>,
    pub legs: Vec<SummaryLeg>,
    pub uses_sets: bool,
    /// The match was ended before anyone won.
    pub ended_early: bool,
    /// When ended early: the 1-based leg it stopped in.
    pub stopped_in_leg: Option<u16>,
}

pub fn summary_view(state: &MatchState) -> SummaryView {
    let summary = MatchSummary::of(state);
    let names: Vec<String> = state
        .config()
        .players
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let players = summary
        .players
        .iter()
        .map(|p| {
            let t = &p.totals;
            SummaryPlayer {
                name: names[p.index].clone(),
                won: summary.winner == Some(p.index),
                legs_won: t.legs.won,
                sets_won: state.sets_won()[p.index],
                average: average_text(t.three_dart_average()),
                first9: average_text(t.first9_average()),
                checkout: t.checkout_percentage().to_string(),
                highest_checkout: t
                    .highest_checkout
                    .map_or_else(|| "—".to_owned(), |c| c.to_string()),
                scores_180: t.scores_180,
                scores_140: t.scores_140_plus,
                scores_100: t.scores_100_plus,
                best_leg: t.best_leg.map_or_else(|| "—".to_owned(), |b| b.to_string()),
            }
        })
        .collect();
    let ended_early = state.closed() == Some(MatchEnd::Abandoned);
    let unfinished = state.current_leg().number;
    let best_leg_avg = summary
        .legs
        .iter()
        .flat_map(|l| l.players.iter().filter_map(|p| p.average()))
        .fold(0.0_f64, f64::max);
    // Won legs; after an early end, also the leg it stopped in, if any
    // visit was thrown in it.
    let legs = summary
        .legs
        .iter()
        .filter(|l| l.winner.is_some() || (ended_early && l.number == unfinished))
        .map(|l| SummaryLeg {
            number: l.number + 1,
            winner: l.winner.map(|w| names[w].clone()),
            checkout: l.checkout,
            winner_darts: l.winner.map(|w| l.players[w].darts),
            averages: l
                .players
                .iter()
                .map(|p| average_text(p.average()))
                .collect(),
            bars: l
                .players
                .iter()
                .map(|p| match p.average() {
                    Some(a) if best_leg_avg > 0.0 => (a / best_leg_avg * 1000.0).round() as u16,
                    _ => 0,
                })
                .collect(),
        })
        .collect();
    SummaryView {
        winner: summary.winner.map(|w| names[w].clone()),
        players,
        legs,
        uses_sets: state.config().format.sets_to_win.is_some(),
        ended_early,
        stopped_in_leg: ended_early.then_some(unfinished + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{TestSource, config};
    use crate::session::{EventLog, Session};
    use darts_core::event::{Event, Visit};

    struct NoLog;
    impl EventLog for NoLog {
        fn append(&self, _: &Event) -> anyhow::Result<()> {
            Ok(())
        }
    }

    fn visit(player: usize, points: u16, n: u8, dad: Option<u8>) -> Visit {
        Visit {
            player,
            points: Some(points),
            darts_thrown: n,
            bust: false,
            darts: None,
            darts_at_double: dad,
            source: None,
        }
    }

    #[test]
    fn routes_follow_checkouts_md_examples() {
        assert_eq!(route_view(40, 3, true).targets, vec!["D20"]);
        assert_eq!(route_view(130, 3, false).targets, vec!["T20", "T20", "D5"]);
        let next = route_view(45, 1, false);
        assert_eq!(next.targets, vec!["S13"]);
        assert_eq!(next.leaves, Some(32));
        assert!(route_view(169, 3, true).is_empty());
        assert!(route_view(501, 3, true).is_empty());
        assert_eq!(route_view(99, 2, true).targets, vec!["T19"]);
        assert_eq!(route_view(70, 2, true).targets, vec!["T20", "D5"]);
        assert_eq!(route_view(70, 2, false).targets, vec!["T18", "D8"]);
    }

    #[test]
    fn rust_level_is_points_scored_over_start() {
        assert_eq!(rust_level(501, 501), 0.0);
        assert_eq!(rust_level(501, 0), 1.0);
        assert!((rust_level(500, 250) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn averages_show_a_dash_when_unknown() {
        assert_eq!(average_text(None), "—");
        assert_eq!(average_text(Some(58.4444)), "58.4");
    }

    #[test]
    fn game_view_marks_turn_route_and_order() {
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(3, 301, 1)).unwrap();
        s.record(&NoLog, &mut src, visit(0, 180, 3, Some(0)))
            .unwrap();
        let v = game_view(s.state(), &PanelStat::defaults());
        assert_eq!(v.active, Some(1));
        assert!(v.panels[1].active && !v.panels[0].active);
        assert_eq!(v.order, vec![2, 0]);
        assert!(
            v.panels[0].route.is_empty(),
            "only the active player gets a route"
        );
        assert_eq!(v.panels[0].remaining, 121);
        assert_eq!(v.panels[0].before, 301);
        assert_eq!(v.panels[1].before, 301);
        assert_eq!(v.panels[0].leg_before, 121);
        assert_eq!(v.panels[0].last, Some(180));
        assert_eq!(v.panels[0].average, "180.0");
        assert_eq!(v.panels[1].average, "—");
        // 301 left for player 2: no route.
        assert!(v.panels[1].route.is_empty());
        s.record(&NoLog, &mut src, visit(1, 0, 3, Some(0))).unwrap();
        s.record(&NoLog, &mut src, visit(2, 0, 3, Some(0))).unwrap();
        // Player 1 has 121 left: T20 T11 D14 per CHECKOUTS.md.
        let v = game_view(s.state(), &PanelStat::defaults());
        assert_eq!(v.active, Some(0));
        assert_eq!(v.panels[0].route.targets.len(), 3);
    }

    #[test]
    fn history_lists_this_legs_visits_with_busts() {
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(2, 301, 2)).unwrap();
        s.record(&NoLog, &mut src, visit(0, 100, 3, None)).unwrap();
        s.record(&NoLog, &mut src, visit(1, 60, 3, None)).unwrap();
        s.record(&NoLog, &mut src, visit(0, 140, 3, None)).unwrap();
        s.record(&NoLog, &mut src, visit(1, 45, 3, None)).unwrap();
        // 61 left: 70 is a bust.
        s.record(
            &NoLog,
            &mut src,
            Visit {
                bust: true,
                ..visit(0, 70, 3, None)
            },
        )
        .unwrap();
        let v = game_view(s.state(), &PanelStat::defaults());
        assert_eq!(v.panels[0].history, vec![100, 140, -1]);
        assert_eq!(v.panels[1].history, vec![60, 45]);
    }

    #[test]
    fn panel_stats_follow_the_choice_and_show_unknowns() {
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(2, 301, 1)).unwrap();
        let all = PanelStat::ALL;
        let none = panel_stats(s.state(), 0, &all);
        let values: Vec<&str> = none.iter().map(|v| v.value.as_str()).collect();
        assert_eq!(values, vec!["—", "—", "—", "—", "0", "1", "—"]);
        s.record(&NoLog, &mut src, visit(0, 100, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(1, 60, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(0, 41, 3, Some(0)))
            .unwrap();
        // Player 1: 141 from 6 darts; player 2 to throw in round 2.
        let p1 = panel_stats(s.state(), 0, &all);
        let values: Vec<&str> = p1.iter().map(|v| v.value.as_str()).collect();
        assert_eq!(values, vec!["41", "70.5", "70.5", "70.5", "6", "2", "—"]);
        let busted = Visit {
            bust: true,
            points: None,
            ..visit(1, 0, 3, None)
        };
        s.record(&NoLog, &mut src, busted).unwrap();
        let last = panel_stats(s.state(), 1, &[PanelStat::LastVisit]);
        assert!(last[0].bust);
        // Round 3: player 1 to throw for the third time.
        assert_eq!(leg_round(s.state()), 3);
        // Player 1 checks out 160 with the third dart at a double.
        s.record(&NoLog, &mut src, visit(0, 160, 3, Some(1)))
            .unwrap();
        let co = panel_stats(s.state(), 0, &[PanelStat::Checkout]);
        assert_eq!(co[0].value, "100% (1/1)");
    }

    #[test]
    fn summary_lists_won_legs_and_ratios() {
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(2, 301, 1)).unwrap();
        s.record(&NoLog, &mut src, visit(0, 180, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(1, 60, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(0, 81, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(1, 60, 3, Some(0)))
            .unwrap();
        s.record(&NoLog, &mut src, visit(0, 40, 1, Some(1)))
            .unwrap();
        let v = summary_view(s.state());
        assert_eq!(v.winner.as_deref(), Some("Player 1"));
        assert!(v.players[0].won);
        assert_eq!(v.players[0].scores_180, 1);
        assert_eq!(v.players[0].checkout, "100% (1/1)");
        assert_eq!(v.players[1].checkout, "—");
        assert_eq!(v.players[0].highest_checkout, "40");
        assert_eq!(v.legs.len(), 1);
        assert_eq!(v.legs[0].winner_darts, Some(7));
        assert_eq!(v.legs[0].checkout, Some(40));
        assert!(!v.ended_early);
    }

    #[test]
    fn summary_of_a_match_ended_early() {
        // First to 2 legs. Player 1 wins leg 1 (180, 81, 40 out); in leg 2
        // player 2 scores 100 and player 1 45, then the match is ended.
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(2, 301, 2)).unwrap();
        for v in [
            visit(0, 180, 3, Some(0)),
            visit(1, 60, 3, Some(0)),
            visit(0, 81, 3, Some(0)),
            visit(1, 60, 3, Some(0)),
            visit(0, 40, 1, Some(1)),
            visit(1, 100, 3, Some(0)),
            visit(0, 45, 3, Some(0)),
        ] {
            s.record(&NoLog, &mut src, v).unwrap();
        }
        s.end(&NoLog, &mut src, MatchEnd::Abandoned).unwrap();
        let v = summary_view(s.state());
        assert!(v.ended_early);
        assert_eq!(v.stopped_in_leg, Some(2));
        assert_eq!(v.winner, None);
        assert!(!v.players[0].won && !v.players[1].won);
        assert_eq!((v.players[0].legs_won, v.players[1].legs_won), (1, 0));
        // Player 1: 301 in 7 darts + 45 in 3 = 346 / 10 × 3 = 103.8.
        assert_eq!(v.players[0].average, "103.8");
        // Player 2: 60 + 60 + 100 = 220 in 9 darts = 73.3.
        assert_eq!(v.players[1].average, "73.3");
        assert_eq!(v.legs.len(), 2);
        assert_eq!(v.legs[1].number, 2);
        assert_eq!(v.legs[1].winner, None);
        assert_eq!(v.legs[1].averages, vec!["45.0", "100.0"]);
        // Bars against the best leg average, P1's 129.0 in leg 1: leg 1
        // 1000 and 60 / 129 = 0.465; leg 2 45 / 129 = 0.349, 100 / 129 =
        // 0.775.
        assert_eq!(v.legs[0].bars, vec![1000, 465]);
        assert_eq!(v.legs[1].bars, vec![349, 775]);
        // P1: no 140+ or 100+ visit (the 180 has its own band); best leg 7
        // darts. P2: the 100. P2 has not won a leg.
        assert_eq!((v.players[0].scores_140, v.players[0].scores_100), (0, 0));
        assert_eq!(v.players[1].scores_100, 1);
        assert_eq!(v.players[0].best_leg, "7");
        assert_eq!(v.players[1].best_leg, "—");
    }

    #[test]
    fn a_new_leg_remembers_where_the_last_one_ended() {
        let mut src = TestSource::default();
        let mut s = Session::start(&NoLog, &mut src, config(2, 301, 2)).unwrap();
        for v in [
            visit(0, 180, 3, Some(0)),
            visit(1, 60, 3, Some(0)),
            visit(0, 121, 3, Some(1)),
        ] {
            s.record(&NoLog, &mut src, v).unwrap();
        }
        let v = game_view(s.state(), &PanelStat::defaults());
        assert_eq!((v.panels[0].remaining, v.panels[0].leg_before), (301, 0));
        assert_eq!((v.panels[1].remaining, v.panels[1].leg_before), (301, 241));
        // Once the new leg has a visit, there is nothing to hold.
        s.record(&NoLog, &mut src, visit(1, 60, 3, Some(0)))
            .unwrap();
        let v = game_view(s.state(), &PanelStat::defaults());
        assert_eq!(v.panels[1].leg_before, v.panels[1].remaining);
        assert_eq!(v.panels[0].leg_before, 301);
    }
}
