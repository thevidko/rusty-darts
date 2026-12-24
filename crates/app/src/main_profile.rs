//! The main profile: the player who owns this copy of the app (DESIGN.md
//! "Home"). Stored as the setting `profile.main`, the player's ID as a
//! 32-digit hex string (the same form as everywhere else). The first-run
//! wizard sets it too; Home and Players can change it.

use darts_core::event::{PlayerId, PlayerKind, Timestamp};
use darts_core::stats::history::{MatchOutcome, PlayerHistory, StatsFilter};
use darts_core::x01::MatchState;
use darts_storage::{MatchFilter, Store};

pub const KEY_MAIN_PROFILE: &str = "profile.main";

/// Bot levels, weakest first (the 3-dart averages they aim at).
pub const BOT_LEVELS: [u8; 6] = [30, 45, 60, 75, 90, 100];

/// The bot level for a quick game when the main profile has no average
/// yet.
pub const DEFAULT_QUICK_LEVEL: u8 = 45;

/// How far back the profile card's average looks.
pub const RECENT_DAYS: i64 = 30;

/// How many matches the form shows.
pub const FORM_LEN: usize = 5;

/// The main profile, when it is set and still an active human player.
pub fn main_profile(store: &Store) -> Option<PlayerId> {
    let id: PlayerId = store.setting(KEY_MAIN_PROFILE).ok().flatten()?;
    let p = store.player(id).ok().flatten()?;
    (p.kind == PlayerKind::Human && !p.archived).then_some(id)
}

pub fn set_main_profile(store: &Store, id: PlayerId) -> anyhow::Result<()> {
    store.set_setting(KEY_MAIN_PROFILE, &id)
}

/// The bot level closest to an average, for a fair quick game; ties go to
/// the weaker bot.
pub fn quick_bot_level(average: Option<f64>) -> u8 {
    let Some(avg) = average.filter(|a| a.is_finite()) else {
        return DEFAULT_QUICK_LEVEL;
    };
    BOT_LEVELS
        .into_iter()
        .min_by(|a, b| {
            let da = (f64::from(*a) - avg).abs();
            let db = (f64::from(*b) - avg).abs();
            da.total_cmp(&db)
        })
        .unwrap_or(DEFAULT_QUICK_LEVEL)
}

/// What the profile card on Home shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSummary {
    /// 3-dart average over the last [`RECENT_DAYS`] days.
    pub recent_average: Option<f64>,
    /// Matches behind it.
    pub recent_matches: usize,
    /// The last [`FORM_LEN`] decided matches against others, oldest first:
    /// true for a win.
    pub form: Vec<bool>,
    /// Highest checkout of all time.
    pub best_checkout: Option<u16>,
    /// The average a quick game is matched to: the recent one, else the
    /// all-time one.
    pub level_average: Option<f64>,
}

/// Builds the summary from a player's whole history and the part of it
/// since `recent_since`.
pub fn summarize(all: &PlayerHistory, recent: &PlayerHistory) -> ProfileSummary {
    let form: Vec<bool> = all
        .matches
        .iter()
        .filter_map(|m| match m.outcome {
            MatchOutcome::Won => Some(true),
            MatchOutcome::Lost => Some(false),
            MatchOutcome::Stopped | MatchOutcome::Finished => None,
        })
        .collect();
    let form = form[form.len().saturating_sub(FORM_LEN)..].to_vec();
    let recent_average = recent.totals.three_dart_average();
    ProfileSummary {
        recent_average,
        recent_matches: recent.matches.len(),
        form,
        best_checkout: all.totals.highest_checkout,
        level_average: recent_average.or(all.totals.three_dart_average()),
    }
}

/// The summary for `player` from the store, as of `now`.
pub fn load_summary(store: &Store, player: PlayerId, now: Timestamp) -> ProfileSummary {
    let filter = MatchFilter {
        player: Some(player),
        include_open: true,
        ..MatchFilter::default()
    };
    let states: Vec<MatchState> = store
        .match_streams(&filter)
        .unwrap_or_default()
        .iter()
        .filter_map(|events| MatchState::replay(events).ok())
        .collect();
    let all = PlayerHistory::build(player, &states, &StatsFilter::default());
    let since = Timestamp(now.0 - RECENT_DAYS * 24 * 60 * 60 * 1000);
    let recent = PlayerHistory::build(
        player,
        &states,
        &StatsFilter {
            since: Some(since),
            ..StatsFilter::default()
        },
    );
    summarize(&all, &recent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_level_is_the_nearest_bot() {
        assert_eq!(quick_bot_level(None), DEFAULT_QUICK_LEVEL);
        assert_eq!(quick_bot_level(Some(f64::NAN)), DEFAULT_QUICK_LEVEL);
        assert_eq!(quick_bot_level(Some(12.0)), 30);
        assert_eq!(quick_bot_level(Some(58.4)), 60);
        assert_eq!(
            quick_bot_level(Some(67.5)),
            60,
            "a tie goes to the weaker bot"
        );
        assert_eq!(quick_bot_level(Some(68.0)), 75);
        assert_eq!(quick_bot_level(Some(96.0)), 100);
        assert_eq!(quick_bot_level(Some(140.0)), 100);
    }

    #[test]
    fn main_profile_must_be_an_active_human() {
        use darts_storage::PlayerRecord;
        let store = Store::open_in_memory().unwrap();
        assert_eq!(main_profile(&store), None);
        let add = |id: u128, kind, archived| {
            store
                .add_player(&PlayerRecord {
                    id: PlayerId(id),
                    name: format!("p{id}"),
                    kind,
                    created: Timestamp(0),
                    archived,
                })
                .unwrap();
        };
        add(1, PlayerKind::Human, false);
        add(2, PlayerKind::Bot { level: 60 }, false);
        add(3, PlayerKind::Human, true);
        set_main_profile(&store, PlayerId(1)).unwrap();
        assert_eq!(main_profile(&store), Some(PlayerId(1)));
        // Stored as the 32-digit hex string.
        let raw: String = store.setting(KEY_MAIN_PROFILE).unwrap().unwrap();
        assert_eq!(raw, format!("{:032x}", 1));
        set_main_profile(&store, PlayerId(2)).unwrap();
        assert_eq!(
            main_profile(&store),
            None,
            "a bot is never the main profile"
        );
        set_main_profile(&store, PlayerId(3)).unwrap();
        assert_eq!(main_profile(&store), None, "nor an archived player");
        set_main_profile(&store, PlayerId(9)).unwrap();
        assert_eq!(main_profile(&store), None, "nor a missing one");
    }

    #[test]
    fn summary_of_nothing_is_unknown() {
        let store = Store::open_in_memory().unwrap();
        let s = load_summary(&store, PlayerId(1), Timestamp(0));
        assert_eq!(
            s,
            ProfileSummary {
                recent_average: None,
                recent_matches: 0,
                form: vec![],
                best_checkout: None,
                level_average: None,
            }
        );
    }
}
