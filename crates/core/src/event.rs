//! A match is an immutable, append-only list of events. Game state and
//! statistics are always recomputed from it.
//!
//! IDs and timestamps are created outside this crate (it has no randomness
//! and no clock) and passed in.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::dart::Dart;

/// Version of the event format. Bump it, and add a migration, when the
/// serialized shape changes.
pub const FORMAT_VERSION: u16 = 1;

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u128);

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:032x})", stringify!($name), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{:032x}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = std::num::ParseIntError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                u128::from_str_radix(s, 16).map($name)
            }
        }

        // Serialized as a 32-digit hex string: JSON numbers cannot hold 128 bits.
        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.to_string())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

id_type!(
    /// Globally unique event ID (a UUID's 128 bits).
    EventId
);
id_type!(
    /// Globally unique match ID.
    MatchId
);
id_type!(
    /// Globally unique player ID.
    PlayerId
);

/// Milliseconds since the Unix epoch, UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(pub i64);

/// One event of a match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub match_id: MatchId,
    /// 0 for `MatchStarted`, then +1 for every event.
    pub seq: u64,
    pub timestamp: Timestamp,
    pub version: u16,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    MatchStarted(MatchConfig),
    VisitRecorded(Visit),
    /// Voids an earlier `VisitRecorded`. Nothing is ever deleted.
    VisitVoided {
        visit: EventId,
    },
    MatchEnded(MatchEnd),
}

/// How a match was closed. A won match is closed once the players leave the
/// summary, so the winning visit can still be undone until then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchEnd {
    /// Someone won; the winner follows from the visits.
    Completed,
    /// Stopped before anyone won.
    Abandoned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchConfig {
    pub game: Game,
    pub players: Vec<PlayerEntry>,
    pub format: MatchFormat,
    /// Index into `players` of who throws first in the first leg.
    pub first_player: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Game {
    /// Straight in, double out, from `start` (301, 501 or 701).
    X01 { start: u16 },
}

/// Starting scores supported for X01.
pub const X01_STARTS: [u16; 3] = [301, 501, 701];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerEntry {
    pub id: PlayerId,
    pub name: String,
    pub kind: PlayerKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerKind {
    Human,
    /// A bot of the given level (target 3-dart average).
    Bot {
        level: u8,
    },
}

/// "First to" format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchFormat {
    /// Legs needed to win a set, or the match when there are no sets.
    pub legs_to_win: u8,
    /// Sets needed to win the match; `None` plays legs only.
    pub sets_to_win: Option<u8>,
}

/// One visit to the oche: up to three darts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    /// Index into the match's players.
    pub player: usize,
    /// Points the darts scored. `None` only for a bust whose total was not
    /// entered. A bust scores nothing whatever this says.
    pub points: Option<u16>,
    /// Darts thrown in this visit, 1–3. Fewer than 3 only on a checkout or
    /// a bust.
    pub darts_thrown: u8,
    pub bust: bool,
    /// The individual darts, when entered dart by dart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darts: Option<Vec<Dart>>,
    /// Darts thrown at a double. `None` means unknown, never zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darts_at_double: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<InputSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputSource {
    Voice,
    Keyboard,
    Bot,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip_through_json() {
        let e = Event {
            id: EventId(0xfeed),
            match_id: MatchId(u128::MAX),
            seq: 3,
            timestamp: Timestamp(1_766_500_000_000),
            version: FORMAT_VERSION,
            kind: EventKind::VisitRecorded(Visit {
                player: 1,
                points: Some(60),
                darts_thrown: 3,
                bust: false,
                darts: Some(vec![Dart::Single(20); 3]),
                darts_at_double: None,
                source: Some(InputSource::Voice),
            }),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert!(
            json.contains("\"ffffffffffffffffffffffffffffffff\""),
            "{json}"
        );
        assert!(
            !json.contains("darts_at_double"),
            "unknown is omitted, not 0: {json}"
        );
        let back: Event = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }
}
