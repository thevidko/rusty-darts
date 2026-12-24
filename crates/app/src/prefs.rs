//! User preferences, stored as settings in the database.

use darts_caller::AnnounceSettings;
use darts_core::event::PlayerId;
use darts_storage::Store;
use serde::{Deserialize, Serialize};

pub const KEY_THEME: &str = "appearance.theme";
pub const KEY_REDUCED_MOTION: &str = "appearance.reduced_motion";
pub const KEY_GAME_STYLE: &str = "appearance.game_style";
pub const KEY_WINDOW_MODE: &str = "appearance.window_mode";
pub const KEY_DOUBLE_PROMPTS: &str = "game.double_prompts";
pub const KEY_LAST_SETUP: &str = "game.last_setup";
pub const KEY_PANEL_STATS: &str = "game.panel_stats";
pub const KEY_KEYPAD_PINNED: &str = "game.keypad_pinned";
pub const KEY_BOT_SPEED: &str = "game.bot_speed";
pub const KEY_VOICE_MUTED: &str = "voice.muted";
pub const KEY_VOICE_DEVICE: &str = "voice.device";
pub const KEY_VOICE_MODEL: &str = "voice.model";
pub const KEY_CALLER_PACK: &str = "caller.pack";
pub const KEY_CALLER_VOLUME: &str = "caller.volume";
pub const KEY_CALLER_MUTED: &str = "caller.muted";
pub const KEY_CALLER_ANNOUNCE: &str = "caller.announce";

/// The caller's volume steps offered in settings, in percent.
pub const VOLUME_STEPS: [u8; 4] = [25, 50, 75, 100];

/// A quiet figure a player panel can show (DESIGN.md "Panel statistics").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelStat {
    LastVisit,
    MatchAverage,
    LegAverage,
    First9,
    /// Darts thrown in the current leg.
    Darts,
    /// The round of the current leg.
    Round,
    Checkout,
}

impl PanelStat {
    /// Every figure, in the order panels show them.
    pub const ALL: [PanelStat; 7] = [
        PanelStat::LastVisit,
        PanelStat::MatchAverage,
        PanelStat::LegAverage,
        PanelStat::First9,
        PanelStat::Darts,
        PanelStat::Round,
        PanelStat::Checkout,
    ];

    /// The default choice: last visit, match average, darts thrown.
    pub fn defaults() -> Vec<PanelStat> {
        vec![
            PanelStat::LastVisit,
            PanelStat::MatchAverage,
            PanelStat::Darts,
        ]
    }
}

/// Turns a figure on or off, keeping the display order and no duplicates.
pub fn set_panel_stat(chosen: &mut Vec<PanelStat>, stat: PanelStat, on: bool) {
    let mut set: Vec<PanelStat> = PanelStat::ALL
        .into_iter()
        .filter(|s| if *s == stat { on } else { chosen.contains(s) })
        .collect();
    std::mem::swap(chosen, &mut set);
}

/// How fast bots throw (Settings › Game). The time per dart is a motion
/// token in theme.slint (`Theme.bot-dart-ms`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotSpeed {
    Slow,
    #[default]
    Normal,
    Fast,
    /// The whole visit at once, as soon as the turn has changed.
    Instant,
}

impl BotSpeed {
    pub const ALL: [BotSpeed; 4] = [
        BotSpeed::Slow,
        BotSpeed::Normal,
        BotSpeed::Fast,
        BotSpeed::Instant,
    ];

    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(1) as i32
    }

    pub fn from_index(i: i32) -> Self {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or_default()
    }
}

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

/// How the app's window opens (Settings › Appearance). In a match, F
/// toggles full screen for the moment without changing this.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Window,
    Maximized,
    Fullscreen,
}

impl WindowMode {
    pub fn index(self) -> i32 {
        match self {
            WindowMode::Window => 0,
            WindowMode::Maximized => 1,
            WindowMode::Fullscreen => 2,
        }
    }

    pub fn from_index(i: i32) -> Self {
        match i {
            1 => WindowMode::Maximized,
            2 => WindowMode::Fullscreen,
            _ => WindowMode::Window,
        }
    }
}

/// How the game screen draws the players (Settings › Appearance). Each
/// style is a set of tokens and a few components in `ui/styles.slint` and
/// `ui/game.slint`; the game itself behaves the same in every one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameStyle {
    /// Calm plate cards; the thrower's card has a rust frame and a tag.
    #[default]
    Cards,
    /// A scoreboard: large numerals on slate, a rust underline under the
    /// thrower and this leg's visits.
    Scoreboard,
    /// The original look: rust climbs each panel as its score falls.
    Rust,
}

impl GameStyle {
    /// Every style, in the order Settings lists them.
    pub const ALL: [GameStyle; 3] = [GameStyle::Cards, GameStyle::Scoreboard, GameStyle::Rust];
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
    pub game_style: GameStyle,
    pub window_mode: WindowMode,
    pub double_prompts: bool,
    pub last_setup: Option<Setup>,
    /// Figures shown on player panels, in display order.
    pub panel_stats: Vec<PanelStat>,
    /// The on-screen keypad stays open after a visit.
    pub keypad_pinned: bool,
    pub bot_speed: BotSpeed,
    /// The microphone is muted (closed).
    pub voice_muted: bool,
    /// The chosen input device; `None` is the system default.
    pub voice_device: Option<String>,
    /// The chosen speech model (folder name); `None` is the default.
    pub voice_model: Option<String>,
    /// The caller's voice pack (folder name); `None` is the default pack.
    pub caller_pack: Option<String>,
    /// The caller's volume in percent, 0–100.
    pub caller_volume: u8,
    pub caller_muted: bool,
    /// What the caller announces.
    pub caller_announce: AnnounceSettings,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            reduced_motion: false,
            game_style: GameStyle::Cards,
            window_mode: WindowMode::Window,
            double_prompts: false,
            last_setup: None,
            panel_stats: PanelStat::defaults(),
            keypad_pinned: false,
            bot_speed: BotSpeed::Normal,
            voice_muted: false,
            voice_device: None,
            voice_model: None,
            caller_pack: None,
            caller_volume: 75,
            caller_muted: false,
            caller_announce: AnnounceSettings::default(),
        }
    }
}

/// The settings step for a volume: the nearest offered one.
pub fn volume_step(percent: u8) -> usize {
    VOLUME_STEPS
        .iter()
        .enumerate()
        .min_by_key(|(_, s)| s.abs_diff(percent))
        .map_or(VOLUME_STEPS.len() - 1, |(i, _)| i)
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
            game_style: store
                .setting(KEY_GAME_STYLE)
                .ok()
                .flatten()
                .unwrap_or(d.game_style),
            window_mode: store
                .setting(KEY_WINDOW_MODE)
                .ok()
                .flatten()
                .unwrap_or(d.window_mode),
            double_prompts: store
                .setting(KEY_DOUBLE_PROMPTS)
                .ok()
                .flatten()
                .unwrap_or(d.double_prompts),
            last_setup: store.setting(KEY_LAST_SETUP).ok().flatten(),
            panel_stats: store
                .setting::<Vec<PanelStat>>(KEY_PANEL_STATS)
                .ok()
                .flatten()
                .map(|v| {
                    let mut s = Vec::new();
                    for stat in v {
                        set_panel_stat(&mut s, stat, true);
                    }
                    s
                })
                .unwrap_or(d.panel_stats),
            keypad_pinned: store
                .setting(KEY_KEYPAD_PINNED)
                .ok()
                .flatten()
                .unwrap_or(d.keypad_pinned),
            bot_speed: store
                .setting(KEY_BOT_SPEED)
                .ok()
                .flatten()
                .unwrap_or(d.bot_speed),
            voice_muted: store
                .setting(KEY_VOICE_MUTED)
                .ok()
                .flatten()
                .unwrap_or(d.voice_muted),
            voice_device: store
                .setting::<Option<String>>(KEY_VOICE_DEVICE)
                .ok()
                .flatten()
                .flatten(),
            voice_model: store
                .setting::<Option<String>>(KEY_VOICE_MODEL)
                .ok()
                .flatten()
                .flatten(),
            caller_pack: store
                .setting::<Option<String>>(KEY_CALLER_PACK)
                .ok()
                .flatten()
                .flatten(),
            caller_volume: store
                .setting::<u8>(KEY_CALLER_VOLUME)
                .ok()
                .flatten()
                .map_or(d.caller_volume, |v| v.min(100)),
            caller_muted: store
                .setting(KEY_CALLER_MUTED)
                .ok()
                .flatten()
                .unwrap_or(d.caller_muted),
            caller_announce: store
                .setting(KEY_CALLER_ANNOUNCE)
                .ok()
                .flatten()
                .unwrap_or(d.caller_announce),
        }
    }

    pub fn save(&self, store: &Store) -> anyhow::Result<()> {
        store.set_setting(KEY_THEME, &self.theme)?;
        store.set_setting(KEY_REDUCED_MOTION, &self.reduced_motion)?;
        store.set_setting(KEY_GAME_STYLE, &self.game_style)?;
        store.set_setting(KEY_WINDOW_MODE, &self.window_mode)?;
        store.set_setting(KEY_DOUBLE_PROMPTS, &self.double_prompts)?;
        store.set_setting(KEY_PANEL_STATS, &self.panel_stats)?;
        store.set_setting(KEY_KEYPAD_PINNED, &self.keypad_pinned)?;
        store.set_setting(KEY_BOT_SPEED, &self.bot_speed)?;
        store.set_setting(KEY_VOICE_MUTED, &self.voice_muted)?;
        store.set_setting(KEY_VOICE_DEVICE, &self.voice_device)?;
        store.set_setting(KEY_VOICE_MODEL, &self.voice_model)?;
        store.set_setting(KEY_CALLER_PACK, &self.caller_pack)?;
        store.set_setting(KEY_CALLER_VOLUME, &self.caller_volume)?;
        store.set_setting(KEY_CALLER_MUTED, &self.caller_muted)?;
        store.set_setting(KEY_CALLER_ANNOUNCE, &self.caller_announce)?;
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
            game_style: GameStyle::Scoreboard,
            window_mode: WindowMode::Fullscreen,
            double_prompts: false,
            last_setup: Some(Setup {
                players: vec![PlayerId(7)],
                ..Setup::default()
            }),
            panel_stats: vec![PanelStat::First9, PanelStat::Checkout],
            keypad_pinned: true,
            bot_speed: BotSpeed::Instant,
            voice_muted: true,
            voice_device: Some("USB PnP Audio Device, USB Audio".into()),
            voice_model: Some("vosk-model-en-us-0.22-lgraph".into()),
            caller_pack: Some("en-gb-northern-male".into()),
            caller_volume: 50,
            caller_muted: true,
            caller_announce: AnnounceSettings {
                score: false,
                remaining: darts_caller::RemainingMode::Always,
                busts_and_wins: false,
                bot_visits: false,
            },
        };
        p.save(&store).unwrap();
        assert_eq!(Prefs::load(&store), p);
    }

    #[test]
    fn window_mode_index_round_trips() {
        for m in [
            WindowMode::Window,
            WindowMode::Maximized,
            WindowMode::Fullscreen,
        ] {
            assert_eq!(WindowMode::from_index(m.index()), m);
        }
        assert_eq!(WindowMode::from_index(9), WindowMode::Window);
        assert_eq!(Prefs::default().window_mode, WindowMode::Window);
    }

    #[test]
    fn caller_defaults_and_bad_values() {
        let d = Prefs::default();
        assert_eq!(d.caller_pack, None);
        assert_eq!(d.caller_volume, 75);
        assert!(!d.caller_muted);
        assert_eq!(
            d.caller_announce.remaining,
            darts_caller::RemainingMode::CheckoutOnly
        );
        let store = Store::open_in_memory().unwrap();
        store.set_setting(KEY_CALLER_VOLUME, &300u16).unwrap();
        store.set_setting(KEY_CALLER_ANNOUNCE, &"nonsense").unwrap();
        let p = Prefs::load(&store);
        assert_eq!(p.caller_volume, d.caller_volume, "unreadable: the default");
        assert_eq!(p.caller_announce, d.caller_announce);
        store.set_setting(KEY_CALLER_VOLUME, &250u8).unwrap();
        assert_eq!(Prefs::load(&store).caller_volume, 100, "capped");
        // Part of an announce setting: the rest keeps its default.
        store
            .set_setting(KEY_CALLER_ANNOUNCE, &serde_json::json!({"score": false}))
            .unwrap();
        let p = Prefs::load(&store);
        assert!(!p.caller_announce.score);
        assert!(p.caller_announce.busts_and_wins);
    }

    #[test]
    fn volume_steps_round_to_the_nearest() {
        assert_eq!(volume_step(100), 3);
        assert_eq!(volume_step(75), 2);
        assert_eq!(volume_step(60), 1);
        assert_eq!(volume_step(0), 0);
    }

    #[test]
    fn panel_stats_keep_display_order_without_duplicates() {
        let mut s = PanelStat::defaults();
        set_panel_stat(&mut s, PanelStat::Checkout, true);
        set_panel_stat(&mut s, PanelStat::LegAverage, true);
        set_panel_stat(&mut s, PanelStat::LegAverage, true);
        assert_eq!(
            s,
            vec![
                PanelStat::LastVisit,
                PanelStat::MatchAverage,
                PanelStat::LegAverage,
                PanelStat::Darts,
                PanelStat::Checkout
            ]
        );
        set_panel_stat(&mut s, PanelStat::LastVisit, false);
        assert_eq!(s[0], PanelStat::MatchAverage);
        let store = Store::open_in_memory().unwrap();
        store
            .set_setting(
                KEY_PANEL_STATS,
                &vec![PanelStat::Round, PanelStat::LastVisit],
            )
            .unwrap();
        assert_eq!(
            Prefs::load(&store).panel_stats,
            vec![PanelStat::LastVisit, PanelStat::Round],
            "stored figures come back in display order"
        );
    }

    #[test]
    fn bot_speed_index_round_trips() {
        for s in BotSpeed::ALL {
            assert_eq!(BotSpeed::from_index(s.index()), s);
        }
        assert_eq!(BotSpeed::from_index(9), BotSpeed::Normal);
        assert_eq!(BotSpeed::from_index(-1), BotSpeed::Normal);
    }

    #[test]
    fn game_style_defaults_to_cards_and_reads_its_names() {
        assert_eq!(Prefs::default().game_style, GameStyle::Cards);
        let store = Store::open_in_memory().unwrap();
        store.set_setting(KEY_GAME_STYLE, &"rust").unwrap();
        assert_eq!(Prefs::load(&store).game_style, GameStyle::Rust);
        store.set_setting(KEY_GAME_STYLE, &"neon").unwrap();
        assert_eq!(
            Prefs::load(&store).game_style,
            GameStyle::Cards,
            "an unknown style (from a newer version) falls back to the default"
        );
    }

    #[test]
    fn theme_index_round_trips() {
        for m in [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light] {
            assert_eq!(ThemeMode::from_index(m.index()), m);
        }
    }
}
