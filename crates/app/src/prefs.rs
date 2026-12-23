//! User preferences, stored as settings in the database.

use darts_core::event::PlayerId;
use darts_storage::Store;
use serde::{Deserialize, Serialize};

pub const KEY_THEME: &str = "appearance.theme";
pub const KEY_REDUCED_MOTION: &str = "appearance.reduced_motion";
pub const KEY_DOUBLE_PROMPTS: &str = "game.double_prompts";
pub const KEY_LAST_SETUP: &str = "game.last_setup";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn index(self) -> i32 {
        match self {
            ThemeMode::System => 0,
            ThemeMode::Dark => 1,
            ThemeMode::Light => 2,
        }
    }

    pub fn from_index(i: i32) -> Self {
        match i {
            1 => ThemeMode::Dark,
            2 => ThemeMode::Light,
            _ => ThemeMode::System,
        }
    }
}

/// The last match setup, for "Play again" and the new match screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    /// Players in throwing order.
    pub players: Vec<PlayerId>,
    pub start: u16,
    pub legs_to_win: u8,
    pub sets_to_win: Option<u8>,
    pub first_player: usize,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            players: Vec::new(),
            start: 501,
            legs_to_win: 3,
            sets_to_win: None,
            first_player: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    pub theme: ThemeMode,
    pub reduced_motion: bool,
    pub double_prompts: bool,
    pub last_setup: Option<Setup>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            reduced_motion: false,
            double_prompts: true,
            last_setup: None,
        }
    }
}

impl Prefs {
    /// Loads preferences; anything missing or unreadable keeps its default.
    pub fn load(store: &Store) -> Self {
        let d = Self::default();
        Self {
            theme: store.setting(KEY_THEME).ok().flatten().unwrap_or(d.theme),
            reduced_motion: store
                .setting(KEY_REDUCED_MOTION)
                .ok()
                .flatten()
                .unwrap_or(d.reduced_motion),
            double_prompts: store
                .setting(KEY_DOUBLE_PROMPTS)
                .ok()
                .flatten()
                .unwrap_or(d.double_prompts),
            last_setup: store.setting(KEY_LAST_SETUP).ok().flatten(),
        }
    }

    pub fn save(&self, store: &Store) -> anyhow::Result<()> {
        store.set_setting(KEY_THEME, &self.theme)?;
        store.set_setting(KEY_REDUCED_MOTION, &self.reduced_motion)?;
        store.set_setting(KEY_DOUBLE_PROMPTS, &self.double_prompts)?;
        if let Some(s) = &self.last_setup {
            store.set_setting(KEY_LAST_SETUP, s)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(Prefs::load(&store), Prefs::default());
        let p = Prefs {
            theme: ThemeMode::Light,
            reduced_motion: true,
            double_prompts: false,
            last_setup: Some(Setup {
                players: vec![PlayerId(7)],
                ..Setup::default()
            }),
        };
        p.save(&store).unwrap();
        assert_eq!(Prefs::load(&store), p);
    }

    #[test]
    fn theme_index_round_trips() {
        for m in [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light] {
            assert_eq!(ThemeMode::from_index(m.index()), m);
        }
    }
}
