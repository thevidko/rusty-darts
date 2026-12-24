//! SQLite storage. Match events are append-only; state and statistics are
//! recomputed from them by `darts-core`.
//!
//! # Durability
//!
//! The database runs in WAL mode with `synchronous = FULL`: every commit
//! syncs the write-ahead log, so an event that [`Store::append_event`]
//! returned `Ok` for survives a crash of the app and a power loss. Each
//! append is its own transaction. The cost (one fsync per visit) is
//! irrelevant at darts speed.
//!
//! # Schema versions
//!
//! `PRAGMA user_version` holds the number of applied [`MIGRATIONS`]. Opening
//! applies the missing ones in one transaction and refuses a database
//! written by a newer version of the app ([`StoreError::SchemaTooNew`]).
//!
//! Before migrating an existing file, [`Store::open`] writes a consistent
//! copy beside it (`VACUUM INTO`, which also covers what is still in the
//! WAL): `darts.db.bak-v<old version>-<UTC time>`, e.g.
//! `darts.db.bak-v1-20270105T183000Z`. The newest [`KEEP_BACKUPS`] are
//! kept. If the copy cannot be written, nothing is migrated and opening
//! fails ([`StoreError::BackupFailed`]).
//!
//! # What storage checks
//!
//! Storage checks only what it can cheaply: a match exists for non-start
//! events, `seq` is the next one, nothing follows `MatchEnded`, IDs are
//! unique. Rule validation is `darts-core`'s job: the app calls
//! `MatchState::check` (or `apply`) before appending.
//!
//! Errors that callers may want to react to are [`StoreError`] values inside
//! the `anyhow::Error`; use `err.downcast_ref::<StoreError>()`.

use std::path::{Path, PathBuf};

pub mod profile;

use darts_core::event::{
    Event, EventKind, Game, MatchConfig, MatchId, PlayerId, PlayerKind, Timestamp,
};
use darts_core::x01::MatchState;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

/// Directory name under the platform data folder.
pub use darts_paths::APP_DIR;

/// Longest allowed player name, in Unicode scalar values, after trimming.
pub const MAX_NAME_CHARS: usize = 40;

/// Schema migrations in order. Step `i` brings the schema from version `i`
/// to `i + 1`. Never edit a released step; append a new one.
pub const MIGRATIONS: &[&str] = &[
    // 1: initial schema.
    r#"
    CREATE TABLE players (
        id       TEXT PRIMARY KEY NOT NULL,   -- 32 hex digits
        name     TEXT NOT NULL,               -- trimmed, as entered
        name_key TEXT NOT NULL,               -- lowercased name, for uniqueness
        kind     TEXT NOT NULL,               -- serde JSON of PlayerKind
        human    INTEGER NOT NULL CHECK (human IN (0, 1)),
        created  INTEGER NOT NULL,            -- ms since epoch, UTC
        archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))
    ) STRICT;
    CREATE UNIQUE INDEX players_active_human_name
        ON players (name_key) WHERE archived = 0 AND human = 1;

    -- One row per MatchStarted: an index for listing and filters. The
    -- events table is the source of truth.
    CREATE TABLE matches (
        id          TEXT PRIMARY KEY NOT NULL,
        started     INTEGER NOT NULL,         -- timestamp of MatchStarted
        game        TEXT NOT NULL,            -- 'x01'
        start_score INTEGER NOT NULL,
        config      TEXT NOT NULL,            -- serde JSON of MatchConfig
        ended       INTEGER,                  -- timestamp of MatchEnded, NULL while open
        end_kind    TEXT                      -- 'completed' | 'abandoned'
    ) STRICT;
    CREATE INDEX matches_started ON matches (started);

    CREATE TABLE match_players (
        match_id  TEXT NOT NULL REFERENCES matches (id),
        position  INTEGER NOT NULL,
        player_id TEXT NOT NULL,              -- not a FK: guests need no players row
        name      TEXT NOT NULL,
        human     INTEGER NOT NULL CHECK (human IN (0, 1)),
        PRIMARY KEY (match_id, position)
    ) STRICT;
    CREATE INDEX match_players_player ON match_players (player_id);

    CREATE TABLE events (
        id        TEXT PRIMARY KEY NOT NULL,
        match_id  TEXT NOT NULL REFERENCES matches (id),
        seq       INTEGER NOT NULL CHECK (seq >= 0),
        timestamp INTEGER NOT NULL,
        version   INTEGER NOT NULL,
        kind      TEXT NOT NULL,              -- 'match_started', 'visit_recorded', ...
        payload   TEXT NOT NULL,              -- full serde JSON of the Event
        UNIQUE (match_id, seq)
    ) STRICT;
    CREATE TRIGGER events_no_update BEFORE UPDATE ON events
        BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
    CREATE TRIGGER events_no_delete BEFORE DELETE ON events
        BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

    CREATE TABLE settings (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL                   -- JSON
    ) STRICT;
    "#,
];

/// Schema version this code writes.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// How many pre-migration backups [`Store::open`] keeps.
pub const KEEP_BACKUPS: usize = 5;

/// Errors the app may want to tell apart.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error(
        "the database has schema version {found}, but this app only knows up to {supported}; \
         update the app"
    )]
    SchemaTooNew { found: u32, supported: u32 },
    #[error("player name must be 1–{MAX_NAME_CHARS} characters")]
    InvalidName,
    #[error("another active player is already called \"{0}\"")]
    DuplicateName(String),
    #[error("player {0} already exists")]
    DuplicatePlayer(PlayerId),
    #[error("unknown player {0}")]
    UnknownPlayer(PlayerId),
    #[error("unknown match {0}")]
    UnknownMatch(MatchId),
    #[error("match {0} already exists")]
    DuplicateMatch(MatchId),
    #[error("match {0} has already ended")]
    MatchClosed(MatchId),
    #[error("event out of sequence: expected seq {expected}, got {got}")]
    WrongSequence { expected: u64, got: u64 },
    #[error("event {0} already exists")]
    DuplicateEvent(darts_core::event::EventId),
    #[error(
        "could not back up the database to {path} before upgrading it ({message}); \
         nothing was changed"
    )]
    BackupFailed { path: String, message: String },
    #[error("setting key must not be empty")]
    EmptySettingKey,
}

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

/// A match without a `MatchEnded` event, for the home screen's list of
/// matches to continue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMatch {
    pub id: MatchId,
    pub started: Timestamp,
    /// Timestamp of the newest event: when it was last played.
    pub last_played: Timestamp,
    /// Player names in throwing order.
    pub players: Vec<String>,
    pub start_score: u16,
}

/// Selects matches for statistics. All conditions must hold; `None` means
/// "any".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchFilter {
    /// Started at or after this time.
    pub since: Option<Timestamp>,
    /// Started before this time.
    pub until: Option<Timestamp>,
    /// X01 starting score.
    pub start_score: Option<u16>,
    /// The player took part.
    pub player: Option<PlayerId>,
    /// `Some(true)`: at least one bot took part; `Some(false)`: humans only.
    pub with_bot: Option<bool>,
    /// Include matches without a `MatchEnded` event.
    pub include_open: bool,
}

/// A match selected by [`Store::matches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchSummary {
    pub id: MatchId,
    pub started: Timestamp,
    pub start_score: u16,
    pub closed: bool,
    /// Player IDs in throwing order.
    pub players: Vec<PlayerId>,
}

/// The `WHERE` clause of a [`MatchFilter`] over `matches m`, with
/// parameters from [`filter_params`].
const FILTER_WHERE: &str = "(?1 IS NULL OR m.started >= ?1)
    AND (?2 IS NULL OR m.started < ?2)
    AND (?3 IS NULL OR m.start_score = ?3)
    AND (?4 IS NULL OR EXISTS (SELECT 1 FROM match_players p
                               WHERE p.match_id = m.id AND p.player_id = ?4))
    AND (?5 IS NULL OR ?5 = EXISTS (SELECT 1 FROM match_players p
                                    WHERE p.match_id = m.id AND p.human = 0))
    AND (?6 OR m.ended IS NOT NULL)";

fn filter_params(f: &MatchFilter) -> Vec<Box<dyn rusqlite::ToSql>> {
    vec![
        Box::new(f.since.map(|t| t.0)),
        Box::new(f.until.map(|t| t.0)),
        Box::new(f.start_score),
        Box::new(f.player.map(|p| p.to_string())),
        Box::new(f.with_bot),
        Box::new(f.include_open),
    ]
}

/// The default database file: `darts.db` in the user data folder
/// (`$XDG_DATA_HOME/rusty-darts` on Linux, `%APPDATA%\rusty-darts` on
/// Windows; see [`darts_paths`]). [`Store::open`] creates the directory.
pub fn default_path() -> PathBuf {
    darts_paths::Layout::current().database()
}

/// Trims a player name and checks it: 1–[`MAX_NAME_CHARS`] characters, no
/// control characters. Any other Unicode is fine. The UI can call this to
/// validate as the user types.
pub fn normalize_name(name: &str) -> Result<String, StoreError> {
    let name = name.trim();
    let len = name.chars().count();
    if len == 0 || len > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(StoreError::InvalidName);
    }
    Ok(name.to_owned())
}

/// Key for case-insensitive uniqueness ("Jiří" and "JIŘÍ" clash).
fn name_key(name: &str) -> String {
    name.to_lowercase()
}

fn is_human(kind: &PlayerKind) -> bool {
    matches!(kind, PlayerKind::Human)
}

fn kind_tag(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::MatchStarted(_) => "match_started",
        EventKind::VisitRecorded(_) => "visit_recorded",
        EventKind::VisitVoided { .. } => "visit_voided",
        EventKind::MatchEnded(_) => "match_ended",
    }
}

fn parse_id<T: std::str::FromStr>(s: &str) -> rusqlite::Result<T> {
    s.parse().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, s.to_owned(), rusqlite::types::Type::Text)
    })
}

fn json_col<T: serde::de::DeserializeOwned>(idx: usize, s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn seq_to_sql(seq: u64) -> anyhow::Result<i64> {
    Ok(i64::try_from(seq)?)
}

/// The SQLite database. One per process; not `Sync`.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens (creating and migrating if needed) the database at `path`,
    /// creating its directory.
    ///
    /// An existing database with an older schema is backed up first (see
    /// the module docs).
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Self::open_with(path, MIGRATIONS, std::time::SystemTime::now())
    }

    fn open_with(
        path: &Path,
        migrations: &[&str],
        now: std::time::SystemTime,
    ) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            anyhow::bail!(
                "could not switch {} to WAL mode (got {mode})",
                path.display()
            );
        }
        let found: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if found > 0 && (found as usize) < migrations.len() {
            backup_before_migration(&conn, path, found, now)?;
        }
        Self::init_with(conn, migrations)
    }

    /// A private in-memory database, for tests.
    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        Self::init_with(conn, MIGRATIONS)
    }

    fn init_with(conn: Connection, migrations: &[&str]) -> anyhow::Result<Self> {
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut store = Self { conn };
        store.migrate(migrations)?;
        Ok(store)
    }

    fn migrate(&mut self, migrations: &[&str]) -> anyhow::Result<()> {
        let supported = migrations.len() as u32;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if found > supported {
            return Err(StoreError::SchemaTooNew { found, supported }.into());
        }
        for (i, step) in migrations.iter().enumerate().skip(found as usize) {
            tx.execute_batch(step)?;
            tx.pragma_update(None, "user_version", i as u32 + 1)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The schema version of the open database.
    pub fn schema_version(&self) -> anyhow::Result<u32> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    fn tx(&self) -> rusqlite::Result<Transaction<'_>> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
    }

    fn check_name_free(
        tx: &Connection,
        name: &str,
        except: Option<PlayerId>,
    ) -> anyhow::Result<()> {
        let clash: Option<String> = tx
            .query_row(
                "SELECT id FROM players
                 WHERE name_key = ?1 AND archived = 0 AND human = 1 AND id IS NOT ?2",
                params![name_key(name), except.map(|id| id.to_string())],
                |r| r.get(0),
            )
            .optional()?;
        if clash.is_some() {
            return Err(StoreError::DuplicateName(name.to_owned()).into());
        }
        Ok(())
    }

    /// Saves a new player. The name is trimmed and checked with
    /// [`normalize_name`]. Names are unique case-insensitively among active
    /// (non-archived) humans; bots and archived players may share names.
    pub fn add_player(&self, player: &PlayerRecord) -> anyhow::Result<()> {
        let tx = self.tx()?;
        Self::insert_player(&tx, player)?;
        tx.commit()?;
        Ok(())
    }

    /// `add_player` inside an open transaction.
    fn insert_player(tx: &Connection, player: &PlayerRecord) -> anyhow::Result<()> {
        let name = normalize_name(&player.name)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM players WHERE id = ?1)",
            [player.id.to_string()],
            |r| r.get(0),
        )?;
        if exists {
            return Err(StoreError::DuplicatePlayer(player.id).into());
        }
        let human = is_human(&player.kind);
        if human && !player.archived {
            Self::check_name_free(tx, &name, None)?;
        }
        tx.execute(
            "INSERT INTO players (id, name, name_key, kind, human, created, archived)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                player.id.to_string(),
                name,
                name_key(&name),
                serde_json::to_string(&player.kind)?,
                human,
                player.created.0,
                player.archived,
            ],
        )?;
        Ok(())
    }

    /// Saved players in the order they were created (then by ID).
    pub fn players(&self, include_archived: bool) -> anyhow::Result<Vec<PlayerRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, created, archived FROM players
             WHERE ?1 OR archived = 0
             ORDER BY created, id",
        )?;
        let rows = stmt.query_map([include_archived], Self::player_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One saved player, archived or not.
    pub fn player(&self, id: PlayerId) -> anyhow::Result<Option<PlayerRecord>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, name, kind, created, archived FROM players WHERE id = ?1",
                [id.to_string()],
                Self::player_row,
            )
            .optional()?)
    }

    fn player_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlayerRecord> {
        Ok(PlayerRecord {
            id: parse_id(&r.get::<_, String>(0)?)?,
            name: r.get(1)?,
            kind: json_col(2, &r.get::<_, String>(2)?)?,
            created: Timestamp(r.get(3)?),
            archived: r.get(4)?,
        })
    }

    /// Renames a player. Past matches keep the name they were played under
    /// (it is part of their `MatchStarted` event).
    pub fn rename_player(&self, id: PlayerId, name: &str) -> anyhow::Result<()> {
        let name = normalize_name(name)?;
        let tx = self.tx()?;
        let (human, archived): (bool, bool) = tx
            .query_row(
                "SELECT human, archived FROM players WHERE id = ?1",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::UnknownPlayer(id))?;
        if human && !archived {
            Self::check_name_free(&tx, &name, Some(id))?;
        }
        tx.execute(
            "UPDATE players SET name = ?2, name_key = ?3 WHERE id = ?1",
            params![id.to_string(), name, name_key(&name)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Archives or restores a player. Restoring fails with
    /// [`StoreError::DuplicateName`] if an active human took the name since.
    pub fn set_player_archived(&self, id: PlayerId, archived: bool) -> anyhow::Result<()> {
        let tx = self.tx()?;
        let (name, human): (String, bool) = tx
            .query_row(
                "SELECT name, human FROM players WHERE id = ?1",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::UnknownPlayer(id))?;
        if human && !archived {
            Self::check_name_free(&tx, &name, Some(id))?;
        }
        tx.execute(
            "UPDATE players SET archived = ?2 WHERE id = ?1",
            params![id.to_string(), archived],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Appends one event durably (committed before returning). Refuses a
    /// duplicate (match, seq) or event ID, a non-start event for an unknown
    /// match, a gap in `seq`, and anything after `MatchEnded`.
    ///
    /// Rules are not checked here: validate with `MatchState::check` first.
    pub fn append_event(&self, event: &Event) -> anyhow::Result<()> {
        let tx = self.tx()?;
        Self::append_in(&tx, event)?;
        tx.commit()?;
        Ok(())
    }

    /// `append_event` inside an open transaction.
    fn append_in(tx: &Connection, event: &Event) -> anyhow::Result<()> {
        let match_id = event.match_id.to_string();
        let dup: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM events WHERE id = ?1)",
            [event.id.to_string()],
            |r| r.get(0),
        )?;
        if dup {
            return Err(StoreError::DuplicateEvent(event.id).into());
        }

        if let EventKind::MatchStarted(config) = &event.kind {
            if event.seq != 0 {
                return Err(StoreError::WrongSequence {
                    expected: 0,
                    got: event.seq,
                }
                .into());
            }
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM matches WHERE id = ?1)",
                [&match_id],
                |r| r.get(0),
            )?;
            if exists {
                return Err(StoreError::DuplicateMatch(event.match_id).into());
            }
            Self::insert_match(tx, event, config)?;
        } else {
            let ended: Option<Option<i64>> = tx
                .query_row(
                    "SELECT ended FROM matches WHERE id = ?1",
                    [&match_id],
                    |r| r.get(0),
                )
                .optional()?;
            match ended {
                None => return Err(StoreError::UnknownMatch(event.match_id).into()),
                Some(Some(_)) => return Err(StoreError::MatchClosed(event.match_id).into()),
                Some(None) => {}
            }
            let last: i64 = tx.query_row(
                "SELECT MAX(seq) FROM events WHERE match_id = ?1",
                [&match_id],
                |r| r.get(0),
            )?;
            let expected = u64::try_from(last)? + 1;
            if event.seq != expected {
                return Err(StoreError::WrongSequence {
                    expected,
                    got: event.seq,
                }
                .into());
            }
            if let EventKind::MatchEnded(end) = &event.kind {
                let end_kind = serde_json::to_value(end)?;
                tx.execute(
                    "UPDATE matches SET ended = ?2, end_kind = ?3 WHERE id = ?1",
                    params![match_id, event.timestamp.0, end_kind.as_str()],
                )?;
            }
        }

        tx.execute(
            "INSERT INTO events (id, match_id, seq, timestamp, version, kind, payload)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                event.id.to_string(),
                match_id,
                seq_to_sql(event.seq)?,
                event.timestamp.0,
                event.version,
                kind_tag(&event.kind),
                serde_json::to_string(event)?,
            ],
        )?;
        Ok(())
    }

    fn insert_match(tx: &Connection, event: &Event, config: &MatchConfig) -> anyhow::Result<()> {
        let (game, start_score) = match config.game {
            Game::X01 { start } => ("x01", start),
        };
        let match_id = event.match_id.to_string();
        tx.execute(
            "INSERT INTO matches (id, started, game, start_score, config)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                match_id,
                event.timestamp.0,
                game,
                start_score,
                serde_json::to_string(config)?,
            ],
        )?;
        let mut stmt = tx.prepare(
            "INSERT INTO match_players (match_id, position, player_id, name, human)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (i, p) in config.players.iter().enumerate() {
            stmt.execute(params![
                match_id,
                i64::try_from(i)?,
                p.id.to_string(),
                p.name,
                is_human(&p.kind),
            ])?;
        }
        Ok(())
    }

    /// All events of a match in sequence order. Empty for an unknown match.
    pub fn match_events(&self, id: MatchId) -> anyhow::Result<Vec<Event>> {
        let mut stmt = self
            .conn
            .prepare("SELECT payload FROM events WHERE match_id = ?1 ORDER BY seq")?;
        let rows = stmt.query_map([id.to_string()], |r| json_col(0, &r.get::<_, String>(0)?))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The most recently started match without a `MatchEnded` event, if
    /// any: the one to offer as "Continue match" after a crash.
    pub fn unfinished_match(&self) -> anyhow::Result<Option<MatchId>> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM matches WHERE ended IS NULL
                 ORDER BY started DESC, rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.map(|s| parse_id(&s)).transpose()?)
    }

    /// Every match without a `MatchEnded` event, the most recently played
    /// first (ties: the later start first). Matches that were won but whose
    /// summary was never left are included: continuing one shows its
    /// summary.
    pub fn unfinished_matches(&self) -> anyhow::Result<Vec<OpenMatch>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.started, m.start_score,
                    (SELECT MAX(e.timestamp) FROM events e WHERE e.match_id = m.id)
             FROM matches m WHERE m.ended IS NULL
             ORDER BY 4 DESC, m.started DESC, m.rowid DESC",
        )?;
        let heads = stmt
            .query_map([], |r| {
                Ok((
                    parse_id::<MatchId>(&r.get::<_, String>(0)?)?,
                    Timestamp(r.get(1)?),
                    r.get::<_, u16>(2)?,
                    Timestamp(r.get(3)?),
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut names = self
            .conn
            .prepare("SELECT name FROM match_players WHERE match_id = ?1 ORDER BY position")?;
        let mut out = Vec::with_capacity(heads.len());
        for (id, started, start_score, last_played) in heads {
            let players = names
                .query_map([id.to_string()], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            out.push(OpenMatch {
                id,
                started,
                last_played,
                players,
                start_score,
            });
        }
        Ok(out)
    }

    /// Recent matches, newest first.
    ///
    /// The winner is derived by replaying each listed match with
    /// `darts-core` (cheap for a short list, and never out of sync). A match
    /// whose events no longer replay shows no winner.
    pub fn recent_matches(&self, limit: usize) -> anyhow::Result<Vec<MatchRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, started, start_score, ended IS NOT NULL FROM matches
             ORDER BY started DESC, rowid DESC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let heads = stmt
            .query_map([limit], |r| {
                Ok((
                    parse_id::<MatchId>(&r.get::<_, String>(0)?)?,
                    Timestamp(r.get(1)?),
                    r.get::<_, u16>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut names = self
            .conn
            .prepare("SELECT name FROM match_players WHERE match_id = ?1 ORDER BY position")?;
        let mut out = Vec::with_capacity(heads.len());
        for (id, started, start_score, closed) in heads {
            let players = names
                .query_map([id.to_string()], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            let winner = MatchState::replay(&self.match_events(id)?)
                .ok()
                .and_then(|s| s.winner());
            out.push(MatchRow {
                id,
                started,
                players,
                winner,
                closed,
                start_score,
            });
        }
        Ok(out)
    }

    /// Matches selected by `filter`, oldest first, for statistics.
    pub fn matches(&self, filter: &MatchFilter) -> anyhow::Result<Vec<MatchSummary>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT m.id, m.started, m.start_score, m.ended IS NOT NULL FROM matches m
             WHERE {FILTER_WHERE}
             ORDER BY m.started, m.rowid"
        ))?;
        let heads = stmt
            .query_map(rusqlite::params_from_iter(filter_params(filter)), |r| {
                Ok((
                    parse_id::<MatchId>(&r.get::<_, String>(0)?)?,
                    Timestamp(r.get(1)?),
                    r.get::<_, u16>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut ids = self
            .conn
            .prepare("SELECT player_id FROM match_players WHERE match_id = ?1 ORDER BY position")?;
        let mut out = Vec::with_capacity(heads.len());
        for (id, started, start_score, closed) in heads {
            let players = ids
                .query_map([id.to_string()], |r| parse_id(&r.get::<_, String>(0)?))?
                .collect::<Result<Vec<PlayerId>, _>>()?;
            out.push(MatchSummary {
                id,
                started,
                start_score,
                closed,
                players,
            });
        }
        Ok(out)
    }

    /// The complete event streams of the matches selected by `filter`,
    /// oldest match first, each in sequence order. One query, for
    /// statistics and profile export.
    pub fn match_streams(&self, filter: &MatchFilter) -> anyhow::Result<Vec<Vec<Event>>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.match_id, e.payload FROM matches m JOIN events e ON e.match_id = m.id
             WHERE {FILTER_WHERE}
             ORDER BY m.started, m.rowid, e.seq"
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(filter_params(filter)))?;
        let mut out: Vec<Vec<Event>> = Vec::new();
        let mut current: Option<String> = None;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let event: Event = json_col(1, &r.get::<_, String>(1)?)?;
            if current.as_deref() != Some(id.as_str()) {
                out.push(Vec::new());
                current = Some(id);
            }
            out.last_mut().expect("pushed above").push(event);
        }
        Ok(out)
    }

    /// IDs of every match the player took part in, oldest first, open ones
    /// included.
    pub fn matches_for_player(&self, player: PlayerId) -> anyhow::Result<Vec<MatchId>> {
        Ok(self
            .matches(&MatchFilter {
                player: Some(player),
                include_open: true,
                ..MatchFilter::default()
            })?
            .into_iter()
            .map(|m| m.id)
            .collect())
    }

    /// Reads a setting stored as JSON.
    pub fn setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> anyhow::Result<Option<T>> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    /// Writes a setting as JSON, replacing any earlier value.
    pub fn set_setting<T: serde::Serialize>(&self, key: &str, value: &T) -> anyhow::Result<()> {
        if key.is_empty() {
            return Err(StoreError::EmptySettingKey.into());
        }
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}

/// Writes `<db>.bak-v<version>-<time>` with `VACUUM INTO` (a consistent
/// snapshot that includes the WAL) and keeps the newest [`KEEP_BACKUPS`].
fn backup_before_migration(
    conn: &Connection,
    db: &Path,
    version: u32,
    now: std::time::SystemTime,
) -> anyhow::Result<PathBuf> {
    let prefix = backup_prefix(db);
    let mut target = db.with_file_name(format!("{prefix}{version}-{}", utc_stamp(now)));
    // Two upgrades within a second (tests, or a crash loop): never overwrite.
    let mut n = 1;
    while target.exists() {
        target = db.with_file_name(format!("{prefix}{version}-{}-{n}", utc_stamp(now)));
        n += 1;
    }
    let failed = |message: String| StoreError::BackupFailed {
        path: target.display().to_string(),
        message,
    };
    let target_str = target
        .to_str()
        .ok_or_else(|| failed("the path is not valid UTF-8".into()))?;
    if let Err(e) = conn.execute("VACUUM INTO ?1", [target_str]) {
        let _ = std::fs::remove_file(&target);
        return Err(failed(e.to_string()).into());
    }
    prune_backups(db, KEEP_BACKUPS);
    Ok(target)
}

/// `darts.db.bak-v`: backups are this prefix, the old version, `-`, a time.
fn backup_prefix(db: &Path) -> String {
    format!(
        "{}.bak-v",
        db.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// The pre-migration backups of `db`, oldest first.
pub fn backups(db: &Path) -> Vec<PathBuf> {
    let prefix = backup_prefix(db);
    let dir = db
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let rest = name.strip_prefix(&prefix)?;
            // "<version>-<stamp>[-n]": sort by the stamp, then n.
            let (_, stamp) = rest.split_once('-')?;
            Some((stamp.to_owned(), e.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

fn prune_backups(db: &Path, keep: usize) {
    let all = backups(db);
    let excess = all.len().saturating_sub(keep);
    for old in &all[..excess] {
        let _ = std::fs::remove_file(old);
    }
}

/// `20270105T183000Z` (UTC, sorts chronologically).
fn utc_stamp(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests;
