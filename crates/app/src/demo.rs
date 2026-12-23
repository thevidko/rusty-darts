//! Scripted screens for screenshots and visual checks.
//!
//! `RUSTY_DARTS_SCREEN=<name>` starts the app on an in-memory database with
//! a prepared state; nothing is written to disk. Timed banners stay on screen
//! so they can be captured. Not a user feature.

use darts_core::event::{InputSource, PlayerId, PlayerKind};
use darts_storage::PlayerRecord;
use slint::ComponentHandle;

use crate::app::{self, App, Shared};
use crate::headless::key_text;
use crate::prefs::Setup;
use crate::session::now;
use crate::visit_flow::{Entry, Step, VisitFlow};
use crate::{AppWindow, Screen};

pub const SCREENS: &[&str] = &[
    "empty-home",
    "home",
    "home-many",
    "home-discard",
    "new-match",
    "game-501",
    "game-250",
    "game-checkout",
    "all-stats",
    "typing",
    "not-possible",
    "voice-later",
    "bust",
    "180",
    "leg-won",
    "question-checkout",
    "question-double",
    "1-player",
    "3-players",
    "8-players",
    "long-name",
    "stats-overlay",
    "shortcuts",
    "menu",
    "menu-right",
    "menu-end",
    "ended-early",
    "summary",
    "players",
    "settings",
    "statistics",
    "about",
];

/// With `RUSTY_DARTS_SNAPSHOT=<file.ppm>`, renders the window into that file
/// after `RUSTY_DARTS_SNAPSHOT_MS` (default 1500 ms) and quits. Only the app's
/// own window content is captured, nothing else on the screen.
pub fn schedule_snapshot(ui: &AppWindow) {
    let Some(path) = std::env::var_os("RUSTY_DARTS_SNAPSHOT") else {
        return;
    };
    let ms = std::env::var("RUSTY_DARTS_SNAPSHOT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500);
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(ms), move || {
        let Some(ui) = weak.upgrade() else { return };
        match ui.window().take_snapshot() {
            Ok(buf) => {
                let (w, h) = (buf.width(), buf.height());
                let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                for px in buf.as_slice() {
                    out.extend_from_slice(&[px.r, px.g, px.b]);
                }
                if let Err(e) = std::fs::write(&path, out) {
                    eprintln!("snapshot: {e}");
                }
            }
            Err(e) => eprintln!("snapshot: {e}"),
        }
        let _ = slint::quit_event_loop();
    });
}

/// `RUSTY_DARTS_SCRIPT`: steps run after start-up against the real database
/// (use `RUSTY_DARTS_DB` to point it at a scratch file). Steps are separated
/// by spaces: `new`, `player:<name>`, `start`, `continue`, `home`,
/// `key:<k>` (`enter`, `esc`, `bs` or a single character). For end-to-end
/// checks such as crash resume; not a user feature.
pub fn run_script(ui: &AppWindow, shared: &Shared, script: &str) -> anyhow::Result<()> {
    for step in script.split_whitespace() {
        let (cmd, arg) = step.split_once(':').unwrap_or((step, ""));
        match cmd {
            "new" => app::open_new_match(ui, &mut shared.borrow_mut()),
            "player" => {
                let name = arg.replace('_', " ");
                app::nm_add_player(ui, &mut shared.borrow_mut(), &name);
            }
            "start" => app::nm_start(ui, &mut shared.borrow_mut()),
            "continue" => app::continue_latest(ui, &mut shared.borrow_mut()),
            "home" => app::show_home(ui, &mut shared.borrow_mut()),
            "key" => {
                let k = match arg {
                    "enter" => "\n",
                    "esc" => "\u{1b}",
                    "bs" => "\u{8}",
                    other => other,
                };
                app::game_key(ui, shared, k);
            }
            other => anyhow::bail!("unknown script step {other:?}"),
        }
    }
    Ok(())
}

const NAMES: [&str; 8] = [
    "Jiří", "Honza", "Eva", "Petr", "Lucie", "Tomáš", "Klára", "Ondřej",
];
const LONG_NAME: &str = "Příliš žluťoučký kůň úpěl";

fn add_players(app: &mut App, names: &[&str]) -> Vec<PlayerId> {
    names
        .iter()
        .map(|n| {
            let id = PlayerId(uuid::Uuid::now_v7().as_u128());
            app.store
                .add_player(&PlayerRecord {
                    id,
                    name: (*n).to_owned(),
                    kind: PlayerKind::Human,
                    created: now(),
                    archived: false,
                })
                .expect("demo player");
            id
        })
        .collect()
}

fn setup(players: Vec<PlayerId>, start: u16, legs: u8) -> Setup {
    Setup {
        players,
        start,
        legs_to_win: legs,
        sets_to_win: None,
        first_player: 0,
    }
}

/// Records a total for whoever is to throw, answering questions with the
/// last choice (the third dart, all darts at a double).
fn play(app: &mut App, totals: &[u16]) {
    for &t in totals {
        let session = app.session.as_mut().expect("demo session");
        let st = session.state();
        let Some(player) = st.current_player() else {
            return;
        };
        let remaining = st.remaining(player);
        let (flow, mut step) = VisitFlow::begin(
            player,
            remaining,
            Entry::Total(t),
            InputSource::Keyboard,
            true,
        );
        let mut flow = flow;
        let visit = loop {
            match step {
                Step::Record(v) => break v,
                Step::Ask(q) => step = flow.as_mut().unwrap().answer(*q.choices().end()),
                Step::Refuse(r) => panic!("demo total {t} refused: {r:?}"),
            }
        };
        session
            .record(&app.store, &mut app.src, visit)
            .expect("demo visit");
    }
}

fn keys(ui: &AppWindow, shared: &Shared, keys: &[&str]) {
    for k in keys {
        app::game_key(ui, shared, k);
    }
}

fn start(ui: &AppWindow, shared: &Shared, names: &[&str], start: u16, legs: u8, totals: &[u16]) {
    let mut a = shared.borrow_mut();
    let ids = add_players(&mut a, names);
    app::start_match(ui, &mut a, setup(ids, start, legs));
    play(&mut a, totals);
    app::enter_game(ui, &mut a);
}

/// P1 at 56 to throw, P2 at 256.
const CHECKOUT: &[u16] = &[180, 60, 140, 85, 125, 100];
/// P1 at 250 to throw, P2 at 321.
const TWO_FIFTY: &[u16] = &[100, 60, 81, 45, 70, 75];

pub fn run(ui: &AppWindow, shared: &Shared, screen: &str) -> anyhow::Result<()> {
    shared.borrow_mut().freeze = true;
    let duo = &NAMES[..2];
    match screen {
        "empty-home" => app::show_home(ui, &mut shared.borrow_mut()),
        "home" => {
            start(ui, shared, duo, 301, 1, &[180, 60, 81, 60, 40]);
            {
                let mut a = shared.borrow_mut();
                app::summary_done(ui, &mut a);
                let ids: Vec<PlayerId> = a.store.players(false)?.iter().map(|p| p.id).collect();
                app::start_match(ui, &mut a, setup(ids, 501, 3));
                play(&mut a, &[100, 85]);
                app::show_home(ui, &mut a);
            }
        }
        "home-many" | "home-discard" => {
            let mut a = shared.borrow_mut();
            let mut ids = add_players(&mut a, &NAMES[..4]);
            ids.extend(add_players(&mut a, &[LONG_NAME]));
            let games: [(&[usize], u16, u8, &[u16]); 6] = [
                (&[0, 1], 501, 3, &[100, 85, 140, 60]),
                (&[0, 4], 301, 2, &[180, 60, 81, 60, 40, 100, 45]),
                (&[1, 2, 3], 501, 1, &[60, 45, 100, 26]),
                (&[0], 701, 1, &[140]),
                (&[2, 3], 501, 2, &[]),
                (&[0, 1, 2, 3], 301, 1, &[100, 100, 60, 81]),
            ];
            for (players, start, legs, totals) in games {
                let s = setup(players.iter().map(|&i| ids[i]).collect(), start, legs);
                app::start_match(ui, &mut a, s);
                play(&mut a, totals);
            }
            app::show_home(ui, &mut a);
            if screen == "home-discard" {
                let first = a.store.unfinished_matches()?[0].id.to_string();
                ui.set_home_asking(first.into());
            }
        }
        "new-match" => {
            let mut a = shared.borrow_mut();
            let ids = add_players(&mut a, &NAMES[..4]);
            a.prefs.last_setup = Some(setup(ids[..2].to_vec(), 501, 3));
            app::open_new_match(ui, &mut a);
            a.nm.more_open = true;
            app::refresh_new_match(ui, &mut a);
        }
        "game-501" => start(ui, shared, duo, 501, 3, &[]),
        "game-250" => start(ui, shared, duo, 501, 3, TWO_FIFTY),
        "game-checkout" => start(ui, shared, duo, 501, 3, CHECKOUT),
        "all-stats" => {
            shared.borrow_mut().prefs.panel_stats = crate::prefs::PanelStat::ALL.to_vec();
            start(ui, shared, duo, 501, 3, CHECKOUT);
        }
        "typing" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            keys(ui, shared, &["5", "6"]);
        }
        "not-possible" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["1", "7", "9", "\n"]);
        }
        "voice-later" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["m"]);
        }
        "bust" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            keys(ui, shared, &["6", "0", "\n", "1"]);
        }
        "180" => {
            start(ui, shared, duo, 501, 3, &[60, 100]);
            keys(ui, shared, &["1", "8", "0", "\n"]);
        }
        "leg-won" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            keys(ui, shared, &["5", "6", "\n", "3", "1"]);
        }
        "question-checkout" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            keys(ui, shared, &["5", "6", "\n"]);
        }
        "question-double" => {
            start(ui, shared, duo, 301, 3, &[180, 60, 81, 60]);
            keys(ui, shared, &["4", "0", "\n", "3"]);
        }
        "1-player" => start(ui, shared, &NAMES[..1], 501, 3, &[100, 140, 60]),
        "3-players" => start(ui, shared, &NAMES[..3], 501, 3, &[100, 60, 140, 45, 85]),
        "8-players" => start(
            ui,
            shared,
            &NAMES,
            501,
            2,
            &[
                100, 60, 140, 45, 85, 26, 180, 81, 60, 100, 45, 60, 41, 95, 100,
            ],
        ),
        "long-name" => start(ui, shared, &[LONG_NAME, "Honza"], 501, 3, &[100, 60, 81]),
        "stats-overlay" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["s"]);
        }
        "shortcuts" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["?"]);
        }
        "menu" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["\u{1b}"]);
        }
        "menu-right" => {
            // Player 2 to throw: the menu opens over player 1's side.
            start(ui, shared, duo, 501, 3, &[100, 60, 81]);
            keys(ui, shared, &["\t", &key_text("down"), &key_text("down")]);
        }
        "menu-end" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            keys(ui, shared, &["\t", &key_text("end"), "\n"]);
        }
        "ended-early" => {
            start(ui, shared, duo, 301, 2, &[180, 60, 81, 60, 40, 100, 45]);
            keys(ui, shared, &["\t", &key_text("end"), "\n", "\n"]);
        }
        "summary" => {
            start(
                ui,
                shared,
                duo,
                301,
                2,
                &[180, 60, 81, 60, 40, 100, 45, 140, 60, 61, 180, 60, 121],
            );
            let mut a = shared.borrow_mut();
            app::show_summary(ui, &mut a);
        }
        "players" => {
            let mut a = shared.borrow_mut();
            let ids = add_players(&mut a, &[NAMES[0], NAMES[1], LONG_NAME, NAMES[2]]);
            a.store.set_player_archived(ids[3], true)?;
            a.pl.show_archived = true;
            app::show_players(ui, &mut a);
            a.pl.show_archived = true;
            app::refresh_players(ui, &mut a);
        }
        "settings" => ui.set_screen(Screen::Settings),
        "statistics" => {
            app::show_home(ui, &mut shared.borrow_mut());
            ui.set_screen(Screen::Statistics);
        }
        "about" => {
            ui.set_screen(Screen::Settings);
            ui.set_about_open(true);
        }
        other => anyhow::bail!("unknown screen {other:?}; known: {}", SCREENS.join(", ")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;
    use darts_core::event::{Game, MatchConfig, MatchFormat, PlayerEntry};

    fn replay(totals: &[u16], start: u16, legs: u8, players: usize) -> darts_core::x01::MatchState {
        let store = darts_storage::Store::open_in_memory().unwrap();
        let mut app = App::new(store);
        let config = MatchConfig {
            game: Game::X01 { start },
            players: (0..players)
                .map(|i| PlayerEntry {
                    id: PlayerId(i as u128 + 1),
                    name: NAMES[i].to_owned(),
                    kind: PlayerKind::Human,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: legs,
                sets_to_win: None,
            },
            first_player: 0,
        };
        app.session = Some(Session::start(&app.store, &mut app.src, config).unwrap());
        play(&mut app, totals);
        app.session.unwrap().state().clone()
    }

    #[test]
    fn scripted_states_are_what_the_screens_claim() {
        let s = replay(CHECKOUT, 501, 3, 2);
        assert_eq!(
            (s.remaining(0), s.remaining(1), s.current_player()),
            (56, 256, Some(0))
        );
        let s = replay(TWO_FIFTY, 501, 3, 2);
        assert_eq!(
            (s.remaining(0), s.remaining(1), s.current_player()),
            (250, 321, Some(0))
        );
        let s = replay(
            &[180, 60, 81, 60, 40, 100, 45, 140, 60, 61, 180, 60, 121],
            301,
            2,
            2,
        );
        assert!(s.winner().is_some(), "summary demo ends with a winner");
        let s = replay(
            &[
                100, 60, 140, 45, 85, 26, 180, 81, 60, 100, 45, 60, 41, 95, 100,
            ],
            501,
            2,
            8,
        );
        assert!(s.current_player().is_some());
    }
}
