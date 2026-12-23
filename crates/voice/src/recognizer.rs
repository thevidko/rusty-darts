//! The recognizer abstraction. Vosk implements it today; another engine can
//! replace it without touching the rest of the app.

/// One recognized word with its timing in seconds from the start of the
/// audio fed since the last reset, and the engine's confidence in 0.0–1.0.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Word {
    pub word: String,
    pub confidence: f32,
    pub start: f32,
    pub end: f32,
}

/// One hypothesis for a complete utterance.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hypothesis {
    /// The recognized text, words separated by single spaces. `[unk]` marks
    /// speech outside the grammar. Empty when nothing was heard.
    pub text: String,
    /// Engine score for the whole hypothesis. Comparable only between
    /// hypotheses of the same recognition.
    pub score: f32,
}

/// The final result for one utterance (the engine decided speech ended).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Recognition {
    /// The best hypothesis' text.
    pub text: String,
    /// Per-word results of the best hypothesis. May be empty if the engine
    /// does not report words.
    pub words: Vec<Word>,
    /// N-best list, best first. Contains at least the best hypothesis when
    /// the engine supports alternatives, otherwise may be empty.
    pub alternatives: Vec<Hypothesis>,
}

impl Recognition {
    /// Lowest word confidence of the best hypothesis, or `None` without word
    /// data.
    pub fn min_word_confidence(&self) -> Option<f32> {
        self.words.iter().map(|w| w.confidence).reduce(f32::min)
    }

    /// End of the last word in seconds, or `None` without word data.
    pub fn speech_end(&self) -> Option<f32> {
        self.words.last().map(|w| w.end)
    }
}

/// A streaming speech recognizer restricted to a phrase list.
pub trait SpeechRecognizer {
    /// Restricts recognition to exactly these phrases (lowercase words
    /// separated by spaces). `[unk]` is always added by the implementation
    /// so that other speech is not forced onto a phrase.
    fn set_grammar(&mut self, phrases: &[String]) -> anyhow::Result<()>;

    /// Feeds 16 kHz mono samples. Returns a final result when the engine
    /// detects the end of an utterance.
    fn accept(&mut self, samples: &[i16]) -> anyhow::Result<Option<Recognition>>;

    /// Forces the end of the current utterance and returns its result, if
    /// anything was heard.
    fn flush(&mut self) -> anyhow::Result<Option<Recognition>>;

    /// Drops all buffered audio and partial results.
    fn reset(&mut self);

    /// Returns the words from `words` that the model's vocabulary lacks.
    fn missing_words(&self, words: &[&str]) -> Vec<String>;
}
