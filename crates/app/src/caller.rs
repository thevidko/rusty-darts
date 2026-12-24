//! The caller (the app's own voice) wired into the window.
//!
//! - [`phrases`]: what to say for each [`Say`], from the announce settings.
//! - [`Speaker`] and [`Gate`]: the app's [`Announcer`] and [`CallerGate`]
//!   seams on top of one `darts_caller::Caller`.
//! - [`start`]: finds the voice packs and starts playback; the caller's
//!   events reach the UI thread through `slint::invoke_from_event_loop`.
//! - Settings › Caller: pack, sample, volume, mute and what is announced.
//!
//! Headless, demo and scripted runs never call [`start`], so they never
//! open the audio device.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use darts_caller::pack::PackProblem;
use darts_caller::phrase::{MAX_REMAINING, MAX_SCORE, MIN_REMAINING};
use darts_caller::{
    AnnounceSettings, Caller, CallerConfig, CallerEvent, CallerStatus, DEFAULT_PACK_ID, Library,
    Phrase, RemainingMode, SpeechGate, VisitOutcome, Win, announce, wants_remaining,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::{self, App, Shared};
use crate::prefs::{VOLUME_STEPS, volume_step};
use crate::voice::caller::{Announcer, CallerGate, Say, Won};
use crate::{AppWindow, ChoiceItem};

/// The phrases for one thing that happened. Visits follow the announce
/// settings; answers to the player ("Sixty?", "remaining", undo, pause)
/// are always said, because the player asked for them.
pub fn phrases(say: &Say, settings: &AnnounceSettings) -> Vec<Phrase> {
    match *say {
        Say::Visit {
            points,
            remaining,
            bust,
            won,
            bot,
            ..
        } => announce(
            &VisitOutcome {
                points,
                remaining,
                bust,
                won: won.map(|w| match w {
                    Won::Leg => Win::Leg,
                    Won::Set => Win::Set,
                    Won::Match => Win::Match,
                }),
                bot,
            },
            // "You require" is for the player who throws next (Say::Require).
            &AnnounceSettings {
                remaining: RemainingMode::Never,
                ..*settings
            },
        ),
        Say::Require(n) => {
            if wants_remaining(n, settings.remaining) {
                vec![Phrase::Remaining(n)]
            } else {
                Vec::new()
            }
        }
        // Above 170 there is no call; the strip shows the number.
        Say::Remaining(n) if (MIN_REMAINING..=MAX_REMAINING).contains(&n) => {
            vec![Phrase::Remaining(n)]
        }
        Say::Remaining(_) => Vec::new(),
        Say::Ask(n) => ask(n).into_iter().collect(),
        Say::AskEither(a, b) => ask(a).into_iter().chain(ask(b)).collect(),
        Say::NotPossible(_) => vec![Phrase::NotPossible],
        Say::Undone => vec![Phrase::Undo],
        Say::Paused => vec![Phrase::Paused],
        Say::Resumed => vec![Phrase::GameOn],
    }
}

fn ask(n: u16) -> Option<Phrase> {
    u8::try_from(n)
        .ok()
        .filter(|&n| n <= MAX_SCORE)
        .map(Phrase::Ask)
}

/// The pack that plays: the chosen one if it is installed, else the
/// default pack.
pub fn chosen_pack(library: &Library, chosen: Option<&str>) -> String {
    chosen
        .filter(|id| library.get(id).is_some())
        .unwrap_or(DEFAULT_PACK_ID)
        .to_string()
}

/// Says phrases through the caller. A new announcement cuts off the one
/// still playing: the latest visit matters, and calls never pile up
/// behind the game.
pub struct Speaker {
    caller: Rc<Caller>,
    settings: Rc<Cell<AnnounceSettings>>,
    said: Rc<RefCell<Vec<String>>>,
}

/// The pause between a visit's call and "you require" for the next player.
pub const REQUIRE_PAUSE: Duration = Duration::from_millis(700);

impl Announcer for Speaker {
    fn announce(&self, says: &[Say]) {
        let settings = self.settings.get();
        // "You require" comes after a short pause, like a caller turning
        // to the next player; the rest plays straight through.
        let (require, rest): (Vec<&Say>, Vec<&Say>) =
            says.iter().partition(|s| matches!(s, Say::Require(_)));
        let first: Vec<Phrase> = rest.iter().flat_map(|s| phrases(s, &settings)).collect();
        let then: Vec<Phrase> = require.iter().flat_map(|s| phrases(s, &settings)).collect();
        if first.is_empty() && then.is_empty() {
            return;
        }
        self.said.borrow_mut().clear();
        self.caller.stop();
        self.caller.say(&first);
        if !first.is_empty() {
            self.caller.pause(REQUIRE_PAUSE);
        }
        self.caller.say(&then);
    }
}

/// The self-hearing gate from real playback. The voice thread adds its
/// own tail ([`crate::voice::caller::GATE_TAIL`]) after the caller stops.
pub struct Gate(pub SpeechGate);

impl CallerGate for Gate {
    fn busy(&self, _now: Instant) -> bool {
        self.0.is_speaking()
    }
}

/// Caller state on the UI thread.
pub struct CallerHub {
    pub caller: Option<Rc<Caller>>,
    pub library: Library,
    /// Packs that could not be read.
    pub problems: Vec<PackProblem>,
    pub status: CallerStatus,
    /// What is announced; shared with the [`Speaker`].
    pub settings: Rc<Cell<AnnounceSettings>>,
    /// Phrases of the current announcement that could only be shown.
    pub said: Rc<RefCell<Vec<String>>>,
    events: Option<Receiver<CallerEvent>>,
}

impl Default for CallerHub {
    fn default() -> Self {
        Self {
            caller: None,
            library: Library::default(),
            problems: Vec::new(),
            status: CallerStatus::Idle,
            settings: Rc::new(Cell::new(AnnounceSettings::default())),
            said: Rc::new(RefCell::new(Vec::new())),
            events: None,
        }
    }
}

thread_local! {
    /// Drains caller events on the UI thread; set by [`start`].
    static PUMP: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn volume(percent: u8) -> f32 {
    f32::from(percent.min(100)) / 100.0
}

/// Finds the voice packs, starts the playback thread on the default audio
/// output and plugs the caller into voice input. Call before
/// [`crate::voice::ui::start`], which hands the gate to the voice thread.
pub fn start(ui: &AppWindow, shared: &Shared) {
    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        PUMP.with(|p| {
            *p.borrow_mut() = Some(Box::new(move || {
                if let Some(ui) = weak.upgrade() {
                    pump(&ui, &shared);
                }
            }));
        });
    }
    let mut guard = shared.borrow_mut();
    let app = &mut *guard;
    let (library, problems) = Library::discover(&[]);
    for p in &problems {
        eprintln!("rusty-darts: voice pack {}: {}", p.dir.display(), p.message);
    }
    let config = CallerConfig {
        library: library.clone(),
        pack: chosen_pack(&library, app.prefs.caller_pack.as_deref()),
        volume: volume(app.prefs.caller_volume),
        muted: app.prefs.caller_muted,
    };
    let (tx, rx) = mpsc::channel();
    let caller = Rc::new(Caller::new(config, move |event| {
        let _ = tx.send(event);
        let _ = slint::invoke_from_event_loop(|| {
            PUMP.with(|p| {
                if let Some(f) = p.borrow().as_ref() {
                    f();
                }
            });
        });
    }));
    let hub = &mut app.caller;
    hub.library = library;
    hub.problems = problems;
    hub.status = caller.status();
    hub.settings.set(app.prefs.caller_announce);
    hub.events = Some(rx);
    hub.caller = Some(caller.clone());
    let speaker = Speaker {
        caller: caller.clone(),
        settings: hub.settings.clone(),
        said: hub.said.clone(),
    };
    app.voice
        .set_caller(Rc::new(speaker), std::sync::Arc::new(Gate(caller.gate())));
}

/// Carries every waiting caller event to the app.
fn pump(ui: &AppWindow, shared: &Shared) {
    let Ok(mut guard) = shared.try_borrow_mut() else {
        // Busy in a callback: try again in a moment.
        let weak = ui.as_weak();
        let shared = shared.clone();
        slint::Timer::single_shot(Duration::from_millis(10), move || {
            if let Some(ui) = weak.upgrade() {
                pump(&ui, &shared);
            }
        });
        return;
    };
    let app = &mut *guard;
    while let Some(event) = app.caller.events.as_ref().and_then(|rx| rx.try_recv().ok()) {
        event_in(ui, app, event);
    }
}

fn event_in(ui: &AppWindow, app: &mut App, event: CallerEvent) {
    match event {
        CallerEvent::Started => {
            app.voice.caller_playing = true;
            crate::voice::ui::push_mic(ui, app);
        }
        CallerEvent::Finished => {
            app.voice.caller_playing = false;
            crate::voice::ui::push_mic(ui, app);
        }
        CallerEvent::Text(text) => {
            let joined = {
                let mut said = app.caller.said.borrow_mut();
                said.push(text);
                said.join(", ")
            };
            let mut strip = ui.get_strip();
            strip.caller = ss(joined);
            ui.set_strip(strip);
        }
        CallerEvent::Status(status) => {
            if let CallerStatus::Error(e) = &status {
                eprintln!("rusty-darts: caller: {e}");
            }
            app.caller.status = status;
            refresh_settings(ui, app);
        }
    }
}

/// Looks for new or removed packs (Settings opened): a pack copied into
/// the voices folder appears without a restart.
pub fn rescan(app: &mut App) {
    if app.caller.caller.is_none() {
        return;
    }
    let (library, problems) = Library::discover(&[]);
    if library != app.caller.library {
        if let Some(c) = &app.caller.caller {
            c.set_library(library.clone());
            c.set_pack(&chosen_pack(&library, app.prefs.caller_pack.as_deref()));
        }
        app.caller.library = library;
    }
    app.caller.problems = problems;
}

/// Fills Settings › Caller.
pub fn refresh_settings(ui: &AppWindow, app: &App) {
    let hub = &app.caller;
    let chosen = chosen_pack(&hub.library, app.prefs.caller_pack.as_deref());
    let rows: Vec<ChoiceItem> = hub
        .library
        .packs()
        .iter()
        .map(|p| ChoiceItem {
            id: ss(&p.id),
            title: ss(&p.manifest.name),
            detail: ss(p.manifest.description.clone().unwrap_or_default()),
            license: ss(&p.manifest.license),
            missing_count: i32::try_from(p.missing.len()).unwrap_or(i32::MAX),
            selected: p.id == chosen,
            ..Default::default()
        })
        .collect();
    ui.set_caller_packs(ModelRc::new(VecModel::from(rows)));
    ui.set_caller_volume(volume_step(app.prefs.caller_volume) as i32);
    ui.set_caller_muted(app.prefs.caller_muted);
    let a = app.prefs.caller_announce;
    ui.set_say_scores(a.score);
    ui.set_say_remaining(match a.remaining {
        RemainingMode::Always => 0,
        RemainingMode::CheckoutOnly => 1,
        RemainingMode::Never => 2,
    });
    ui.set_say_busts(a.busts_and_wins);
    ui.set_say_bots(a.bot_visits);
    ui.set_caller_error(match &hub.status {
        CallerStatus::Error(e) => ss(e),
        _ => SharedString::new(),
    });
    let unreadable: Vec<String> = hub
        .problems
        .iter()
        .map(|p| {
            let name = p.dir.file_name().map_or_else(
                || p.dir.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
            format!("{name} ({})", p.message)
        })
        .collect();
    ui.set_caller_unreadable(ss(unreadable.join("; ")));
}

pub fn choose_pack(ui: &AppWindow, app: &mut App, id: &str) {
    app.prefs.caller_pack = Some(id.to_string());
    if let Some(c) = &app.caller.caller {
        c.set_pack(id);
    }
    app::save_prefs(app);
    refresh_settings(ui, app);
}

pub fn preview(app: &App, id: &str) {
    if let Some(c) = &app.caller.caller {
        c.preview(id);
    }
}

pub fn set_volume(ui: &AppWindow, app: &mut App, step: i32) {
    let Some(&percent) = usize::try_from(step).ok().and_then(|i| VOLUME_STEPS.get(i)) else {
        return;
    };
    app.prefs.caller_volume = percent;
    if let Some(c) = &app.caller.caller {
        c.set_volume(volume(percent));
    }
    app::save_prefs(app);
    refresh_settings(ui, app);
}

pub fn set_muted(ui: &AppWindow, app: &mut App, muted: bool) {
    app.prefs.caller_muted = muted;
    if let Some(c) = &app.caller.caller {
        c.set_muted(muted);
    }
    app::save_prefs(app);
    refresh_settings(ui, app);
}

/// One of the "What the caller says" settings.
#[derive(Debug, Clone, Copy)]
pub enum AnnounceChange {
    Scores(bool),
    /// 0 always, 1 when a checkout exists, 2 never.
    Remaining(i32),
    BustsAndWins(bool),
    BotVisits(bool),
}

/// Applies a change to the announce settings.
pub fn changed(mut a: AnnounceSettings, change: AnnounceChange) -> AnnounceSettings {
    match change {
        AnnounceChange::Scores(v) => a.score = v,
        AnnounceChange::Remaining(i) => {
            a.remaining = match i {
                0 => RemainingMode::Always,
                2 => RemainingMode::Never,
                _ => RemainingMode::CheckoutOnly,
            }
        }
        AnnounceChange::BustsAndWins(v) => a.busts_and_wins = v,
        AnnounceChange::BotVisits(v) => a.bot_visits = v,
    }
    a
}

pub fn set_announce(ui: &AppWindow, app: &mut App, change: AnnounceChange) {
    app.prefs.caller_announce = changed(app.prefs.caller_announce, change);
    app.caller.settings.set(app.prefs.caller_announce);
    app::save_prefs(app);
    refresh_settings(ui, app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_caller::Clip;
    use darts_caller::pack::{PackInfo, PackManifest};
    use darts_caller::playback::{ClipHooks, Output};
    use std::sync::Arc;

    fn visit(points: u16, remaining: u16) -> Say {
        Say::Visit {
            points,
            remaining,
            bust: false,
            won: None,
            player: "Jo".into(),
            bot: false,
        }
    }

    #[test]
    fn visits_follow_the_announce_settings() {
        let s = AnnounceSettings::default();
        // The visit itself never calls "you require": that is for the
        // player who throws next.
        assert_eq!(phrases(&visit(60, 141), &s), [Phrase::Score(60)]);
        assert_eq!(phrases(&Say::Require(141), &s), [Phrase::Remaining(141)]);
        assert!(phrases(&Say::Require(401), &s).is_empty(), "no checkout");
        assert!(phrases(&Say::Require(169), &s).is_empty(), "no checkout");
        assert_eq!(phrases(&visit(100, 401), &s), [Phrase::Score(100)]);
        assert_eq!(phrases(&visit(180, 321), &s), [Phrase::TonEighty]);
        let bust = Say::Visit {
            points: 0,
            remaining: 40,
            bust: true,
            won: None,
            player: "Jo".into(),
            bot: false,
        };
        assert_eq!(phrases(&bust, &s), [Phrase::Bust]);
        for (won, phrase) in [
            (Won::Leg, Phrase::LegWon),
            (Won::Set, Phrase::SetWon),
            (Won::Match, Phrase::MatchWon),
        ] {
            let v = Say::Visit {
                points: 81,
                remaining: 0,
                bust: false,
                won: Some(won),
                player: "Jo".into(),
                bot: false,
            };
            assert_eq!(phrases(&v, &s), [phrase]);
        }
        let quiet = changed(s, AnnounceChange::Remaining(2));
        assert!(phrases(&Say::Require(141), &quiet).is_empty());
        let always = changed(s, AnnounceChange::Remaining(0));
        assert_eq!(
            phrases(&Say::Require(169), &always),
            [Phrase::Remaining(169)]
        );
    }

    #[test]
    fn bot_visits_can_be_left_unsaid() {
        let s = changed(
            AnnounceSettings::default(),
            AnnounceChange::BotVisits(false),
        );
        let bot = Say::Visit {
            points: 60,
            remaining: 141,
            bust: false,
            won: None,
            player: "Bot".into(),
            bot: true,
        };
        assert!(phrases(&bot, &s).is_empty());
        assert_eq!(phrases(&visit(60, 141), &s).len(), 1, "humans still called");
    }

    #[test]
    fn answers_are_always_said() {
        let s = AnnounceSettings {
            score: false,
            remaining: RemainingMode::Never,
            busts_and_wins: false,
            bot_visits: false,
        };
        assert_eq!(phrases(&Say::Remaining(141), &s), [Phrase::Remaining(141)]);
        assert!(
            phrases(&Say::Remaining(301), &s).is_empty(),
            "no call above 170"
        );
        assert!(phrases(&Say::Remaining(1), &s).is_empty());
        assert_eq!(phrases(&Say::Ask(60), &s), [Phrase::Ask(60)]);
        assert_eq!(phrases(&Say::Ask(0), &s), [Phrase::Ask(0)]);
        assert!(phrases(&Say::Ask(181), &s).is_empty());
        assert_eq!(
            phrases(&Say::AskEither(14, 40), &s),
            [Phrase::Ask(14), Phrase::Ask(40)]
        );
        assert_eq!(phrases(&Say::NotPossible(179), &s), [Phrase::NotPossible]);
        assert_eq!(phrases(&Say::Undone, &s), [Phrase::Undo]);
        assert_eq!(phrases(&Say::Paused, &s), [Phrase::Paused]);
        assert_eq!(phrases(&Say::Resumed, &s), [Phrase::GameOn]);
    }

    #[test]
    fn announce_changes() {
        let d = AnnounceSettings::default();
        assert!(!changed(d, AnnounceChange::Scores(false)).score);
        assert!(!changed(d, AnnounceChange::BustsAndWins(false)).busts_and_wins);
        assert_eq!(
            changed(d, AnnounceChange::Remaining(0)).remaining,
            RemainingMode::Always
        );
        assert_eq!(
            changed(d, AnnounceChange::Remaining(1)).remaining,
            RemainingMode::CheckoutOnly
        );
    }

    fn pack(id: &str) -> PackInfo {
        PackInfo {
            id: id.into(),
            dir: std::path::PathBuf::from(id),
            manifest: PackManifest {
                name: id.into(),
                language: "en-GB".into(),
                author: "a".into(),
                license: "CC0-1.0".into(),
                version: "1".into(),
                gender: None,
                description: None,
                source: None,
            },
            missing: Vec::new(),
        }
    }

    #[test]
    fn a_missing_pack_falls_back_to_the_default() {
        let lib = Library::new(vec![pack(DEFAULT_PACK_ID), pack("en-gb-northern-male")]);
        assert_eq!(
            chosen_pack(&lib, Some("en-gb-northern-male")),
            "en-gb-northern-male"
        );
        assert_eq!(chosen_pack(&lib, Some("gone")), DEFAULT_PACK_ID);
        assert_eq!(chosen_pack(&lib, None), DEFAULT_PACK_ID);
    }

    /// An output that plays nothing and says each clip started and ended.
    struct Fake;
    impl Output for Fake {
        fn play(&mut self, _clip: Clip, hooks: Arc<ClipHooks>) {
            hooks.started();
            hooks.finished();
        }
        fn clear(&mut self) {}
        fn set_volume(&mut self, _volume: f32) {}
    }

    #[test]
    fn speaker_shows_text_for_phrases_without_a_recording() {
        let (tx, rx) = mpsc::channel();
        let caller = Rc::new(Caller::with_output(
            CallerConfig {
                library: Library::default(),
                pack: DEFAULT_PACK_ID.into(),
                volume: 1.0,
                muted: false,
            },
            Box::new(|_| Ok(Fake)),
            move |e| {
                let _ = tx.send(e);
            },
        ));
        let speaker = Speaker {
            caller: caller.clone(),
            settings: Rc::new(Cell::new(AnnounceSettings::default())),
            said: Rc::new(RefCell::new(vec!["old".into()])),
        };
        // The next player's "you require" follows the call, after a pause.
        speaker.announce(&[visit(60, 301), Say::Require(141)]);
        let mut texts = Vec::new();
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
            if let CallerEvent::Text(t) = e {
                texts.push(t);
                if texts.len() == 2 {
                    break;
                }
            }
        }
        assert_eq!(texts, ["60", "You require 141"]);
        assert!(speaker.said.borrow().is_empty(), "cleared for the new call");
        // Nothing to say: the previous call is left alone.
        speaker.announce(&[Say::Remaining(301)]);
        assert!(!Gate(caller.gate()).busy(Instant::now()));
    }
}
