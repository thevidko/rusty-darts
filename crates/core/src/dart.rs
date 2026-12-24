//! A single dart and where it landed.

use serde::{Deserialize, Serialize};

/// Segment numbers clockwise from the top of the board.
pub const BOARD_ORDER: [u8; 20] = [
    20, 1, 18, 4, 13, 6, 10, 15, 2, 17, 3, 19, 7, 16, 8, 11, 14, 9, 12, 5,
];

/// Where one dart landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Dart {
    /// Outside the scoring area, or bounced out.
    Miss,
    Single(u8),
    Double(u8),
    Treble(u8),
    /// Outer bull, 25.
    OuterBull,
    /// Inner bull, 50. Counts as a double.
    Bull,
}

impl Dart {
    /// Points scored by this dart.
    pub fn points(self) -> u16 {
        match self {
            Dart::Miss => 0,
            Dart::Single(n) => u16::from(n),
            Dart::Double(n) => 2 * u16::from(n),
            Dart::Treble(n) => 3 * u16::from(n),
            Dart::OuterBull => 25,
            Dart::Bull => 50,
        }
    }

    /// True for doubles and the inner bull, the darts that can finish a leg.
    pub fn is_double(self) -> bool {
        matches!(self, Dart::Double(_) | Dart::Bull)
    }

    /// True if the segment number is 1–20 where one is required.
    pub fn is_valid(self) -> bool {
        match self {
            Dart::Single(n) | Dart::Double(n) | Dart::Treble(n) => (1..=20).contains(&n),
            _ => true,
        }
    }

    /// Every distinct dart, misses and bulls included (63 in total).
    pub fn all() -> Vec<Dart> {
        let mut darts = vec![Dart::Miss, Dart::OuterBull, Dart::Bull];
        for n in 1..=20 {
            darts.extend([Dart::Single(n), Dart::Double(n), Dart::Treble(n)]);
        }
        darts
    }

    /// The double that finishes `score` with one dart, if any.
    pub fn finishing_double(score: u16) -> Option<Dart> {
        match score {
            50 => Some(Dart::Bull),
            2..=40 if score.is_multiple_of(2) => u8::try_from(score / 2).ok().map(Dart::Double),
            _ => None,
        }
    }

    /// Short notation used in UI and logs: T20, D16, S5, 25, BULL, MISS.
    pub fn label(self) -> String {
        match self {
            Dart::Miss => "MISS".into(),
            Dart::Single(n) => format!("S{n}"),
            Dart::Double(n) => format!("D{n}"),
            Dart::Treble(n) => format!("T{n}"),
            Dart::OuterBull => "25".into(),
            Dart::Bull => "BULL".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_doubles() {
        assert_eq!(Dart::Treble(20).points(), 60);
        assert_eq!(Dart::Bull.points(), 50);
        assert!(Dart::Bull.is_double());
        assert!(!Dart::OuterBull.is_double());
        assert_eq!(Dart::all().len(), 63);
        assert_eq!(Dart::finishing_double(32), Some(Dart::Double(16)));
        assert_eq!(Dart::finishing_double(50), Some(Dart::Bull));
        assert_eq!(Dart::finishing_double(41), None);
        assert_eq!(Dart::finishing_double(42), None);
        assert!(!Dart::Single(21).is_valid());
    }
}
