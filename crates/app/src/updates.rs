//! Update checks (`darts-update`) in the app: the updater for this app,
//! with its state (on/off switch, last check, "Later") in the settings
//! table under [`darts_update::SETTINGS_KEY`], and its UI: the notice on
//! Home, "What's new", and the switch and "Check for updates" in
//! Settings › About (DESIGN.md "Updates").
//!
//! How it is wired:
//!
//! 1. At startup (not in demo or scripted runs), create the updater with
//!    [`create`], keep it (e.g. in `App`), register a listener with
//!    `updater.on_status(..)` that forwards each [`Status`] to the UI with
//!    `slint::invoke_from_event_loop`, then call `check_on_startup()`.
//! 2. Home screen: show the notice only for `Status::Available(r)` with
//!    `!r.snoozed`. "Update" → if `r.can_install()`, `start_update()`
//!    (progress comes as `Downloading { done, total }`, then `Verifying`,
//!    then `ReadyToInstall`); otherwise open `r.url`, and show
//!    `r.install_blocked` as the reason. "What's new" → `r.notes_markdown`
//!    (GitHub Markdown; plain text is fine). "Later" → `snooze(&r.version)`.
//! 3. `ReadyToInstall`: at a safe moment (not mid-leg), "Restart to update"
//!    → `updater.install()`. On `Ok(after)`, store it, call
//!    `slint::quit_event_loop()`, and after `ui.run()` returns call
//!    [`finish`]. On `Err(msg)` show it (the status is also `Failed`).
//! 4. Settings: a switch bound to `enabled()` / `set_enabled(..)`, and
//!    "Check for updates" → `check_now()` (shows `Checking`, then
//!    `UpToDate`, `Available` or `Failed(msg)`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use darts_storage::Store;
pub use darts_update::{AfterInstall, Release, Status, Updater};
use darts_update::{MemoryStore, SETTINGS_KEY, State, StateStore};
use slint::{ComponentHandle, SharedString};

use crate::app::{App, Shared};
use crate::{AppWindow, UpdateData, UpdateKind};

/// Keeps [`State`] in the settings table of the database at `path`. Each
/// call opens its own connection, because it runs on the updater's thread
/// (the database is in WAL mode, so this does not block the app).
pub struct SettingsStore {
    path: PathBuf,
}

impl StateStore for SettingsStore {
    fn load(&self) -> State {
        Store::open(&self.path)
            .ok()
            .and_then(|s| s.setting::<State>(SETTINGS_KEY).ok().flatten())
            .unwrap_or_default()
    }

    fn save(&self, state: &State) {
        let saved = Store::open(&self.path).and_then(|s| s.set_setting(SETTINGS_KEY, state));
        if let Err(e) = saved {
            eprintln!("rusty-darts: could not save the update settings: {e:#}");
        }
    }
}

/// The updater for this app. `db` is the database file in use, or `None`
/// when nothing is saved this session (the state is then kept in memory).
pub fn create(db: Option<PathBuf>) -> Updater {
    let store: Box<dyn StateStore> = match db {
        Some(path) => Box::new(SettingsStore { path }),
        None => Box::new(MemoryStore::default()),
    };
    Updater::for_this_app(store)
}

/// After the event loop has ended: finish what [`Updater::install`]
/// started. Restarts into the new version on Linux; on Windows the
/// installer is already running and starts it.
pub fn finish(after: Option<AfterInstall>) {
    if let Some(AfterInstall::Restart(exe)) = after
        && let Err(e) = darts_update::install::relaunch(&exe)
    {
        eprintln!(
            "rusty-darts: updated, but could not restart {}: {e}. Start it again by hand.",
            exe.display()
        );
    }
}

// ---------------------------------------------------------------------------
// The UI

/// What the UI needs to know about the release on offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub url: String,
    pub notes_markdown: String,
    /// Why the app cannot install it itself, if it cannot.
    pub blocked: Option<String>,
}

impl From<&Release> for ReleaseInfo {
    fn from(r: &Release) -> Self {
        ReleaseInfo {
            version: r.version.to_string(),
            url: r.url.clone(),
            notes_markdown: r.notes_markdown.clone(),
            blocked: r.install_blocked.clone(),
        }
    }
}

/// The updater's status without the release (kept in [`UpdateUi`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available { snoozed: bool },
    Downloading { done: u64, total: Option<u64> },
    Verifying,
    Ready,
    Failed(String),
}

impl From<&Status> for Phase {
    fn from(s: &Status) -> Self {
        match s {
            Status::Idle => Phase::Idle,
            Status::Checking => Phase::Checking,
            Status::UpToDate => Phase::UpToDate,
            Status::Available(r) => Phase::Available { snoozed: r.snoozed },
            Status::Downloading { done, total } => Phase::Downloading {
                done: *done,
                total: *total,
            },
            Status::Verifying => Phase::Verifying,
            Status::ReadyToInstall(_) => Phase::Ready,
            Status::Failed(m) => Phase::Failed(m.clone()),
        }
    }
}

/// Update state on the UI thread.
pub struct UpdateUi {
    /// `None` in demo, scripted and headless runs: nothing is checked.
    pub updater: Option<Updater>,
    pub phase: Phase,
    /// The last release found this run.
    pub release: Option<ReleaseInfo>,
    /// The user pressed "Update" (or "Restart to update") on Home: a
    /// failure from then on shows on Home too.
    pub attempted: bool,
    /// "Update" on a release the app cannot install opened its page.
    pub opened_page: bool,
    /// "Later" on Home: the notice is hidden for the rest of this run.
    pub hidden: bool,
    /// Set by a successful install; done after the event loop ends.
    pub after: Option<AfterInstall>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            updater: None,
            phase: Phase::Idle,
            release: None,
            attempted: false,
            opened_page: false,
            hidden: false,
            after: None,
        }
    }
}

impl UpdateUi {
    /// Takes a status from the updater.
    pub fn status(&mut self, status: &Status) {
        if let Status::Available(r) | Status::ReadyToInstall(r) = status {
            let info = ReleaseInfo::from(r);
            if self
                .release
                .as_ref()
                .is_some_and(|old| old.version != info.version)
            {
                self.opened_page = false;
                self.hidden = false;
            }
            self.release = Some(info);
        }
        self.phase = Phase::from(status);
    }
}

/// What Home and Settings › About show (the Slint `UpdateData` without
/// Slint types, so it can be tested).
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateView {
    pub kind: UpdateKind,
    pub version: String,
    pub notice: bool,
    pub can_install: bool,
    pub opened_page: bool,
    /// 0..1, or -1 when the size is unknown.
    pub progress: f32,
    pub done_mb: String,
    pub total_mb: String,
    pub message: String,
    pub notes: String,
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000.0)
}

/// The view of the update state. The Home notice shows a release that is
/// not snoozed, a download the user started, and its failure; a failed
/// check shows only in Settings.
pub fn view(u: &UpdateUi) -> UpdateView {
    let r = u.release.as_ref();
    let mut v = UpdateView {
        kind: UpdateKind::Idle,
        version: r.map(|r| r.version.clone()).unwrap_or_default(),
        notice: false,
        can_install: r.is_some_and(|r| r.blocked.is_none()),
        opened_page: u.opened_page,
        progress: -1.0,
        done_mb: String::new(),
        total_mb: String::new(),
        message: r.and_then(|r| r.blocked.clone()).unwrap_or_default(),
        notes: r
            .map(|r| plain_notes(&r.notes_markdown))
            .unwrap_or_default(),
    };
    match &u.phase {
        Phase::Idle => {}
        Phase::Checking => v.kind = UpdateKind::Checking,
        Phase::UpToDate => v.kind = UpdateKind::UpToDate,
        Phase::Available { snoozed } => {
            v.kind = UpdateKind::Available;
            v.notice = r.is_some() && !snoozed && !u.hidden;
        }
        Phase::Downloading { done, total } => {
            v.kind = UpdateKind::Downloading;
            v.notice = true;
            v.done_mb = mb(*done);
            v.total_mb = total.map(mb).unwrap_or_default();
            v.progress = match total {
                Some(t) if *t > 0 => (*done as f64 / *t as f64).clamp(0.0, 1.0) as f32,
                _ => -1.0,
            };
        }
        Phase::Verifying => {
            v.kind = UpdateKind::Verifying;
            v.notice = true;
        }
        Phase::Ready => {
            v.kind = UpdateKind::Ready;
            v.notice = true;
        }
        Phase::Failed(m) => {
            v.kind = UpdateKind::Failed;
            v.message = m.clone();
            v.notice = u.attempted && !u.hidden;
        }
    }
    v
}

/// Release notes (GitHub Markdown) as plain text: headings lose their
/// `#`, bullets become "•", emphasis, code marks and link targets go.
pub fn plain_notes(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_comment = false;
    for raw in md.lines() {
        let mut line = raw.trim_end().to_owned();
        // HTML comments (release templates use them).
        if in_comment {
            match line.find("-->") {
                Some(i) => {
                    line = line[i + 3..].to_owned();
                    in_comment = false;
                }
                None => continue,
            }
        }
        while let Some(i) = line.find("<!--") {
            match line[i..].find("-->") {
                Some(j) => line.replace_range(i..i + j + 3, ""),
                None => {
                    line.truncate(i);
                    in_comment = true;
                }
            }
        }
        let indent = line.len() - line.trim_start().len();
        let body = line.trim_start();
        let text = if body.starts_with('#') {
            let heading = body.trim_start_matches('#').trim();
            if !out.last().is_none_or(|l| l.is_empty()) {
                out.push(String::new());
            }
            inline(heading)
        } else if let Some(item) = ["- ", "* ", "+ "].iter().find_map(|b| body.strip_prefix(b)) {
            let level = indent / 2;
            format!("{}• {}", "  ".repeat(level), inline(item.trim_start()))
        } else if body.chars().all(|c| c == '-' || c == '*' || c == '_') && body.len() >= 3 {
            // A horizontal rule.
            String::new()
        } else {
            inline(body)
        };
        if text.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(text);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// Inline Markdown to plain text: `[text](url)` and `![alt](url)` keep
/// the text, `**`, `__` and backticks go.
fn inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|i| open + i) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|i| close + i) else {
            break;
        };
        let before = &rest[..open];
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        out.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

/// Opens an https link in the system browser. Only https is opened.
pub fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(format!("not an https link: {url}"));
    }
    let mut cmd = if cfg!(windows) {
        // Not `cmd /c start`: it would read `&` in the link as a command
        // separator.
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(url);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    // Reap it without blocking the UI.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

type Sink = Box<dyn Fn(Status)>;

thread_local! {
    /// Takes statuses on the UI thread; set by [`start`].
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Pushes the update state into the window.
pub fn push(ui: &AppWindow, app: &App) {
    let v = view(&app.update);
    let ss = |s: &str| SharedString::from(s);
    ui.set_update(UpdateData {
        kind: v.kind,
        version: ss(&v.version),
        notice: v.notice,
        can_install: v.can_install,
        opened_page: v.opened_page,
        progress: v.progress,
        done_mb: ss(&v.done_mb),
        total_mb: ss(&v.total_mb),
        message: ss(&v.message),
        notes: ss(&v.notes),
    });
    ui.set_auto_update(app.update.updater.as_ref().is_none_or(Updater::enabled));
}

fn status_in(ui: &AppWindow, shared: &Shared, status: Status) {
    let Ok(mut app) = shared.try_borrow_mut() else {
        // Busy in a callback: try again in a moment.
        let weak = ui.as_weak();
        let shared = shared.clone();
        slint::Timer::single_shot(Duration::from_millis(10), move || {
            if let Some(ui) = weak.upgrade() {
                status_in(&ui, &shared, status);
            }
        });
        return;
    };
    app.update.status(&status);
    push(ui, &app);
}

/// Startup (not in demo, scripted or headless runs): creates the updater
/// for the database at `db`, forwards its statuses to the window and
/// starts the automatic check (at most once a day, if switched on).
pub fn start(ui: &AppWindow, shared: &Shared, db: Option<PathBuf>) {
    let updater = create(db);
    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        SINK.with(|s| {
            *s.borrow_mut() = Some(Box::new(move |status| {
                if let Some(ui) = weak.upgrade() {
                    status_in(&ui, &shared, status);
                }
            }));
        });
    }
    updater.on_status(|status| {
        let status = status.clone();
        let _ = slint::invoke_from_event_loop(move || {
            SINK.with(|s| {
                if let Some(f) = s.borrow().as_ref() {
                    f(status);
                }
            });
        });
    });
    updater.check_on_startup();
    let mut app = shared.borrow_mut();
    app.update.updater = Some(updater);
    push(ui, &app);
}

/// Home: "Update" (and "Try again"). Downloads when the app can install
/// the release; otherwise opens the release page and says why.
pub fn update_now(ui: &AppWindow, app: &mut App) {
    let Some(r) = app.update.release.clone() else {
        return;
    };
    if r.blocked.is_none()
        && let Some(u) = &app.update.updater
    {
        app.update.attempted = true;
        app.update.hidden = false;
        u.start_update();
    } else {
        release_page(app);
        app.update.opened_page = true;
    }
    push(ui, app);
}

/// Opens the release page.
pub fn release_page(app: &App) {
    let url = app
        .update
        .release
        .as_ref()
        .map(|r| r.url.clone())
        .unwrap_or_else(|| format!("https://github.com/{}/releases", darts_update::REPOSITORY));
    if let Err(e) = open_url(&url) {
        eprintln!("rusty-darts: could not open {url}: {e}");
    }
}

/// Home: "Later". Hides this version for 7 days (and for this run).
pub fn later(ui: &AppWindow, app: &mut App) {
    if let (Some(u), Some(r)) = (&app.update.updater, &app.update.release)
        && let Ok(v) = darts_update::Version::parse(&r.version)
    {
        u.snooze(&v);
    }
    app.update.hidden = true;
    push(ui, app);
}

pub fn cancel(app: &App) {
    if let Some(u) = &app.update.updater {
        u.cancel();
    }
}

/// Home: "Restart to update". Only offered on Home, so no match is being
/// played; everything is already saved.
pub fn restart(ui: &AppWindow, app: &mut App) {
    let Some(u) = app.update.updater.clone() else {
        return;
    };
    app.update.attempted = true;
    match u.install() {
        Ok(after) => {
            app.update.after = Some(after);
            let _ = slint::quit_event_loop();
        }
        // The updater reports the failure as its status too.
        Err(e) => {
            eprintln!("rusty-darts: update failed: {e}");
            app.update.phase = Phase::Failed(e);
        }
    }
    push(ui, app);
}

/// Settings › About: the automatic check switch.
pub fn set_enabled(ui: &AppWindow, app: &mut App, on: bool) {
    if let Some(u) = &app.update.updater {
        u.set_enabled(on);
    }
    push(ui, app);
}

/// Settings › About: "Check for updates".
pub fn check_now(ui: &AppWindow, app: &mut App) {
    if let Some(u) = &app.update.updater {
        u.check_now();
    }
    push(ui, app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_state_round_trips_through_the_settings_table() {
        let dir = std::env::temp_dir().join(format!("darts-app-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SettingsStore {
            path: dir.join("darts.db"),
        };
        assert_eq!(store.load(), State::default(), "nothing saved yet");
        let state = State {
            enabled: false,
            last_check: Some(1_800_000_000),
            snoozed: Some(darts_update::state::Snooze {
                version: "0.2.0".into(),
                until: 1_800_604_800,
            }),
        };
        store.save(&state);
        assert_eq!(store.load(), state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_development_build_never_installs() {
        let u = create(None);
        assert!(matches!(u.config().mode, darts_update::Mode::NoticeOnly(_)));
        assert!(u.enabled(), "on by default");
    }

    fn release(blocked: Option<&str>) -> ReleaseInfo {
        ReleaseInfo {
            version: "0.2.0".into(),
            url: "https://github.com/x/y/releases/tag/v0.2.0".into(),
            notes_markdown: "## Fixes\n- **Faster** start".into(),
            blocked: blocked.map(Into::into),
        }
    }

    fn ui_with(phase: Phase, release: Option<ReleaseInfo>) -> UpdateUi {
        UpdateUi {
            phase,
            release,
            ..UpdateUi::default()
        }
    }

    #[test]
    fn nothing_to_show_until_a_release_is_found() {
        for phase in [Phase::Idle, Phase::Checking, Phase::UpToDate] {
            let v = view(&ui_with(phase.clone(), None));
            assert!(!v.notice, "{phase:?}");
            assert_eq!(v.version, "");
        }
        assert_eq!(
            view(&ui_with(Phase::Checking, None)).kind,
            UpdateKind::Checking
        );
        assert_eq!(
            view(&ui_with(Phase::UpToDate, None)).kind,
            UpdateKind::UpToDate
        );
    }

    #[test]
    fn an_available_release_shows_on_home_unless_snoozed_or_hidden() {
        let mut u = ui_with(Phase::Available { snoozed: false }, Some(release(None)));
        let v = view(&u);
        assert_eq!(v.kind, UpdateKind::Available);
        assert!(v.notice && v.can_install);
        assert_eq!(v.version, "0.2.0");
        assert_eq!(v.notes, "Fixes\n• Faster start");
        assert_eq!(v.message, "");

        u.phase = Phase::Available { snoozed: true };
        assert!(!view(&u).notice, "\"Later\" in an earlier run");
        u.phase = Phase::Available { snoozed: false };
        u.hidden = true;
        assert!(!view(&u).notice, "\"Later\" in this run");
    }

    #[test]
    fn a_release_the_app_cannot_install_says_why() {
        let u = ui_with(
            Phase::Available { snoozed: false },
            Some(release(Some("Read-only folder."))),
        );
        let v = view(&u);
        assert!(v.notice && !v.can_install);
        assert_eq!(v.message, "Read-only folder.");
    }

    #[test]
    fn download_progress_in_megabytes() {
        let u = ui_with(
            Phase::Downloading {
                done: 10_500_000,
                total: Some(42_000_000),
            },
            Some(release(None)),
        );
        let v = view(&u);
        assert_eq!(v.kind, UpdateKind::Downloading);
        assert!(v.notice);
        assert_eq!((v.done_mb.as_str(), v.total_mb.as_str()), ("10.5", "42.0"));
        assert!((v.progress - 0.25).abs() < 1e-6);
        let u = ui_with(
            Phase::Downloading {
                done: 1_000_000,
                total: None,
            },
            Some(release(None)),
        );
        let v = view(&u);
        assert_eq!((v.progress, v.total_mb.as_str()), (-1.0, ""));
        assert_eq!(
            view(&ui_with(Phase::Verifying, None)).kind,
            UpdateKind::Verifying
        );
        let v = view(&ui_with(Phase::Ready, Some(release(None))));
        assert_eq!((v.kind, v.notice), (UpdateKind::Ready, true));
    }

    #[test]
    fn a_failed_check_shows_only_in_settings_a_failed_update_on_home() {
        let mut u = ui_with(Phase::Failed("Could not check.".into()), None);
        let v = view(&u);
        assert_eq!((v.kind, v.notice), (UpdateKind::Failed, false));
        assert_eq!(v.message, "Could not check.");
        u.attempted = true;
        assert!(view(&u).notice);
        u.hidden = true;
        assert!(!view(&u).notice);
    }

    #[test]
    fn a_newer_release_resets_later_and_the_opened_page() {
        let mut u = UpdateUi {
            release: Some(release(None)),
            hidden: true,
            opened_page: true,
            ..UpdateUi::default()
        };
        u.status(&Status::UpToDate);
        assert!(u.hidden && u.opened_page, "kept for the same release");
        assert_eq!(u.phase, Phase::UpToDate);
    }

    #[test]
    fn release_notes_as_plain_text() {
        let md = "<!-- template -->\r\n## What's new\r\n\r\n\r\n\
                  * Added the **first-run** setup ([#12](https://github.com/x/y/pull/12))\n\
                  - Fixed `undo` after a leg\n  - nested __item__\n\n---\n\
                  # Thanks\n![logo](https://x/y.png) to everyone\n<!-- a\nlong\ncomment -->\n";
        assert_eq!(
            plain_notes(md),
            "What's new\n\n\
             • Added the first-run setup (#12)\n\
             • Fixed undo after a leg\n  • nested item\n\n\
             Thanks\nlogo to everyone"
        );
        assert_eq!(plain_notes(""), "");
        assert_eq!(
            plain_notes("a [b] c"),
            "a [b] c",
            "brackets without a link stay"
        );
    }

    #[test]
    fn only_https_links_are_opened() {
        assert!(open_url("http://example.com").is_err());
        assert!(open_url("file:///etc/passwd").is_err());
    }
}
