//! Bot turns on the game screen: the bot throws dart by dart, each dart is
//! shown on its panel and in the strip, and the visit is then recorded
//! through the same path as a human visit (input source bot).
//!
//! **Randomness.** A bot visit is thrown from a generator seeded with the
//! match ID and the sequence number the visit's event will get
//! (`SplitMix64::for_visit`). The darts are stored in the event, so
//! replaying a match never needs the generator. Nothing extra is stored:
//! the match ID already carries 74 random bits (UUID v7). A visit thrown
//! again after an undo gets a later sequence number and lands differently;
//! a bot turn interrupted (menu, leaving, a crash before recording) throws
//! the same darts when it resumes.
//!
//! **Timing.** The app gives the time: slint timers. A bot turn waits until
//! the visit before it has played its sequence and the panels have swapped
//! (`Theme.turn-shown-ms`), then shows a dart every `Theme.bot-dart-ms`
//! for the speed set in Settings › Game, and records the visit one more
//! interval after the last dart. Undo, the in-game menu, a question or
//! leaving the game screen cancel a pending turn; it starts again from its
//! first dart when nothing stops it any more.

use std::time::Duration;

use darts_bot::{BotVisit, SplitMix64, throw_visit};
use darts_core::checkout;
use darts_core::dart::Dart;
use darts_core::event::{MatchId, PlayerKind};
use darts_core::x01::MatchState;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::{App, Shared};
use crate::{AppWindow, BannerKind, Screen, StripData, StripKind, Theme};

/// A bot turn waiting for its next dart.
#[derive(Debug, Clone)]
pub struct BotTurn {
    token: u64,
    match_id: MatchId,
    /// The sequence number the visit's event will get.
    seq: u64,
    pub player: usize,
    pub visit: BotVisit,
    /// Darts shown so far.
    pub shown: usize,
}

#[derive(Debug, Default)]
pub struct BotState {
    /// Bumped on every cancel; a timer whose token is stale does nothing.
    token: u64,
    pub turn: Option<BotTurn>,
}

impl BotState {
    /// Stops a pending bot turn.
    pub fn cancel(&mut self) {
        self.token += 1;
        self.turn = None;
    }

    /// The darts shown so far for `player`, if that player is throwing.
    pub fn throws_for(&self, player: usize) -> Vec<String> {
        match &self.turn {
            Some(t) if t.player == player => t.visit.throws[..t.shown]
                .iter()
                .map(|th| dart_text(th.landed))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Dart notation for a bot's darts, as in checkout routes: "T20", "S19",
/// "D16", "25", "BULL", "MISS". Singles keep their "S", so a dart never
/// reads as a score or as the average in a bot's name ("Honed · 90").
pub fn dart_text(d: Dart) -> String {
    d.label()
}

/// True when the player to throw is a bot.
pub fn bot_to_throw(state: &MatchState) -> Option<usize> {
    let p = state.current_player()?;
    matches!(state.config().players[p].kind, PlayerKind::Bot { .. }).then_some(p)
}

/// The visit the bot to throw would throw now. It sees its own score and
/// whether an opponent could finish, as the checkout guide does; its
/// accuracy never depends on the match.
pub fn plan_visit(state: &MatchState) -> Option<(usize, BotVisit)> {
    let player = bot_to_throw(state)?;
    let PlayerKind::Bot { level } = state.config().players[player].kind else {
        return None;
    };
    let level = darts_bot::nearest(level);
    let n = state.config().players.len();
    let others = (0..n).filter(|&j| j != player).map(|j| state.remaining(j));
    let opponent = checkout::opponent_can_finish(others);
    let seq = state.events().len() as u64;
    let mut rng = SplitMix64::for_visit(state.match_id().0, seq);
    let remaining = state.remaining(player);
    Some((player, throw_visit(level, remaining, opponent, &mut rng)))
}

/// Nothing keeps the bot from throwing: the game screen is up, no menu or
/// question is open and the match goes on.
fn may_throw(ui: &AppWindow, app: &App) -> bool {
    ui.get_screen() == Screen::Game
        && !app.menu.open
        && app.flow.is_none()
        && app.voice.ctl.pending.is_none()
        && app
            .session
            .as_ref()
            .is_some_and(|s| s.state().closed().is_none() && s.state().winner().is_none())
}

fn speed_ms(ui: &AppWindow, app: &App) -> u64 {
    let ms = ui
        .global::<Theme>()
        .invoke_bot_dart_ms(app.prefs.bot_speed.index());
    ms.max(0.0).round() as u64
}

/// How long the visit just recorded takes to play before the next player's
/// turn shows (its sequence and the swap).
pub fn turn_shown_ms(ui: &AppWindow, kind: BannerKind) -> u64 {
    let ms = ui.global::<Theme>().invoke_turn_shown_ms(kind);
    ms.max(0.0).round() as u64
}

/// Starts the bot's turn when a bot is to throw, after `lead_ms`. Call it
/// after anything that can change whose turn it is or whether play may go
/// on. A turn already waiting for the same visit is left alone; anything
/// else pending is cancelled.
pub fn schedule(ui: &AppWindow, app: &mut App, lead_ms: u64) {
    let planned = app
        .session
        .as_ref()
        .filter(|_| may_throw(ui, app))
        .and_then(|s| {
            let st = s.state();
            plan_visit(st).map(|(p, v)| (st.match_id(), st.events().len() as u64, p, v))
        });
    let Some((match_id, seq, player, visit)) = planned else {
        if app.bot.turn.is_some() {
            app.bot.cancel();
            refresh_throws(app);
        }
        return;
    };
    if app
        .bot
        .turn
        .as_ref()
        .is_some_and(|t| t.match_id == match_id && t.seq == seq && t.player == player)
    {
        return;
    }
    app.bot.cancel();
    let token = app.bot.token;
    app.bot.turn = Some(BotTurn {
        token,
        match_id,
        seq,
        player,
        visit,
        shown: 0,
    });
    let first = lead_ms + speed_ms(ui, app);
    after(ui, app, lead_ms, token, Step::Announce);
    after(ui, app, first, token, Step::Dart);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The turn has come: say who throws.
    Announce,
    /// Show the next dart.
    Dart,
    /// Record the visit.
    Record,
}

fn after(ui: &AppWindow, app: &App, ms: u64, token: u64, step: Step) {
    let weak = ui.as_weak();
    let Some(shared) = app.me.upgrade() else {
        return;
    };
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        let Some(ui) = weak.upgrade() else { return };
        run(&ui, &shared, token, step);
    });
}

fn run(ui: &AppWindow, shared: &Shared, token: u64, step: Step) {
    let Ok(mut guard) = shared.try_borrow_mut() else {
        return;
    };
    let app = &mut *guard;
    let current = app.bot.turn.as_ref().is_some_and(|t| t.token == token);
    if !current {
        return;
    }
    if !may_throw(ui, app) {
        app.bot.cancel();
        refresh_throws(app);
        return;
    }
    let interval = speed_ms(ui, app);
    match step {
        Step::Announce => {
            // Only before the first dart, and not over typed digits.
            if app.bot.turn.as_ref().is_some_and(|t| t.shown == 0) && app.typed.is_empty() {
                show_strip(ui, app);
            }
        }
        Step::Dart => {
            let Some(turn) = app.bot.turn.as_mut() else {
                return;
            };
            // Instant: every dart at once.
            turn.shown = if interval == 0 {
                turn.visit.throws.len()
            } else {
                (turn.shown + 1).min(turn.visit.throws.len())
            };
            let done = turn.shown >= turn.visit.throws.len();
            refresh_throws(app);
            if app.typed.is_empty() {
                show_strip(ui, app);
            }
            let next = if done { Step::Record } else { Step::Dart };
            if interval == 0 && done {
                record(ui, shared.clone(), app);
            } else {
                after(ui, app, interval, token, next);
            }
        }
        Step::Record => record(ui, shared.clone(), app),
    }
}

fn record(ui: &AppWindow, shared: Shared, app: &mut App) {
    let Some(turn) = app.bot.turn.take() else {
        return;
    };
    app.bot.cancel();
    let visit = turn.visit.to_visit(turn.player);
    crate::app::record(ui, shared, app, visit);
}

/// For screenshots: the bot to throw shows its first `shown` darts and
/// stays there (no timer runs for it).
pub fn preview(ui: &AppWindow, app: &mut App, shown: usize) {
    app.bot.cancel();
    let Some(session) = &app.session else { return };
    let st = session.state();
    let Some((player, visit)) = plan_visit(st) else {
        return;
    };
    app.bot.turn = Some(BotTurn {
        token: app.bot.token,
        match_id: st.match_id(),
        seq: st.events().len() as u64,
        player,
        shown: shown.min(visit.throws.len()),
        visit,
    });
    // A token no timer holds: nothing moves on from here.
    app.bot.token += 1;
    if let Some(t) = app.bot.turn.as_mut() {
        t.token = app.bot.token;
    }
    refresh_throws(app);
    show_strip(ui, app);
}

/// "Loose: T20 · 19" in the strip.
fn show_strip(ui: &AppWindow, app: &App) {
    let Some(turn) = &app.bot.turn else { return };
    let Some(session) = &app.session else { return };
    let name = &session.state().config().players[turn.player].name;
    ui.set_strip(StripData {
        kind: StripKind::BotThrowing,
        text: SharedString::from(name.as_str()),
        digits: SharedString::from(app.bot.throws_for(turn.player).join(" · ")),
        ..Default::default()
    });
}

/// Puts the darts shown so far on the panels (and takes them off a panel
/// whose turn ended).
pub fn refresh_throws(app: &App) {
    for i in 0..app.panels.row_count() {
        let Some(mut row) = app.panels.row_data(i) else {
            continue;
        };
        let throws = app.bot.throws_for(row.index as usize);
        if row.throws.row_count() == 0 && throws.is_empty() {
            continue;
        }
        let model: Vec<SharedString> = throws.iter().map(SharedString::from).collect();
        row.throws = ModelRc::new(VecModel::from(model));
        app.panels.set_row_data(i, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_core::event::{
        Event, EventId, EventKind, FORMAT_VERSION, Game, MatchConfig, MatchFormat, PlayerEntry,
        PlayerId, Timestamp,
    };

    fn started(kinds: &[PlayerKind]) -> MatchState {
        let config = MatchConfig {
            game: Game::X01 { start: 501 },
            players: kinds
                .iter()
                .enumerate()
                .map(|(i, k)| PlayerEntry {
                    id: PlayerId(i as u128 + 1),
                    name: format!("P{i}"),
                    kind: *k,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: 1,
                sets_to_win: None,
            },
            first_player: 0,
        };
        MatchState::start(&Event {
            id: EventId(1),
            match_id: MatchId(0xabc),
            seq: 0,
            timestamp: Timestamp(0),
            version: FORMAT_VERSION,
            kind: EventKind::MatchStarted(config),
        })
        .unwrap()
    }

    #[test]
    fn only_a_bot_to_throw_plans_a_visit() {
        let human_first = started(&[PlayerKind::Human, PlayerKind::Bot { level: 60 }]);
        assert!(plan_visit(&human_first).is_none());
        let bot_first = started(&[PlayerKind::Bot { level: 60 }, PlayerKind::Human]);
        let (player, visit) = plan_visit(&bot_first).unwrap();
        assert_eq!(player, 0);
        assert_eq!(visit.remaining, 501);
        // The same match at the same point throws the same darts.
        assert_eq!(plan_visit(&bot_first).unwrap().1, visit);
    }

    /// Bot against bot plays a whole match through the rules.
    #[test]
    fn bots_play_a_match_to_the_end() {
        let mut st = started(&[
            PlayerKind::Bot { level: 100 },
            PlayerKind::Bot { level: 30 },
        ]);
        let mut seq = 1;
        while let Some((player, visit)) = plan_visit(&st) {
            st.apply(&Event {
                id: EventId(u128::from(seq) + 1),
                match_id: st.match_id(),
                seq,
                timestamp: Timestamp(seq as i64),
                version: FORMAT_VERSION,
                kind: EventKind::VisitRecorded(visit.to_visit(player)),
            })
            .unwrap();
            seq += 1;
            assert!(seq < 2_000, "the match never ended");
        }
        assert!(st.winner().is_some());
        let v = st.live_visits().next().unwrap();
        assert_eq!(
            v.visit.source,
            Some(darts_core::event::InputSource::Bot),
            "bot visits say so"
        );
        assert!(v.visit.darts.is_some(), "bot visits keep their darts");
    }

    #[test]
    fn dart_notation() {
        assert_eq!(dart_text(Dart::Single(19)), "S19");
        assert_eq!(dart_text(Dart::Treble(20)), "T20");
        assert_eq!(dart_text(Dart::Double(16)), "D16");
        assert_eq!(dart_text(Dart::Bull), "BULL");
        assert_eq!(dart_text(Dart::OuterBull), "25");
        assert_eq!(dart_text(Dart::Miss), "MISS");
    }
}
