//! SQLite storage. Match events are append-only; state and statistics are
//! recomputed from them by `darts-core`.
//!
//! TODO(storage agent): implement. The signatures below are the contract the
//! app codes against; extend, but do not change them without saying so.

use std::path::Path;

use darts_core::event::{Event, MatchId, PlayerId, PlayerKind, Timestamp};

/// A saved player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerRecord {
    pub id: PlayerId,
    pub name: String,
    pub kind: PlayerKind,
    pub created: Timestamp,
    /// Hidden from pickers but kept for statistics.
    pub archived: bool,
}

/// One line in the recent matches list.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchRow {
    pub id: MatchId,
    pub started: Timestamp,
    /// Player names in throwing order.
    pub players: Vec<String>,
    /// Index of the winner, if the match was won.
    pub winner: Option<usize>,
    /// True once a `MatchEnded` event exists.
    pub closed: bool,
    pub start_score: u16,
}

pub struct Store {}

impl Store {
    /// Opens (creating and migrating if needed) the database at `path`.
    pub fn open(_path: &Path) -> anyhow::Result<Self> {
        anyhow::bail!("not implemented")
    }

    /// A private in-memory database, for tests.
    pub fn open_in_memory() -> anyhow::Result<Self> {
        anyhow::bail!("not implemented")
    }

    pub fn add_player(&self, _player: &PlayerRecord) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }

    pub fn players(&self, _include_archived: bool) -> anyhow::Result<Vec<PlayerRecord>> {
        anyhow::bail!("not implemented")
    }

    pub fn rename_player(&self, _id: PlayerId, _name: &str) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }

    pub fn set_player_archived(&self, _id: PlayerId, _archived: bool) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }

    /// Appends one event durably (committed before returning). Refuses a
    /// duplicate (match, seq) or event ID.
    pub fn append_event(&self, _event: &Event) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }

    /// All events of a match in sequence order.
    pub fn match_events(&self, _id: MatchId) -> anyhow::Result<Vec<Event>> {
        anyhow::bail!("not implemented")
    }

    /// The most recently started match without a `MatchEnded` event, if
    /// any: the one to offer as "Continue match" after a crash.
    pub fn unfinished_match(&self) -> anyhow::Result<Option<MatchId>> {
        anyhow::bail!("not implemented")
    }

    /// Recent matches, newest first.
    pub fn recent_matches(&self, _limit: usize) -> anyhow::Result<Vec<MatchRow>> {
        anyhow::bail!("not implemented")
    }

    /// Reads a setting stored as JSON.
    pub fn setting<T: serde::de::DeserializeOwned>(&self, _key: &str) -> anyhow::Result<Option<T>> {
        anyhow::bail!("not implemented")
    }

    /// Writes a setting as JSON.
    pub fn set_setting<T: serde::Serialize>(&self, _key: &str, _value: &T) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }
}
