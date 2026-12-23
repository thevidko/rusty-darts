//! Voice input for darts scoring.
//!
//! The pipeline is: microphone ([`audio`]) → recognizer behind the
//! [`recognizer::SpeechRecognizer`] trait (Vosk in [`vosk`]) restricted to a
//! state-dependent [`grammar`] → exact phrase lookup ([`phrases`]) → a
//! [`decision`] to record, ask for confirmation or reject.
//!
//! All English voice phrases live in [`phrases`]; nothing else hard-codes
//! spoken words.

pub mod audio;
pub mod decision;
pub mod grammar;
pub mod phrases;
pub mod recognizer;
pub mod risk;
pub mod vosk;

/// Sample rate every recognizer in this crate is fed with (mono, 16-bit PCM).
pub const SAMPLE_RATE: u32 = 16_000;

/// A dart segment as called by the player.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Dart {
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

    pub fn is_double(self) -> bool {
        matches!(self, Dart::Double(_) | Dart::Bull)
    }
}

/// A voice command that is not a score.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Command {
    Undo,
    Bust,
    Yes,
    No,
    Remaining,
    Pause,
    Resume,
}

/// The meaning of one complete recognized utterance.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Utterance {
    /// A three-dart visit total, 0–180.
    Total(u16),
    Dart(Dart),
    Command(Command),
}
