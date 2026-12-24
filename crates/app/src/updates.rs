//! Backend for update checks (`darts-update`): the updater for this app,
//! with its state (on/off switch, last check, "Later") in the settings
//! table under [`darts_update::SETTINGS_KEY`].
//!
//! The UI is built separately (home-screen notice, settings switch and
//! "Check for updates"). How to wire it:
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

// The UI that calls this comes in a later step.
#![allow(dead_code, unused_imports)]

use std::path::PathBuf;

use darts_storage::Store;
pub use darts_update::{AfterInstall, Release, Status, Updater};
use darts_update::{MemoryStore, SETTINGS_KEY, State, StateStore};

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
}
