//! Wiring between the Slint UI and the app state.
//!
//! All state lives in [`App`] on the UI thread. Slint callbacks borrow it,
//! change it and push the result back into the window.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use darts_core::event::{
    Game, InputSource, MatchConfig, MatchEnd, MatchFormat, MatchId, PlayerEntry, PlayerId,
    PlayerKind,
};
use darts_core::stats::{LiveStats, PlayerTotals};
use darts_storage::{PlayerRecord, Store, StoreError, normalize_name};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::input::TypedTotal;
use crate::layout::{Arrangement, game_layout_in};
use crate::main_profile;
use crate::prefs::{self, PanelStat, Prefs, Setup, ThemeMode, WindowMode, set_panel_stat};
use crate::session::{Session, SessionError, SystemSource, now};
use crate::view::{self, average_text, game_view, summary_view};
use crate::visit_flow::{Entry, Question, Refusal, Step, VisitFlow};
use crate::voice::caller::{Say, Won};
use crate::voice::ui as voice;
use crate::{
    AppWindow, BannerData, BannerKind, BotPick, Flake, GameStyle, HomeProfile, LayoutData,
    MotionKind, PanelData, PanelStat as UiStat, PickPlayer, PlayerRow, QuestionData, QuestionKind,
    RecentRow, Screen, StatChoice, StatKind, StatRow, StatsPick, Strings, StripData, StripKind,
    SummaryLegData, SummaryPlayerData, Theme,
};

/// Timers for sequences run from Rust (DESIGN.md "Motion"). Every time is
/// read from the motion tokens in theme.slint, the same ones the
/// animations use, so Rust timers and Slint animations cannot drift apart.
mod motion {
    use slint::ComponentHandle;

    use crate::{AppWindow, BannerKind, Theme};

    fn ms(v: f32) -> u64 {
        v.max(0.0).round() as u64
    }

    /// When the visit's sequence is over, from recording: the moment's
    /// words go then. With reduced motion, words stay a fixed while.
    pub fn sequence(ui: &AppWindow, kind: BannerKind) -> u64 {
        let t = ui.global::<Theme>();
        if t.get_reduced_motion() && kind != BannerKind::Match {
            return ms(t.get_words_still_ms());
        }
        ms(t.invoke_sequence_ms(kind))
    }

    /// A won leg holds, flakes falling, before the rust falls away.
    pub fn leg_hold(ui: &AppWindow) -> u64 {
        let t = ui.global::<Theme>();
        if t.get_reduced_motion() {
            return ms(t.get_words_still_ms());
        }
        ms(t.get_leg_hold_ms())
    }
}

/// How the panels should move after a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anim {
    Instant,
    /// A recorded visit: the score counts down, rust rises, turn swaps.
    Record,
    /// An undo: the score counts back up, rust falls, turn swaps back.
    Undo,
    /// A won leg: rust fills the winner's panel; scores reset at once.
    Leg,
}

#[derive(Debug, Default)]
pub struct NewMatchState {
    pub picked: Vec<PlayerId>,
    pub start: u16,
    pub legs: u8,
    pub sets: u8,
    pub first: usize,
    pub more_open: bool,
}

#[derive(Debug, Default)]
pub struct PlayersState {
    pub show_archived: bool,
    pub editing: Option<PlayerId>,
}

pub struct App {
    pub store: Store,
    pub prefs: Prefs,
    pub system_dark: bool,
    pub scheme_overridden: bool,
    pub src: SystemSource,
    pub session: Option<Session>,
    pub typed: TypedTotal,
    pub flow: Option<VisitFlow>,
    pub banner_token: u64,
    pub nm: NewMatchState,
    pub pl: PlayersState,
    /// Screenshot mode: timed banners and flashes stay on screen.
    pub freeze: bool,
    pub panels: Rc<VecModel<PanelData>>,
    pub stats_open: bool,
    /// Per player: how many moments (bust, 180, won leg) were played, and
    /// the last one. Each new count plays its motion once.
    pub pulses: Vec<(i32, BannerKind)>,
    pub keypad_open: bool,
    pub menu: MenuState,
    pub voice: crate::voice::VoiceHub,
    pub caller: crate::caller::CallerHub,
    /// What voice heard for the visit being entered, shown once recorded.
    pub heard: Option<String>,
    pub st: crate::stats_screen::StatsState,
    pub profiles: crate::profile_ui::ProfileState,
    /// The bot turn being thrown, if any.
    pub bot: crate::bots::BotState,
    /// Updates: the updater (normal runs only) and what the UI shows.
    pub update: crate::updates::UpdateUi,
    /// The first-run wizard.
    pub wizard: crate::wizard::WizardState,
    /// This app's own shared handle, for timers started from code that
    /// only has `&mut App`. Set by [`wire`].
    pub me: std::rc::Weak<RefCell<App>>,
}

/// The in-game menu (DESIGN.md "In-game menu"). Rust owns the cursor, so
/// the keyboard, the mouse and the headless scripts drive it the same way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MenuState {
    pub open: bool,
    /// The highlighted item, see [`menu_item`].
    pub cursor: usize,
    /// "End match now" is asking for confirmation; the cursor is then 0
    /// (end the match) or 1 (keep playing).
    pub confirm: bool,
}

/// What a menu row does, by index (the order on screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    Stat(PanelStat),
    Keypad,
    Pin,
    Shortcuts,
    SaveAndLeave,
    EndMatch,
}

pub const MENU_ITEMS: usize = PanelStat::ALL.len() + 5;
/// Activation codes for the confirmation's two buttons.
pub const MENU_CONFIRM_END: i32 = 100;
pub const MENU_CONFIRM_KEEP: i32 = 101;

pub fn menu_item(i: usize) -> Option<MenuItem> {
    let n = PanelStat::ALL.len();
    match i {
        _ if i < n => Some(MenuItem::Stat(PanelStat::ALL[i])),
        _ => [
            MenuItem::Keypad,
            MenuItem::Pin,
            MenuItem::Shortcuts,
            MenuItem::SaveAndLeave,
            MenuItem::EndMatch,
        ]
        .get(i - n)
        .copied(),
    }
}

pub type Shared = Rc<RefCell<App>>;

impl App {
    pub fn new(store: Store) -> Self {
        let prefs = Prefs::load(&store);
        Self {
            store,
            prefs,
            system_dark: true,
            scheme_overridden: false,
            src: SystemSource,
            session: None,
            typed: TypedTotal::default(),
            flow: None,
            banner_token: 0,
            nm: NewMatchState::default(),
            pl: PlayersState::default(),
            freeze: false,
            panels: Rc::new(VecModel::default()),
            stats_open: false,
            pulses: Vec::new(),
            keypad_open: false,
            menu: MenuState::default(),
            voice: crate::voice::VoiceHub::default(),
            caller: crate::caller::CallerHub::default(),
            heard: None,
            st: crate::stats_screen::StatsState::default(),
            profiles: crate::profile_ui::ProfileState::default(),
            bot: crate::bots::BotState::default(),
            update: crate::updates::UpdateUi::default(),
            wizard: crate::wizard::WizardState::default(),
            me: std::rc::Weak::new(),
        }
    }
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn strings_model(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

fn id_str(id: PlayerId) -> SharedString {
    ss(id.to_string())
}

fn parse_id(s: &str) -> Option<PlayerId> {
    s.parse().ok()
}

// ---------------------------------------------------------------------------
// Theme

/// Puts the window into the chosen mode (Settings › Appearance).
pub fn apply_window_mode(ui: &AppWindow, mode: WindowMode) {
    let w = ui.window();
    match mode {
        WindowMode::Fullscreen => w.set_fullscreen(true),
        WindowMode::Maximized => {
            w.set_fullscreen(false);
            w.set_maximized(true);
        }
        WindowMode::Window => {
            w.set_fullscreen(false);
            w.set_maximized(false);
        }
    }
    ui.set_window_mode(mode.index());
}

pub fn apply_theme(ui: &AppWindow, app: &mut App) {
    let dark = match app.prefs.theme {
        ThemeMode::System => app.system_dark,
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
    };
    ui.global::<Theme>().set_dark(dark);
    ui.global::<Theme>()
        .set_reduced_motion(app.prefs.reduced_motion);
    if app.prefs.theme != ThemeMode::System || app.scheme_overridden {
        ui.invoke_apply_scheme(dark);
        app.scheme_overridden = true;
    }
    ui.set_theme_mode(app.prefs.theme.index());
    ui.set_game_style(ui_game_style(app.prefs.game_style));
    ui.set_reduced_motion(app.prefs.reduced_motion);
    ui.set_double_prompts(app.prefs.double_prompts);
    ui.set_bot_speed(app.prefs.bot_speed.index());
    ui.set_keypad_pinned(app.prefs.keypad_pinned);
    ui.set_stat_choices(stat_choices(&app.prefs.panel_stats));
    ui.set_voice_muted(app.prefs.voice_muted);
}

fn ui_game_style(s: prefs::GameStyle) -> GameStyle {
    match s {
        prefs::GameStyle::Cards => GameStyle::Cards,
        prefs::GameStyle::Scoreboard => GameStyle::Scoreboard,
        prefs::GameStyle::Rust => GameStyle::Rust,
    }
}

pub fn set_game_style(ui: &AppWindow, app: &mut App, style: GameStyle) {
    app.prefs.game_style = prefs::GameStyle::ALL
        .into_iter()
        .find(|s| ui_game_style(*s) == style)
        .unwrap_or_default();
    save_prefs(app);
    ui.set_game_style(style);
}

fn ui_stat_kind(k: PanelStat) -> StatKind {
    match k {
        PanelStat::LastVisit => StatKind::LastVisit,
        PanelStat::MatchAverage => StatKind::MatchAverage,
        PanelStat::LegAverage => StatKind::LegAverage,
        PanelStat::First9 => StatKind::First9,
        PanelStat::Darts => StatKind::Darts,
        PanelStat::Round => StatKind::Round,
        PanelStat::Checkout => StatKind::Checkout,
    }
}

fn panel_stat_of(k: StatKind) -> PanelStat {
    PanelStat::ALL
        .into_iter()
        .find(|p| ui_stat_kind(*p) == k)
        .unwrap_or(PanelStat::LastVisit)
}

fn stat_choices(chosen: &[PanelStat]) -> ModelRc<StatChoice> {
    let rows: Vec<StatChoice> = PanelStat::ALL
        .into_iter()
        .map(|k| StatChoice {
            kind: ui_stat_kind(k),
            on: chosen.contains(&k),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

pub fn set_stat(ui: &AppWindow, app: &mut App, kind: StatKind, on: bool) {
    set_panel_stat(&mut app.prefs.panel_stats, panel_stat_of(kind), on);
    save_prefs(app);
    ui.set_stat_choices(stat_choices(&app.prefs.panel_stats));
    if app.session.is_some() {
        refresh_game(ui, app, Anim::Instant);
    }
}

pub fn save_prefs(app: &App) {
    if let Err(e) = app.prefs.save(&app.store) {
        eprintln!("rusty-darts: could not save settings: {e:#}");
    }
}

// ---------------------------------------------------------------------------
// Home

/// "23 Dec 2026" in UTC.
pub fn date_text(ui: &AppWindow, ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let months = ui.global::<Strings>().get_months();
    let month = months.row_data(m as usize - 1).unwrap_or_default();
    format!("{d} {month} {y}")
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn names_text(ui: &AppWindow, names: &[String]) -> String {
    let s = ui.global::<Strings>();
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, rest @ ..] => rest.iter().fold(first.clone(), |acc, n| {
            s.invoke_vs(ss(acc), ss(n)).to_string()
        }),
    }
}

pub fn show_home(ui: &AppWindow, app: &mut App) {
    app.session = None;
    app.flow = None;
    app.typed.clear();
    let s = ui.global::<Strings>();
    // Unfinished matches, the most recently played first.
    let open: Vec<RecentRow> = app
        .store
        .unfinished_matches()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let detail = app
                .store
                .match_events(m.id)
                .ok()
                .and_then(|ev| Session::resume(&ev).ok())
                .map(|sess| open_detail(ui, sess.state()))
                .unwrap_or_default();
            RecentRow {
                id: ss(m.id.to_string()),
                title: ss(format!(
                    "{} · {}",
                    m.start_score,
                    names_text(ui, &m.players)
                )),
                detail: ss(detail),
                date: ss(date_text(ui, m.last_played.0)),
            }
        })
        .collect();
    ui.set_open_matches(ModelRc::new(VecModel::from(open)));
    ui.set_home_asking(SharedString::new());
    // Play again
    let setup = app
        .prefs
        .last_setup
        .clone()
        .and_then(|s| valid_setup(app, s));
    ui.set_can_play_again(setup.is_some());
    if let Some(setup) = setup {
        let names = setup_names(app, &setup);
        ui.set_play_again_detail(ss(format!("{} · {}", setup.start, names_text(ui, &names))));
    }
    // Recent matches
    let rows: Vec<RecentRow> = app
        .store
        .recent_matches(8)
        .unwrap_or_default()
        .into_iter()
        // Open matches are listed above, with Continue.
        .filter(|m| m.closed)
        .map(|m| {
            let detail = match (m.winner, m.closed) {
                (Some(w), _) => s
                    .invoke_won_by(ss(m.players.get(w).cloned().unwrap_or_default()))
                    .to_string(),
                (None, true) => s.get_abandoned().to_string(),
                (None, false) => s.get_not_finished().to_string(),
            };
            RecentRow {
                id: ss(m.id.to_string()),
                title: ss(format!(
                    "{} · {}",
                    m.start_score,
                    names_text(ui, &m.players)
                )),
                detail: ss(detail),
                date: ss(date_text(ui, m.started.0)),
            }
        })
        .collect();
    ui.set_has_matches(app.store.recent_matches(1).is_ok_and(|r| !r.is_empty()));
    ui.set_recent(ModelRc::new(VecModel::from(rows)));
    push_profile(ui, app);
    ui.set_screen(Screen::Home);
    voice::sync(ui, app);
}

/// The main profile's card, or the players to choose from when none is
/// set (DESIGN.md "Home").
pub(crate) fn push_profile(ui: &AppWindow, app: &App) {
    let main = main_profile::main_profile(&app.store);
    let humans: Vec<StatsPick> = app
        .store
        .players(false)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.kind == PlayerKind::Human)
        .map(|p| StatsPick {
            id: id_str(p.id),
            name: ss(&p.name),
            selected: Some(p.id) == main,
            level: 0,
        })
        .collect();
    ui.set_home_humans(ModelRc::new(VecModel::from(humans)));
    let profile = main
        .and_then(|id| app.store.player(id).ok().flatten())
        .map(|p| {
            let sum = main_profile::load_summary(&app.store, p.id, now());
            HomeProfile {
                has: true,
                name: ss(&p.name),
                average: ss(average_text(sum.recent_average)),
                matches: sum.recent_matches as i32,
                form: ModelRc::new(VecModel::from(sum.form)),
                best_checkout: ss(sum
                    .best_checkout
                    .map_or_else(|| "—".to_owned(), |c| c.to_string())),
                quick_level: i32::from(main_profile::quick_bot_level(sum.level_average)),
            }
        })
        .unwrap_or_default();
    ui.set_home_profile(profile);
}

/// Home's "Who are you?": makes `id` the main profile.
pub fn home_set_profile(ui: &AppWindow, app: &mut App, id: &str) {
    if let Some(id) = parse_id(id)
        && let Err(e) = main_profile::set_main_profile(&app.store, id)
    {
        eprintln!("rusty-darts: could not save the main profile: {e:#}");
    }
    ui.set_home_message(SharedString::new());
    push_profile(ui, app);
}

/// Home's "Who are you?": adds a player and makes them the main profile.
pub fn home_create_profile(ui: &AppWindow, app: &mut App, name: &str) -> bool {
    match create_player(ui, app, name) {
        Ok(id) => {
            home_set_profile(ui, app, &id.to_string());
            true
        }
        Err(msg) => {
            ui.set_home_message(msg);
            false
        }
    }
}

/// Players: "Set as main profile".
pub fn pl_set_main(ui: &AppWindow, app: &mut App, id: &str) {
    if let Some(id) = parse_id(id)
        && let Err(e) = main_profile::set_main_profile(&app.store, id)
    {
        ui.set_pl_message(store_message(ui, &e));
    }
    refresh_players(ui, app);
}

/// Home's quick game: 501 between the main profile and the bot nearest
/// their average, in the last setup's format.
pub fn quick_game(ui: &AppWindow, app: &mut App) {
    let Some(main) = main_profile::main_profile(&app.store) else {
        open_new_match(ui, app);
        return;
    };
    let level = u8::try_from(ui.get_home_profile().quick_level)
        .unwrap_or(main_profile::DEFAULT_QUICK_LEVEL);
    let existing = app
        .store
        .players(false)
        .unwrap_or_default()
        .into_iter()
        .find(|p| p.kind == PlayerKind::Bot { level })
        .map(|p| p.id);
    let bot = match existing {
        Some(id) => id,
        None => match create_bot(ui, app, level) {
            Ok(id) => id,
            Err(msg) => {
                ui.set_home_message(msg);
                return;
            }
        },
    };
    let last = app.prefs.last_setup.clone().unwrap_or_default();
    start_match(
        ui,
        app,
        Setup {
            players: vec![main, bot],
            start: 501,
            legs_to_win: last.legs_to_win,
            sets_to_win: last.sets_to_win,
            first_player: 0,
        },
    );
}

/// "Leg 2 · 141 – 256 · legs 1–0" for an unfinished match; "Jiří won" when
/// it was won but its summary never left.
fn open_detail(ui: &AppWindow, st: &darts_core::x01::MatchState) -> String {
    let s = ui.global::<Strings>();
    let names: Vec<String> = st.config().players.iter().map(|p| p.name.clone()).collect();
    if let Some(w) = st.winner() {
        return s.invoke_won_by(ss(&names[w])).to_string();
    }
    let n = names.len();
    let sep = if n == 2 { " – " } else { " · " };
    let scores = (0..n)
        .map(|i| st.remaining(i).to_string())
        .collect::<Vec<_>>()
        .join(sep);
    let mut parts = vec![
        s.invoke_leg_n(i32::from(st.current_leg().number) + 1)
            .to_string(),
        scores,
    ];
    let played =
        st.legs_won_in_set().iter().any(|&l| l > 0) || st.sets_won().iter().any(|&l| l > 0);
    if n > 1 && played {
        let joined = |v: &[u8]| v.iter().map(u8::to_string).collect::<Vec<_>>().join("–");
        if st.config().format.sets_to_win.is_some() {
            parts.push(s.invoke_sets_score(ss(joined(st.sets_won()))).to_string());
        }
        parts.push(
            s.invoke_legs_score(ss(joined(st.legs_won_in_set())))
                .to_string(),
        );
    }
    parts.join(" · ")
}

/// Drops players that no longer exist or are archived.
fn valid_setup(app: &App, mut setup: Setup) -> Option<Setup> {
    let active: Vec<PlayerId> = app
        .store
        .players(false)
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.id)
        .collect();
    setup.players.retain(|p| active.contains(p));
    if setup.players.is_empty() {
        return None;
    }
    if setup.first_player >= setup.players.len() {
        setup.first_player = 0;
    }
    Some(setup)
}

fn setup_names(app: &App, setup: &Setup) -> Vec<String> {
    setup
        .players
        .iter()
        .filter_map(|id| app.store.player(*id).ok().flatten().map(|p| p.name))
        .collect()
}

// ---------------------------------------------------------------------------
// New match

pub fn open_new_match(ui: &AppWindow, app: &mut App) {
    let setup = app
        .prefs
        .last_setup
        .clone()
        .and_then(|s| valid_setup(app, s))
        .unwrap_or_default();
    app.nm = NewMatchState {
        picked: setup.players.clone(),
        start: setup.start,
        legs: setup.legs_to_win,
        sets: setup.sets_to_win.unwrap_or(0),
        first: setup.first_player,
        more_open: false,
    };
    ui.set_nm_message(SharedString::new());
    refresh_new_match(ui, app);
    ui.set_screen(Screen::NewMatch);
}

pub fn refresh_new_match(ui: &AppWindow, app: &mut App) {
    let players = app.store.players(false).unwrap_or_default();
    let order_of = |id: PlayerId| {
        app.nm
            .picked
            .iter()
            .position(|x| *x == id)
            .map_or(0, |i| i as i32 + 1)
    };
    let bots: Vec<BotPick> = darts_bot::level::AVERAGES
        .iter()
        .map(|&level| BotPick {
            level: i32::from(level),
            order: players
                .iter()
                .filter(|p| p.kind == PlayerKind::Bot { level })
                .map(|p| order_of(p.id))
                .max()
                .unwrap_or(0),
        })
        .collect();
    ui.set_nm_bots(ModelRc::new(VecModel::from(bots)));
    let rows: Vec<PickPlayer> = players
        .iter()
        .filter(|p| p.kind == PlayerKind::Human)
        .map(|p| PickPlayer {
            id: id_str(p.id),
            name: ss(&p.name),
            order: app
                .nm
                .picked
                .iter()
                .position(|x| *x == p.id)
                .map_or(0, |i| i as i32 + 1),
        })
        .collect();
    let picked_names: Vec<String> = app
        .nm
        .picked
        .iter()
        .filter_map(|id| players.iter().find(|p| p.id == *id).map(|p| p.name.clone()))
        .collect();
    if app.nm.first >= app.nm.picked.len() {
        app.nm.first = 0;
    }
    ui.set_nm_players(ModelRc::new(VecModel::from(rows)));
    ui.set_nm_picked_count(app.nm.picked.len() as i32);
    ui.set_nm_picked_names(strings_model(picked_names));
    ui.set_nm_start_index(match app.nm.start {
        301 => 0,
        701 => 2,
        _ => 1,
    });
    ui.set_nm_legs(i32::from(app.nm.legs));
    ui.set_nm_sets(i32::from(app.nm.sets));
    ui.set_nm_first(app.nm.first as i32);
    ui.set_nm_more_open(app.nm.more_open);
}

pub fn toggle_pick(ui: &AppWindow, app: &mut App, id: &str) {
    let Some(id) = parse_id(id) else { return };
    if let Some(pos) = app.nm.picked.iter().position(|p| *p == id) {
        app.nm.picked.remove(pos);
        ui.set_nm_message(SharedString::new());
    } else if app.nm.picked.len() >= 8 {
        ui.set_nm_message(ui.global::<Strings>().get_max_players());
    } else {
        app.nm.picked.push(id);
        ui.set_nm_message(SharedString::new());
    }
    refresh_new_match(ui, app);
}

/// Adds the bot of `level` to the match, or takes it out. One bot player
/// is kept per level and reused; it is created the first time.
pub fn toggle_bot(ui: &AppWindow, app: &mut App, level: i32) {
    let Ok(level) = u8::try_from(level) else {
        return;
    };
    let bots: Vec<PlayerId> = app
        .store
        .players(false)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.kind == PlayerKind::Bot { level })
        .map(|p| p.id)
        .collect();
    if let Some(pos) = app.nm.picked.iter().position(|p| bots.contains(p)) {
        app.nm.picked.remove(pos);
        ui.set_nm_message(SharedString::new());
    } else if app.nm.picked.len() >= 8 {
        ui.set_nm_message(ui.global::<Strings>().get_max_players());
    } else {
        let id = match bots.first() {
            Some(id) => Ok(*id),
            None => create_bot(ui, app, level),
        };
        match id {
            Ok(id) => {
                app.nm.picked.push(id);
                ui.set_nm_message(SharedString::new());
            }
            Err(msg) => ui.set_nm_message(msg),
        }
    }
    refresh_new_match(ui, app);
}

/// Saves the bot player of `level`, named by its condition and average.
pub(crate) fn create_bot(
    ui: &AppWindow,
    app: &mut App,
    level: u8,
) -> Result<PlayerId, SharedString> {
    let name = ui
        .global::<Strings>()
        .invoke_bot_name(i32::from(level))
        .to_string();
    let id = PlayerId(uuid::Uuid::now_v7().as_u128());
    let rec = PlayerRecord {
        id,
        name,
        kind: PlayerKind::Bot { level },
        created: now(),
        archived: false,
    };
    app.store
        .add_player(&rec)
        .map_err(|e| store_message(ui, &e))?;
    Ok(id)
}

/// Creates a human player. Returns the new ID or a message to show.
pub fn create_player(ui: &AppWindow, app: &mut App, name: &str) -> Result<PlayerId, SharedString> {
    let s = ui.global::<Strings>();
    let name = normalize_name(name).map_err(|_| s.get_name_invalid())?;
    let id = PlayerId(uuid::Uuid::now_v7().as_u128());
    let rec = PlayerRecord {
        id,
        name,
        kind: PlayerKind::Human,
        created: now(),
        archived: false,
    };
    app.store
        .add_player(&rec)
        .map_err(|e| store_message(ui, &e))?;
    Ok(id)
}

fn store_message(ui: &AppWindow, e: &anyhow::Error) -> SharedString {
    let s = ui.global::<Strings>();
    match e.downcast_ref::<StoreError>() {
        Some(StoreError::DuplicateName(_)) => s.get_name_taken(),
        Some(StoreError::InvalidName) => s.get_name_invalid(),
        _ => ss(format!("{e:#}")),
    }
}

pub fn nm_add_player(ui: &AppWindow, app: &mut App, name: &str) -> bool {
    match create_player(ui, app, name) {
        Ok(id) => {
            if app.nm.picked.len() < 8 {
                app.nm.picked.push(id);
            }
            ui.set_nm_message(SharedString::new());
            refresh_new_match(ui, app);
            true
        }
        Err(msg) => {
            ui.set_nm_message(msg);
            false
        }
    }
}

fn config_from(app: &App, setup: &Setup) -> Option<MatchConfig> {
    let players: Vec<PlayerEntry> = setup
        .players
        .iter()
        .filter_map(|id| app.store.player(*id).ok().flatten())
        .map(|p| PlayerEntry {
            id: p.id,
            name: p.name,
            kind: p.kind,
        })
        .collect();
    if players.is_empty() || players.len() != setup.players.len() {
        return None;
    }
    Some(MatchConfig {
        game: Game::X01 { start: setup.start },
        first_player: setup.first_player.min(players.len() - 1),
        players,
        format: MatchFormat {
            legs_to_win: setup.legs_to_win.max(1),
            sets_to_win: setup.sets_to_win.filter(|&s| s > 0),
        },
    })
}

pub fn nm_start(ui: &AppWindow, app: &mut App) {
    let setup = Setup {
        players: app.nm.picked.clone(),
        start: app.nm.start,
        legs_to_win: app.nm.legs,
        sets_to_win: (app.nm.sets > 0).then_some(app.nm.sets),
        first_player: app.nm.first,
    };
    if setup.players.is_empty() {
        ui.set_nm_message(ui.global::<Strings>().get_pick_a_player());
        return;
    }
    start_match(ui, app, setup);
}

pub fn start_match(ui: &AppWindow, app: &mut App, setup: Setup) {
    let Some(config) = config_from(app, &setup) else {
        open_new_match(ui, app);
        return;
    };
    app.prefs.last_setup = Some(setup);
    save_prefs(app);
    match Session::start(&app.store, &mut app.src, config) {
        Ok(s) => {
            app.session = Some(s);
            enter_game(ui, app);
        }
        Err(e) => {
            ui.set_nm_message(ss(format!(
                "{}  ({e})",
                ui.global::<Strings>().get_save_failed()
            )));
            refresh_new_match(ui, app);
            ui.set_screen(Screen::NewMatch);
        }
    }
}

pub fn play_again(ui: &AppWindow, app: &mut App) {
    match app
        .prefs
        .last_setup
        .clone()
        .and_then(|s| valid_setup(app, s))
    {
        Some(setup) => start_match(ui, app, setup),
        None => open_new_match(ui, app),
    }
}

fn parse_match_id(s: &str) -> Option<MatchId> {
    s.parse().ok()
}

/// Continues the unfinished match `id` (home screen list, crash resume).
pub fn continue_match(ui: &AppWindow, app: &mut App, id: &str) {
    let Some(id) = parse_match_id(id) else {
        show_home(ui, app);
        return;
    };
    let resumed = app
        .store
        .match_events(id)
        .map_err(|e| e.to_string())
        .and_then(|ev| Session::resume(&ev).map_err(|e| e.to_string()));
    match resumed {
        Ok(s) => {
            app.session = Some(s);
            enter_game(ui, app);
        }
        Err(e) => {
            eprintln!("rusty-darts: could not resume match {id}: {e}");
            show_home(ui, app);
        }
    }
}

/// Continues the most recently started unfinished match, if any.
pub fn continue_latest(ui: &AppWindow, app: &mut App) {
    match app.store.unfinished_match().ok().flatten() {
        Some(id) => continue_match(ui, app, &id.to_string()),
        None => show_home(ui, app),
    }
}

/// Ends the unfinished match `id` from the home screen. Nothing is
/// deleted: a `MatchEnded` event closes it (abandoned, or completed when it
/// was already won).
pub fn discard_match(ui: &AppWindow, app: &mut App, id: &str) {
    if let Some(id) = parse_match_id(id)
        && let Ok(events) = app.store.match_events(id)
        && let Ok(mut s) = Session::resume(&events)
        && s.state().closed().is_none()
    {
        let end = if s.state().winner().is_some() {
            MatchEnd::Completed
        } else {
            MatchEnd::Abandoned
        };
        if let Err(e) = s.end(&app.store, &mut app.src, end) {
            eprintln!("rusty-darts: could not discard match {id}: {e}");
        }
    }
    show_home(ui, app);
}

// ---------------------------------------------------------------------------
// Game

pub fn enter_game(ui: &AppWindow, app: &mut App) {
    app.typed.clear();
    app.flow = None;
    app.stats_open = false;
    app.banner_token += 1;
    ui.set_banner(BannerData::default());
    ui.set_flash_player(-1);
    ui.set_question(QuestionData::default());
    ui.set_stats_open(false);
    ui.set_shortcuts_open(false);
    set_menu(ui, app, MenuState::default());
    app.keypad_open = app.prefs.keypad_pinned;
    ui.set_keypad_open(app.keypad_open);
    set_strip(ui, StripKind::Idle, 0);
    // Replace the model so panels start at their level without animating.
    app.panels = Rc::new(VecModel::default());
    app.pulses.clear();
    ui.set_panels(ModelRc::from(app.panels.clone()));
    refresh_game(ui, app, Anim::Instant);
    let won = app
        .session
        .as_ref()
        .is_some_and(|s| s.state().winner().is_some());
    if won {
        show_summary(ui, app);
    } else {
        ui.set_screen(Screen::Game);
    }
    voice::sync(ui, app);
    // A match resumed on a bot's turn: the bot simply throws.
    app.bot.cancel();
    let lead = crate::bots::turn_shown_ms(ui, BannerKind::None);
    crate::bots::schedule(ui, app, lead);
}

pub fn set_strip(ui: &AppWindow, kind: StripKind, value: i32) {
    ui.set_strip(StripData {
        kind,
        value,
        ..Default::default()
    });
}

fn panel_data(
    p: &view::PanelView,
    start: u16,
    slot: usize,
    pulse: (i32, BannerKind),
    throws: Vec<String>,
) -> PanelData {
    let stats: Vec<UiStat> = p
        .stats
        .iter()
        .map(|s| UiStat {
            kind: ui_stat_kind(s.kind),
            value: ss(&s.value),
            bust: s.bust,
        })
        .collect();
    let flakes: Vec<Flake> = p
        .flakes
        .iter()
        .map(|f| Flake {
            x: f.x,
            y: f.y,
            size: f.size,
            drift: f.drift,
            delay: f.delay,
            spin: f.spin,
        })
        .collect();
    PanelData {
        index: p.index as i32,
        name: ss(&p.name),
        remaining: i32::from(p.remaining),
        level: p.level,
        count_from: i32::from(p.before),
        level_from: p.level_before,
        leg_from: i32::from(p.leg_before),
        leg_level_from: view::rust_level(start, p.leg_before),
        active: p.active,
        slot: slot as i32,
        route: strings_model(p.route.targets.clone()),
        throws: strings_model(throws),
        leaves: p.route.leaves.map_or(-1, i32::from),
        average: ss(&p.average),
        leg_average: ss(&p.leg_average),
        has_last: p.last.is_some(),
        last: p.last.map_or(0, i32::from),
        last_bust: p.last_bust,
        legs: i32::from(p.legs),
        sets: i32::from(p.sets),
        darts: p.darts_in_leg as i32,
        history: ModelRc::new(VecModel::from(p.history.clone())),
        edge_fill: ss(&p.edge.fill),
        stats: ModelRc::new(VecModel::from(stats)),
        pulse: pulse.0,
        moment: pulse.1,
        flakes: ModelRc::new(VecModel::from(flakes)),
    }
}

/// Plays a moment (bust, 180, won leg) on a player's panel.
fn pulse(app: &mut App, player: usize, kind: BannerKind) {
    if app.pulses.len() <= player {
        app.pulses.resize(player + 1, (0, BannerKind::None));
    }
    let p = &mut app.pulses[player];
    p.0 += 1;
    p.1 = kind;
}

pub fn refresh_game(ui: &AppWindow, app: &mut App, anim: Anim) {
    let Some(session) = &app.session else { return };
    let state = session.state();
    let v = game_view(state, &app.prefs.panel_stats);
    // Set before the panels change: Slint picks durations from it.
    if anim != Anim::Record && anim != Anim::Leg {
        ui.set_sequence(BannerKind::None);
    }
    ui.set_motion(match anim {
        Anim::Instant => MotionKind::Instant,
        Anim::Record => MotionKind::Record,
        Anim::Undo => MotionKind::Undo,
        Anim::Leg => MotionKind::Leg,
    });
    let n = v.panels.len();
    let focus = v.active.or(state.winner()).unwrap_or(0);
    let pulses = &app.pulses;
    let rows: Vec<PanelData> = v
        .panels
        .iter()
        .map(|p| {
            let pulse = pulses
                .get(p.index)
                .copied()
                .unwrap_or((0, BannerKind::None));
            let throws = app.bot.throws_for(p.index);
            panel_data(p, v.start, (p.index + n - focus) % n, pulse, throws)
        })
        .collect();
    if app.panels.row_count() == rows.len() {
        for (i, r) in rows.into_iter().enumerate() {
            app.panels.set_row_data(i, r);
        }
    } else {
        app.panels.set_vec(rows);
    }
    ui.set_uses_sets(v.uses_sets);
    if app.stats_open {
        ui.set_stat_rows(stat_rows(app));
    }
    voice::sync(ui, app);
}

fn stat_rows(app: &App) -> ModelRc<StatRow> {
    let Some(session) = &app.session else {
        return ModelRc::default();
    };
    let st = session.state();
    let rows: Vec<StatRow> = st
        .config()
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let t = PlayerTotals::from_match(st, i);
            let live = LiveStats::of(st, i);
            StatRow {
                name: ss(&p.name),
                average: ss(average_text(t.three_dart_average())),
                leg_average: ss(average_text(live.leg_average)),
                first9: ss(average_text(t.first9_average())),
                checkout: ss(t.checkout_percentage().to_string()),
                highest: ss(t
                    .highest_checkout
                    .map_or_else(|| "—".into(), |c| c.to_string())),
                s180: t.scores_180 as i32,
                legs: i32::from(st.legs_won_in_set()[i]),
                sets: i32::from(st.sets_won()[i]),
                darts: live.leg_darts as i32,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn key_is(text: &str, key: slint::platform::Key) -> bool {
    text == SharedString::from(key).as_str()
}

/// The digit a number pad key sends with Num Lock off (End = 1, Down = 2
/// …), or Backspace for its Delete key. Keypad 5 sends nothing then, so
/// it has no mapping.
pub fn numpad_key(text: &str) -> Option<SharedString> {
    use slint::platform::Key;
    let digits = [
        (Key::Insert, "0"),
        (Key::End, "1"),
        (Key::DownArrow, "2"),
        (Key::PageDown, "3"),
        (Key::LeftArrow, "4"),
        (Key::RightArrow, "6"),
        (Key::Home, "7"),
        (Key::UpArrow, "8"),
        (Key::PageUp, "9"),
    ];
    if let Some((_, d)) = digits.into_iter().find(|(k, _)| key_is(text, *k)) {
        return Some(SharedString::from(d));
    }
    key_is(text, Key::Delete).then(|| SharedString::from(Key::Backspace))
}

/// Handles a key on the game screen. Returns true when it was used.
/// The on-screen keypad sends its keys here too.
pub fn game_key(ui: &AppWindow, shared: &Shared, text: &str) -> bool {
    use slint::platform::Key;
    let plain = {
        let a = shared.borrow();
        !a.menu.open && !ui.get_shortcuts_open() && a.voice.ctl.pending.is_none()
    };
    if plain && (text == "m" || text == "M") {
        voice::mic_control(ui, shared);
        return true;
    }
    let mut app = shared.borrow_mut();
    let app = &mut *app;
    // "Sixty?" is open: 1/2 (or Y/N, Enter/Esc) answer it; any other key
    // closes it and works as usual.
    if voice::confirm_key(ui, shared, app, text) {
        return true;
    }
    // The menu reads arrow keys as arrows, before the number pad mapping.
    if app.menu.open {
        let is_digit = text.len() == 1 && text.chars().all(|c| c.is_ascii_digit());
        if !is_digit {
            menu_key(ui, app, text);
            return true;
        }
        // Typing a score closes the menu: input is never blocked.
        set_menu(ui, app, MenuState::default());
    }
    let mapped = numpad_key(text);
    let text = mapped.as_deref().unwrap_or(text);
    let esc = key_is(text, Key::Escape);
    if ui.get_shortcuts_open() {
        if esc || text == "?" {
            ui.set_shortcuts_open(false);
        }
        return true;
    }
    if app.flow.is_some() {
        if esc {
            cancel_question(ui, app);
            return true;
        }
        if let Some(d) = text.chars().next().and_then(|c| c.to_digit(10)) {
            answer(ui, shared_clone(shared), app, d as u8);
        }
        return true;
    }
    let match_over = app
        .session
        .as_ref()
        .is_none_or(|s| s.state().current_player().is_none());
    if let Some(c) = text
        .chars()
        .next()
        .filter(|c| c.is_ascii_digit() && text.len() == 1)
    {
        if match_over {
            set_strip(ui, StripKind::MatchWon, 0);
            return true;
        }
        if bots_turn(app) {
            show_bot_turn(ui, app);
            return true;
        }
        app.typed.push(c);
        show_typed(ui, app);
        return true;
    }
    if key_is(text, Key::Backspace) {
        app.typed.backspace();
        if app.typed.is_empty() {
            set_strip(ui, StripKind::Idle, 0);
        } else {
            show_typed(ui, app);
        }
        return true;
    }
    if text == "\n" || text == "\r" {
        if let Some(total) = app.typed.take() {
            enter(
                ui,
                shared_clone(shared),
                app,
                Entry::Total(total),
                InputSource::Keyboard,
                "",
            );
        }
        return true;
    }
    match text {
        "u" | "U" => {
            app.typed.clear();
            undo(ui, app);
            true
        }
        "b" | "B" => {
            if bots_turn(app) {
                show_bot_turn(ui, app);
            } else if !match_over {
                app.typed.clear();
                enter(
                    ui,
                    shared_clone(shared),
                    app,
                    Entry::Bust,
                    InputSource::Keyboard,
                    "",
                );
            }
            true
        }
        "s" | "S" => {
            app.stats_open = !app.stats_open;
            if app.stats_open {
                ui.set_stat_rows(stat_rows(app));
            }
            ui.set_stats_open(app.stats_open);
            true
        }
        "k" | "K" => {
            set_keypad(ui, app, !app.keypad_open);
            true
        }
        "f" | "F" => {
            let w = ui.window();
            w.set_fullscreen(!w.is_fullscreen());
            true
        }
        "?" => {
            ui.set_shortcuts_open(true);
            true
        }
        _ if esc => {
            if !app.typed.is_empty() {
                app.typed.clear();
                set_strip(ui, StripKind::Idle, 0);
            } else if app.stats_open {
                app.stats_open = false;
                ui.set_stats_open(false);
            } else {
                open_menu(ui, app);
            }
            true
        }
        _ if key_is(text, Key::Tab) => {
            open_menu(ui, app);
            true
        }
        _ => false,
    }
}

// The shared handle is only needed to schedule timers.
fn shared_clone(shared: &Shared) -> Shared {
    shared.clone()
}

fn show_typed(ui: &AppWindow, app: &App) {
    let typed = app.typed.as_str();
    let split = typed.len().saturating_sub(1);
    ui.set_strip(StripData {
        kind: StripKind::Typing,
        digits: ss(&typed[..split]),
        last: ss(&typed[split..]),
        ..Default::default()
    });
}

pub fn set_keypad(ui: &AppWindow, app: &mut App, open: bool) {
    app.keypad_open = open;
    ui.set_keypad_open(open);
}

pub fn toggle_pin(ui: &AppWindow, app: &mut App) {
    app.prefs.keypad_pinned = !app.prefs.keypad_pinned;
    save_prefs(app);
    ui.set_keypad_pinned(app.prefs.keypad_pinned);
}

pub fn set_menu(ui: &AppWindow, app: &mut App, menu: MenuState) {
    let was_open = app.menu.open;
    app.menu = menu;
    ui.set_menu_open(menu.open);
    ui.set_menu_cursor(menu.cursor as i32);
    ui.set_menu_confirm(menu.confirm);
    // The menu pauses a bot; closing it lets the bot throw again.
    if menu.open {
        if app.bot.turn.is_some() {
            app.bot.cancel();
            crate::bots::refresh_throws(app);
            set_strip(ui, StripKind::Idle, 0);
        }
    } else if was_open {
        let lead = bot_resume_ms(ui);
        crate::bots::schedule(ui, app, lead);
    }
}

/// A pause before a bot throws again after an interruption (menu, undo):
/// the length of a turn change.
fn bot_resume_ms(ui: &AppWindow) -> u64 {
    let t = ui.global::<Theme>();
    if t.get_reduced_motion() {
        0
    } else {
        (t.get_swap_ms() + t.get_beat_ms()).round() as u64
    }
}

pub fn open_menu(ui: &AppWindow, app: &mut App) {
    app.stats_open = false;
    ui.set_stats_open(false);
    set_menu(
        ui,
        app,
        MenuState {
            open: true,
            cursor: 0,
            confirm: false,
        },
    );
}

/// A key while the menu is open: arrows move, Enter or Space picks, Esc
/// closes (or backs out of the confirmation), Tab closes.
fn menu_key(ui: &AppWindow, app: &mut App, text: &str) {
    use slint::platform::Key;
    let mut m = app.menu;
    if key_is(text, Key::Escape) {
        if m.confirm {
            m.confirm = false;
            m.cursor = MENU_ITEMS - 1;
        } else {
            m = MenuState::default();
        }
        set_menu(ui, app, m);
        return;
    }
    if key_is(text, Key::Tab) || key_is(text, Key::Backtab) {
        set_menu(ui, app, MenuState::default());
        return;
    }
    let count = if m.confirm { 2 } else { MENU_ITEMS };
    let up = key_is(text, Key::UpArrow) || (m.confirm && key_is(text, Key::LeftArrow));
    let down = key_is(text, Key::DownArrow) || (m.confirm && key_is(text, Key::RightArrow));
    if up {
        m.cursor = (m.cursor + count - 1) % count;
    } else if down {
        m.cursor = (m.cursor + 1) % count;
    } else if key_is(text, Key::Home) {
        m.cursor = 0;
    } else if key_is(text, Key::End) {
        m.cursor = count - 1;
    } else if text == "\n" || text == "\r" || text == " " {
        let code = if m.confirm {
            MENU_CONFIRM_END + m.cursor as i32
        } else {
            m.cursor as i32
        };
        menu_activate(ui, app, code);
        return;
    } else {
        return;
    }
    set_menu(ui, app, m);
}

/// Runs menu row `code` (an index, or a confirmation code), from a click
/// or the keyboard.
pub fn menu_activate(ui: &AppWindow, app: &mut App, code: i32) {
    if code == MENU_CONFIRM_END {
        end_match_now(ui, app);
        return;
    }
    if code == MENU_CONFIRM_KEEP {
        let m = MenuState {
            open: true,
            cursor: MENU_ITEMS - 1,
            confirm: false,
        };
        set_menu(ui, app, m);
        return;
    }
    let Some(item) = usize::try_from(code).ok().and_then(menu_item) else {
        return;
    };
    let mut m = app.menu;
    m.cursor = code as usize;
    match item {
        MenuItem::Stat(k) => {
            let on = !app.prefs.panel_stats.contains(&k);
            set_menu(ui, app, m);
            set_stat(ui, app, ui_stat_kind(k), on);
        }
        MenuItem::Keypad => {
            set_menu(ui, app, m);
            set_keypad(ui, app, !app.keypad_open);
        }
        MenuItem::Pin => {
            set_menu(ui, app, m);
            toggle_pin(ui, app);
        }
        MenuItem::Shortcuts => {
            set_menu(ui, app, MenuState::default());
            ui.set_shortcuts_open(true);
        }
        MenuItem::SaveAndLeave => {
            set_menu(ui, app, MenuState::default());
            leave(ui, app);
        }
        MenuItem::EndMatch => {
            m.confirm = true;
            m.cursor = 0;
            set_menu(ui, app, m);
        }
    }
}

/// Ends the match early: a `MatchEnded(Abandoned)` event (or Completed
/// when it was already won), then the summary, which says so.
pub fn end_match_now(ui: &AppWindow, app: &mut App) {
    set_menu(ui, app, MenuState::default());
    app.banner_token += 1;
    ui.set_banner(BannerData::default());
    ui.set_flash_player(-1);
    if let Some(s) = app.session.as_mut()
        && s.state().closed().is_none()
    {
        let end = if s.state().winner().is_some() {
            MatchEnd::Completed
        } else {
            MatchEnd::Abandoned
        };
        if let Err(e) = s.end(&app.store, &mut app.src, end) {
            eprintln!("rusty-darts: could not end match: {e}");
            set_strip(ui, StripKind::SaveFailed, 0);
            return;
        }
    }
    show_summary(ui, app);
}

/// "Loose is throwing. Press U to undo your last visit."
fn show_bot_turn(ui: &AppWindow, app: &mut App) {
    app.typed.clear();
    app.heard = None;
    let name = app.session.as_ref().and_then(|s| {
        let st = s.state();
        crate::bots::bot_to_throw(st).map(|p| st.config().players[p].name.clone())
    });
    ui.set_strip(StripData {
        kind: StripKind::BotTurn,
        text: ss(name.unwrap_or_default()),
        ..Default::default()
    });
}

fn bots_turn(app: &App) -> bool {
    app.session
        .as_ref()
        .is_some_and(|s| crate::bots::bot_to_throw(s.state()).is_some())
}

/// Forgets the visit being completed (Esc or "undo" during a question).
pub fn cancel_question(ui: &AppWindow, app: &mut App) {
    app.flow = None;
    ui.set_question(QuestionData::default());
    set_strip(ui, StripKind::Idle, 0);
    voice::sync(ui, app);
}

/// Starts a visit from a total or "bust", typed or said. `heard` is the
/// recognized text for a spoken one (shown in the strip).
pub fn enter(
    ui: &AppWindow,
    shared: Shared,
    app: &mut App,
    entry: Entry,
    source: InputSource,
    heard: &str,
) {
    app.heard = (source == InputSource::Voice).then(|| heard.to_string());
    let Some(session) = &app.session else { return };
    let st = session.state();
    let Some(player) = st.current_player() else {
        set_strip(ui, StripKind::MatchWon, 0);
        return;
    };
    // A bot throws its own darts; a score typed or said now is not its.
    if crate::bots::bot_to_throw(st).is_some() {
        show_bot_turn(ui, app);
        return;
    }
    let remaining = st.remaining(player);
    let (flow, step) = VisitFlow::begin(player, remaining, entry, source, app.prefs.double_prompts);
    app.flow = flow;
    handle_step(ui, shared, app, step);
}

pub fn answer(ui: &AppWindow, shared: Shared, app: &mut App, choice: u8) {
    let Some(flow) = app.flow.as_mut() else {
        return;
    };
    let step = flow.answer(choice);
    handle_step(ui, shared, app, step);
}

fn handle_step(ui: &AppWindow, shared: Shared, app: &mut App, step: Step) {
    match step {
        Step::Refuse(r) => {
            app.flow = None;
            ui.set_question(QuestionData::default());
            let (kind, n) = match r {
                Refusal::TooHigh(n) => (StripKind::TooHigh, n),
                Refusal::Impossible(n) => (StripKind::Impossible, n),
                Refusal::NoCheckout(n) => (StripKind::NoCheckout, n),
            };
            set_strip(ui, kind, i32::from(n));
            voice::sync(ui, app);
        }
        Step::Ask(q) => {
            let (kind, r) = match &q {
                Question::CheckoutDart(r) => (QuestionKind::CheckoutDart, r.clone()),
                Question::DartsAtDouble(r) => (QuestionKind::DartsAtDouble, r.clone()),
            };
            ui.set_question(QuestionData {
                kind,
                first: i32::from(*r.start()),
                last: i32::from(*r.end()),
            });
            ui.set_strip(StripData {
                kind: StripKind::Question,
                text: ss(app.heard.clone().unwrap_or_default()),
                ..Default::default()
            });
            voice::sync(ui, app);
        }
        Step::Record(visit) => {
            app.flow = None;
            ui.set_question(QuestionData::default());
            record(ui, shared, app, visit);
        }
    }
}

/// Records a visit, typed, said or thrown by a bot, and plays its
/// sequence. A bot to throw next is scheduled once the sequence is over.
pub(crate) fn record(
    ui: &AppWindow,
    shared: Shared,
    app: &mut App,
    visit: darts_core::event::Visit,
) {
    // Whatever bot turn was pending is over: this visit decides what next.
    app.bot.cancel();
    let bot_darts: Option<String> = (visit.source == Some(InputSource::Bot)).then(|| {
        visit
            .darts
            .iter()
            .flatten()
            .map(|d| crate::bots::dart_text(*d))
            .collect::<Vec<_>>()
            .join(" · ")
    });
    let Some(session) = app.session.as_mut() else {
        return;
    };
    let legs_before = session.state().legs().len();
    let sets_before: u32 = session
        .state()
        .sets_won()
        .iter()
        .map(|&s| u32::from(s))
        .sum();
    let player = visit.player;
    let bust = visit.bust;
    let points = visit.points;
    match session.record(&app.store, &mut app.src, visit) {
        Ok(()) => {}
        Err(SessionError::Storage(e)) => {
            eprintln!("rusty-darts: could not store visit: {e:#}");
            set_strip(ui, StripKind::SaveFailed, 0);
            return;
        }
        Err(SessionError::Rule(e)) => {
            eprintln!("rusty-darts: visit refused: {e}");
            set_strip(ui, StripKind::Impossible, i32::from(points.unwrap_or(0)));
            return;
        }
    }
    let st = session.state();
    let leg_won = st.legs().len() > legs_before || st.winner().is_some();
    let sets_after: u32 = st.sets_won().iter().map(|&s| u32::from(s)).sum();
    let match_won = st.winner().is_some();
    let name = st.config().players[player].name.clone();
    let bot = matches!(st.config().players[player].kind, PlayerKind::Bot { .. });
    let left = st.remaining(player);
    let next_left = st.current_player().map(|next| st.remaining(next));
    // A visit during an earlier visit's sequence: that one jumps to its
    // end (its words go, a won leg's rust lets go) and this one plays.
    ui.set_flash_player(-1);
    // The statistics overlay closes by itself on the next visit; the
    // keypad slides back unless pinned.
    app.stats_open = false;
    ui.set_stats_open(false);
    if !app.prefs.keypad_pinned && app.keypad_open {
        set_keypad(ui, app, false);
    }
    let heard = app.heard.take();
    if let Some(darts) = bot_darts {
        ui.set_strip(StripData {
            kind: StripKind::BotVisit,
            value: i32::from(points.unwrap_or(0)),
            value2: i32::from(bust),
            text: ss(&name),
            digits: ss(darts),
            ..Default::default()
        });
    } else {
        let kind = match (&heard, bust) {
            (Some(_), true) => StripKind::HeardBust,
            (Some(_), false) => StripKind::Heard,
            (None, true) => StripKind::RecordedBust,
            (None, false) => StripKind::Recorded,
        };
        ui.set_strip(StripData {
            kind,
            value: i32::from(points.unwrap_or(0)),
            text: ss(heard.unwrap_or_default()),
            ..Default::default()
        });
    }
    // The caller says what happened; which parts it says is its setting.
    let won = match (leg_won, match_won, sets_after > sets_before) {
        (false, _, _) => None,
        (true, true, _) => Some(Won::Match),
        (true, false, true) => Some(Won::Set),
        (true, false, false) => Some(Won::Leg),
    };
    let mut say = vec![Say::Visit {
        points: points.unwrap_or(0),
        remaining: if leg_won { 0 } else { left },
        bust,
        won,
        player: name.clone(),
        bot,
    }];
    // "You require" is for the player who throws next, not the one who
    // just threw.
    if !leg_won && let Some(n) = next_left {
        say.push(Say::Require(n));
    }
    app.voice.announcer.announce(&say);
    if leg_won {
        let kind = if match_won {
            BannerKind::Match
        } else if sets_after > sets_before {
            BannerKind::Set
        } else {
            BannerKind::Leg
        };
        leg_won_motion(ui, shared, app, player, &name, kind);
        let lead = crate::bots::turn_shown_ms(ui, kind);
        crate::bots::schedule(ui, app, lead);
        return;
    }
    // Shake, rust jump and words, the 180 burst and its exit: all in Slint,
    // on the panel's moment clock. The swap waits for the whole sequence.
    let moment = if bust {
        BannerKind::Bust
    } else if points == Some(180) {
        BannerKind::TonEighty
    } else {
        BannerKind::None
    };
    ui.set_sequence(moment);
    if moment != BannerKind::None {
        pulse(app, player, moment);
    }
    refresh_game(ui, app, Anim::Record);
    if moment == BannerKind::None {
        app.banner_token += 1;
        ui.set_banner(BannerData::default());
    } else {
        let ms = motion::sequence(ui, moment);
        show_banner(ui, &shared, app, moment, player, &name, ms);
    }
    // The next bot waits for this visit's sequence and the swap.
    let lead = crate::bots::turn_shown_ms(ui, moment);
    crate::bots::schedule(ui, app, lead);
}

fn show_banner(
    ui: &AppWindow,
    shared: &Shared,
    app: &mut App,
    kind: BannerKind,
    player: usize,
    name: &str,
    ms: u64,
) {
    app.banner_token += 1;
    let token = app.banner_token;
    ui.set_banner(BannerData {
        kind,
        player: player as i32,
        name: ss(name),
    });
    if app.freeze {
        return;
    }
    let weak = ui.as_weak();
    let shared = shared.clone();
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        let (Some(ui), Ok(app)) = (weak.upgrade(), shared.try_borrow()) else {
            return;
        };
        if app.banner_token == token {
            ui.set_banner(BannerData::default());
        }
    });
}

fn leg_won_motion(
    ui: &AppWindow,
    shared: Shared,
    app: &mut App,
    player: usize,
    name: &str,
    kind: BannerKind,
) {
    let reduced = app.prefs.reduced_motion;
    let hold = motion::leg_hold(ui);
    // Rust fills the winner's panel, flakes fall off as it holds, the words
    // fade, the rust falls away to bare steel and the new leg fades in.
    ui.set_sequence(kind);
    pulse(app, player, kind);
    refresh_game(ui, app, Anim::Leg);
    if !reduced {
        ui.set_flash_player(player as i32);
    }
    show_banner(
        ui,
        &shared,
        app,
        kind,
        player,
        name,
        motion::sequence(ui, kind),
    );
    if app.freeze {
        return;
    }
    let token = app.banner_token;
    let weak = ui.as_weak();
    let shared2 = shared.clone();
    slint::Timer::single_shot(Duration::from_millis(hold), move || {
        let Some(ui) = weak.upgrade() else { return };
        // Only if nothing happened since (a visit or an undo settles it).
        if shared2.try_borrow().is_ok_and(|a| a.banner_token == token) {
            ui.set_motion(MotionKind::LegClear);
            ui.set_flash_player(-1);
        }
    });
    if kind == BannerKind::Match {
        let weak = ui.as_weak();
        let to_summary = motion::sequence(ui, BannerKind::Match);
        slint::Timer::single_shot(Duration::from_millis(to_summary), move || {
            let Some(ui) = weak.upgrade() else { return };
            let Ok(mut app) = shared.try_borrow_mut() else {
                return;
            };
            let still_won = app
                .session
                .as_ref()
                .is_some_and(|s| s.state().winner().is_some());
            if still_won && app.banner_token == token && ui.get_screen() == Screen::Game {
                show_summary(&ui, &mut app);
            }
        });
    }
}

pub fn undo(ui: &AppWindow, app: &mut App) {
    // Undo cancels a bot's pending throw first.
    let bot_was_throwing = app.bot.turn.is_some();
    app.bot.cancel();
    if bot_was_throwing {
        crate::bots::refresh_throws(app);
    }
    let lead = bot_resume_ms(ui);
    undo_visits(ui, app);
    crate::bots::schedule(ui, app, lead);
}

fn undo_visits(ui: &AppWindow, app: &mut App) {
    let Some(session) = app.session.as_mut() else {
        return;
    };
    match session.undo(&app.store, &mut app.src) {
        Ok(0) => set_strip(ui, StripKind::NothingToUndo, 0),
        Ok(_) => {
            app.banner_token += 1;
            ui.set_banner(BannerData::default());
            ui.set_flash_player(-1);
            set_strip(ui, StripKind::Undone, 0);
            if ui.get_screen() == Screen::Summary {
                ui.set_screen(Screen::Game);
            }
            refresh_game(ui, app, Anim::Undo);
            app.voice.announcer.announce(&[Say::Undone]);
        }
        Err(e) => {
            eprintln!("rusty-darts: undo failed: {e}");
            set_strip(ui, StripKind::SaveFailed, 0);
        }
    }
}

/// Settings: the voice section lists devices and models when it opens.
pub fn open_settings(ui: &AppWindow, app: &mut App) {
    ui.set_screen(Screen::Settings);
    app.voice.test = None;
    app.voice.models = crate::voice::models::find_models(&crate::voice::models::search_roots());
    if !matches!(app.voice.engine, crate::voice::EngineState::Disabled) {
        voice::load_devices(ui);
    }
    voice::refresh_settings(ui, app);
    crate::caller::rescan(app);
    crate::caller::refresh_settings(ui, app);
    voice::sync(ui, app);
}

/// Save and leave: the match stays unfinished and can be continued.
pub fn leave(ui: &AppWindow, app: &mut App) {
    set_menu(ui, app, MenuState::default());
    show_home(ui, app);
}

// ---------------------------------------------------------------------------
// Summary

pub fn show_summary(ui: &AppWindow, app: &mut App) {
    let Some(session) = &app.session else { return };
    let st = session.state();
    let v = summary_view(st);
    let result = if v.uses_sets {
        v.players
            .iter()
            .map(|p| p.sets_won.to_string())
            .collect::<Vec<_>>()
    } else {
        v.players
            .iter()
            .map(|p| p.legs_won.to_string())
            .collect::<Vec<_>>()
    }
    .join("–");
    ui.set_sum_winner(ss(v.winner.clone().unwrap_or_default()));
    ui.set_sum_result(ss(result));
    ui.set_sum_ended_early(v.ended_early);
    ui.set_sum_stopped_leg(v.stopped_in_leg.map_or(0, i32::from));
    ui.set_sum_uses_sets(v.uses_sets);
    ui.set_sum_can_undo(st.closed().is_none() && !st.undo_targets().is_empty());
    let players: Vec<SummaryPlayerData> = v
        .players
        .iter()
        .map(|p| SummaryPlayerData {
            name: ss(&p.name),
            won: p.won,
            legs: p.legs_won as i32,
            sets: i32::from(p.sets_won),
            average: ss(&p.average),
            first9: ss(&p.first9),
            checkout: ss(&p.checkout),
            highest: ss(&p.highest_checkout),
            s180: p.scores_180 as i32,
            s140: p.scores_140 as i32,
            s100: p.scores_100 as i32,
            best_leg: ss(&p.best_leg),
        })
        .collect();
    let legs: Vec<SummaryLegData> = v
        .legs
        .iter()
        .map(|l| SummaryLegData {
            number: i32::from(l.number),
            winner: ss(l.winner.clone().unwrap_or_default()),
            finished: l.winner.is_some(),
            darts: l.winner_darts.unwrap_or(0) as i32,
            checkout: l.checkout.map_or(0, i32::from),
            averages: ss(l.averages.join(" · ")),
            leg_averages: strings_model(l.averages.clone()),
            bars: ModelRc::new(VecModel::from(
                l.bars
                    .iter()
                    .map(|b| f32::from(*b) / 1000.0)
                    .collect::<Vec<f32>>(),
            )),
        })
        .collect();
    ui.set_sum_players(ModelRc::new(VecModel::from(players)));
    ui.set_sum_legs(ModelRc::new(VecModel::from(legs)));
    ui.set_screen(Screen::Summary);
    voice::sync(ui, app);
}

/// Closes a won match as completed (leaving the summary).
fn close_completed(app: &mut App) {
    if let Some(s) = app.session.as_mut()
        && s.state().winner().is_some()
        && s.state().closed().is_none()
        && let Err(e) = s.end(&app.store, &mut app.src, MatchEnd::Completed)
    {
        eprintln!("rusty-darts: could not close match: {e}");
    }
}

pub fn summary_done(ui: &AppWindow, app: &mut App) {
    close_completed(app);
    show_home(ui, app);
}

pub fn summary_play_again(ui: &AppWindow, app: &mut App) {
    close_completed(app);
    let setup = app.session.as_ref().map(|s| {
        let c = s.state().config();
        Setup {
            players: c.players.iter().map(|p| p.id).collect(),
            start: s.state().start_score(),
            legs_to_win: c.format.legs_to_win,
            sets_to_win: c.format.sets_to_win,
            first_player: c.first_player,
        }
    });
    app.session = None;
    match setup {
        Some(setup) => start_match(ui, app, setup),
        None => show_home(ui, app),
    }
}

// ---------------------------------------------------------------------------
// Players

pub fn show_players(ui: &AppWindow, app: &mut App) {
    app.pl.editing = None;
    app.profiles = Default::default();
    crate::profile_ui::push(ui, app);
    ui.set_pl_message(SharedString::new());
    refresh_players(ui, app);
    ui.set_screen(Screen::Players);
}

pub fn refresh_players(ui: &AppWindow, app: &mut App) {
    let main = main_profile::main_profile(&app.store);
    let rows: Vec<PlayerRow> = app
        .store
        .players(app.pl.show_archived)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| matches!(p.kind, PlayerKind::Human))
        .map(|p| PlayerRow {
            id: id_str(p.id),
            name: ss(&p.name),
            archived: p.archived,
            main: Some(p.id) == main,
        })
        .collect();
    ui.set_pl_rows(ModelRc::new(VecModel::from(rows)));
    ui.set_pl_show_archived(app.pl.show_archived);
    ui.set_pl_editing_id(app.pl.editing.map(id_str).unwrap_or_default());
}

pub fn pl_add(ui: &AppWindow, app: &mut App, name: &str) -> bool {
    match create_player(ui, app, name) {
        Ok(_) => {
            ui.set_pl_message(SharedString::new());
            refresh_players(ui, app);
            true
        }
        Err(msg) => {
            ui.set_pl_message(msg);
            false
        }
    }
}

pub fn pl_rename(ui: &AppWindow, app: &mut App, id: &str, name: &str) -> bool {
    let Some(id) = parse_id(id) else { return false };
    let s = ui.global::<Strings>();
    let result = normalize_name(name)
        .map_err(|_| s.get_name_invalid())
        .and_then(|n| {
            app.store
                .rename_player(id, &n)
                .map_err(|e| store_message(ui, &e))
        });
    match result {
        Ok(()) => {
            app.pl.editing = None;
            ui.set_pl_message(SharedString::new());
            refresh_players(ui, app);
            true
        }
        Err(msg) => {
            ui.set_pl_message(msg);
            false
        }
    }
}

pub fn pl_set_archived(ui: &AppWindow, app: &mut App, id: &str, archived: bool) {
    let Some(id) = parse_id(id) else { return };
    match app.store.set_player_archived(id, archived) {
        Ok(()) => ui.set_pl_message(SharedString::new()),
        Err(e) => ui.set_pl_message(store_message(ui, &e)),
    }
    app.nm.picked.retain(|p| *p != id || !archived);
    refresh_players(ui, app);
}

// ---------------------------------------------------------------------------
// Wiring

/// Layout for the panels' `area` (the window less the keypad) in a window
/// of `width` × `height`.
pub fn layout_data(area: f32, width: f32, height: f32, players: i32) -> LayoutData {
    let l = game_layout_in(area, width, height, players.max(1) as usize);
    LayoutData {
        arrangement: match l.arrangement {
            Arrangement::Single => 0,
            Arrangement::Duo => 1,
            Arrangement::Column => 2,
            Arrangement::Stacked => 3,
        },
        active_share: l.active_share,
        strip_height: l.strip_height,
        active_score: l.active_score,
        other_score: l.other_score,
        route: l.route,
        name: l.name,
        small: l.small,
        show_averages: l.show_averages,
        show_last: l.show_last,
        show_legs: l.show_legs,
    }
}

macro_rules! on {
    ($ui:expr, $shared:expr, $setter:ident, |$u:ident, $a:ident $(, $arg:ident)*| $body:expr) => {{
        let weak = $ui.as_weak();
        let shared = $shared.clone();
        $ui.$setter(move |$($arg),*| {
            let $u = weak.unwrap();
            let mut guard = shared.borrow_mut();
            let $a: &mut App = &mut guard;
            $body
        });
    }};
}

pub(crate) use on;

pub fn wire(ui: &AppWindow, shared: &Shared) {
    shared.borrow_mut().me = Rc::downgrade(shared);
    ui.on_compute_layout(layout_data);
    crate::wizard::wire(ui, shared);

    on!(ui, shared, on_system_dark_changed, |ui, app, dark| {
        if !app.scheme_overridden {
            app.system_dark = dark;
            apply_theme(&ui, app);
        }
    });

    on!(ui, shared, on_go_home, |ui, app| show_home(&ui, app));
    on!(ui, shared, on_new_match, |ui, app| open_new_match(&ui, app));
    on!(ui, shared, on_play_again, |ui, app| play_again(&ui, app));
    on!(ui, shared, on_quick_game, |ui, app| quick_game(&ui, app));
    on!(ui, shared, on_home_set_profile, |ui, app, id| {
        home_set_profile(&ui, app, &id)
    });
    on!(ui, shared, on_home_create_profile, |ui, app, name| {
        home_create_profile(&ui, app, &name)
    });
    on!(ui, shared, on_pl_set_main, |ui, app, id| pl_set_main(
        &ui, app, &id
    ));
    on!(ui, shared, on_continue_match, |ui, app, id| continue_match(
        &ui, app, &id
    ));
    on!(ui, shared, on_discard_match, |ui, app, id| discard_match(
        &ui, app, &id
    ));
    on!(ui, shared, on_open_players, |ui, app| show_players(
        &ui, app
    ));
    on!(ui, shared, on_open_settings, |ui, app| open_settings(
        &ui, app
    ));
    on!(ui, shared, on_pl_export, |ui, app, id| {
        crate::profile_ui::export(&ui, app, &id)
    });
    on!(ui, shared, on_pl_set_import_open, |ui, app, v| {
        crate::profile_ui::set_import_open(&ui, app, v)
    });
    on!(ui, shared, on_pl_import, |ui, app, path| {
        crate::profile_ui::import(&ui, app, &path)
    });
    on!(ui, shared, on_open_statistics, |ui, app| {
        crate::stats_screen::show_statistics(&ui, app)
    });
    on!(ui, shared, on_st_pick, |ui, app, id| {
        crate::stats_screen::pick(&ui, app, &id)
    });
    on!(ui, shared, on_st_period, |ui, app, i| {
        crate::stats_screen::set_period(&ui, app, i)
    });
    on!(ui, shared, on_st_game, |ui, app, i| {
        crate::stats_screen::set_game(&ui, app, i)
    });
    on!(ui, shared, on_st_opponents, |ui, app, i| {
        crate::stats_screen::set_opponents(&ui, app, i)
    });
    on!(ui, shared, on_st_metric, |ui, app, i| {
        crate::stats_screen::set_metric(&ui, app, i)
    });
    on!(ui, shared, on_st_export_legs, |ui, app, v| {
        crate::stats_screen::set_export_legs(&ui, app, v)
    });
    on!(ui, shared, on_st_export, |ui, app| {
        crate::stats_screen::export_csv(&ui, app)
    });

    on!(ui, shared, on_nm_toggle_player, |ui, app, id| toggle_pick(
        &ui, app, &id
    ));
    on!(ui, shared, on_nm_toggle_bot, |ui, app, level| toggle_bot(
        &ui, app, level
    ));
    on!(ui, shared, on_nm_add_player, |ui, app, name| nm_add_player(
        &ui, app, &name
    ));
    on!(ui, shared, on_nm_name_edited, |ui, _app, _t| ui
        .set_nm_message(SharedString::new()));
    on!(ui, shared, on_nm_set_start, |ui, app, i| {
        app.nm.start = [301, 501, 701][i.clamp(0, 2) as usize];
        refresh_new_match(&ui, app);
    });
    on!(ui, shared, on_nm_set_legs, |ui, app, v| {
        app.nm.legs = v.clamp(1, 21) as u8;
        refresh_new_match(&ui, app);
    });
    on!(ui, shared, on_nm_set_sets, |ui, app, v| {
        app.nm.sets = v.clamp(0, 13) as u8;
        refresh_new_match(&ui, app);
    });
    on!(ui, shared, on_nm_set_first, |ui, app, i| {
        app.nm.first = i.max(0) as usize;
        refresh_new_match(&ui, app);
    });
    on!(ui, shared, on_nm_toggle_more, |ui, app| {
        app.nm.more_open = !app.nm.more_open;
        refresh_new_match(&ui, app);
    });
    on!(ui, shared, on_nm_start, |ui, app| nm_start(&ui, app));
    on!(ui, shared, on_set_double_prompts, |ui, app, v| {
        app.prefs.double_prompts = v;
        save_prefs(app);
        ui.set_double_prompts(v);
    });
    on!(ui, shared, on_set_bot_speed, |ui, app, i| {
        app.prefs.bot_speed = crate::prefs::BotSpeed::from_index(i);
        save_prefs(app);
        ui.set_bot_speed(app.prefs.bot_speed.index());
    });

    {
        let weak = ui.as_weak();
        let shared2 = shared.clone();
        ui.on_game_key(move |k| {
            let ui = weak.unwrap();
            game_key(&ui, &shared2, &k)
        });
    }
    {
        let weak = ui.as_weak();
        let shared2 = shared.clone();
        ui.on_game_answer(move |v| {
            let ui = weak.unwrap();
            let mut app = shared2.borrow_mut();
            answer(&ui, shared2.clone(), &mut app, v.clamp(0, 9) as u8);
        });
    }
    on!(ui, shared, on_toggle_pin, |ui, app| toggle_pin(&ui, app));
    on!(ui, shared, on_set_stat, |ui, app, k, on| set_stat(
        &ui, app, k, on
    ));
    on!(ui, shared, on_open_menu, |ui, app| {
        if app.menu.open {
            set_menu(&ui, app, MenuState::default());
        } else {
            open_menu(&ui, app);
        }
    });
    on!(ui, shared, on_close_menu, |ui, app| set_menu(
        &ui,
        app,
        MenuState::default()
    ));
    on!(ui, shared, on_menu_activate, |ui, app, code| menu_activate(
        &ui, app, code
    ));
    on!(ui, shared, on_close_shortcuts, |ui, _app| ui
        .set_shortcuts_open(false));

    on!(ui, shared, on_sum_done, |ui, app| summary_done(&ui, app));
    on!(ui, shared, on_sum_play_again, |ui, app| summary_play_again(
        &ui, app
    ));
    on!(ui, shared, on_sum_undo, |ui, app| undo(&ui, app));

    on!(ui, shared, on_pl_add, |ui, app, name| pl_add(
        &ui, app, &name
    ));
    on!(ui, shared, on_pl_name_edited, |ui, _app, _t| ui
        .set_pl_message(SharedString::new()));
    on!(ui, shared, on_pl_start_rename, |ui, app, id| {
        app.pl.editing = parse_id(&id);
        ui.set_pl_message(SharedString::new());
        refresh_players(&ui, app);
    });
    on!(ui, shared, on_pl_rename, |ui, app, id, name| pl_rename(
        &ui, app, &id, &name
    ));
    on!(ui, shared, on_pl_cancel_rename, |ui, app| {
        app.pl.editing = None;
        ui.set_pl_message(SharedString::new());
        refresh_players(&ui, app);
    });
    on!(ui, shared, on_pl_set_archived, |ui, app, id, a| {
        pl_set_archived(&ui, app, &id, a)
    });
    on!(ui, shared, on_pl_set_show_archived, |ui, app, v| {
        app.pl.show_archived = v;
        refresh_players(&ui, app);
    });

    on!(ui, shared, on_set_theme, |ui, app, i| {
        app.prefs.theme = ThemeMode::from_index(i);
        save_prefs(app);
        apply_theme(&ui, app);
    });
    on!(ui, shared, on_set_window_mode, |ui, app, i| {
        app.prefs.window_mode = WindowMode::from_index(i);
        save_prefs(app);
        apply_window_mode(&ui, app.prefs.window_mode);
    });
    // Every visit is already on disk, so quitting never loses a match.
    on!(ui, shared, on_quit_app, |_ui, _app| {
        let _ = slint::quit_event_loop();
    });
    on!(ui, shared, on_set_game_style, |ui, app, s| {
        set_game_style(&ui, app, s)
    });
    on!(ui, shared, on_set_reduced_motion, |ui, app, v| {
        app.prefs.reduced_motion = v;
        save_prefs(app);
        apply_theme(&ui, app);
    });

    // Voice
    on!(ui, shared, on_set_voice_muted, |ui, app, v| {
        voice::set_muted(&ui, app, v)
    });
    on!(ui, shared, on_choose_device, |ui, app, id| {
        voice::choose_device(&ui, app, &id)
    });
    {
        use crate::caller::{self, AnnounceChange};
        on!(ui, shared, on_choose_pack, |ui, app, id| {
            caller::choose_pack(&ui, app, &id)
        });
        on!(ui, shared, on_preview_pack, |_ui, app, id| {
            caller::preview(app, &id)
        });
        on!(ui, shared, on_set_caller_volume, |ui, app, i| {
            caller::set_volume(&ui, app, i)
        });
        on!(ui, shared, on_set_caller_muted, |ui, app, v| {
            caller::set_muted(&ui, app, v)
        });
        on!(ui, shared, on_set_say_scores, |ui, app, v| {
            caller::set_announce(&ui, app, AnnounceChange::Scores(v))
        });
        on!(ui, shared, on_set_say_remaining, |ui, app, i| {
            caller::set_announce(&ui, app, AnnounceChange::Remaining(i))
        });
        on!(ui, shared, on_set_say_busts, |ui, app, v| {
            caller::set_announce(&ui, app, AnnounceChange::BustsAndWins(v))
        });
        on!(ui, shared, on_set_say_bots, |ui, app, v| {
            caller::set_announce(&ui, app, AnnounceChange::BotVisits(v))
        });
    }
    // Updates
    {
        use crate::updates;
        on!(ui, shared, on_update_now, |ui, app| updates::update_now(
            &ui, app
        ));
        on!(ui, shared, on_update_later, |ui, app| updates::later(
            &ui, app
        ));
        on!(ui, shared, on_update_cancel, |_ui, app| updates::cancel(
            app
        ));
        on!(ui, shared, on_update_restart, |ui, app| updates::restart(
            &ui, app
        ));
        on!(ui, shared, on_update_release_page, |_ui, app| {
            updates::release_page(app)
        });
        on!(ui, shared, on_set_auto_update, |ui, app, v| {
            updates::set_enabled(&ui, app, v)
        });
        on!(ui, shared, on_check_updates, |ui, app| updates::check_now(
            &ui, app
        ));
    }
    on!(ui, shared, on_devices_listed, |ui, app, list| {
        app.voice.devices = list.iter().map(|s| s.to_string()).collect();
        voice::refresh_settings(&ui, app);
    });
    {
        let weak = ui.as_weak();
        let shared2 = shared.clone();
        ui.on_mic_control(move || {
            let ui = weak.unwrap();
            voice::mic_control(&ui, &shared2);
        });
    }
    {
        let weak = ui.as_weak();
        let shared2 = shared.clone();
        ui.on_voice_retry(move || {
            let ui = weak.unwrap();
            voice::retry(&ui, &shared2);
        });
    }
    {
        let weak = ui.as_weak();
        let shared2 = shared.clone();
        ui.on_game_confirm(move |v| {
            let ui = weak.unwrap();
            let mut app = shared2.borrow_mut();
            voice::confirm_choice(&ui, &shared2, &mut app, v);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpad_keys_without_num_lock_are_digits() {
        use slint::platform::Key;
        let k = |key: Key| SharedString::from(key);
        assert_eq!(numpad_key(&k(Key::End)).as_deref(), Some("1"));
        assert_eq!(numpad_key(&k(Key::DownArrow)).as_deref(), Some("2"));
        assert_eq!(numpad_key(&k(Key::PageDown)).as_deref(), Some("3"));
        assert_eq!(numpad_key(&k(Key::LeftArrow)).as_deref(), Some("4"));
        assert_eq!(numpad_key(&k(Key::RightArrow)).as_deref(), Some("6"));
        assert_eq!(numpad_key(&k(Key::Home)).as_deref(), Some("7"));
        assert_eq!(numpad_key(&k(Key::UpArrow)).as_deref(), Some("8"));
        assert_eq!(numpad_key(&k(Key::PageUp)).as_deref(), Some("9"));
        assert_eq!(numpad_key(&k(Key::Insert)).as_deref(), Some("0"));
        assert_eq!(numpad_key(&k(Key::Delete)), Some(k(Key::Backspace)));
        assert_eq!(numpad_key("5"), None);
        assert_eq!(numpad_key("u"), None);
    }

    /// Rust's timers and Slint's swap delays come from the same tokens, and
    /// each visit's sequence ends before the swap starts (DESIGN.md
    /// "Motion"). One test: Slint's platform is set once per process.
    #[test]
    fn sequence_timings_come_from_the_motion_tokens() {
        let h = crate::headless::for_tests(800, 600);
        h.install().unwrap();
        let ui = AppWindow::new().unwrap();
        let t = ui.global::<Theme>();
        let swap = |k| t.invoke_swap_delay_ms(k).round() as u64;
        // ms from recording until the swap starts.
        assert_eq!(swap(BannerKind::None), 520);
        assert_eq!(swap(BannerKind::Bust), 1000);
        assert_eq!(swap(BannerKind::TonEighty), 1660);
        assert_eq!(swap(BannerKind::Leg), 1770);
        // Rust takes a moment's words away when its exit is over: just
        // before the swap, never after it has started.
        for k in [BannerKind::Bust, BannerKind::TonEighty, BannerKind::Leg] {
            assert_eq!(motion::sequence(&ui, k) + 100, swap(k), "{k:?}");
        }
        // The count and rust settle before an ordinary visit's swap.
        assert!(t.get_count_ms().max(t.get_rise_ms()) < swap(BannerKind::None) as f32);
        assert_eq!(motion::leg_hold(&ui), 1220);
        assert_eq!(motion::sequence(&ui, BannerKind::Match), 2400);
        // Reduced motion: the turn swaps at once; words stay 1.5 s.
        t.set_reduced_motion(true);
        assert_eq!(swap(BannerKind::TonEighty), 0);
        assert_eq!(motion::sequence(&ui, BannerKind::Bust), 1500);

        // A bot's turn shows once the panels have swapped.
        t.set_reduced_motion(false);
        assert_eq!(crate::bots::turn_shown_ms(&ui, BannerKind::None), 780);
        assert_eq!(crate::bots::turn_shown_ms(&ui, BannerKind::Leg), 2030);
        t.set_reduced_motion(true);
        assert_eq!(crate::bots::turn_shown_ms(&ui, BannerKind::TonEighty), 0);

        bot_turns(&h);
    }

    /// A human against a bot, on the real window with the simulated clock:
    /// the bot throws on its own; undo during its turn cancels the throw;
    /// the menu pauses it.
    fn bot_turns(h: &crate::headless::Headless) {
        use crate::prefs::BotSpeed;
        let store = Store::open_in_memory().unwrap();
        let shared: Shared = Rc::new(RefCell::new(App::new(store)));
        let ui = AppWindow::new().unwrap();
        wire(&ui, &shared);
        {
            let mut a = shared.borrow_mut();
            let human = create_player(&ui, &mut a, "Jiří").unwrap();
            let bot = create_bot(&ui, &mut a, 60).unwrap();
            a.prefs.bot_speed = BotSpeed::Fast;
            let setup = Setup {
                players: vec![human, bot],
                ..Setup::default()
            };
            start_match(&ui, &mut a, setup);
            assert_eq!(
                a.session.as_ref().unwrap().state().config().players[1].name,
                "Loose · 60"
            );
        }
        let visits = |s: &Shared| {
            let a = s.borrow();
            let st = a.session.as_ref().unwrap().state();
            st.live_visits()
                .map(|v| (v.visit.player, v.visit.source))
                .collect::<Vec<_>>()
        };
        let type_score = |keys: &str| {
            for k in keys.chars() {
                game_key(&ui, &shared, &k.to_string());
            }
            game_key(&ui, &shared, "\n");
        };
        let wait = |ms: u64| h.advance_to(h.now_ms() + ms);

        // The human scores; the bot throws by itself: swap 780 ms, then a
        // dart every 350 ms and one more interval before recording.
        type_score("60");
        wait(780 + 4 * 350 + 100);
        assert_eq!(
            visits(&shared),
            vec![
                (0, Some(InputSource::Keyboard)),
                (1, Some(InputSource::Bot))
            ]
        );

        // Mid-turn: one dart shown on the panel, then undo.
        type_score("45");
        wait(780 + 350 + 50);
        assert_eq!(shared.borrow().bot.turn.as_ref().map(|t| t.shown), Some(1));
        assert_eq!(
            shared
                .borrow()
                .panels
                .row_data(1)
                .unwrap()
                .throws
                .row_count(),
            1
        );
        // A score typed now is not the bot's.
        game_key(&ui, &shared, "5");
        assert_eq!(ui.get_strip().kind, StripKind::BotTurn);
        game_key(&ui, &shared, "u");
        assert!(shared.borrow().bot.turn.is_none(), "undo cancels the throw");
        assert_eq!(
            shared
                .borrow()
                .panels
                .row_data(1)
                .unwrap()
                .throws
                .row_count(),
            0
        );
        wait(3000);
        assert_eq!(
            visits(&shared).len(),
            2,
            "the human's 45 was undone; nobody threw"
        );

        // The menu pauses the bot; closing it lets the bot throw.
        type_score("45");
        {
            let mut a = shared.borrow_mut();
            open_menu(&ui, &mut a);
        }
        wait(3000);
        assert_eq!(visits(&shared).len(), 3, "paused while the menu is open");
        {
            let mut a = shared.borrow_mut();
            set_menu(&ui, &mut a, MenuState::default());
        }
        wait(360 + 4 * 350 + 100);
        assert_eq!(
            visits(&shared).len(),
            4,
            "the bot threw once the menu closed"
        );
        assert_eq!(visits(&shared)[3], (1, Some(InputSource::Bot)));
    }

    #[test]
    fn menu_rows_in_screen_order() {
        assert_eq!(menu_item(0), Some(MenuItem::Stat(PanelStat::ALL[0])));
        assert_eq!(menu_item(6), Some(MenuItem::Stat(PanelStat::ALL[6])));
        assert_eq!(menu_item(7), Some(MenuItem::Keypad));
        assert_eq!(menu_item(8), Some(MenuItem::Pin));
        assert_eq!(menu_item(9), Some(MenuItem::Shortcuts));
        assert_eq!(menu_item(10), Some(MenuItem::SaveAndLeave));
        assert_eq!(menu_item(MENU_ITEMS - 1), Some(MenuItem::EndMatch));
        assert_eq!(menu_item(MENU_ITEMS), None);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // 2026-12-23
        assert_eq!(civil_from_days(20_810), (2026, 12, 23));
        // Leap day 2024-02-29
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }
}
