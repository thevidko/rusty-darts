//! Voice wired into the window: starts the voice thread, carries its
//! events to the UI thread, keeps the grammar in step with the screen and
//! carries out what was heard with the keyboard's own functions.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use darts_core::event::InputSource;
use darts_core::totals;
use darts_voice::decision::{Decision, Rejection};
use darts_voice::phrases::canonical;
use darts_voice::{Command, Utterance};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::caller::Say;
use super::control::{Action, Answer, Context, Dropped, Pending};
use super::service::{self, CpalSource, Event, MicStatus, Problem, Start};
use super::{EngineState, TestHeard, devices, models, vosk_loader};
use crate::app::{self, App, Shared};
use crate::visit_flow::{Entry, Question};
use crate::{
    AppWindow, ChoiceItem, ConfirmData, ConfirmKind, MicData, MicKind, Screen, StripData,
    StripKind, TestData, TestOutcome,
};

/// How long "Sixty?" waits for an answer.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(8);

thread_local! {
    /// Drains voice events on the UI thread; set by [`start`].
    static PUMP: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

/// Starts (or restarts) the voice thread with the model and device from
/// the preferences.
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
    let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
        let _ = slint::invoke_from_event_loop(|| {
            PUMP.with(|p| {
                if let Some(f) = p.borrow().as_ref() {
                    f();
                }
            });
        });
    });
    let mut app = shared.borrow_mut();
    let app = &mut *app;
    let start = Start {
        muted: app.prefs.voice_muted,
        device: app.prefs.voice_device.clone(),
    };
    // Dropping the old link stops its thread.
    app.voice.link = None;
    app.voice.engine = EngineState::Starting;
    app.voice.mic = MicStatus::Closed;
    app.voice.models = models::find_models(&models::search_roots());
    app.voice.link = Some(service::spawn(
        vosk_loader(app.prefs.voice_model.clone()),
        Box::new(CpalSource),
        app.voice.gate.clone(),
        start,
        notify,
    ));
    // The new thread starts with an empty grammar.
    app.voice.ctl = Default::default();
    sync(ui, app);
}

/// Carries every waiting voice event to the app.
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
    while let Some(event) = app
        .voice
        .link
        .as_ref()
        .and_then(|l| l.events.try_recv().ok())
    {
        event_in(ui, shared, app, event);
    }
}

fn event_in(ui: &AppWindow, shared: &Shared, app: &mut App, event: Event) {
    match event {
        Event::Ready {
            book,
            report,
            model,
            thresholds,
        } => {
            app.voice.ready(book, thresholds);
            app.voice.report = Some(report);
            app.voice.engine = EngineState::Ready { model };
            sync(ui, app);
            refresh_settings(ui, app);
        }
        Event::Failed(p) => {
            eprintln!("rusty-darts: voice input is off: {p:?}");
            app.voice.engine = EngineState::Failed(p);
            push_mic(ui, app);
            refresh_settings(ui, app);
        }
        Event::Mic(m) => {
            if let MicStatus::Unavailable(e) | MicStatus::Lost(e) = &m {
                eprintln!("rusty-darts: microphone: {e}");
            }
            app.voice.mic = m;
            push_mic(ui, app);
            refresh_settings(ui, app);
        }
        Event::Caller(on) => {
            app.voice.caller_speaking = on;
            push_mic(ui, app);
        }
        Event::Level(l) => {
            app.voice.level = l;
            let mut m = ui.get_mic();
            m.level = l;
            ui.set_mic(m);
        }
        Event::Heard {
            generation,
            recognition,
            latency,
        } => {
            let ctx = context(ui, app);
            let action = app.voice.ctl.heard(generation, &recognition, ctx);
            if log_enabled() {
                let words: Vec<String> = recognition
                    .words
                    .iter()
                    .map(|w| format!("{}:{:.2}@{:.2}-{:.2}", w.word, w.confidence, w.start, w.end))
                    .collect();
                let alts: Vec<String> = recognition
                    .alternatives
                    .iter()
                    .map(|a| format!("{:?}:{:.2}", a.text, a.score))
                    .collect();
                eprintln!(
                    "rusty-darts voice: heard {:?} words [{}] alternatives [{}] latency {:?} ctx {ctx:?} -> {action:?}",
                    recognition.text,
                    words.join(" "),
                    alts.join(" "),
                    latency
                );
            }
            if let Action::Test {
                heard,
                confidence,
                decision,
            } = action
            {
                app.voice.test = Some(TestHeard {
                    text: heard,
                    confidence,
                    decision,
                    latency_ms: latency.map(|l| l.as_millis()),
                });
                push_test(ui, app);
                return;
            }
            apply(ui, shared, app, action);
        }
        Event::Overlapped => {}
        Event::RecognizerError(e) => eprintln!("rusty-darts: recognizer: {e}"),
    }
}

/// What voice listens for on the current screen.
pub fn context(ui: &AppWindow, app: &App) -> Context {
    match ui.get_screen() {
        Screen::Game => {
            if let Some(q) = app.flow.as_ref().and_then(|f| f.question()) {
                let r = match q {
                    Question::CheckoutDart(r) | Question::DartsAtDouble(r) => r,
                };
                return Context::Question {
                    min: *r.start(),
                    max: *r.end(),
                };
            }
            let st = app.session.as_ref().map(|s| s.state());
            match st.and_then(|s| s.current_player().map(|p| (s, p))) {
                Some((s, p)) => Context::Scoring {
                    remaining: s.remaining(p),
                    turn: s.events().len() as u64,
                },
                None => Context::MatchOver,
            }
        }
        Screen::Summary => Context::MatchOver,
        Screen::Settings => Context::Test,
        Screen::Wizard if app.wizard.step == crate::wizard::STEP_MIC => Context::Test,
        _ => Context::Off,
    }
}

/// Brings the voice thread in step with the screen: the grammar for the
/// current state, and whether to listen at all. Cheap; call it after any
/// change.
pub fn sync(ui: &AppWindow, app: &mut App) {
    let ctx = context(ui, app);
    if ctx != app.voice.ctx {
        // A question belongs to the state it was asked in.
        if app.voice.ctl.pending.is_some() {
            app.voice.ctl.cancel_pending();
            ui.set_confirm(ConfirmData::default());
        }
        app.voice.ctx = ctx;
    }
    if let Some(link) = &app.voice.link {
        if let Some((generation, phrases)) = app.voice.ctl.sync(ctx) {
            link.send(service::Control::Grammar {
                generation,
                phrases,
            });
        }
        link.send(service::Control::Listen(ctx.listens()));
    }
    push_mic(ui, app);
}

/// The microphone state as the strip shows it.
pub fn mic_kind(app: &App) -> MicKind {
    let v = &app.voice;
    match &v.engine {
        EngineState::Disabled => return MicKind::Off,
        EngineState::Starting => return MicKind::Starting,
        EngineState::Failed(Problem::NoModel) => return MicKind::NoModel,
        EngineState::Failed(Problem::NoLibrary) => return MicKind::NoLibrary,
        EngineState::Failed(Problem::LoadFailed(_)) => return MicKind::Failed,
        EngineState::Ready { .. } => {}
    }
    if app.prefs.voice_muted {
        return MicKind::Muted;
    }
    match &v.mic {
        MicStatus::Unavailable(_) => MicKind::NoMic,
        MicStatus::Lost(_) => MicKind::Lost,
        MicStatus::Closed => MicKind::Starting,
        MicStatus::Listening { .. } if v.caller_speaking || v.caller_playing => MicKind::Caller,
        MicStatus::Listening { .. } if v.ctl.paused => MicKind::Paused,
        MicStatus::Listening { .. } => MicKind::Listening,
    }
}

pub fn push_mic(ui: &AppWindow, app: &App) {
    let device = match &app.voice.mic {
        MicStatus::Listening { device } => device.clone(),
        _ => String::new(),
    };
    let detail = match (&app.voice.engine, &app.voice.mic) {
        (EngineState::Failed(Problem::LoadFailed(e)), _) => e.clone(),
        (_, MicStatus::Unavailable(e) | MicStatus::Lost(e)) => e.clone(),
        _ => String::new(),
    };
    ui.set_mic(MicData {
        kind: mic_kind(app),
        level: app.voice.level,
        device: ss(device),
        detail: ss(detail),
    });
}

fn strip(ui: &AppWindow, kind: StripKind, value: i32, value2: i32, text: &str) {
    ui.set_strip(StripData {
        kind,
        value,
        value2,
        text: ss(text),
        ..Default::default()
    });
}

fn confirm_data(p: Pending) -> ConfirmData {
    match (p.either, p.meaning) {
        (Some((low, high)), Utterance::Total(guess)) => ConfirmData {
            kind: ConfirmKind::Either,
            guess: i32::from(guess),
            low: i32::from(low),
            high: i32::from(high),
            text: SharedString::new(),
        },
        (_, Utterance::Total(guess)) => ConfirmData {
            kind: ConfirmKind::Total,
            guess: i32::from(guess),
            low: 0,
            high: 0,
            text: SharedString::new(),
        },
        (_, other) => ConfirmData {
            kind: ConfirmKind::Words,
            guess: 0,
            low: 0,
            high: 0,
            text: ss(canonical(other)),
        },
    }
}

/// Carries out what was heard (or answered).
pub fn apply(ui: &AppWindow, shared: &Shared, app: &mut App, action: Action) {
    let ann = app.voice.announcer.clone();
    match action {
        Action::Ignore | Action::Test { .. } => {}
        Action::Record { total, heard } => {
            close_confirm(ui, app);
            app.typed.clear();
            app::enter(
                ui,
                shared.clone(),
                app,
                Entry::Total(total),
                InputSource::Voice,
                &heard,
            );
        }
        Action::Bust { heard } => {
            close_confirm(ui, app);
            app.typed.clear();
            app::enter(
                ui,
                shared.clone(),
                app,
                Entry::Bust,
                InputSource::Voice,
                &heard,
            );
        }
        Action::Undo => {
            close_confirm(ui, app);
            app.typed.clear();
            app::undo(ui, app);
        }
        Action::Answer(n) => {
            close_confirm(ui, app);
            app::answer(ui, shared.clone(), app, n);
        }
        Action::CancelQuestion => {
            close_confirm(ui, app);
            app::cancel_question(ui, app);
        }
        Action::Remaining => {
            if let Some((name, r)) = app.session.as_ref().and_then(|s| {
                let st = s.state();
                st.current_player()
                    .map(|p| (st.config().players[p].name.clone(), st.remaining(p)))
            }) {
                strip(ui, StripKind::Remaining, i32::from(r), 0, &name);
                ann.announce(&[Say::Remaining(r)]);
            }
        }
        Action::Ask(p) => {
            ui.set_confirm(confirm_data(p));
            strip(ui, StripKind::Asking, i32::from(p.either.is_some()), 0, "");
            match (p.either, p.meaning) {
                (Some((a, b)), _) => ann.announce(&[Say::AskEither(a, b)]),
                (None, Utterance::Total(t)) => ann.announce(&[Say::Ask(t)]),
                _ => {}
            }
            app.voice.confirm_token += 1;
            let token = app.voice.confirm_token;
            if !app.freeze {
                let weak = ui.as_weak();
                let shared2 = shared.clone();
                slint::Timer::single_shot(CONFIRM_TIMEOUT, move || {
                    let (Some(ui), Ok(mut app)) = (weak.upgrade(), shared2.try_borrow_mut()) else {
                        return;
                    };
                    if app.voice.confirm_token == token {
                        let a = app.voice.ctl.expire();
                        apply(&ui, &shared2, &mut app, a);
                    }
                });
            }
        }
        Action::Dropped(why) => {
            close_confirm(ui, app);
            let kind = match why {
                Dropped::Declined => StripKind::Declined,
                Dropped::NoAnswer => StripKind::NoAnswer,
            };
            strip(ui, kind, 0, 0, "");
        }
        Action::Refused { total, remaining } => {
            let (kind, value2) = match remaining {
                _ if !totals::is_possible_total(total) => (StripKind::ImpossibleSaid, 0),
                Some(r) if r == total => (StripKind::NoCheckoutSaid, 0),
                Some(r) => (StripKind::NotNow, i32::from(r)),
                None => (StripKind::ImpossibleSaid, 0),
            };
            strip(ui, kind, i32::from(total), value2, "");
            ann.announce(&[Say::NotPossible(total)]);
        }
        Action::Paused => {
            strip(ui, StripKind::Paused, 0, 0, "");
            ann.announce(&[Say::Paused]);
        }
        Action::Resumed => {
            strip(ui, StripKind::Resumed, 0, 0, "");
            ann.announce(&[Say::Resumed]);
        }
    }
    sync(ui, app);
}

fn close_confirm(ui: &AppWindow, app: &mut App) {
    app.voice.confirm_token += 1;
    ui.set_confirm(ConfirmData::default());
}

/// A key or click while "Sixty?" is open. `choice`: 1 = yes (or the
/// lower total), 2 = no (or the higher total), 0 = neither. Returns false
/// when nothing was open.
pub fn confirm_choice(ui: &AppWindow, shared: &Shared, app: &mut App, choice: i32) -> bool {
    let Some(p) = app.voice.ctl.pending else {
        return false;
    };
    let answer = match (p.either, choice) {
        (Some((low, _)), 1) => Answer::Total(low),
        (Some((_, high)), 2) => Answer::Total(high),
        (None, 1) => Answer::Yes,
        _ => Answer::No,
    };
    let heard = match answer {
        Answer::Total(n) => n.to_string(),
        _ => String::new(),
    };
    let ctx = context(ui, app);
    let action = app.voice.ctl.resolve(answer, ctx, &heard);
    apply(ui, shared, app, action);
    true
}

/// Keys while "Sixty?" is open: 1 / Y / Enter for yes (or the lower
/// total), 2 / N for no (or the higher), Esc for neither. Any other key
/// closes the question and goes on as usual. Returns true when used.
pub fn confirm_key(ui: &AppWindow, shared: &Shared, app: &mut App, text: &str) -> bool {
    let Some(p) = app.voice.ctl.pending else {
        return false;
    };
    let esc = text == "\u{1b}";
    let choice = match text {
        "1" => 1,
        "2" => 2,
        "y" | "Y" | "\n" | "\r" if p.either.is_none() => 1,
        "n" | "N" if p.either.is_none() => 2,
        _ if esc => 0,
        _ => {
            app.voice.ctl.cancel_pending();
            close_confirm(ui, app);
            sync(ui, app);
            return false;
        }
    };
    confirm_choice(ui, shared, app, choice)
}

/// `M` and the strip's microphone control: mute or unmute, or try again
/// after an error.
pub fn mic_control(ui: &AppWindow, shared: &Shared) {
    let kind = mic_kind(&shared.borrow());
    match kind {
        MicKind::NoMic | MicKind::Lost => retry(ui, shared),
        MicKind::NoModel | MicKind::NoLibrary | MicKind::Failed => retry(ui, shared),
        _ => {
            let mut app = shared.borrow_mut();
            let on = !app.prefs.voice_muted;
            set_muted(ui, &mut app, on);
        }
    }
}

pub fn set_muted(ui: &AppWindow, app: &mut App, muted: bool) {
    app.prefs.voice_muted = muted;
    app::save_prefs(app);
    if let Some(l) = &app.voice.link {
        l.send(service::Control::Mute(muted));
    }
    ui.set_voice_muted(muted);
    push_mic(ui, app);
}

/// Tries again: the microphone, or (when the model or library was missing)
/// the whole voice start-up, which looks for models again.
pub fn retry(ui: &AppWindow, shared: &Shared) {
    let restart = {
        let app = shared.borrow();
        match (&app.voice.engine, &app.voice.link) {
            (EngineState::Failed(_), _) | (_, None) => true,
            (_, Some(l)) => {
                l.send(service::Control::Retry);
                false
            }
        }
    };
    if restart && !matches!(shared.borrow().voice.engine, EngineState::Disabled) {
        start(ui, shared);
    }
}

// ---------------------------------------------------------------------------
// Settings › Voice

/// Lists input devices off the UI thread (ALSA probing can take a
/// moment), then fills the settings.
pub fn load_devices(ui: &AppWindow) {
    let weak = ui.as_weak();
    let spawned = std::thread::Builder::new()
        .name("list-devices".into())
        .spawn(move || {
            let names = darts_voice::audio::input_devices().unwrap_or_default();
            let offered = devices::offered(&names);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.invoke_devices_listed(ModelRc::new(VecModel::from(
                    offered
                        .into_iter()
                        .map(SharedString::from)
                        .collect::<Vec<_>>(),
                )));
            });
        });
    if let Err(e) = spawned {
        eprintln!("rusty-darts: cannot list devices: {e}");
    }
}

fn pct(v: f32) -> String {
    let p = v * 100.0;
    if p == p.round() {
        format!("{p:.0}")
    } else {
        format!("{p:.1}")
    }
}

/// Fills Settings › Voice from the app state.
pub fn refresh_settings(ui: &AppWindow, app: &App) {
    // Microphones: the system default first, then the offered devices.
    let chosen = app.prefs.voice_device.clone();
    let mut devs = vec![ChoiceItem {
        id: SharedString::new(),
        title: SharedString::new(),
        detail: ss(app.voice.devices.first().cloned().unwrap_or_default()),
        selected: chosen.is_none(),
        ..Default::default()
    }];
    for d in app.voice.devices.iter().skip(1) {
        devs.push(ChoiceItem {
            id: ss(d),
            title: ss(d),
            selected: chosen.as_deref() == Some(d.as_str()),
            ..Default::default()
        });
    }
    // A chosen device that is not plugged in now stays visible.
    if let Some(c) = &chosen
        && !app.voice.devices.iter().skip(1).any(|d| d == c)
    {
        devs.push(ChoiceItem {
            id: ss(c),
            title: ss(c),
            selected: true,
            missing: true,
            ..Default::default()
        });
    }
    ui.set_voice_devices(ModelRc::new(VecModel::from(devs)));

    let active = match &app.voice.engine {
        EngineState::Ready { model } => Some(model.clone()),
        _ => None,
    };
    let picked = models::pick_model(&app.voice.models, app.prefs.voice_model.as_deref())
        .map(|m| m.id.clone());
    let rows: Vec<ChoiceItem> = app
        .voice
        .models
        .iter()
        .map(|m| {
            let measured = models::measured(&m.id);
            ChoiceItem {
                id: ss(&m.id),
                title: ss(&m.id),
                selected: picked.as_deref() == Some(m.id.as_str()),
                measured: measured.is_some(),
                correct: ss(measured.map(|x| pct(x.correct)).unwrap_or_default()),
                wrong: ss(measured.map(|x| pct(x.wrong)).unwrap_or_default()),
                asked: ss(measured.map(|x| pct(x.asked)).unwrap_or_default()),
                p95: ss(measured
                    .map(|x| format!("{:.1}", x.p95_s))
                    .unwrap_or_default()),
                detail: SharedString::new(),
                missing: false,
                active: active.as_deref() == Some(m.id.as_str()),
                ..Default::default()
            }
        })
        .collect();
    ui.set_voice_models(ModelRc::new(VecModel::from(rows)));
    ui.set_voice_muted(app.prefs.voice_muted);
    ui.set_voice_model(ss(active.unwrap_or_default()));
    let (missing, fallbacks) = match &app.voice.report {
        Some(r) => (
            r.missing_words
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            r.using_fallback
                .iter()
                .map(|(m, p)| format!("{} → {}", canonical(*m), p.join(" / ")))
                .chain(
                    r.unavailable
                        .iter()
                        .map(|m| format!("{} → —", canonical(*m))),
                )
                .collect::<Vec<_>>()
                .join("; "),
        ),
        None => (String::new(), String::new()),
    };
    ui.set_voice_vocab_known(app.voice.report.is_some());
    ui.set_voice_missing(ss(missing));
    ui.set_voice_fallbacks(ss(fallbacks));
    push_test(ui, app);
}

fn push_test(ui: &AppWindow, app: &App) {
    let Some(t) = &app.voice.test else {
        ui.set_voice_test(TestData::default());
        return;
    };
    let (outcome, what) = match t.decision {
        Decision::Accept(m) => (TestOutcome::Record, what(m)),
        Decision::Confirm(m) => (TestOutcome::Ask, what(m)),
        Decision::Reject(Rejection::NotValidNow(m)) => (TestOutcome::NotPossible, what(m)),
        Decision::Reject(Rejection::TooUncertain(m)) => (TestOutcome::Unsure, what(m)),
        Decision::Reject(Rejection::NotUnderstood) => (TestOutcome::NotUnderstood, String::new()),
    };
    ui.set_voice_test(TestData {
        has: true,
        heard: ss(&t.text),
        confidence: (t.confidence * 100.0).round() as i32,
        outcome,
        what: ss(what),
        latency_ms: t.latency_ms.map_or(-1, |l| l.min(99_999) as i32),
    });
}

fn what(m: Utterance) -> String {
    match m {
        Utterance::Total(t) => t.to_string(),
        Utterance::Command(Command::Undo) => "undo".into(),
        other => canonical(other),
    }
}

pub fn choose_device(ui: &AppWindow, app: &mut App, id: &str) {
    let device = (!id.is_empty()).then(|| id.to_string());
    app.prefs.voice_device = device.clone();
    app::save_prefs(app);
    if let Some(l) = &app.voice.link {
        l.send(service::Control::Device(device));
    }
    refresh_settings(ui, app);
}

pub fn choose_model(ui: &AppWindow, shared: &Shared, id: &str) {
    {
        let mut app = shared.borrow_mut();
        if app.prefs.voice_model.as_deref() == Some(id) {
            return;
        }
        app.prefs.voice_model = Some(id.to_string());
        app::save_prefs(&app);
    }
    let enabled = !matches!(shared.borrow().voice.engine, EngineState::Disabled);
    if enabled {
        start(ui, shared);
    }
    refresh_settings(ui, &shared.borrow());
}

/// `RUSTY_DARTS_VOICE_LOG=1` prints every recognition and what the app did
/// with it to stderr, for diagnosing misheard calls. Nothing is saved.
fn log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RUSTY_DARTS_VOICE_LOG").is_some_and(|v| v != "0"))
}
