//! What the updater remembers between runs, and the clock it reads.

use std::sync::Mutex;

use semver::Version;
use serde::{Deserialize, Serialize};

/// The settings key the app stores [`State`] under (as JSON).
pub const SETTINGS_KEY: &str = "updates";
/// At most one automatic check per this many seconds (24 h).
pub const CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;
/// "Later" hides a version for this many seconds (7 days).
pub const SNOOZE_SECS: i64 = 7 * 24 * 60 * 60;

/// Persisted updater state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Check automatically at startup (the settings switch).
    pub enabled: bool,
    /// Unix seconds of the last successful check.
    pub last_check: Option<i64>,
    /// The version hidden by "Later", and until when.
    pub snoozed: Option<Snooze>,
}

impl Default for State {
    fn default() -> Self {
        State {
            enabled: true,
            last_check: None,
            snoozed: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    pub version: String,
    /// Unix seconds.
    pub until: i64,
}

impl State {
    /// Whether an automatic check is due at `now`. A last check in the
    /// future (the clock was changed) counts as due.
    pub fn check_due(&self, now: i64) -> bool {
        self.enabled
            && self
                .last_check
                .is_none_or(|t| now - t >= CHECK_INTERVAL_SECS || t > now)
    }

    /// Whether `version` is hidden by "Later" at `now`.
    pub fn is_snoozed(&self, version: &Version, now: i64) -> bool {
        self.snoozed
            .as_ref()
            .is_some_and(|s| s.version == version.to_string() && now < s.until)
    }
}

/// Where [`State`] is kept. Called from the updater's worker thread.
pub trait StateStore: Send + Sync {
    fn load(&self) -> State;
    fn save(&self, state: &State);
}

/// Keeps the state in memory only (tests, or no database).
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<State>);

impl MemoryStore {
    pub fn new(state: State) -> Self {
        MemoryStore(Mutex::new(state))
    }
}

impl StateStore for MemoryStore {
    fn load(&self) -> State {
        self.0.lock().map(|s| s.clone()).unwrap_or_default()
    }
    fn save(&self, state: &State) {
        if let Ok(mut s) = self.0.lock() {
            *s = state.clone();
        }
    }
}

/// Unix time in seconds; injected so tests control it.
pub trait Clock: Send + Sync {
    fn now(&self) -> i64;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}
