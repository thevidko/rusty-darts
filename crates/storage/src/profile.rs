//! Player profiles: one player's record and the complete event streams of
//! every match they took part in, as one versioned JSON file
//! (`*.dartsprofile.json`), for moving a player between computers.
//!
//! Statistics are not in the file: they are recomputed from the events, as
//! everywhere else. Importing merges by UUID and never changes the database
//! schema:
//!
//! - a player whose ID is known is reused as it is; a new one is added, with
//!   " (2)", " (3)"… after the name if an active human already has it;
//! - events are deduplicated by event ID: a match that is already stored
//!   gets only the events it lacks, and only if the stored ones are a prefix
//!   of the file's;
//! - every match in the file is replayed with `darts-core` before anything
//!   is written, and everything is written in one transaction, so a bad file
//!   changes nothing. Importing the same file twice changes nothing the
//!   second time.

use std::collections::HashSet;

use darts_core::event::{Event, EventKind, MatchId, PlayerId, PlayerKind, Timestamp};
use darts_core::x01::MatchState;
use serde::{Deserialize, Serialize};

use crate::{MAX_NAME_CHARS, MatchFilter, PlayerRecord, Store, StoreError, normalize_name};

/// The `format` field of a profile file.
pub const PROFILE_FORMAT: &str = "rusty-darts-profile";
/// The newest profile format version this app reads and the one it writes.
pub const PROFILE_VERSION: u32 = 1;
/// File name ending for profiles.
pub const PROFILE_EXTENSION: &str = "dartsprofile.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub format: String,
    pub format_version: u32,
    pub exported_at: Timestamp,
    /// The player the profile is of.
    pub player: PlayerId,
    /// That player first, then the saved players they played against.
    pub players: Vec<ProfilePlayer>,
    /// Oldest first.
    pub matches: Vec<ProfileMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilePlayer {
    pub id: PlayerId,
    pub name: String,
    pub kind: PlayerKind,
    pub created: Timestamp,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMatch {
    pub id: MatchId,
    /// Every event of the match in sequence order.
    pub events: Vec<Event>,
}

/// Why a profile cannot be read or imported. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error("this is not a Rusty Darts player profile")]
    NotAProfile,
    #[error(
        "this profile was made by a newer version of Rusty Darts (format {found}; this app reads \
         up to {supported}). Update the app to import it"
    )]
    TooNew { found: u32, supported: u32 },
    #[error("the profile file is damaged: {0}")]
    Damaged(String),
    #[error("match {id} in the profile is not valid: {reason}")]
    BadMatch { id: MatchId, reason: String },
    #[error("match {0} is stored here with different events; it was not imported")]
    Conflict(MatchId),
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Names as saved.
    pub players_added: Vec<String>,
    pub players_reused: Vec<String>,
    /// (name in the file, name saved) for added players whose name was taken.
    pub renamed: Vec<(String, String)>,
    pub matches_added: usize,
    /// Stored matches that got events they lacked.
    pub matches_extended: usize,
    /// Matches already stored in full.
    pub matches_skipped: usize,
}

impl ImportReport {
    /// True when the import wrote nothing.
    pub fn changed_nothing(&self) -> bool {
        self.players_added.is_empty() && self.matches_added == 0 && self.matches_extended == 0
    }
}

/// Reads a profile file's text. The format and version are checked before
/// the rest, so a newer file is refused with a clear message.
pub fn parse_profile(text: &str) -> Result<Profile, ProfileError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| ProfileError::Damaged(e.to_string()))?;
    if value.get("format").and_then(|f| f.as_str()) != Some(PROFILE_FORMAT) {
        return Err(ProfileError::NotAProfile);
    }
    let version = value
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| ProfileError::Damaged("no format_version".into()))?;
    if version > u64::from(PROFILE_VERSION) {
        return Err(ProfileError::TooNew {
            found: u32::try_from(version).unwrap_or(u32::MAX),
            supported: PROFILE_VERSION,
        });
    }
    serde_json::from_value(value).map_err(|e| ProfileError::Damaged(e.to_string()))
}

/// The profile as pretty-printed JSON.
pub fn profile_json(profile: &Profile) -> String {
    serde_json::to_string_pretty(profile).expect("a profile always serializes")
}

/// Checks one match of a file on its own: events belong to it, run from
/// seq 0 without gaps, start with `MatchStarted` and replay under the rules.
fn check_match(m: &ProfileMatch) -> Result<(), ProfileError> {
    let bad = |reason: String| ProfileError::BadMatch { id: m.id, reason };
    let first = m
        .events
        .first()
        .ok_or_else(|| bad("it has no events".into()))?;
    if !matches!(first.kind, EventKind::MatchStarted(_)) {
        return Err(bad("it does not begin with the start of the match".into()));
    }
    for (i, e) in m.events.iter().enumerate() {
        if e.match_id != m.id {
            return Err(bad(format!("event {} belongs to another match", e.id)));
        }
        if e.seq != i as u64 {
            return Err(bad(format!("event {} is out of sequence", e.id)));
        }
    }
    MatchState::replay(&m.events).map_err(|e| bad(format!("{e:?}")))?;
    Ok(())
}

/// `name`, or `name (2)`, `name (3)`… shortened to fit, whichever no active
/// human has.
fn free_name(tx: &rusqlite::Connection, name: &str) -> String {
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let room = MAX_NAME_CHARS - suffix.chars().count();
            let base: String = name.chars().take(room).collect();
            format!("{}{suffix}", base.trim_end())
        })
        .find(|candidate| Store::check_name_free(tx, candidate, None).is_ok())
        .expect("some suffix is free")
}

impl Store {
    /// The profile of a saved player: their record, every match they took
    /// part in (open ones too) and the saved players they met.
    pub fn export_profile(&self, player: PlayerId, now: Timestamp) -> anyhow::Result<Profile> {
        let me = self
            .player(player)?
            .ok_or(StoreError::UnknownPlayer(player))?;
        let streams = self.match_streams(&MatchFilter {
            player: Some(player),
            include_open: true,
            ..MatchFilter::default()
        })?;
        let mut players = vec![to_profile_player(&me)];
        let mut seen: HashSet<PlayerId> = HashSet::from([player]);
        let mut matches = Vec::with_capacity(streams.len());
        for events in streams {
            if let Some(EventKind::MatchStarted(config)) = events.first().map(|e| &e.kind) {
                for entry in &config.players {
                    if seen.insert(entry.id)
                        && let Some(rec) = self.player(entry.id)?
                    {
                        players.push(to_profile_player(&rec));
                    }
                }
            }
            matches.push(ProfileMatch {
                id: events[0].match_id,
                events,
            });
        }
        Ok(Profile {
            format: PROFILE_FORMAT.into(),
            format_version: PROFILE_VERSION,
            exported_at: now,
            player,
            players,
            matches,
        })
    }

    /// Merges a profile into this database (see the module docs). On any
    /// error nothing is written; the error is a [`ProfileError`] or a
    /// [`StoreError`] inside the `anyhow::Error`.
    pub fn import_profile(&self, profile: &Profile) -> anyhow::Result<ImportReport> {
        if profile.format != PROFILE_FORMAT {
            return Err(ProfileError::NotAProfile.into());
        }
        if profile.format_version > PROFILE_VERSION {
            return Err(ProfileError::TooNew {
                found: profile.format_version,
                supported: PROFILE_VERSION,
            }
            .into());
        }
        if !profile.players.iter().any(|p| p.id == profile.player) {
            return Err(ProfileError::Damaged("the profile's player is missing".into()).into());
        }
        for p in &profile.players {
            normalize_name(&p.name)
                .map_err(|_| ProfileError::Damaged(format!("player {} has no valid name", p.id)))?;
        }
        // Everything is checked before the first write.
        let mut plan = Vec::with_capacity(profile.matches.len());
        for m in &profile.matches {
            check_match(m)?;
            let local = self.match_events(m.id)?;
            let common = local.len().min(m.events.len());
            if local[..common]
                .iter()
                .zip(&m.events[..common])
                .any(|(a, b)| a.id != b.id)
            {
                return Err(ProfileError::Conflict(m.id).into());
            }
            plan.push((m, local.len()));
        }

        let mut report = ImportReport::default();
        let tx = self.tx()?;
        for p in &profile.players {
            if let Some(existing) = self.player(p.id)? {
                report.players_reused.push(existing.name);
                continue;
            }
            let name = normalize_name(&p.name)?;
            let mut saved = name.clone();
            if matches!(p.kind, PlayerKind::Human)
                && !p.archived
                && Self::check_name_free(&tx, &name, None).is_err()
            {
                saved = free_name(&tx, &name);
                report.renamed.push((name, saved.clone()));
            }
            Self::insert_player(
                &tx,
                &PlayerRecord {
                    id: p.id,
                    name: saved.clone(),
                    kind: p.kind,
                    created: p.created,
                    archived: p.archived,
                },
            )?;
            report.players_added.push(saved);
        }
        for (m, stored) in plan {
            if stored >= m.events.len() {
                report.matches_skipped += 1;
                continue;
            }
            for e in &m.events[stored..] {
                Self::append_in(&tx, e)?;
            }
            if stored == 0 {
                report.matches_added += 1;
            } else {
                report.matches_extended += 1;
            }
        }
        tx.commit()?;
        Ok(report)
    }
}

fn to_profile_player(p: &PlayerRecord) -> ProfilePlayer {
    ProfilePlayer {
        id: p.id,
        name: p.name.clone(),
        kind: p.kind,
        created: p.created,
        archived: p.archived,
    }
}
