//! Vosk implementation of [`SpeechRecognizer`], loading `libvosk.so` at run
//! time with `libloading` so the app still starts (keyboard only) when the
//! library or model is missing.
//!
//! TODO(agent B): implement.

use std::path::Path;

use crate::recognizer::{Recognition, SpeechRecognizer};

/// A loaded Vosk model. Cheap to share between recognizers.
pub struct VoskModel {}

impl VoskModel {
    /// Loads `libvosk.so` from `lib_path` (a file, or a directory containing
    /// it) and the model directory `model_dir`.
    pub fn load(_lib_path: &Path, _model_dir: &Path) -> anyhow::Result<Self> {
        anyhow::bail!("not implemented")
    }

    /// Returns true if the model's vocabulary contains `word`.
    pub fn knows_word(&self, _word: &str) -> bool {
        false
    }
}

/// Settings for a Vosk recognizer.
#[derive(Debug, Clone)]
pub struct VoskOptions {
    /// Size of the n-best list (0 disables alternatives).
    pub max_alternatives: u32,
}

impl Default for VoskOptions {
    fn default() -> Self {
        Self {
            max_alternatives: 3,
        }
    }
}

pub struct VoskRecognizer {}

impl VoskRecognizer {
    pub fn new(_model: &VoskModel, _options: VoskOptions) -> anyhow::Result<Self> {
        anyhow::bail!("not implemented")
    }
}

impl SpeechRecognizer for VoskRecognizer {
    fn set_grammar(&mut self, _phrases: &[String]) -> anyhow::Result<()> {
        anyhow::bail!("not implemented")
    }
    fn accept(&mut self, _samples: &[i16]) -> anyhow::Result<Option<Recognition>> {
        anyhow::bail!("not implemented")
    }
    fn flush(&mut self) -> anyhow::Result<Option<Recognition>> {
        anyhow::bail!("not implemented")
    }
    fn reset(&mut self) {}
    fn missing_words(&self, _words: &[&str]) -> Vec<String> {
        Vec::new()
    }
}
