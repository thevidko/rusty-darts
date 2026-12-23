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

pub use darts_core::dart::Dart;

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
