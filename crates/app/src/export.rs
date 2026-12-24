//! CSV export of a player's matches, and where exported files go.
//!
//! The CSV is RFC 4180: comma-separated, CRLF line ends, fields quoted when
//! they hold a comma, a quote or a line break, with quotes doubled. It is
//! UTF-8 with a byte order mark, so spreadsheet apps on Windows read names
//! with diacritics correctly. Column names and the result words are part of
//! the file format, in English, and stay the same whatever the UI language.

use std::path::{Path, PathBuf};

use darts_core::event::Timestamp;
use darts_core::stats::PlayerTotals;
use darts_core::stats::history::{MatchEntry, MatchOutcome};
use darts_core::x01::MatchState;

use crate::app::civil_from_days;

pub const COLUMNS: [&str; 24] = [
    "row",
    "date",
    "match_id",
    "game",
    "players",
    "result",
    "legs_won",
    "legs_lost",
    "leg",
    "average",
    "first_9",
    "checkout_pct",
    "checkout_hits",
    "checkout_darts",
    "highest_checkout",
    "checkouts_100_plus",
    "180s",
    "140_plus",
    "100_plus",
    "60_plus",
    "busts",
    "visits",
    "darts",
    "points",
];

const BOM: &str = "\u{feff}";

/// One field, quoted when needed.
pub fn field(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

fn push_row(out: &mut String, fields: &[String]) {
    let line: Vec<String> = fields.iter().map(|f| field(f)).collect();
    out.push_str(&line.join(","));
    out.push_str("\r\n");
}

/// "2026-12-24T18:30:05Z".
pub fn iso_time(t: Timestamp) -> String {
    let secs = t.0.div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

fn avg(v: Option<f64>) -> String {
    v.map(|a| format!("{a:.2}")).unwrap_or_default()
}

/// The statistic columns from `average` on.
fn figures(t: &PlayerTotals) -> Vec<String> {
    let co = t.checkout_percentage();
    // Counts are known once a leg has complete darts-at-double data (0 of
    // 0 is a known count); the percentage needs at least one dart.
    let known = t.checkout_known_legs > 0;
    vec![
        avg(t.three_dart_average()),
        avg(t.first9_average()),
        co.percent().map(|p| format!("{p:.1}")).unwrap_or_default(),
        if known {
            co.hit.to_string()
        } else {
            String::new()
        },
        if known {
            co.of.to_string()
        } else {
            String::new()
        },
        opt(t.highest_checkout),
        t.checkouts_100_plus.to_string(),
        t.scores_180.to_string(),
        t.scores_140_plus.to_string(),
        t.scores_100_plus.to_string(),
        t.scores_60_plus.to_string(),
        t.busts.to_string(),
        t.visits.to_string(),
        t.darts.to_string(),
        t.points.to_string(),
    ]
}

fn outcome_word(o: MatchOutcome) -> &'static str {
    match o {
        MatchOutcome::Won => "won",
        MatchOutcome::Lost => "lost",
        MatchOutcome::Stopped => "stopped",
        MatchOutcome::Finished => "finished",
    }
}

/// The CSV for a player's matches: a header, one `match` row per match and,
/// with `legs`, a `leg` row per leg the player threw in after it. Unknown
/// values are empty fields, never 0.
pub fn csv(matches: &[(&MatchEntry, &MatchState)], legs: bool) -> String {
    let mut out = String::from(BOM);
    push_row(
        &mut out,
        &COLUMNS.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>(),
    );
    for (entry, state) in matches {
        let config = state.config();
        let names: Vec<&str> = config.players.iter().map(|p| p.name.as_str()).collect();
        let players = names.join(" vs ");
        let solo = names.len() == 1;
        let t = &entry.totals;
        let head = |row: &str, result: &str| {
            vec![
                row.to_owned(),
                iso_time(entry.started),
                entry.match_id.to_string(),
                entry.start.to_string(),
                players.clone(),
                result.to_owned(),
            ]
        };
        let mut row = head("match", outcome_word(entry.outcome));
        let (won, lost) = if solo {
            (t.legs_finished, 0)
        } else {
            (t.legs.won, t.legs.lost)
        };
        row.extend([won.to_string(), lost.to_string(), String::new()]);
        row.extend(figures(t));
        push_row(&mut out, &row);
        if !legs {
            continue;
        }
        for leg in state.legs() {
            if !leg.visits.iter().any(|v| v.visit.player == entry.index) {
                continue;
            }
            let lt = PlayerTotals::from_leg(leg, entry.index, names.len());
            let result = match leg.winner {
                None => "unfinished",
                Some(_) if solo => "finished",
                Some(w) if w == entry.index => "won",
                Some(_) => "lost",
            };
            let mut row = head("leg", result);
            row.extend([String::new(), String::new(), (leg.number + 1).to_string()]);
            row.extend(figures(&lt));
            push_row(&mut out, &row);
        }
    }
    out
}

/// The folder exported files go to: `$XDG_DOCUMENTS_DIR` (from the
/// environment or `user-dirs.dirs`), else `~/Documents` when it exists
/// (`%USERPROFILE%\Documents` on Windows), else the home folder, else the
/// current folder.
pub fn export_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(d) = std::env::var_os("XDG_DOCUMENTS_DIR").map(PathBuf::from)
        && d.is_dir()
    {
        return d;
    }
    if let Some(home) = &home {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs"))
            && let Some(d) = documents_from_user_dirs(&text, home)
            && d.is_dir()
        {
            return d;
        }
        let docs = home.join("Documents");
        if docs.is_dir() {
            return docs;
        }
        return home.clone();
    }
    PathBuf::from(".")
}

/// `XDG_DOCUMENTS_DIR="$HOME/Documents"` from a `user-dirs.dirs` file.
pub fn documents_from_user_dirs(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("XDG_DOCUMENTS_DIR="))?;
    let value = line["XDG_DOCUMENTS_DIR=".len()..].trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    // A documents folder equal to home means "not set".
    (path.is_absolute() && path != home).then_some(path)
}

/// A file name part from a player name: letters and digits kept (Czech
/// ones too), anything else becomes `-`.
pub fn name_slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        "player".to_owned()
    } else {
        out
    }
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on when it exists, so an
/// export never overwrites a file.
pub fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .expect("some free name")
}

/// "2026-12-24".
pub fn iso_date(t: Timestamp) -> String {
    iso_time(t)[..10].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_core::event::{
        Event, EventId, EventKind, FORMAT_VERSION, Game, InputSource, MatchConfig, MatchEnd,
        MatchFormat, MatchId, PlayerEntry, PlayerId, PlayerKind, Visit,
    };
    use darts_core::stats::history::{PlayerHistory, StatsFilter};

    /// A minimal RFC 4180 reader for checking round trips.
    fn parse(text: &str) -> Vec<Vec<String>> {
        let text = text.strip_prefix(BOM).expect("BOM");
        let mut rows = Vec::new();
        let mut row = Vec::new();
        let mut f = String::new();
        let mut quoted = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (quoted, c) {
                (true, '"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    f.push('"');
                }
                (true, '"') => quoted = false,
                (true, c) => f.push(c),
                (false, '"') => quoted = true,
                (false, ',') => row.push(std::mem::take(&mut f)),
                (false, '\r') => {
                    assert_eq!(chars.next(), Some('\n'), "CRLF");
                    row.push(std::mem::take(&mut f));
                    rows.push(std::mem::take(&mut row));
                }
                (false, c) => f.push(c),
            }
        }
        assert!(f.is_empty() && row.is_empty(), "ends with CRLF");
        rows
    }

    const ME: PlayerId = PlayerId(1);

    fn event(seq: u64, kind: EventKind) -> Event {
        Event {
            id: EventId(500 + u128::from(seq)),
            match_id: MatchId(0xabc),
            seq,
            // 2026-12-24 18:30:00 UTC
            timestamp: Timestamp(1_798_137_000_000 + seq as i64 * 1000),
            version: FORMAT_VERSION,
            kind,
        }
    }

    fn visit(player: usize, points: u16, darts: u8, at_double: Option<u8>) -> EventKind {
        EventKind::VisitRecorded(Visit {
            player,
            points: Some(points),
            darts_thrown: darts,
            bust: false,
            darts: None,
            darts_at_double: at_double,
            source: Some(InputSource::Keyboard),
        })
    }

    /// 301, first to 1 leg. Me ("Jiří, \"the rust\"") vs Honza.
    /// Me 180 (121), Honza 100 (201), me 81 (40, none at a double), Honza
    /// 60 (141), me 40 out in 2 darts with 2 at a double. Won and closed.
    fn sample() -> MatchState {
        let config = MatchConfig {
            game: Game::X01 { start: 301 },
            players: vec![
                PlayerEntry {
                    id: ME,
                    name: "Jiří, \"the rust\"".into(),
                    kind: PlayerKind::Human,
                },
                PlayerEntry {
                    id: PlayerId(2),
                    name: "Honza".into(),
                    kind: PlayerKind::Human,
                },
            ],
            format: MatchFormat {
                legs_to_win: 1,
                sets_to_win: None,
            },
            first_player: 0,
        };
        let events = vec![
            event(0, EventKind::MatchStarted(config)),
            event(1, visit(0, 180, 3, None)),
            event(2, visit(1, 100, 3, None)),
            event(3, visit(0, 81, 3, Some(0))),
            event(4, visit(1, 60, 3, None)),
            event(5, visit(0, 40, 2, Some(2))),
            event(6, EventKind::MatchEnded(MatchEnd::Completed)),
        ];
        MatchState::replay(&events).expect("valid")
    }

    #[test]
    fn csv_output_is_exact() {
        // Me: 180 + 81 + 40 = 301 in 3 + 3 + 2 = 8 darts: 301 / 8 × 3 =
        // 112.875 → "112.88"; first 9 the same. Checkout 1 of 2 = 50.0%.
        // Highest checkout 40. 180s 1; 60–99: the 81. Visits 3.
        let state = sample();
        let states = [state];
        let h = PlayerHistory::build(ME, &states, &StatsFilter::default());
        let rows: Vec<(&MatchEntry, &MatchState)> = vec![(&h.matches[0], &states[0])];
        let text = csv(&rows, true);
        let expected = "\u{feff}row,date,match_id,game,players,result,legs_won,legs_lost,leg,\
average,first_9,checkout_pct,checkout_hits,checkout_darts,highest_checkout,checkouts_100_plus,\
180s,140_plus,100_plus,60_plus,busts,visits,darts,points\r\n\
match,2026-12-24T18:30:00Z,00000000000000000000000000000abc,301,\
\"Jiří, \"\"the rust\"\" vs Honza\",won,1,0,,112.88,112.88,50.0,1,2,40,0,1,0,0,1,0,3,8,301\r\n\
leg,2026-12-24T18:30:00Z,00000000000000000000000000000abc,301,\
\"Jiří, \"\"the rust\"\" vs Honza\",won,,,1,112.88,112.88,50.0,1,2,40,0,1,0,0,1,0,3,8,301\r\n";
        assert_eq!(text, expected);
        let without_legs = csv(&rows, false);
        assert_eq!(without_legs.matches("\r\n").count(), 2);
    }

    #[test]
    fn names_round_trip_through_quoting() {
        let state = sample();
        let states = [state];
        let h = PlayerHistory::build(ME, &states, &StatsFilter::default());
        let rows = parse(&csv(&[(&h.matches[0], &states[0])], true));
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].len(), COLUMNS.len());
        assert_eq!(rows[1][4], "Jiří, \"the rust\" vs Honza");
        assert!(rows.iter().all(|r| r.len() == COLUMNS.len()));
        for name in ["Žluťoučký kůň", "a,b", "say \"hi\"", "line\nbreak", "plain"] {
            let mut out = String::from(BOM);
            push_row(&mut out, &[name.to_owned(), "x".to_owned()]);
            assert_eq!(parse(&out), vec![vec![name.to_owned(), "x".to_owned()]]);
        }
    }

    #[test]
    fn unknown_checkout_is_an_empty_field() {
        // Same match with no darts at a double entered: the 81 from 121
        // could have had darts at a double, so checkout % is unknown.
        let mut events = sample().events().to_vec();
        for e in &mut events {
            if let EventKind::VisitRecorded(v) = &mut e.kind {
                v.darts_at_double = None;
            }
        }
        let states = [MatchState::replay(&events).unwrap()];
        let h = PlayerHistory::build(ME, &states, &StatsFilter::default());
        let rows = parse(&csv(&[(&h.matches[0], &states[0])], false));
        let col = |name: &str| COLUMNS.iter().position(|c| *c == name).unwrap();
        assert_eq!(rows[1][col("checkout_pct")], "");
        assert_eq!(rows[1][col("checkout_hits")], "");
        assert_eq!(rows[1][col("checkout_darts")], "");
        assert_eq!(rows[1][col("highest_checkout")], "40");
    }

    #[test]
    fn file_names_and_folders() {
        assert_eq!(name_slug("Jiří Dostál"), "Jiří-Dostál");
        assert_eq!(name_slug("  a/b\\c:d  "), "a-b-c-d");
        assert_eq!(name_slug("???"), "player");
        assert_eq!(iso_date(Timestamp(1_798_137_000_000)), "2026-12-24");
        // XDG user dirs exist only on Linux; "/home/u" is not absolute on Windows.
        #[cfg(unix)]
        {
            let home = Path::new("/home/u");
            let dirs = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumenty\"\n";
            assert_eq!(
                documents_from_user_dirs(dirs, home),
                Some(PathBuf::from("/home/u/Dokumenty"))
            );
            assert_eq!(
                documents_from_user_dirs("XDG_DOCUMENTS_DIR=\"$HOME/\"", home),
                None
            );
        }
        let dir = std::env::temp_dir().join(format!("rd-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = free_path(&dir, "x", "csv");
        assert_eq!(a, dir.join("x.csv"));
        std::fs::write(&a, "").unwrap();
        assert_eq!(free_path(&dir, "x", "csv"), dir.join("x (2).csv"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
