//! Voice input in the app (AGENTS.md "Voice input", DESIGN.md "Voice
//! strip").
//!
//! - [`service`]: the voice thread (microphone, Vosk, the caller gate).
//! - [`control`]: what a recognition means in the current game state.
//! - [`caller`]: the seams for the caller's voice.
//! - [`models`]: where models are found and how each measured.
//! - [`devices`]: which input devices to offer.
//! - [`ui`]: wiring into the window.

pub mod caller;
pub mod control;
pub mod devices;
pub mod models;
pub mod service;
pub mod ui;

#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;

use darts_voice::decision::Decision;
use darts_voice::phrases::{PhraseBook, VocabularyReport};
use darts_voice::vosk::{ModelOptions, VoskModel, VoskOptions, VoskRecognizer};

use caller::{Announcer, CallerGate, Silent};
use control::{Context, VoiceCtl};
use service::{Engine, EngineLoader, MicStatus, Problem, VoiceLink};

/// Where the recognizer stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineState {
    /// Voice is not started (screenshots, tests).
    Disabled,
    /// Loading the model.
    Starting,
    Ready {
        model: String,
    },
    Failed(Problem),
}

/// The last thing the Settings › Voice test heard.
#[derive(Debug, Clone, PartialEq)]
pub struct TestHeard {
    pub text: String,
    pub confidence: f32,
    pub decision: Decision,
    pub latency_ms: Option<u128>,
}

/// Voice state on the UI thread.
pub struct VoiceHub {
    pub ctl: VoiceCtl,
    pub link: Option<VoiceLink>,
    pub engine: EngineState,
    pub mic: MicStatus,
    /// The voice thread's gate is closed (caller speaking, or its tail).
    pub caller_speaking: bool,
    /// The caller is playing (its Started/Finished events).
    pub caller_playing: bool,
    pub level: f32,
    pub report: Option<VocabularyReport>,
    pub announcer: Rc<dyn Announcer>,
    pub gate: Arc<dyn CallerGate>,
    /// Bumped for every "Sixty?"; its timeout only acts on its own.
    pub confirm_token: u64,
    /// The context the grammar was last built for.
    pub ctx: Context,
    pub test: Option<TestHeard>,
    /// Offered input devices, default first (filled when settings open).
    pub devices: Vec<String>,
    pub models: Vec<models::FoundModel>,
}

impl Default for VoiceHub {
    fn default() -> Self {
        Self {
            ctl: VoiceCtl::default(),
            link: None,
            engine: EngineState::Disabled,
            mic: MicStatus::Closed,
            caller_speaking: false,
            caller_playing: false,
            level: 0.0,
            report: None,
            announcer: Rc::new(Silent),
            gate: Arc::new(Silent),
            confirm_token: 0,
            ctx: Context::Off,
            test: None,
            devices: Vec::new(),
            models: Vec::new(),
        }
    }
}

impl VoiceHub {
    /// Plugs in the caller: the announcer for the UI thread, the gate for
    /// the voice thread. Takes effect for the gate at the next (re)start.
    pub fn set_caller(&mut self, announcer: Rc<dyn Announcer>, gate: Arc<dyn CallerGate>) {
        self.announcer = announcer;
        self.gate = gate;
    }

    /// Takes the book and thresholds of a freshly loaded engine.
    pub fn ready(&mut self, book: PhraseBook, thresholds: darts_voice::decision::Thresholds) {
        let paused = self.ctl.paused;
        self.ctl = VoiceCtl::new(book, thresholds);
        self.ctl.paused = paused;
    }
}

/// Loads Vosk and the chosen model (or the default) on the voice thread.
pub fn vosk_loader(chosen: Option<String>) -> EngineLoader {
    vosk_loader_in(None, chosen)
}

/// [`vosk_loader`] searching `roots` instead of the usual places.
pub fn vosk_loader_in(
    roots: Option<Vec<std::path::PathBuf>>,
    chosen: Option<String>,
) -> EngineLoader {
    Box::new(move || {
        let (model_roots, lib_roots) = match roots {
            Some(r) => (r.clone(), r),
            None => (models::search_roots(), models::library_roots()),
        };
        let found = models::find_models(&model_roots);
        let m = models::pick_model(&found, chosen.as_deref()).ok_or(Problem::NoModel)?;
        let lib = models::find_library(&lib_roots).ok_or(Problem::NoLibrary)?;
        let (thresholds, endpoint) = models::tuning(&m.id);
        let options = ModelOptions {
            endpoint,
            ..ModelOptions::default()
        };
        let model = VoskModel::load_with(&lib, &m.dir, &options)
            .map_err(|e| Problem::LoadFailed(format!("{e:#}")))?;
        let (book, report) = PhraseBook::build(|w| model.knows_word(w));
        let recognizer = VoskRecognizer::new(&model, VoskOptions::default())
            .map_err(|e| Problem::LoadFailed(format!("{e:#}")))?;
        Ok(Engine {
            recognizer: Box::new(recognizer),
            book,
            report,
            model: m.id.clone(),
            thresholds,
        })
    })
}
