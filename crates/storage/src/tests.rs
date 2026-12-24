use super::*;
use darts_core::event::{
    EventId, FORMAT_VERSION, InputSource, MatchEnd, MatchFormat, PlayerEntry, Visit,
};

/// A unique database path under the system temp dir; removed on drop.
struct TempDb {
    dir: PathBuf,
}

impl TempDb {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "darts-storage-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Self { dir }
    }

    /// Inside a not-yet-existing subdirectory, so `open` must create it.
    fn path(&self) -> PathBuf {
        self.dir.join("nested").join("darts.db")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn human(id: u128, name: &str) -> PlayerRecord {
    PlayerRecord {
        id: PlayerId(id),
        name: name.to_owned(),
        kind: PlayerKind::Human,
        created: Timestamp(1_000 + id as i64),
        archived: false,
    }
}

fn bot(id: u128, name: &str, level: u8) -> PlayerRecord {
    PlayerRecord {
        kind: PlayerKind::Bot { level },
        ..human(id, name)
    }
}

fn store_err(e: &anyhow::Error) -> &StoreError {
    e.downcast_ref::<StoreError>()
        .unwrap_or_else(|| panic!("not a StoreError: {e:#}"))
}

/// Builds valid events for one match, checked with core before use.
struct Script {
    match_id: MatchId,
    state: MatchState,
    events: Vec<Event>,
}

impl Script {
    fn new(match_id: u128, started: i64, start: u16, players: &[(u128, &str, PlayerKind)]) -> Self {
        let config = MatchConfig {
            game: Game::X01 { start },
            players: players
                .iter()
                .map(|&(id, name, kind)| PlayerEntry {
                    id: PlayerId(id),
                    name: name.to_owned(),
                    kind,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: 1,
                sets_to_win: None,
            },
            first_player: 0,
        };
        let first = Event {
            id: EventId(match_id << 32),
            match_id: MatchId(match_id),
            seq: 0,
            timestamp: Timestamp(started),
            version: FORMAT_VERSION,
            kind: EventKind::MatchStarted(config),
        };
        Self {
            match_id: MatchId(match_id),
            state: MatchState::start(&first).expect("valid start"),
            events: vec![first],
        }
    }

    fn next(&self, kind: EventKind) -> Event {
        let seq = self.events.len() as u64;
        Event {
            id: EventId((self.match_id.0 << 32) + u128::from(seq)),
            match_id: self.match_id,
            seq,
            timestamp: Timestamp(self.events[0].timestamp.0 + seq as i64 * 1000),
            version: FORMAT_VERSION,
            kind,
        }
    }

    fn push(&mut self, kind: EventKind) -> Event {
        let e = self.next(kind);
        self.state.apply(&e).expect("valid event");
        self.events.push(e.clone());
        e
    }

    fn visit(&mut self, points: u16, darts: u8) -> Event {
        let player = self.state.current_player().expect("running");
        self.push(EventKind::VisitRecorded(Visit {
            player,
            points: Some(points),
            darts_thrown: darts,
            bust: false,
            darts: None,
            darts_at_double: None,
            source: Some(InputSource::Keyboard),
        }))
    }

    /// 301, P0 wins in three visits; not closed.
    fn won(match_id: u128, started: i64) -> Self {
        let mut s = Self::new(
            match_id,
            started,
            301,
            &[
                (1, "Jiří", PlayerKind::Human),
                (2, "Bot 60", PlayerKind::Bot { level: 60 }),
            ],
        );
        s.visit(100, 3);
        s.visit(60, 3);
        s.visit(100, 3);
        s.visit(60, 3);
        s.visit(101, 2);
        s
    }

    fn append_all(&self, store: &Store) {
        for e in &self.events {
            store.append_event(e).expect("append");
        }
    }
}

// --- opening and migrations ---

#[test]
fn migrates_empty_database_and_reopens_idempotently() {
    let tmp = TempDb::new("migrate");
    {
        let store = Store::open(&tmp.path()).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        store.add_player(&human(1, "Anna")).unwrap();
    }
    for _ in 0..2 {
        let store = Store::open(&tmp.path()).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.players(true).unwrap().len(), 1);
    }
}

#[test]
fn in_memory_is_migrated() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn file_database_uses_wal_full_sync_and_foreign_keys() {
    let tmp = TempDb::new("pragmas");
    let store = Store::open(&tmp.path()).unwrap();
    let c = &store.conn;
    let mode: String = c
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    let sync: i64 = c
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    let fk: bool = c
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(sync, 2, "FULL");
    assert!(fk);
}

#[test]
fn refuses_newer_schema() {
    let tmp = TempDb::new("newer");
    drop(Store::open(&tmp.path()).unwrap());
    {
        let conn = Connection::open(tmp.path()).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let err = Store::open(&tmp.path()).err().expect("must refuse");
    assert_eq!(
        store_err(&err),
        &StoreError::SchemaTooNew {
            found: SCHEMA_VERSION + 1,
            supported: SCHEMA_VERSION
        }
    );
    assert!(err.to_string().contains("update the app"), "{err}");
}

#[test]
fn default_path_is_in_the_data_folder() {
    // The rules themselves are tested in darts-paths.
    assert!(default_path().ends_with("rusty-darts/darts.db"));
}

// --- players ---

#[test]
fn add_and_list_players_with_czech_names() {
    let store = Store::open_in_memory().unwrap();
    store.add_player(&human(2, "  Řehoř Žluťoučký  ")).unwrap();
    store.add_player(&human(1, "Jiří")).unwrap();
    store.add_player(&bot(3, "Bot 60", 60)).unwrap();
    let players = store.players(false).unwrap();
    let names: Vec<_> = players.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["Jiří", "Řehoř Žluťoučký", "Bot 60"],
        "created order, trimmed"
    );
    assert_eq!(players[2].kind, PlayerKind::Bot { level: 60 });
    assert_eq!(players[0].created, Timestamp(1_001));
    assert_eq!(store.player(PlayerId(1)).unwrap(), Some(human(1, "Jiří")));
    assert_eq!(store.player(PlayerId(99)).unwrap(), None);
}

#[test]
fn name_validation() {
    assert_eq!(normalize_name("  Šárka "), Ok("Šárka".to_owned()));
    assert_eq!(normalize_name("   "), Err(StoreError::InvalidName));
    assert_eq!(normalize_name("a\tb"), Err(StoreError::InvalidName));
    // 40 two-byte characters are fine; 41 are not.
    assert!(normalize_name(&"ř".repeat(40)).is_ok());
    assert_eq!(
        normalize_name(&"ř".repeat(41)),
        Err(StoreError::InvalidName)
    );

    let store = Store::open_in_memory().unwrap();
    let err = store.add_player(&human(1, "")).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::InvalidName);
    store.add_player(&human(2, "Ok")).unwrap();
    let err = store
        .rename_player(PlayerId(2), &"x".repeat(41))
        .unwrap_err();
    assert_eq!(store_err(&err), &StoreError::InvalidName);
}

#[test]
fn active_human_names_are_unique_case_insensitively() {
    let store = Store::open_in_memory().unwrap();
    store.add_player(&human(1, "Jiří")).unwrap();
    let err = store.add_player(&human(2, "JIŘÍ")).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicateName("JIŘÍ".into()));
    // Bots may share a name, with each other and with humans.
    store.add_player(&bot(3, "jiří", 45)).unwrap();
    store.add_player(&bot(4, "jiří", 45)).unwrap();
    // An archived player frees the name.
    store.set_player_archived(PlayerId(1), true).unwrap();
    store.add_player(&human(5, "Jiří")).unwrap();
    // ...and cannot be restored while it is taken.
    let err = store.set_player_archived(PlayerId(1), false).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicateName("Jiří".into()));
    // Adding an already archived duplicate is fine.
    store
        .add_player(&PlayerRecord {
            archived: true,
            ..human(6, "jiří")
        })
        .unwrap();
}

#[test]
fn duplicate_player_id_is_refused() {
    let store = Store::open_in_memory().unwrap();
    store.add_player(&human(1, "A")).unwrap();
    let err = store.add_player(&human(1, "B")).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicatePlayer(PlayerId(1)));
}

#[test]
fn rename_player() {
    let store = Store::open_in_memory().unwrap();
    store.add_player(&human(1, "Anna")).unwrap();
    store.add_player(&human(2, "Bára")).unwrap();
    store.rename_player(PlayerId(1), " Anička ").unwrap();
    // Changing only the case of your own name is fine.
    store.rename_player(PlayerId(2), "BÁRA").unwrap();
    let err = store.rename_player(PlayerId(1), "bára").unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicateName("bára".into()));
    let err = store.rename_player(PlayerId(9), "X").unwrap_err();
    assert_eq!(store_err(&err), &StoreError::UnknownPlayer(PlayerId(9)));
    let names: Vec<_> = store
        .players(false)
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["Anička", "BÁRA"]);
}

#[test]
fn archive_and_restore() {
    let store = Store::open_in_memory().unwrap();
    store.add_player(&human(1, "Anna")).unwrap();
    store.add_player(&human(2, "Bára")).unwrap();
    store.set_player_archived(PlayerId(1), true).unwrap();
    assert_eq!(store.players(false).unwrap().len(), 1);
    let all = store.players(true).unwrap();
    assert_eq!(all.len(), 2);
    assert!(all[0].archived);
    store.set_player_archived(PlayerId(1), false).unwrap();
    assert_eq!(store.players(false).unwrap().len(), 2);
    let err = store.set_player_archived(PlayerId(9), true).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::UnknownPlayer(PlayerId(9)));
}

// --- events ---

#[test]
fn append_and_read_events_in_order() {
    let store = Store::open_in_memory().unwrap();
    let s = Script::won(1, 10_000);
    s.append_all(&store);
    assert_eq!(store.match_events(MatchId(1)).unwrap(), s.events);
    assert_eq!(store.match_events(MatchId(2)).unwrap(), vec![]);
}

#[test]
fn unknown_stays_unknown() {
    let store = Store::open_in_memory().unwrap();
    let mut s = Script::new(1, 0, 501, &[(1, "A", PlayerKind::Human)]);
    s.visit(60, 3);
    s.append_all(&store);
    let back = store.match_events(MatchId(1)).unwrap();
    let EventKind::VisitRecorded(v) = &back[1].kind else {
        panic!("visit expected")
    };
    assert_eq!(v.darts_at_double, None);
    assert_eq!(v.darts, None);
}

#[test]
fn duplicate_seq_and_event_id_are_refused() {
    let store = Store::open_in_memory().unwrap();
    let mut s = Script::new(1, 0, 501, &[(1, "A", PlayerKind::Human)]);
    s.visit(60, 3);
    s.append_all(&store);

    // Same seq, new ID.
    let mut again = s.events[1].clone();
    again.id = EventId(999);
    let err = store.append_event(&again).unwrap_err();
    assert_eq!(
        store_err(&err),
        &StoreError::WrongSequence {
            expected: 2,
            got: 1
        }
    );
    // Same ID, next seq.
    let mut same_id = s.next(EventKind::MatchEnded(MatchEnd::Abandoned));
    same_id.id = s.events[1].id;
    let err = store.append_event(&same_id).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicateEvent(s.events[1].id));
    // A gap.
    let mut gap = s.next(EventKind::MatchEnded(MatchEnd::Abandoned));
    gap.seq = 5;
    let err = store.append_event(&gap).unwrap_err();
    assert_eq!(
        store_err(&err),
        &StoreError::WrongSequence {
            expected: 2,
            got: 5
        }
    );
    // Starting the same match twice.
    let mut restart = s.events[0].clone();
    restart.id = EventId(1234);
    let err = store.append_event(&restart).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::DuplicateMatch(MatchId(1)));
    // Nothing was written by the refusals.
    assert_eq!(store.match_events(MatchId(1)).unwrap(), s.events);
}

#[test]
fn non_start_event_needs_a_match_and_start_needs_seq_zero() {
    let store = Store::open_in_memory().unwrap();
    let mut s = Script::new(1, 0, 501, &[(1, "A", PlayerKind::Human)]);
    let visit = s.visit(60, 3);
    let err = store.append_event(&visit).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::UnknownMatch(MatchId(1)));

    let mut start = s.events[0].clone();
    start.seq = 1;
    let err = store.append_event(&start).unwrap_err();
    assert_eq!(
        store_err(&err),
        &StoreError::WrongSequence {
            expected: 0,
            got: 1
        }
    );
}

#[test]
fn nothing_after_match_ended() {
    let store = Store::open_in_memory().unwrap();
    let mut s = Script::new(1, 0, 501, &[(1, "A", PlayerKind::Human)]);
    s.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    s.append_all(&store);
    let late = s.next(EventKind::MatchEnded(MatchEnd::Abandoned));
    let err = store.append_event(&late).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::MatchClosed(MatchId(1)));
}

#[test]
fn events_cannot_be_updated_or_deleted_even_with_raw_sql() {
    let store = Store::open_in_memory().unwrap();
    Script::won(1, 0).append_all(&store);
    assert!(store.conn.execute("DELETE FROM events", []).is_err());
    assert!(
        store
            .conn
            .execute("UPDATE events SET seq = seq + 100", [])
            .is_err()
    );
    assert_eq!(store.match_events(MatchId(1)).unwrap().len(), 6);
}

#[test]
fn voided_visits_are_stored_as_events() {
    let store = Store::open_in_memory().unwrap();
    let mut s = Script::new(1, 0, 501, &[(1, "A", PlayerKind::Human)]);
    let v = s.visit(26, 3);
    s.push(EventKind::VisitVoided { visit: v.id });
    s.visit(60, 3);
    s.append_all(&store);
    let replayed = MatchState::replay(&store.match_events(MatchId(1)).unwrap()).unwrap();
    assert_eq!(replayed, s.state);
    assert_eq!(replayed.remaining(0), 441);
}

// --- crash resume ---

#[test]
fn resumes_after_crash() {
    let tmp = TempDb::new("crash");
    let mut s = Script::new(
        7,
        50_000,
        501,
        &[
            (1, "Jiří", PlayerKind::Human),
            (2, "Šimon", PlayerKind::Human),
        ],
    );
    s.visit(100, 3);
    s.visit(140, 3);
    s.visit(45, 3);
    {
        let store = Store::open(&tmp.path()).unwrap();
        // A finished match before it, which must not be offered.
        let mut done = Script::won(6, 40_000);
        done.push(EventKind::MatchEnded(MatchEnd::Completed));
        done.append_all(&store);
        s.append_all(&store);
        // Crash: the connection is never closed, the WAL never checkpointed.
        std::mem::forget(store);
    }
    let store = Store::open(&tmp.path()).unwrap();
    let id = store.unfinished_match().unwrap().expect("open match");
    assert_eq!(id, MatchId(7));
    let state = MatchState::replay(&store.match_events(id).unwrap()).unwrap();
    assert_eq!(state, s.state);
    assert_eq!(state.remaining(0), 356);
    assert_eq!(state.current_player(), Some(1));
    // Play continues on the reopened store.
    s.visit(60, 3);
    store.append_event(s.events.last().unwrap()).unwrap();
    assert_eq!(store.match_events(id).unwrap(), s.events);
}

// --- listing ---

#[test]
fn unfinished_match_is_the_newest_open_one() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.unfinished_match().unwrap(), None);
    Script::new(1, 100, 501, &[(1, "A", PlayerKind::Human)]).append_all(&store);
    Script::new(2, 300, 501, &[(1, "A", PlayerKind::Human)]).append_all(&store);
    Script::new(3, 200, 501, &[(1, "A", PlayerKind::Human)]).append_all(&store);
    assert_eq!(store.unfinished_match().unwrap(), Some(MatchId(2)));
    let mut s = Script::new(4, 400, 501, &[(1, "A", PlayerKind::Human)]);
    s.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    s.append_all(&store);
    assert_eq!(store.unfinished_match().unwrap(), Some(MatchId(2)));
}

#[test]
fn unfinished_matches_most_recently_played_first() {
    let store = Store::open_in_memory().unwrap();
    assert!(store.unfinished_matches().unwrap().is_empty());
    let two = [
        (1, "Jiří", PlayerKind::Human),
        (2, "Žofie", PlayerKind::Human),
    ];
    // Started first but played last.
    let mut a = Script::new(1, 10_000, 501, &two);
    a.visit(60, 3);
    a.visit(100, 3);
    a.visit(45, 3);
    a.append_all(&store);
    // Started later, one visit.
    let mut b = Script::new(2, 11_000, 301, &two);
    b.visit(81, 3);
    b.append_all(&store);
    // Closed matches are not listed.
    let mut c = Script::new(3, 20_000, 501, &two);
    c.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    c.append_all(&store);
    let mut d = Script::won(4, 30_000);
    d.push(EventKind::MatchEnded(MatchEnd::Completed));
    d.append_all(&store);
    // Won, summary never left: still open.
    Script::won(5, 0).append_all(&store);

    let rows = store.unfinished_matches().unwrap();
    let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [MatchId(1), MatchId(2), MatchId(5)]);
    assert_eq!(
        rows[1],
        OpenMatch {
            id: MatchId(2),
            started: Timestamp(11_000),
            last_played: Timestamp(12_000),
            players: vec!["Jiří".into(), "Žofie".into()],
            start_score: 301,
        }
    );
    assert_eq!(rows[0].last_played, Timestamp(13_000));
    assert_eq!(rows[2].last_played, Timestamp(5_000));
    // The single-match query still picks the newest started open match.
    assert_eq!(store.unfinished_match().unwrap(), Some(MatchId(2)));
}

#[test]
fn two_unfinished_matches_survive_a_crash() {
    let tmp = TempDb::new("crash-two");
    let two = [
        (1, "Jiří", PlayerKind::Human),
        (2, "Šimon", PlayerKind::Human),
    ];
    let mut a = Script::new(10, 1_000, 501, &two);
    a.visit(100, 3);
    a.visit(140, 3);
    let mut b = Script::new(11, 9_000, 301, &two);
    b.visit(60, 3);
    {
        let store = Store::open(&tmp.path()).unwrap();
        a.append_all(&store);
        b.append_all(&store);
        std::mem::forget(store);
    }
    let store = Store::open(&tmp.path()).unwrap();
    let rows = store.unfinished_matches().unwrap();
    assert_eq!(
        rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        [MatchId(11), MatchId(10)]
    );
    for (id, script) in [(MatchId(10), &a), (MatchId(11), &b)] {
        let state = MatchState::replay(&store.match_events(id).unwrap()).unwrap();
        assert_eq!(state, script.state);
    }
    // Discarding one ends it as abandoned; its events stay.
    let end = b.next(EventKind::MatchEnded(MatchEnd::Abandoned));
    store.append_event(&end).unwrap();
    assert_eq!(
        store
            .unfinished_matches()
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        [MatchId(10)]
    );
    assert_eq!(store.match_events(MatchId(11)).unwrap().len(), 3);
}

#[test]
fn recent_matches_newest_first_with_winner() {
    let store = Store::open_in_memory().unwrap();
    assert!(store.recent_matches(10).unwrap().is_empty());
    let mut won = Script::won(1, 100);
    won.push(EventKind::MatchEnded(MatchEnd::Completed));
    won.append_all(&store);
    Script::won(2, 300).append_all(&store); // won, summary not left yet
    let mut quit = Script::new(
        3,
        200,
        701,
        &[
            (1, "Jiří", PlayerKind::Human),
            (5, "Žofie", PlayerKind::Human),
        ],
    );
    quit.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    quit.append_all(&store);

    let rows = store.recent_matches(10).unwrap();
    let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [MatchId(2), MatchId(3), MatchId(1)]);
    assert_eq!(
        rows[0],
        MatchRow {
            id: MatchId(2),
            started: Timestamp(300),
            players: vec!["Jiří".into(), "Bot 60".into()],
            winner: Some(0),
            closed: false,
            start_score: 301,
        }
    );
    assert_eq!(rows[1].winner, None);
    assert!(rows[1].closed);
    assert_eq!(rows[1].start_score, 701);
    assert_eq!(rows[1].players, ["Jiří", "Žofie"]);
    assert!(rows[2].closed);
    assert_eq!(rows[2].winner, Some(0));
    assert_eq!(store.recent_matches(1).unwrap().len(), 1);
    assert!(store.recent_matches(0).unwrap().is_empty());
}

#[test]
fn match_filters() {
    let store = Store::open_in_memory().unwrap();
    let a = (1, "A", PlayerKind::Human);
    let b = (2, "B", PlayerKind::Human);
    let bot = (3, "Bot", PlayerKind::Bot { level: 45 });
    let closed = |id: u128, t: i64, start: u16, players: &[(u128, &str, PlayerKind)]| {
        let mut s = Script::new(id, t, start, players);
        s.push(EventKind::MatchEnded(MatchEnd::Abandoned));
        s.append_all(&store);
    };
    closed(1, 100, 501, &[a, b]);
    closed(2, 200, 301, &[a, bot]);
    closed(3, 300, 501, &[b, bot]);
    Script::new(4, 400, 501, &[a, b]).append_all(&store); // open

    let ids = |f: MatchFilter| -> Vec<u128> {
        store.matches(&f).unwrap().iter().map(|m| m.id.0).collect()
    };
    assert_eq!(ids(MatchFilter::default()), [1, 2, 3]);
    assert_eq!(
        ids(MatchFilter {
            include_open: true,
            ..Default::default()
        }),
        [1, 2, 3, 4]
    );
    assert_eq!(
        ids(MatchFilter {
            since: Some(Timestamp(200)),
            until: Some(Timestamp(300)),
            ..Default::default()
        }),
        [2]
    );
    assert_eq!(
        ids(MatchFilter {
            start_score: Some(501),
            ..Default::default()
        }),
        [1, 3]
    );
    assert_eq!(
        ids(MatchFilter {
            player: Some(PlayerId(1)),
            ..Default::default()
        }),
        [1, 2]
    );
    assert_eq!(
        ids(MatchFilter {
            with_bot: Some(true),
            ..Default::default()
        }),
        [2, 3]
    );
    assert_eq!(
        ids(MatchFilter {
            with_bot: Some(false),
            include_open: true,
            ..Default::default()
        }),
        [1, 4]
    );
    let m = &store.matches(&MatchFilter::default()).unwrap()[1];
    assert_eq!(
        m,
        &MatchSummary {
            id: MatchId(2),
            started: Timestamp(200),
            start_score: 301,
            closed: true,
            players: vec![PlayerId(1), PlayerId(3)],
        }
    );
    assert_eq!(
        store.matches_for_player(PlayerId(1)).unwrap(),
        [MatchId(1), MatchId(2), MatchId(4)]
    );
    assert!(store.matches_for_player(PlayerId(9)).unwrap().is_empty());
}

#[test]
fn match_streams_load_every_selected_match_in_one_query() {
    let store = Store::open_in_memory().unwrap();
    let a = (1, "A", PlayerKind::Human);
    let b = (2, "B", PlayerKind::Human);
    // Match 2 starts first; match 1 is won (5 visits); match 3 is A-less.
    let mut m2 = Script::new(2, 100, 501, &[a, b]);
    m2.visit(60, 3);
    m2.push(EventKind::MatchEnded(MatchEnd::Abandoned));
    m2.append_all(&store);
    let m1 = Script::won(1, 200);
    m1.append_all(&store);
    Script::new(3, 300, 501, &[b]).append_all(&store);

    let streams = store
        .match_streams(&MatchFilter {
            player: Some(PlayerId(1)),
            include_open: true,
            ..Default::default()
        })
        .unwrap();
    // Oldest first, each stream complete and in sequence order.
    assert_eq!(streams.len(), 2);
    assert_eq!(streams[0], m2.events);
    assert_eq!(streams[1], m1.events);
    // The same filter as `matches`: closed only leaves match 2.
    let closed = store
        .match_streams(&MatchFilter {
            player: Some(PlayerId(1)),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(closed, vec![m2.events.clone()]);
    assert!(
        store
            .match_streams(&MatchFilter {
                start_score: Some(701),
                ..Default::default()
            })
            .unwrap()
            .is_empty()
    );
}

// --- settings ---

#[test]
fn settings_round_trip() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Caller {
        voice: String,
        volume: f32,
        remaining: Option<String>,
    }
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.setting::<bool>("missing").unwrap(), None);
    let c = Caller {
        voice: "en_GB-alba".into(),
        volume: 0.75,
        remaining: None,
    };
    store.set_setting("caller", &c).unwrap();
    assert_eq!(store.setting::<Caller>("caller").unwrap(), Some(c));
    store.set_setting("dark", &true).unwrap();
    store.set_setting("dark", &false).unwrap();
    assert_eq!(store.setting::<bool>("dark").unwrap(), Some(false));
    store.set_setting("jméno", &"Jiří").unwrap();
    assert_eq!(
        store.setting::<String>("jméno").unwrap().as_deref(),
        Some("Jiří")
    );
    // Wrong type is an error, not a silent default.
    assert!(store.setting::<u32>("caller").is_err());
    let err = store.set_setting("", &1).unwrap_err();
    assert_eq!(store_err(&err), &StoreError::EmptySettingKey);
}

#[test]
fn settings_persist_across_reopen() {
    let tmp = TempDb::new("settings");
    Store::open(&tmp.path())
        .unwrap()
        .set_setting("volume", &42)
        .unwrap();
    let store = Store::open(&tmp.path()).unwrap();
    assert_eq!(store.setting::<i32>("volume").unwrap(), Some(42));
}

/// Measures how long one durable append takes on a real disk. Run with
/// `DARTS_BENCH_DIR=<dir> cargo test -p darts-storage --release append_latency -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark on a real disk"]
fn append_latency() {
    let Some(dir) = std::env::var_os("DARTS_BENCH_DIR") else {
        eprintln!("set DARTS_BENCH_DIR");
        return;
    };
    let path = PathBuf::from(dir).join("bench.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open(&path).unwrap();
    let mut s = Script::new(
        9,
        1,
        501,
        &[(1, "A", PlayerKind::Human), (2, "B", PlayerKind::Human)],
    );
    for _ in 0..60 {
        s.visit(0, 3);
    }
    let mut times: Vec<f64> = s
        .events
        .iter()
        .map(|e| {
            let t = std::time::Instant::now();
            store.append_event(e).unwrap();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    eprintln!(
        "append: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        times[times.len() - 1]
    );
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

// --- player profiles ---

mod profiles {
    use super::*;
    use crate::profile::{
        ImportReport, PROFILE_VERSION, ProfileError, parse_profile, profile_json,
    };

    const NOW: Timestamp = Timestamp(1_798_137_000_000);

    fn profile_err(e: &anyhow::Error) -> &ProfileError {
        e.downcast_ref::<ProfileError>()
            .unwrap_or_else(|| panic!("not a ProfileError: {e:#}"))
    }

    /// Jiří (1) beat Bot 60 (2) in match 1, stopped a match against Honza
    /// (3) as match 2, and Honza played match 3 alone.
    fn source() -> (Store, Script, Script, Script) {
        let store = Store::open_in_memory().unwrap();
        store.add_player(&human(1, "Jiří")).unwrap();
        store.add_player(&bot(2, "Bot 60", 60)).unwrap();
        store.add_player(&human(3, "Honza")).unwrap();
        let m1 = Script::won(1, 100);
        m1.append_all(&store);
        let mut m2 = Script::new(
            2,
            200,
            501,
            &[
                (1, "Jiří", PlayerKind::Human),
                (3, "Honza", PlayerKind::Human),
            ],
        );
        m2.visit(60, 3);
        m2.visit(45, 3);
        m2.push(EventKind::MatchEnded(MatchEnd::Abandoned));
        m2.append_all(&store);
        let mut m3 = Script::new(3, 300, 301, &[(3, "Honza", PlayerKind::Human)]);
        m3.visit(100, 3);
        m3.append_all(&store);
        (store, m1, m2, m3)
    }

    fn exported() -> String {
        let (a, ..) = source();
        profile_json(&a.export_profile(PlayerId(1), NOW).unwrap())
    }

    fn counts(store: &Store) -> (usize, usize, usize) {
        let players = store.players(true).unwrap().len();
        let matches = store
            .matches(&MatchFilter {
                include_open: true,
                ..Default::default()
            })
            .unwrap();
        let events = matches
            .iter()
            .map(|m| store.match_events(m.id).unwrap().len())
            .sum();
        (players, matches.len(), events)
    }

    #[test]
    fn export_holds_the_player_their_matches_and_who_they_met() {
        let (a, m1, m2, _) = source();
        let p = a.export_profile(PlayerId(1), NOW).unwrap();
        assert_eq!(p.format, "rusty-darts-profile");
        assert_eq!(p.format_version, PROFILE_VERSION);
        assert_eq!(p.exported_at, NOW);
        assert_eq!(p.player, PlayerId(1));
        let ids: Vec<u128> = p.players.iter().map(|x| x.id.0).collect();
        assert_eq!(ids, [1, 2, 3], "Jiří first, then whom he met");
        assert_eq!(p.matches.len(), 2, "Honza's solo match is not his");
        assert_eq!(p.matches[0].events, m1.events);
        assert_eq!(p.matches[1].events, m2.events);
        let err = a.export_profile(PlayerId(9), NOW).unwrap_err();
        assert_eq!(store_err(&err), &StoreError::UnknownPlayer(PlayerId(9)));
    }

    #[test]
    fn round_trip_into_another_store_and_again_changes_nothing() {
        let (a, m1, m2, _) = source();
        let text = exported();
        let b = Store::open_in_memory().unwrap();
        let report = b.import_profile(&parse_profile(&text).unwrap()).unwrap();
        assert_eq!(
            report,
            ImportReport {
                players_added: vec!["Jiří".into(), "Bot 60".into(), "Honza".into()],
                matches_added: 2,
                ..Default::default()
            }
        );
        // Same records and the same events, so the same statistics.
        for id in [1, 2, 3] {
            assert_eq!(
                b.player(PlayerId(id)).unwrap(),
                a.player(PlayerId(id)).unwrap()
            );
        }
        assert_eq!(b.match_events(MatchId(1)).unwrap(), m1.events);
        assert_eq!(b.match_events(MatchId(2)).unwrap(), m2.events);
        assert!(b.match_events(MatchId(3)).unwrap().is_empty());
        assert_eq!(
            b.recent_matches(5).unwrap()[1].winner,
            Some(0),
            "match 1 replays with Jiří as winner"
        );
        let before = counts(&b);
        // The same file again: everything is known.
        let again = b.import_profile(&parse_profile(&text).unwrap()).unwrap();
        assert!(again.changed_nothing());
        assert_eq!(again.players_reused.len(), 3);
        assert_eq!(again.matches_skipped, 2);
        assert_eq!(counts(&b), before);
    }

    #[test]
    fn a_taken_name_gets_a_suffix_and_is_reported() {
        let b = Store::open_in_memory().unwrap();
        b.add_player(&human(99, "jiří")).unwrap();
        b.add_player(&human(98, "Jiří (2)")).unwrap();
        let report = b
            .import_profile(&parse_profile(&exported()).unwrap())
            .unwrap();
        assert_eq!(report.renamed, vec![("Jiří".into(), "Jiří (3)".into())]);
        assert_eq!(b.player(PlayerId(1)).unwrap().unwrap().name, "Jiří (3)");
        // The match still names him as he played: events are unchanged.
        assert_eq!(b.match_events(MatchId(1)).unwrap().len(), 6);
    }

    #[test]
    fn a_damaged_file_writes_nothing() {
        let b = Store::open_in_memory().unwrap();
        let empty = counts(&b);
        // A visit of 200 points: impossible, so the match does not replay.
        let mut p = parse_profile(&exported()).unwrap();
        if let EventKind::VisitRecorded(v) = &mut p.matches[1].events[1].kind {
            v.points = Some(200);
        }
        let err = b.import_profile(&p).unwrap_err();
        assert!(
            matches!(profile_err(&err), ProfileError::BadMatch { id, .. } if *id == MatchId(2)),
            "{err}"
        );
        assert_eq!(counts(&b), empty, "not even the players were added");
        // A gap in the sequence.
        let mut p = parse_profile(&exported()).unwrap();
        p.matches[0].events.remove(2);
        assert!(matches!(
            profile_err(&b.import_profile(&p).unwrap_err()),
            ProfileError::BadMatch { .. }
        ));
        // Cut off in the middle.
        let text = exported();
        let cut = &text[..text.len() / 2];
        assert!(matches!(
            parse_profile(cut).unwrap_err(),
            ProfileError::Damaged(_)
        ));
        assert_eq!(
            parse_profile("{\"format\": \"something else\"}").unwrap_err(),
            ProfileError::NotAProfile
        );
        assert_eq!(counts(&b), empty);
    }

    #[test]
    fn a_newer_format_is_refused_with_a_clear_message() {
        let text = exported().replacen("\"format_version\": 1", "\"format_version\": 2", 1);
        let err = parse_profile(&text).unwrap_err();
        assert_eq!(
            err,
            ProfileError::TooNew {
                found: 2,
                supported: 1
            }
        );
        assert!(
            err.to_string().contains("newer version of Rusty Darts"),
            "{err}"
        );
    }

    #[test]
    fn a_match_played_on_is_extended_and_a_different_one_refused() {
        // B got match 2 while it was still open (one visit).
        let (a, _, m2, _) = source();
        let b = Store::open_in_memory().unwrap();
        for e in &m2.events[..2] {
            b.append_event(e).unwrap();
        }
        let report = b
            .import_profile(&a.export_profile(PlayerId(1), NOW).unwrap())
            .unwrap();
        assert_eq!((report.matches_added, report.matches_extended), (1, 1));
        assert_eq!(b.match_events(MatchId(2)).unwrap(), m2.events);

        // C has a match 2 of its own with other events: refused, nothing written.
        let c = Store::open_in_memory().unwrap();
        let mut other = Script::new(2, 200, 501, &[(7, "Eva", PlayerKind::Human)]);
        other.visit(100, 3);
        let mut first = other.events[0].clone();
        first.id = EventId(0xdead);
        c.append_event(&first).unwrap();
        let before = counts(&c);
        let err = c
            .import_profile(&a.export_profile(PlayerId(1), NOW).unwrap())
            .unwrap_err();
        assert_eq!(profile_err(&err), &ProfileError::Conflict(MatchId(2)));
        assert_eq!(counts(&c), before);
    }
}

// ---- Backup before migration ----

/// A database left at schema version 1 by an "older app", with a player.
fn old_database(path: &Path) {
    let store = Store::open_with(path, &MIGRATIONS[..1], std::time::UNIX_EPOCH).unwrap();
    store.add_player(&human(1, "Jiří")).unwrap();
}

/// The real migrations plus one more step, as a newer app would have.
fn newer_migrations() -> Vec<&'static str> {
    let mut m = MIGRATIONS.to_vec();
    m.push("CREATE TABLE upgrade_probe (x INTEGER) STRICT;");
    m
}

fn at(secs: u64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)
}

#[test]
fn utc_stamps_are_calendar_dates() {
    assert_eq!(utc_stamp(at(0)), "19700101T000000Z");
    // 2000-02-29 12:34:56 UTC (a leap day).
    assert_eq!(utc_stamp(at(951_827_696)), "20000229T123456Z");
    // 2027-01-05 18:30:00 UTC.
    assert_eq!(utc_stamp(at(1_799_173_800)), "20270105T183000Z");
}

#[test]
fn an_older_schema_is_backed_up_before_migrating() {
    let tmp = TempDb::new("backup");
    let path = tmp.path();
    old_database(&path);
    let migrations = newer_migrations();
    let store = Store::open_with(&path, &migrations, at(1_799_173_800)).unwrap();
    assert_eq!(store.schema_version().unwrap(), migrations.len() as u32);

    let backups = backups(&path);
    assert_eq!(backups.len(), 1);
    assert_eq!(
        backups[0].file_name().unwrap().to_str().unwrap(),
        "darts.db.bak-v1-20270105T183000Z"
    );
    // The copy is a complete database at the old version, data included
    // (the player was still in the WAL when it was taken).
    let copy = rusqlite::Connection::open(&backups[0]).unwrap();
    let version: u32 = copy
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let name: String = copy
        .query_row("SELECT name FROM players", [], |r| r.get(0))
        .unwrap();
    assert_eq!(name, "Jiří");
    let probe: i64 = copy
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'upgrade_probe'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(probe, 0, "the backup predates the migration");
}

#[test]
fn no_backup_for_a_new_or_current_database() {
    let tmp = TempDb::new("nobackup");
    let path = tmp.path();
    drop(Store::open(&path).unwrap()); // new: version 0 → current
    drop(Store::open(&path).unwrap()); // already current
    assert!(backups(&path).is_empty());
}

#[test]
fn only_the_newest_backups_are_kept() {
    let tmp = TempDb::new("prune");
    let path = tmp.path();
    old_database(&path);
    let dir = path.parent().unwrap();
    // Older backups from earlier upgrades, out of name order on purpose.
    for stamp in [
        "v1-20250101T000000Z",
        "v1-20240101T000000Z",
        "v2-20250601T000000Z",
        "v1-20230101T000000Z",
        "v1-20250301T000000Z",
    ] {
        std::fs::write(dir.join(format!("darts.db.bak-{stamp}")), b"old").unwrap();
    }
    std::fs::write(dir.join("unrelated.db.bak-v1-20990101T000000Z"), b"x").unwrap();
    drop(Store::open_with(&path, &newer_migrations(), at(1_799_173_800)).unwrap());

    let names: Vec<String> = backups(&path)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "darts.db.bak-v1-20240101T000000Z",
            "darts.db.bak-v1-20250101T000000Z",
            "darts.db.bak-v1-20250301T000000Z",
            "darts.db.bak-v2-20250601T000000Z",
            "darts.db.bak-v1-20270105T183000Z",
        ]
    );
    assert_eq!(names.len(), KEEP_BACKUPS);
    assert!(dir.join("unrelated.db.bak-v1-20990101T000000Z").exists());
}

#[test]
fn a_failed_backup_is_an_error() {
    let tmp = TempDb::new("backupfail");
    let path = tmp.path();
    old_database(&path);
    let conn = rusqlite::Connection::open(&path).unwrap();
    // The backup would go into a folder that does not exist.
    let elsewhere = tmp.dir.join("missing").join("darts.db");
    let err = backup_before_migration(&conn, &elsewhere, 1, at(0)).unwrap_err();
    let err = err.downcast_ref::<StoreError>().cloned();
    assert!(
        matches!(err, Some(StoreError::BackupFailed { .. })),
        "{err:?}"
    );
    // `open_with` returns before `init_with`, so the schema is untouched.
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
}
