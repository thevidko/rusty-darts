//! Everything the caller can say, and where each phrase lives in a pack.

use std::fmt;

/// The highest score a visit can make, and the range of `score/` and `ask/`.
pub const MAX_SCORE: u8 = 180;
/// The lowest remaining score with a "you require" call.
pub const MIN_REMAINING: u16 = 2;
/// The highest remaining score with a "you require" call (the highest
/// checkout).
pub const MAX_REMAINING: u16 = 170;

/// One thing the caller announces. Player names are not phrases: they cannot
/// be pre-generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Phrase {
    /// A visit total, 0–180. 0 is "no score".
    Score(u8),
    /// The celebratory call for a maximum. Falls back to `score/180.wav`.
    TonEighty,
    /// "You require …", 2–170.
    Remaining(u16),
    /// The confirmation question for a total, 0–180: "Sixty?"
    Ask(u8),
    /// The visit is a bust.
    Bust,
    /// "Game shot, and the leg."
    LegWon,
    /// "Game shot, and the set."
    SetWon,
    /// "Game shot, and the match."
    MatchWon,
    /// The last visit was taken back.
    Undo,
    /// The caller did not catch that: "Say again?"
    Repeat,
    /// The heard score cannot be recorded: impossible, or it contradicts the
    /// game state.
    NotPossible,
    /// A leg or match starts, or play resumes.
    GameOn,
    /// Play is paused.
    Paused,
}

/// The fixed (non-numbered) phrases, in a stable order.
pub const EVENTS: [Phrase; 10] = [
    Phrase::TonEighty,
    Phrase::Bust,
    Phrase::LegWon,
    Phrase::SetWon,
    Phrase::MatchWon,
    Phrase::Undo,
    Phrase::Repeat,
    Phrase::NotPossible,
    Phrase::GameOn,
    Phrase::Paused,
];

/// The phrase played by "Play sample" in settings.
pub const PREVIEW: &[Phrase] = &[Phrase::Score(140)];

impl Phrase {
    /// Every phrase a complete pack contains, each once.
    pub fn all() -> Vec<Phrase> {
        let mut all: Vec<Phrase> = (0..=MAX_SCORE).map(Phrase::Score).collect();
        all.extend((MIN_REMAINING..=MAX_REMAINING).map(Phrase::Remaining));
        all.extend((0..=MAX_SCORE).map(Phrase::Ask));
        all.extend(EVENTS);
        all
    }

    /// True if a pack can hold a recording of this phrase.
    pub fn is_valid(self) -> bool {
        match self {
            Phrase::Score(n) | Phrase::Ask(n) => n <= MAX_SCORE,
            Phrase::Remaining(n) => (MIN_REMAINING..=MAX_REMAINING).contains(&n),
            _ => true,
        }
    }

    /// The file that records this phrase, relative to the pack folder.
    /// `None` for values outside the pack's range.
    pub fn file(self) -> Option<String> {
        if !self.is_valid() {
            return None;
        }
        Some(match self {
            Phrase::Score(n) => format!("score/{n}.wav"),
            Phrase::Remaining(n) => format!("remaining/{n}.wav"),
            Phrase::Ask(n) => format!("ask/{n}.wav"),
            Phrase::TonEighty => "event/ton_eighty.wav".into(),
            Phrase::Bust => "event/bust.wav".into(),
            Phrase::LegWon => "event/leg.wav".into(),
            Phrase::SetWon => "event/set.wav".into(),
            Phrase::MatchWon => "event/match.wav".into(),
            Phrase::Undo => "event/undo.wav".into(),
            Phrase::Repeat => "event/repeat.wav".into(),
            Phrase::NotPossible => "event/not_possible.wav".into(),
            Phrase::GameOn => "event/game_on.wav".into(),
            Phrase::Paused => "event/paused.wav".into(),
        })
    }

    /// Files to try in one pack, best first. A phrase with a fallback inside
    /// the same pack (the 180 call) lists both.
    pub fn candidates(self) -> Vec<String> {
        let mut files: Vec<String> = self.file().into_iter().collect();
        if self == Phrase::TonEighty {
            files.extend(Phrase::Score(MAX_SCORE).file());
        }
        files
    }

    /// Text shown when no recording exists. See [`crate::text`].
    pub fn display_text(self) -> String {
        crate::text::display(self)
    }
}

impl fmt::Display for Phrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn paths_follow_the_pack_layout() {
        assert_eq!(Phrase::Score(0).file().unwrap(), "score/0.wav");
        assert_eq!(Phrase::Score(180).file().unwrap(), "score/180.wav");
        assert_eq!(Phrase::Remaining(2).file().unwrap(), "remaining/2.wav");
        assert_eq!(Phrase::Remaining(170).file().unwrap(), "remaining/170.wav");
        assert_eq!(Phrase::Ask(60).file().unwrap(), "ask/60.wav");
        assert_eq!(Phrase::Bust.file().unwrap(), "event/bust.wav");
        assert_eq!(Phrase::LegWon.file().unwrap(), "event/leg.wav");
        assert_eq!(Phrase::SetWon.file().unwrap(), "event/set.wav");
        assert_eq!(Phrase::MatchWon.file().unwrap(), "event/match.wav");
        assert_eq!(Phrase::Undo.file().unwrap(), "event/undo.wav");
        assert_eq!(Phrase::Repeat.file().unwrap(), "event/repeat.wav");
        assert_eq!(Phrase::GameOn.file().unwrap(), "event/game_on.wav");
    }

    #[test]
    fn out_of_range_values_have_no_file() {
        assert_eq!(Phrase::Score(181).file(), None);
        assert_eq!(Phrase::Ask(200).file(), None);
        assert_eq!(Phrase::Remaining(1).file(), None);
        assert_eq!(Phrase::Remaining(171).file(), None);
        assert_eq!(Phrase::Remaining(501).file(), None);
        assert!(Phrase::Remaining(501).candidates().is_empty());
    }

    #[test]
    fn ton_eighty_falls_back_to_the_plain_score_in_the_same_pack() {
        assert_eq!(
            Phrase::TonEighty.candidates(),
            ["event/ton_eighty.wav", "score/180.wav"]
        );
        assert_eq!(Phrase::Score(60).candidates(), ["score/60.wav"]);
    }

    #[test]
    fn all_lists_every_file_once() {
        let all = Phrase::all();
        assert_eq!(all.len(), 181 + 169 + 181 + 10);
        let files: HashSet<String> = all.iter().map(|p| p.file().unwrap()).collect();
        assert_eq!(files.len(), all.len());
        assert!(all.iter().all(|p| p.is_valid()));
    }
}
