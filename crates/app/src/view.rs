//! Plain data for the game and summary screens, computed from the match
//! state. No Slint types here, so it can be tested; `ui.rs` converts it.

use darts_core::checkout::{self, Suggestion};
use darts_core::event::MatchConfig;
use darts_core::stats::{LiveStats, MatchSummary};
use darts_core::x01::MatchState;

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

/// One player panel.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelView {
    pub index: usize,
    pub name: String,
    pub remaining: u16,
    /// Rust level: (start − remaining) / start, 0 to 1.
    pub level: f32,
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
    pub edge: rust_edge::Edge,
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

pub fn game_view(state: &MatchState) -> GameView {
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
                active: active == Some(i),
                route,
                average: average_text(live.match_average),
                leg_average: average_text(live.leg_average),
                last: live.last_visit.map(|v| v.scored),
                last_bust: live.last_visit.is_some_and(|v| v.bust),
                legs: state.legs_won_in_set()[i],
                sets: state.sets_won()[i],
                darts_in_leg: live.leg_darts,
                edge: rust_edge::edge(match_id, leg.number, i),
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryView {
    pub winner: Option<String>,
    pub players: Vec<SummaryPlayer>,
    pub legs: Vec<SummaryLeg>,
    pub uses_sets: bool,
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
            }
        })
        .collect();
    let legs = summary
        .legs
        .iter()
        .filter(|l| l.winner.is_some())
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
        })
        .collect();
    SummaryView {
        winner: summary.winner.map(|w| names[w].clone()),
        players,
        legs,
        uses_sets: state.config().format.sets_to_win.is_some(),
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
        let v = game_view(s.state());
        assert_eq!(v.active, Some(1));
        assert!(v.panels[1].active && !v.panels[0].active);
        assert_eq!(v.order, vec![2, 0]);
        assert!(
            v.panels[0].route.is_empty(),
            "only the active player gets a route"
        );
        assert_eq!(v.panels[0].remaining, 121);
        assert_eq!(v.panels[0].last, Some(180));
        assert_eq!(v.panels[0].average, "180.0");
        assert_eq!(v.panels[1].average, "—");
        // 301 left for player 2: no route.
        assert!(v.panels[1].route.is_empty());
        s.record(&NoLog, &mut src, visit(1, 0, 3, Some(0))).unwrap();
        s.record(&NoLog, &mut src, visit(2, 0, 3, Some(0))).unwrap();
        // Player 1 has 121 left: T20 T11 D14 per CHECKOUTS.md.
        let v = game_view(s.state());
        assert_eq!(v.active, Some(0));
        assert_eq!(v.panels[0].route.targets.len(), 3);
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
    }
}
