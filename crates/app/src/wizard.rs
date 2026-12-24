//! First-run setup (DESIGN.md "First-run setup"): profile, game screen
//! style and theme, speech model, caller voice and microphone, one step
//! per page.
//!
//! It shows by itself on the first start: when no main profile is set and
//! the setting `wizard.done` was never written. Opening it writes
//! `wizard.done = false`, so a crash or quit part-way shows it again next
//! time (every choice is saved the moment it is made); finishing or
//! skipping writes `true`. Existing users (a main profile, no setting)
//! never see it automatically. Settings › About can run it again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use darts_paths::Layout;
use darts_storage::Store;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::{self, App, Shared};
use crate::downloads::{self, EntryState, Event, Handle, Installed};
use crate::main_profile;
use crate::voice::models::{self, FoundModel, Measured};
use crate::voice::ui as voice;
use crate::{AppWindow, ModelState, Screen, WizardModel, WizardSummary};

pub const KEY_WIZARD_DONE: &str = "wizard.done";

pub const STEP_WELCOME: usize = 0;
pub const STEP_STYLE: usize = 1;
pub const STEP_MODEL: usize = 2;
pub const STEP_VOICE: usize = 3;
pub const STEP_MIC: usize = 4;
pub const STEP_DONE: usize = 5;

/// Whether the wizard opens by itself at start-up. `done` is the stored
/// setting: `None` never written, `Some(false)` opened but not finished.
pub fn should_show(done: Option<bool>, has_main_profile: bool) -> bool {
    match done {
        Some(done) => !done,
        None => !has_main_profile,
    }
}

pub fn load_done(store: &Store) -> Option<bool> {
    store.setting(KEY_WIZARD_DONE).ok().flatten()
}

fn save_done(store: &Store, done: bool) {
    if let Err(e) = store.set_setting(KEY_WIZARD_DONE, &done) {
        eprintln!("rusty-darts: could not save the setup state: {e:#}");
    }
}

/// [`should_show`] for the database.
pub fn should_show_now(store: &Store) -> bool {
    should_show(
        load_done(store),
        main_profile::main_profile(store).is_some(),
    )
}

/// A model download started from the wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DlState {
    Running { done: u64, total: Option<u64> },
    Verifying,
    Unpacking,
    Failed(String),
}

/// What a download event means for the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DlOutcome {
    /// Still going, or stopped with an error to show.
    Changed,
    /// Installed: the model can be used now.
    Finished,
    /// Cancelled: the row is as the disk says again.
    Gone,
}

/// Applies a download event for model `id`.
pub fn apply_event(downloads: &mut HashMap<String, DlState>, id: &str, event: Event) -> DlOutcome {
    let state = match event {
        Event::Progress { done, total } => DlState::Running { done, total },
        Event::Verifying => DlState::Verifying,
        Event::Unpacking => DlState::Unpacking,
        Event::Finished { .. } => {
            downloads.remove(id);
            return DlOutcome::Finished;
        }
        Event::Cancelled => {
            downloads.remove(id);
            return DlOutcome::Gone;
        }
        Event::Failed(e) => DlState::Failed(capitalized(&e.to_string())),
    };
    downloads.insert(id.to_owned(), state);
    DlOutcome::Changed
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Wizard state on the UI thread.
#[derive(Default)]
pub struct WizardState {
    pub step: usize,
    pub downloads: HashMap<String, DlState>,
    pub handles: HashMap<String, Handle>,
    /// The model to switch to when its download finishes (the last one
    /// downloaded, unless the user picked another since).
    pub want: Option<String>,
    /// Demo screens: the catalog state to show instead of the disk's.
    pub entries: Option<Vec<EntryState>>,
}

/// One row of the model table, without Slint types.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub size_mb: String,
    pub state: ModelState,
    pub selected: bool,
    pub usable: bool,
    pub measured: Option<Measured>,
    pub is_default: bool,
    pub fewer_wrong: bool,
    pub asks_more: bool,
    pub slower: bool,
    pub progress: f32,
    pub done_mb: String,
    pub total_mb: String,
    pub error: String,
}

fn mb(bytes: u64) -> String {
    format!("{:.0}", bytes as f64 / 1_000_000.0)
}

fn mb1(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000.0)
}

/// The model table: every catalog model with its state on disk, then any
/// other model found on disk. The figures come from
/// `voice::models::MEASURED`, the same as Settings › Voice; "best for"
/// compares each with the default model.
pub fn model_rows(
    entries: &[EntryState],
    found: &[FoundModel],
    chosen: Option<&str>,
    downloads: &HashMap<String, DlState>,
) -> Vec<ModelRow> {
    let default = models::measured(models::DEFAULT_MODEL);
    let mut rows: Vec<ModelRow> = Vec::new();
    let mut push = |id: &str, name: &str, size: Option<u64>, installed: Installed| {
        let measured = models::measured(id).copied();
        let mut row = ModelRow {
            id: id.to_owned(),
            name: name.to_owned(),
            size_mb: size.map(mb).unwrap_or_default(),
            state: match installed {
                Installed::Bundled(_) => ModelState::Included,
                Installed::Downloaded(_) | Installed::Found(_) => ModelState::Installed,
                Installed::Partial(_) => ModelState::Partial,
                Installed::No => ModelState::Available,
            },
            selected: false,
            usable: installed.is_usable(),
            measured,
            is_default: id == models::DEFAULT_MODEL,
            fewer_wrong: false,
            asks_more: false,
            slower: false,
            progress: -1.0,
            done_mb: String::new(),
            total_mb: String::new(),
            error: String::new(),
        };
        if let (Some(m), Some(d)) = (measured, default) {
            row.fewer_wrong = m.wrong < d.wrong;
            row.asks_more = m.asked > d.asked;
            row.slower = m.p95_s > d.p95_s;
        }
        if !row.usable {
            match downloads.get(id) {
                Some(DlState::Running { done, total }) => {
                    row.state = ModelState::Downloading;
                    row.done_mb = mb1(*done);
                    row.total_mb = total.map(mb1).unwrap_or_default();
                    row.progress = match total {
                        Some(t) if *t > 0 => (*done as f64 / *t as f64).clamp(0.0, 1.0) as f32,
                        _ => -1.0,
                    };
                }
                Some(DlState::Verifying) => row.state = ModelState::Verifying,
                Some(DlState::Unpacking) => row.state = ModelState::Unpacking,
                Some(DlState::Failed(e)) => {
                    row.state = ModelState::Failed;
                    row.error = e.clone();
                }
                None => {}
            }
        }
        rows.push(row);
    };
    for e in entries
        .iter()
        .filter(|e| e.entry.kind == downloads::Kind::SpeechModel)
    {
        push(
            e.entry.id,
            e.entry.name,
            Some(e.entry.size),
            e.installed.clone(),
        );
    }
    for f in found {
        if !entries.iter().any(|e| e.entry.id == f.id) {
            push(&f.id, &f.id, None, Installed::Found(f.dir.clone()));
        }
    }
    // The one in use: the chosen model if usable, else the default, else
    // the first (the same rule the voice start-up follows).
    let usable: Vec<FoundModel> = rows
        .iter()
        .filter(|r| r.usable)
        .map(|r| FoundModel {
            id: r.id.clone(),
            dir: Default::default(),
        })
        .collect();
    if let Some(picked) = models::pick_model(&usable, chosen) {
        for r in &mut rows {
            r.selected = r.id == picked.id;
        }
    }
    rows
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn entries(app: &App) -> Vec<EntryState> {
    app.wizard
        .entries
        .clone()
        .unwrap_or_else(|| downloads::list(&Layout::current()))
}

/// Fills the model table.
pub fn push_models(ui: &AppWindow, app: &App) {
    let rows = model_rows(
        &entries(app),
        &app.voice.models,
        app.prefs.voice_model.as_deref(),
        &app.wizard.downloads,
    );
    let pct = |v: Option<f32>| {
        v.map(|v| {
            let p = v * 100.0;
            if p == p.round() {
                format!("{p:.0}")
            } else {
                format!("{p:.1}")
            }
        })
        .unwrap_or_default()
    };
    let items: Vec<WizardModel> = rows
        .into_iter()
        .map(|r| WizardModel {
            id: ss(&r.id),
            name: ss(&r.name),
            size_mb: ss(&r.size_mb),
            state: r.state,
            selected: r.selected,
            usable: r.usable,
            measured: r.measured.is_some(),
            correct: ss(pct(r.measured.map(|m| m.correct))),
            wrong: ss(pct(r.measured.map(|m| m.wrong))),
            asked: ss(pct(r.measured.map(|m| m.asked))),
            p95: ss(r
                .measured
                .map(|m| format!("{:.1}", m.p95_s))
                .unwrap_or_default()),
            is_default: r.is_default,
            fewer_wrong: r.fewer_wrong,
            asks_more: r.asks_more,
            slower: r.slower,
            progress: r.progress,
            done_mb: ss(&r.done_mb),
            total_mb: ss(&r.total_mb),
            error: ss(&r.error),
        })
        .collect();
    ui.set_wz_models(ModelRc::new(VecModel::from(items)));
}

/// The last page: what was chosen.
fn push_summary(ui: &AppWindow, app: &App) {
    let profile = main_profile::main_profile(&app.store)
        .and_then(|id| app.store.player(id).ok().flatten())
        .map(|p| p.name)
        .unwrap_or_default();
    let model = model_rows(
        &entries(app),
        &app.voice.models,
        app.prefs.voice_model.as_deref(),
        &app.wizard.downloads,
    )
    .into_iter()
    .find(|r| r.selected)
    .map(|r| r.name)
    .unwrap_or_default();
    let pack = crate::caller::chosen_pack(&app.caller.library, app.prefs.caller_pack.as_deref());
    let voice = app
        .caller
        .library
        .get(&pack)
        .map(|p| p.manifest.name.clone())
        .unwrap_or_default();
    ui.set_wz_summary(WizardSummary {
        profile: ss(profile),
        model: ss(model),
        voice: ss(voice),
        device: ss(app.prefs.voice_device.clone().unwrap_or_default()),
        keyboard_only: app.prefs.voice_muted,
    });
}

/// Shows step `step` and loads what it needs.
pub fn go_to(ui: &AppWindow, app: &mut App, step: usize) {
    let step = step.min(STEP_DONE);
    app.wizard.step = step;
    ui.set_wz_message(SharedString::new());
    match step {
        STEP_WELCOME => app::push_profile(ui, app),
        STEP_MODEL => {
            app.voice.models = models::find_models(&models::search_roots());
            push_models(ui, app);
        }
        STEP_VOICE => {
            crate::caller::rescan(app);
            crate::caller::refresh_settings(ui, app);
        }
        STEP_MIC => {
            app.voice.test = None;
            if !matches!(app.voice.engine, crate::voice::EngineState::Disabled) {
                voice::load_devices(ui);
            }
            voice::refresh_settings(ui, app);
        }
        STEP_DONE => {
            app::push_profile(ui, app);
            push_summary(ui, app);
        }
        _ => {}
    }
    ui.set_wz_step(step as i32);
    ui.set_screen(Screen::Wizard);
    voice::sync(ui, app);
}

/// Opens the wizard at its first step. `auto`: by itself at start-up, so
/// an unfinished run shows again next time.
pub fn open(ui: &AppWindow, app: &mut App, auto: bool) {
    if auto {
        save_done(&app.store, false);
    }
    app.session = None;
    go_to(ui, app, STEP_WELCOME);
}

/// Finish or skip: never again by itself. A download keeps running.
pub fn close(ui: &AppWindow, app: &mut App) {
    save_done(&app.store, true);
    app::show_home(ui, app);
}

type Sink = Box<dyn Fn(String, Event)>;

thread_local! {
    /// Takes download events on the UI thread; set by [`wire`].
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

fn event_in(ui: &AppWindow, shared: &Shared, id: String, event: Event) {
    let Ok(mut guard) = shared.try_borrow_mut() else {
        let weak = ui.as_weak();
        let shared = shared.clone();
        slint::Timer::single_shot(Duration::from_millis(10), move || {
            if let Some(ui) = weak.upgrade() {
                event_in(&ui, &shared, id, event);
            }
        });
        return;
    };
    let app = &mut *guard;
    if let Event::Failed(e) = &event {
        eprintln!("rusty-darts: download of {id} failed: {e}");
    }
    let outcome = apply_event(&mut app.wizard.downloads, &id, event);
    if outcome != DlOutcome::Changed {
        app.wizard.handles.remove(&id);
    }
    let switch = outcome == DlOutcome::Finished && app.wizard.want.as_deref() == Some(id.as_str());
    if outcome == DlOutcome::Finished {
        app.voice.models = models::find_models(&models::search_roots());
    }
    if switch {
        app.wizard.want = None;
        drop(guard);
        voice::choose_model(ui, shared, &id);
        guard = shared.borrow_mut();
    }
    let app = &mut *guard;
    push_models(ui, app);
    voice::refresh_settings(ui, app);
}

/// Starts (or resumes) downloading model `id`.
pub fn download(ui: &AppWindow, app: &mut App, id: &str) {
    let Some(entry) = downloads::find(id) else {
        return;
    };
    if app.wizard.handles.contains_key(id) {
        return;
    }
    let key = id.to_owned();
    let handle = downloads::start(entry, &Layout::current(), move |event| {
        let key = key.clone();
        let _ = slint::invoke_from_event_loop(move || {
            SINK.with(|s| {
                if let Some(f) = s.borrow().as_ref() {
                    f(key, event);
                }
            });
        });
    });
    app.wizard.handles.insert(id.to_owned(), handle);
    app.wizard.downloads.insert(
        id.to_owned(),
        DlState::Running {
            done: 0,
            total: Some(entry.size),
        },
    );
    app.wizard.want = Some(id.to_owned());
    push_models(ui, app);
}

pub fn cancel(app: &App, id: &str) {
    if let Some(h) = app.wizard.handles.get(id) {
        h.cancel();
    }
}

/// "That's me" or a typed name: the main profile.
fn set_profile(ui: &AppWindow, app: &mut App, id: &str) {
    if let Ok(id) = id.parse()
        && let Err(e) = main_profile::set_main_profile(&app.store, id)
    {
        eprintln!("rusty-darts: could not save the main profile: {e:#}");
    }
    app::push_profile(ui, app);
}

pub fn wire(ui: &AppWindow, shared: &Shared) {
    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        SINK.with(|s| {
            *s.borrow_mut() = Some(Box::new(move |id, event| {
                if let Some(ui) = weak.upgrade() {
                    event_in(&ui, &shared, id, event);
                }
            }));
        });
    }
    app::on!(ui, shared, on_wz_next, |ui, app| {
        let next = app.wizard.step + 1;
        go_to(&ui, app, next)
    });
    app::on!(ui, shared, on_wz_back, |ui, app| {
        if app.wizard.step > 0 {
            let back = app.wizard.step - 1;
            go_to(&ui, app, back);
        }
    });
    app::on!(ui, shared, on_wz_skip, |ui, app| close(&ui, app));
    app::on!(ui, shared, on_wz_finish, |ui, app| close(&ui, app));
    app::on!(ui, shared, on_wz_quick_game, |ui, app| {
        save_done(&app.store, true);
        app::quick_game(&ui, app)
    });
    app::on!(ui, shared, on_wz_set_profile, |ui, app, id| {
        set_profile(&ui, app, &id);
        go_to(&ui, app, STEP_STYLE);
    });
    app::on!(ui, shared, on_wz_create_profile, |ui, app, name| {
        match app::create_player(&ui, app, &name) {
            Ok(id) => {
                set_profile(&ui, app, &id.to_string());
                true
            }
            Err(msg) => {
                ui.set_wz_message(msg);
                false
            }
        }
    });
    app::on!(ui, shared, on_wz_name_edited, |ui, _app| ui
        .set_wz_message(SharedString::new()));
    app::on!(ui, shared, on_wz_download, |ui, app, id| download(
        &ui, app, &id
    ));
    app::on!(ui, shared, on_wz_cancel, |_ui, app, id| cancel(app, &id));
    app::on!(ui, shared, on_run_wizard, |ui, app| open(&ui, app, false));
    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        ui.on_wz_choose_model(move |id| {
            let ui = weak.unwrap();
            shared.borrow_mut().wizard.want = None;
            voice::choose_model(&ui, &shared, &id);
            push_models(&ui, &shared.borrow());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn shows_on_a_first_start_and_after_an_unfinished_run_only() {
        assert!(should_show(None, false), "first start");
        assert!(!should_show(None, true), "an existing user");
        assert!(
            should_show(Some(false), true),
            "quit part-way, profile kept"
        );
        assert!(should_show(Some(false), false));
        assert!(!should_show(Some(true), false), "finished or skipped");
        assert!(!should_show(Some(true), true));
    }

    #[test]
    fn the_setting_round_trips() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(load_done(&store), None);
        assert!(should_show_now(&store));
        save_done(&store, false);
        assert_eq!(load_done(&store), Some(false));
        save_done(&store, true);
        assert!(!should_show_now(&store));
    }

    fn entry(id: &str) -> &'static downloads::CatalogEntry {
        downloads::find(id).unwrap()
    }

    const SMALL: &str = "vosk-model-small-en-us-0.15";
    const LARGE: &str = "vosk-model-en-us-0.22-lgraph";

    #[test]
    fn the_table_shows_the_catalog_with_its_state_and_measurements() {
        let entries = vec![
            EntryState {
                entry: entry(SMALL),
                installed: Installed::Bundled(PathBuf::from("res/small")),
            },
            EntryState {
                entry: entry(LARGE),
                installed: Installed::No,
            },
        ];
        let found = vec![FoundModel {
            id: "vosk-model-own".into(),
            dir: PathBuf::from("models/own"),
        }];
        let rows = model_rows(&entries, &found, None, &HashMap::new());
        assert_eq!(rows.len(), 3);
        let (small, large, own) = (&rows[0], &rows[1], &rows[2]);
        assert_eq!(small.state, ModelState::Included);
        assert!(
            small.usable && small.selected && small.is_default,
            "the default is in use"
        );
        assert_eq!(small.size_mb, "41");
        assert_eq!(small.measured, models::measured(SMALL).copied());
        assert_eq!(large.state, ModelState::Available);
        assert!(!large.usable && !large.selected);
        assert_eq!(large.size_mb, "131");
        // Measured: never records a wrong number, asks back more, slower.
        assert!(large.fewer_wrong && large.asks_more && large.slower);
        assert_eq!(own.state, ModelState::Installed);
        assert!(own.usable && own.measured.is_none() && own.size_mb.is_empty());

        // A chosen model that is not installed falls back to the default.
        let rows = model_rows(&entries, &found, Some(LARGE), &HashMap::new());
        assert!(rows[0].selected && !rows[1].selected);
        let rows = model_rows(&entries, &found, Some("vosk-model-own"), &HashMap::new());
        assert!(rows[2].selected && !rows[0].selected);
    }

    #[test]
    fn downloads_show_progress_errors_and_finish() {
        let entries = vec![EntryState {
            entry: entry(LARGE),
            installed: Installed::Partial(1_000),
        }];
        let mut dl = HashMap::new();
        assert_eq!(
            model_rows(&entries, &[], None, &dl)[0].state,
            ModelState::Partial
        );
        let changed = apply_event(
            &mut dl,
            LARGE,
            Event::Progress {
                done: 32_500_000,
                total: Some(130_000_000),
            },
        );
        assert_eq!(changed, DlOutcome::Changed);
        let row = &model_rows(&entries, &[], None, &dl)[0];
        assert_eq!(row.state, ModelState::Downloading);
        assert_eq!(
            (row.done_mb.as_str(), row.total_mb.as_str()),
            ("32.5", "130.0")
        );
        assert!((row.progress - 0.25).abs() < 1e-6);

        apply_event(&mut dl, LARGE, Event::Verifying);
        assert_eq!(
            model_rows(&entries, &[], None, &dl)[0].state,
            ModelState::Verifying
        );
        apply_event(
            &mut dl,
            LARGE,
            Event::Failed(darts_download::Error::Network("timed out".into())),
        );
        let row = &model_rows(&entries, &[], None, &dl)[0];
        assert_eq!(row.state, ModelState::Failed);
        assert!(row.error.starts_with("Could not reach"), "{}", row.error);

        assert_eq!(
            apply_event(&mut dl, LARGE, Event::Cancelled),
            DlOutcome::Gone
        );
        assert!(dl.is_empty());
        apply_event(&mut dl, LARGE, Event::Unpacking);
        let done = apply_event(
            &mut dl,
            LARGE,
            Event::Finished {
                dir: PathBuf::from("x"),
            },
        );
        assert_eq!(done, DlOutcome::Finished);
        assert!(dl.is_empty());
    }
}
