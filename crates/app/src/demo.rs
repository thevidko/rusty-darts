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
use crate::voice::ui as voice_ui;
use crate::{AppWindow, Screen};

pub const SCREENS: &[&str] = &[
    "empty-home",
    "home",
    "home-profile",
    "home-profile-long",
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
    "settings-appearance",
    "statistics",
    "statistics-empty",
    "statistics-none",
    "statistics-one",
    "statistics-long-name",
    "statistics-checkout",
    "statistics-exported",
    "players-import",
    "players-imported",
    "about",
    "mic-starting",
    "mic-listening",
    "mic-caller",
    "mic-muted",
    "mic-paused",
    "mic-no-mic",
    "mic-lost",
    "mic-no-model",
    "heard",
    "not-now",
    "remaining",
    "declined",
    "confirm",
    "confirm-either",
    "confirm-checkout",
    "settings-voice",
    "settings-voice-error",
    "settings-caller",
    "settings-caller-error",
    "caller-text",
    "new-match-bots",
    "bot-throwing",
    "human-vs-bot",
    "bot-vs-bot",
    "bot-turn",
    "settings-bots",
    "statistics-bots",
    "home-update",
    "home-update-progress",
    "home-update-notes",
    "home-update-ready",
    "home-update-failed",
    "home-update-blocked",
    "about-update",
    "wizard-welcome",
    "wizard-welcome-players",
    "wizard-style",
    "wizard-model",
    "wizard-model-downloading",
    "wizard-model-error",
    "wizard-voice",
    "wizard-mic",
    "wizard-mic-heard",
    "wizard-mic-wrong",
    "wizard-mic-none",
    "wizard-done",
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

/// Plays `totals` for the humans and lets every bot throw its own visit
/// in between, until the humans' totals run out on a human's turn, or
/// `stop_on_bot` and a bot is to throw.
fn play_with_bots(app: &mut App, totals: &[u16], stop_on_bot: bool) {
    let mut totals = totals.iter();
    loop {
        let session = app.session.as_mut().expect("demo session");
        let st = session.state();
        if let Some((player, visit)) = crate::bots::plan_visit(st) {
            if stop_on_bot && totals.len() == 0 {
                return;
            }
            session
                .record(&app.store, &mut app.src, visit.to_visit(player))
                .expect("bot visit");
            continue;
        }
        let Some(&t) = totals.next() else { return };
        play(app, &[t]);
    }
}

fn bot(ui: &AppWindow, app: &mut App, level: u8) -> PlayerId {
    app::create_bot(ui, app, level).expect("demo bot")
}

/// P1 at 56 to throw, P2 at 256.
const CHECKOUT: &[u16] = &[180, 60, 140, 85, 125, 100];
/// P1 at 250 to throw, P2 at 321.
const TWO_FIFTY: &[u16] = &[100, 60, 81, 45, 70, 75];

/// Pretends voice is running: the model loaded and the microphone open.
fn voice_on(ui: &AppWindow, app: &mut App) {
    use crate::voice::service::MicStatus;
    use crate::voice::{EngineState, models};
    let m = models::measured(models::DEFAULT_MODEL).expect("measured");
    app.voice
        .ready(darts_voice::phrases::PhraseBook::full(), m.thresholds);
    app.voice.report = Some(Default::default());
    app.voice.engine = EngineState::Ready {
        model: models::DEFAULT_MODEL.into(),
    };
    app.voice.mic = MicStatus::Listening {
        device: "USB PnP Audio Device, USB Audio".into(),
    };
    app.voice.level = 0.55;
    voice_ui::sync(ui, app);
}

fn say(ui: &AppWindow, shared: &Shared, text: &str, confidence: f32) {
    use darts_voice::recognizer::{Recognition, Word};
    let mut a = shared.borrow_mut();
    let app = &mut *a;
    let r = Recognition {
        text: text.into(),
        words: text
            .split(' ')
            .map(|w| Word {
                word: w.into(),
                confidence,
                start: 0.5,
                end: 0.8,
            })
            .collect(),
        alternatives: Vec::new(),
    };
    voice_ui::sync(ui, app);
    let ctx = voice_ui::context(ui, app);
    let action = app.voice.ctl.heard(app.voice.ctl.generation(), &r, ctx);
    voice_ui::apply(ui, shared, app, action);
}

fn demo_packs() -> Vec<darts_caller::PackInfo> {
    let pack = |id: &str, name: &str, license: &str, description: &str, missing: usize| {
        darts_caller::PackInfo {
            id: id.into(),
            dir: std::path::PathBuf::from("voices").join(id),
            manifest: darts_caller::PackManifest {
                name: name.into(),
                language: "en-GB".into(),
                author: "demo".into(),
                license: license.into(),
                version: "1.0.0".into(),
                gender: None,
                description: Some(description.into()),
                source: None,
            },
            missing: (0..missing).map(|i| format!("score/{i}.wav")).collect(),
        }
    };
    vec![
        pack(
            darts_caller::DEFAULT_PACK_ID,
            "Cori (female)",
            "CC-BY-4.0",
            "British English, received pronunciation. Generated with Piper.",
            0,
        ),
        pack("my-voice", "My voice", "Private", "Recorded at home", 412),
        pack(
            "en-gb-northern-male",
            "Northern English (male)",
            "CC-BY-SA-4.0",
            "British English, northern accent. Generated with Piper.",
            0,
        ),
    ]
}

fn demo_models() -> Vec<crate::voice::models::FoundModel> {
    [
        "vosk-model-en-us-0.22-lgraph",
        "vosk-model-small-en-us-0.15",
        "vosk-model-en-us-0.42-gigaspeech-lgraph",
    ]
    .map(|id| crate::voice::models::FoundModel {
        id: id.into(),
        dir: std::path::PathBuf::from("models").join(id),
    })
    .to_vec()
}

/// The first-run wizard's steps, with made-up disk and device states.
fn wizard(ui: &AppWindow, shared: &Shared, screen: &str) -> anyhow::Result<()> {
    use crate::downloads::{EntryState, Installed, find};
    use crate::voice::TestHeard;
    use crate::wizard::{self, DlState};
    use darts_voice::Utterance;
    use darts_voice::decision::Decision;
    let mut a = shared.borrow_mut();
    let small = find(crate::voice::models::DEFAULT_MODEL).expect("catalog");
    let large = find("vosk-model-en-us-0.22-lgraph").expect("catalog");
    a.wizard.entries = Some(vec![
        EntryState {
            entry: small,
            installed: Installed::Bundled(small.id.into()),
        },
        EntryState {
            entry: large,
            installed: Installed::No,
        },
    ]);
    a.caller.library = darts_caller::Library::new(demo_packs());
    if screen == "wizard-welcome-players" {
        add_players(&mut a, &[NAMES[0], NAMES[1], LONG_NAME]);
    }
    if matches!(
        screen,
        "wizard-done" | "wizard-mic" | "wizard-mic-heard" | "wizard-mic-wrong"
    ) {
        let ids = add_players(&mut a, &[LONG_NAME]);
        crate::main_profile::set_main_profile(&a.store, ids[0])?;
    }
    let step = match screen {
        "wizard-style" => wizard::STEP_STYLE,
        "wizard-model" | "wizard-model-downloading" | "wizard-model-error" => wizard::STEP_MODEL,
        "wizard-voice" => wizard::STEP_VOICE,
        "wizard-mic" | "wizard-mic-heard" | "wizard-mic-wrong" | "wizard-mic-none" => {
            wizard::STEP_MIC
        }
        "wizard-done" => wizard::STEP_DONE,
        _ => wizard::STEP_WELCOME,
    };
    voice_on(ui, &mut a);
    a.voice.devices = vec![
        "Default Audio Device".into(),
        "HD-Audio Generic, ALCS1200A Analog".into(),
        "USB PnP Audio Device, USB Audio".into(),
    ];
    a.prefs.voice_device = Some("USB PnP Audio Device, USB Audio".into());
    if screen == "wizard-mic-none" {
        a.voice.mic = crate::voice::service::MicStatus::Unavailable("no input device".into());
        a.voice.devices.truncate(1);
        a.prefs.voice_device = None;
    }
    match screen {
        "wizard-model-downloading" => {
            a.wizard.downloads.insert(
                large.id.into(),
                DlState::Running {
                    done: 48_200_000,
                    total: Some(large.size),
                },
            );
        }
        "wizard-model-error" => {
            a.wizard.downloads.insert(
                large.id.into(),
                DlState::Failed(
                    "The download stopped after 61.3 MB of 130.6 MB (connection reset). \
                     Start it again to resume."
                        .into(),
                ),
            );
        }
        _ => {}
    }
    wizard::open(ui, &mut a, false);
    wizard::go_to(ui, &mut a, step);
    // Demo models are not on disk: show the catalog only.
    a.voice.models.clear();
    wizard::push_models(ui, &a);
    if screen == "wizard-mic-heard" || screen == "wizard-mic-wrong" {
        let (text, n) = if screen == "wizard-mic-heard" {
            ("sixty", 60)
        } else {
            ("sixteen", 16)
        };
        a.voice.test = Some(TestHeard {
            text: text.into(),
            confidence: if n == 60 { 0.94 } else { 0.71 },
            decision: Decision::Accept(Utterance::Total(n)),
            latency_ms: Some(610),
        });
    }
    voice_ui::refresh_settings(ui, &a);
    voice_ui::push_mic(ui, &a);
    Ok(())
}

/// Release notes as GitHub shows them, for the update screens.
const DEMO_NOTES: &str = "## What's new\n\n\
    - **First-run setup**: your profile, game screen, speech model, caller and microphone.\n\
    - Updates from GitHub Releases, verified before they are installed.\n\n\
    ## Fixes\n\n\
    - The statistics filters fit on one row from 1100 px ([#41](https://github.com/thevidko/rusty-darts/issues/41)).\n\
    - `Undo` after a won leg returns to the right player.\n";

pub fn run(ui: &AppWindow, shared: &Shared, screen: &str) -> anyhow::Result<()> {
    shared.borrow_mut().freeze = true;
    let duo = &NAMES[..2];
    if let Some(state) = screen.strip_prefix("mic-") {
        use crate::voice::EngineState;
        use crate::voice::service::{MicStatus, Problem};
        start(ui, shared, duo, 501, 3, TWO_FIFTY);
        let mut a = shared.borrow_mut();
        voice_on(ui, &mut a);
        match state {
            "starting" => a.voice.engine = EngineState::Starting,
            "caller" => a.voice.caller_speaking = true,
            "muted" => a.prefs.voice_muted = true,
            "paused" => a.voice.ctl.paused = true,
            "no-mic" => a.voice.mic = MicStatus::Unavailable("no input device".into()),
            "lost" => a.voice.mic = MicStatus::Lost("the microphone stopped".into()),
            "no-model" => a.voice.engine = EngineState::Failed(Problem::NoModel),
            _ => {}
        }
        voice_ui::push_mic(ui, &a);
        return Ok(());
    }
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
        "home-profile" | "home-profile-long" => {
            // 40 matches of history, the main profile set, one match left
            // unfinished.
            let mut a = shared.borrow_mut();
            let me = if screen == "home-profile-long" {
                LONG_NAME
            } else {
                NAMES[0]
            };
            let ids = add_players(&mut a, &[me, NAMES[1], NAMES[2]]);
            let mut rng = crate::rust_edge::SplitMix64::new(11);
            let plans = crate::demo_history::history_plans(
                (ids[0], me.to_owned()),
                (ids[1], NAMES[1].to_owned()),
                40,
                60,
                0,
                now(),
                &mut rng,
            );
            crate::demo_history::seed(&a.store, &plans, &mut rng)?;
            crate::main_profile::set_main_profile(&a.store, ids[0])?;
            app::start_match(ui, &mut a, setup(vec![ids[0], ids[1]], 501, 3));
            play(&mut a, &[100, 85]);
            app::show_home(ui, &mut a);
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
        "new-match-bots" => {
            let mut a = shared.borrow_mut();
            let mut ids = add_players(&mut a, &NAMES[..2]);
            ids.push(bot(ui, &mut a, 60));
            ids.push(bot(ui, &mut a, 100));
            a.prefs.last_setup = Some(setup(vec![ids[0], ids[3], ids[2]], 501, 3));
            app::open_new_match(ui, &mut a);
        }
        "bot-throwing" | "human-vs-bot" | "bot-turn" => {
            let mut a = shared.borrow_mut();
            let mut ids = add_players(&mut a, &NAMES[..1]);
            ids.push(bot(ui, &mut a, 90));
            app::start_match(ui, &mut a, setup(ids, 501, 3));
            let humans: &[u16] = match screen {
                "bot-throwing" | "bot-turn" => &[100, 60],
                _ => &[100, 60, 81],
            };
            play_with_bots(&mut a, humans, true);
            app::enter_game(ui, &mut a);
            match screen {
                "bot-throwing" => crate::bots::preview(ui, &mut a, 2),
                "bot-turn" => {
                    crate::bots::preview(ui, &mut a, 1);
                    drop(a);
                    keys(ui, shared, &["6"]);
                }
                _ => {
                    // The bot's visit through the real path: recorded,
                    // counted, announced, then the turn swaps.
                    let st = a.session.as_ref().unwrap().state();
                    let (player, visit) = crate::bots::plan_visit(st).unwrap();
                    a.bot.cancel();
                    app::record(ui, shared.clone(), &mut a, visit.to_visit(player));
                }
            }
        }
        "bot-vs-bot" => {
            let mut a = shared.borrow_mut();
            a.prefs.bot_speed = crate::prefs::BotSpeed::Fast;
            let ids = vec![bot(ui, &mut a, 75), bot(ui, &mut a, 100)];
            app::start_match(ui, &mut a, setup(ids, 501, 3));
        }
        "settings-bots" => {
            let mut a = shared.borrow_mut();
            a.prefs.bot_speed = crate::prefs::BotSpeed::Fast;
            app::apply_theme(ui, &mut a);
            app::open_settings(ui, &mut a);
        }
        "statistics-bots" => {
            // 40 matches of 501, Loose against Honed, through the real
            // match path; the statistics then show each bot's average.
            let mut a = shared.borrow_mut();
            let ids = [bot(ui, &mut a, 60), bot(ui, &mut a, 90)];
            let config = |a: &App| {
                let players = ids
                    .iter()
                    .map(|id| {
                        let p = a.store.player(*id).unwrap().unwrap();
                        darts_core::event::PlayerEntry {
                            id: p.id,
                            name: p.name,
                            kind: p.kind,
                        }
                    })
                    .collect();
                darts_core::event::MatchConfig {
                    game: darts_core::event::Game::X01 { start: 501 },
                    players,
                    format: darts_core::event::MatchFormat {
                        legs_to_win: 3,
                        sets_to_win: None,
                    },
                    first_player: 0,
                }
            };
            for _ in 0..40 {
                let cfg = config(&a);
                let app = &mut *a;
                let mut s = crate::session::Session::start(&app.store, &mut app.src, cfg)?;
                while let Some((player, visit)) = crate::bots::plan_visit(s.state()) {
                    s.record(&app.store, &mut app.src, visit.to_visit(player))?;
                }
                s.end(
                    &app.store,
                    &mut app.src,
                    darts_core::event::MatchEnd::Completed,
                )?;
            }
            a.st.player = Some(ids[0]);
            crate::stats_screen::show_statistics(ui, &mut a);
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
            crate::main_profile::set_main_profile(&a.store, ids[0])?;
            a.pl.show_archived = true;
            app::show_players(ui, &mut a);
            a.pl.show_archived = true;
            app::refresh_players(ui, &mut a);
        }
        "settings" => ui.set_screen(Screen::Settings),
        "settings-appearance" => {
            ui.set_settings_tab(3);
            ui.set_screen(Screen::Settings);
        }
        "statistics"
        | "statistics-checkout"
        | "statistics-long-name"
        | "statistics-one"
        | "statistics-exported" => {
            let mut a = shared.borrow_mut();
            let first = if screen == "statistics-long-name" {
                LONG_NAME
            } else {
                NAMES[0]
            };
            let ids = add_players(&mut a, &[first, NAMES[1], NAMES[2]]);
            let mut rng = crate::rust_edge::SplitMix64::new(7);
            let n = if screen == "statistics-one" { 1 } else { 100 };
            let plans = crate::demo_history::history_plans(
                (ids[0], first.to_owned()),
                (ids[1], NAMES[1].to_owned()),
                n,
                80,
                if n == 1 { 0 } else { 12 },
                now(),
                &mut rng,
            );
            crate::demo_history::seed(&a.store, &plans, &mut rng)?;
            a.st.period = crate::stats_view::Period::Quarter;
            if screen == "statistics-checkout" {
                a.st.metric = crate::stats_view::Metric::Checkout;
            }
            crate::stats_screen::show_statistics(ui, &mut a);
            if screen == "statistics-exported" {
                // Writes a real file to the export folder (set
                // XDG_DOCUMENTS_DIR to a scratch folder).
                a.st.export_legs = true;
                crate::stats_screen::export_csv(ui, &mut a);
            }
        }
        "players-import" | "players-imported" => {
            // A profile from "another computer": Jiří with 20 matches,
            // written to the export folder (set XDG_DOCUMENTS_DIR to a
            // scratch folder). Here a different Jiří already exists.
            let other = darts_storage::Store::open_in_memory()?;
            let mut rng = crate::rust_edge::SplitMix64::new(11);
            let me = PlayerId(u128::from(rng.next_u64()));
            let rival = PlayerId(u128::from(rng.next_u64()));
            for (id, name) in [(me, NAMES[0]), (rival, NAMES[2])] {
                other.add_player(&PlayerRecord {
                    id,
                    name: name.to_owned(),
                    kind: PlayerKind::Human,
                    created: now(),
                    archived: false,
                })?;
            }
            let plans = crate::demo_history::history_plans(
                (me, NAMES[0].to_owned()),
                (rival, NAMES[2].to_owned()),
                20,
                30,
                0,
                now(),
                &mut rng,
            );
            crate::demo_history::seed(&other, &plans, &mut rng)?;
            let profile = other.export_profile(me, now())?;
            let path = crate::export::export_dir().join("Jiří-2026-12-20.dartsprofile.json");
            std::fs::write(&path, darts_storage::profile::profile_json(&profile))?;
            let mut a = shared.borrow_mut();
            add_players(&mut a, &[NAMES[0], NAMES[1]]);
            app::show_players(ui, &mut a);
            crate::profile_ui::set_import_open(ui, &mut a, true);
            if screen == "players-imported" {
                crate::profile_ui::import(ui, &mut a, &path.display().to_string());
            }
        }
        "statistics-empty" => {
            crate::stats_screen::show_statistics(ui, &mut shared.borrow_mut());
        }
        "statistics-none" => {
            let mut a = shared.borrow_mut();
            add_players(&mut a, &[NAMES[0], NAMES[1]]);
            crate::stats_screen::show_statistics(ui, &mut a);
        }
        "about" => {
            ui.set_screen(Screen::Settings);
            ui.set_settings_tab(4);
        }
        "heard" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "one hundred and forty", 0.97);
        }
        "not-now" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "sixty", 0.97);
        }
        "remaining" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "remaining", 0.97);
        }
        "declined" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "forty five", 0.6);
            say(ui, shared, "no", 0.97);
        }
        "confirm" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "forty five", 0.6);
        }
        "confirm-either" => {
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "forty", 0.6);
        }
        "confirm-checkout" => {
            start(ui, shared, duo, 501, 3, CHECKOUT);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "fifty six", 0.97);
        }
        "settings-voice" | "settings-voice-error" => {
            use crate::voice::TestHeard;
            use darts_voice::Utterance;
            use darts_voice::decision::Decision;
            let mut a = shared.borrow_mut();
            voice_on(ui, &mut a);
            a.voice.models = demo_models();
            a.voice.devices = vec![
                "Default Audio Device".into(),
                "PipeWire Sound Server".into(),
                "HD-Audio Generic, ALCS1200A Analog".into(),
                "USB PnP Audio Device, USB Audio".into(),
                "Full HD webcam, USB Audio".into(),
            ];
            a.prefs.voice_device = Some("USB PnP Audio Device, USB Audio".into());
            if screen == "settings-voice-error" {
                a.voice.mic = crate::voice::service::MicStatus::Unavailable(
                    "no input device named \"USB PnP Audio Device, USB Audio\"".into(),
                );
                a.voice.devices.truncate(3);
                let (_, report) =
                    darts_voice::phrases::PhraseBook::build(|w| w != "triple" && w != "remaining");
                a.voice.report = Some(report);
            } else {
                a.voice.test = Some(TestHeard {
                    text: "ton forty".into(),
                    confidence: 0.93,
                    decision: Decision::Accept(Utterance::Total(140)),
                    latency_ms: Some(640),
                });
            }
            ui.set_settings_tab(1);
            ui.set_screen(Screen::Settings);
            voice_ui::refresh_settings(ui, &a);
            voice_ui::push_mic(ui, &a);
        }
        "settings-caller" | "settings-caller-error" => {
            let mut a = shared.borrow_mut();
            voice_on(ui, &mut a);
            a.caller.library = darts_caller::Library::new(demo_packs());
            a.prefs.caller_pack = Some("en-gb-northern-male".into());
            if screen == "settings-caller-error" {
                a.caller.status =
                    darts_caller::CallerStatus::Error("no audio output device".into());
                a.caller.problems = vec![darts_caller::pack::PackProblem {
                    dir: "voices/old-pack".into(),
                    message: "pack.toml: missing field `license`".into(),
                }];
                a.prefs.caller_pack = Some("gone".into());
                a.prefs.caller_muted = true;
            }
            ui.set_settings_focus_caller(true);
            ui.set_screen(Screen::Settings);
            crate::caller::refresh_settings(ui, &a);
            voice_ui::push_mic(ui, &a);
        }
        "caller-text" => {
            // No sound: what the caller would say is shown in the strip.
            start(ui, shared, duo, 501, 3, TWO_FIFTY);
            voice_on(ui, &mut shared.borrow_mut());
            say(ui, shared, "sixty", 0.97);
            let mut strip = ui.get_strip();
            strip.caller = "60".into();
            ui.set_strip(strip);
        }
        "home-update"
        | "home-update-progress"
        | "home-update-notes"
        | "home-update-ready"
        | "home-update-failed"
        | "home-update-blocked"
        | "about-update" => {
            use crate::updates::{Phase, ReleaseInfo};
            let mut a = shared.borrow_mut();
            let ids = add_players(&mut a, &[NAMES[0], NAMES[1]]);
            crate::main_profile::set_main_profile(&a.store, ids[0])?;
            a.update.release = Some(ReleaseInfo {
                version: "0.2.0".into(),
                url: "https://github.com/thevidko/rusty-darts/releases/tag/v0.2.0".into(),
                notes_markdown: DEMO_NOTES.into(),
                blocked: (screen == "home-update-blocked").then(|| {
                    "This copy is in a folder you cannot write to, so it cannot update itself."
                        .to_owned()
                }),
            });
            a.update.phase = match screen {
                "home-update-progress" => Phase::Downloading {
                    done: 17_300_000,
                    total: Some(41_800_000),
                },
                "home-update-ready" => Phase::Ready,
                "home-update-failed" => {
                    a.update.attempted = true;
                    Phase::Failed(
                        "The update could not be downloaded: could not reach the download \
                         server (timed out). Check the internet connection."
                            .into(),
                    )
                }
                _ => Phase::Available { snoozed: false },
            };
            a.update.opened_page = screen == "home-update-blocked";
            if screen == "about-update" {
                ui.set_settings_tab(4);
                ui.set_screen(Screen::Settings);
            } else {
                app::show_home(ui, &mut a);
            }
            crate::updates::push(ui, &a);
            ui.set_notes_open(screen == "home-update-notes");
        }
        _ if screen.starts_with("wizard-") => wizard(ui, shared, screen)?,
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
