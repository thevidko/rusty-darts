//! The voice thread: microphone, recognizer, endpointing, the caller gate.
//!
//! Everything slow or blocking runs here, never on the UI thread: loading
//! the model, opening the device, feeding audio to the recognizer. The UI
//! thread sends [`Control`] messages (the grammar for the current game
//! state, mute, device, listen) and receives [`Event`]s. It decides what a
//! recognition means; this thread only hears.
//!
//! A failure here never stops a match: the thread reports it and keeps
//! retrying the microphone every [`RETRY`].

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use darts_voice::SAMPLE_RATE;
use darts_voice::decision::Thresholds;
use darts_voice::phrases::{PhraseBook, VocabularyReport};
use darts_voice::recognizer::{Recognition, SpeechRecognizer};

use super::caller::{CallerGate, GATE_TAIL};

/// How often a missing or failed microphone is tried again.
pub const RETRY: Duration = Duration::from_secs(2);

/// Speech over the caller: when the gate opens while the microphone is
/// at least this loud (about −37 dBFS), someone is already talking. What
/// they say is not trusted until the room has been quiet (below
/// [`QUIET_LEVEL`]) for [`QUIET_RUN`], or for at most [`OVERLAP_MAX`];
/// the first result before then is dropped. Vosk's word times cannot tell
/// this: it often puts the first word's start at the reset.
pub const SPEECH_LEVEL: f32 = 0.45;
pub const QUIET_LEVEL: f32 = 0.3;
pub const QUIET_RUN: Duration = Duration::from_millis(150);
pub const OVERLAP_MAX: Duration = Duration::from_secs(2);

/// How often the microphone level is reported at most.
const LEVEL_EVERY: Duration = Duration::from_millis(80);

/// Opens the microphone. The real one is cpal; tests use a fake.
pub trait AudioSource: Send {
    fn open(&mut self, device: Option<&str>) -> anyhow::Result<OpenMic>;
}

/// An open capture stream: 16 kHz mono chunks until dropped.
pub struct OpenMic {
    pub name: String,
    pub chunks: Receiver<Vec<i16>>,
    /// Keeps the stream alive; reports a failure the stream cannot recover
    /// from (device unplugged).
    pub handle: Box<dyn MicHandle>,
}

pub trait MicHandle {
    fn failed(&self) -> bool;
}

/// The system microphone through cpal.
pub struct CpalSource;

impl MicHandle for darts_voice::audio::Microphone {
    fn failed(&self) -> bool {
        self.has_failed()
    }
}

impl AudioSource for CpalSource {
    fn open(&mut self, device: Option<&str>) -> anyhow::Result<OpenMic> {
        let (mic, chunks) = darts_voice::audio::Microphone::open(device)?;
        Ok(OpenMic {
            name: mic.name().to_string(),
            chunks,
            handle: Box::new(mic),
        })
    }
}

/// A loaded recognizer and what the UI needs to interpret it.
pub struct Engine {
    pub recognizer: Box<dyn SpeechRecognizer + Send>,
    pub book: PhraseBook,
    pub report: VocabularyReport,
    /// The model's ID (folder name).
    pub model: String,
    pub thresholds: Thresholds,
}

/// Why there is no recognizer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The Vosk library was not found.
    NoLibrary,
    /// No usable speech model was found.
    NoModel,
    /// Found, but loading failed.
    LoadFailed(String),
}

pub type EngineLoader = Box<dyn FnOnce() -> Result<Engine, Problem> + Send>;

/// From the UI thread to the voice thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// Recognize only these phrases from now on. `generation` comes back
    /// with every result, so a result heard under an older grammar (an
    /// older game state) can be dropped.
    Grammar {
        generation: u64,
        phrases: Vec<String>,
    },
    /// Capture only while true (the game screen, the settings test).
    Listen(bool),
    /// Muted: the microphone is closed.
    Mute(bool),
    /// Use this device (`None`: the system default).
    Device(Option<String>),
    /// Try the microphone again now.
    Retry,
    Stop,
}

/// What the microphone is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicStatus {
    /// Closed: not listening, or muted.
    Closed,
    Listening {
        device: String,
    },
    /// No device could be opened; retrying.
    Unavailable(String),
    /// The open device stopped delivering audio; retrying.
    Lost(String),
}

/// From the voice thread to the UI thread.
#[derive(Debug, Clone)]
pub enum Event {
    Ready {
        book: PhraseBook,
        report: VocabularyReport,
        model: String,
        thresholds: Thresholds,
    },
    Failed(Problem),
    Mic(MicStatus),
    /// The caller started (true) or stopped (false, after the tail).
    Caller(bool),
    /// Microphone level, 0 (silence) to 1 (loud).
    Level(f32),
    /// A complete utterance. `latency` is from the end of speech to now.
    Heard {
        generation: u64,
        recognition: Recognition,
        latency: Option<Duration>,
    },
    /// Speech dropped because it overlapped the caller.
    Overlapped,
    /// The recognizer failed on some audio; it was reset.
    RecognizerError(String),
}

/// The UI side of a running voice thread. Dropping it stops the thread
/// (without waiting: the thread may be stuck opening a device).
pub struct VoiceLink {
    pub control: Sender<Control>,
    pub events: Receiver<Event>,
}

impl VoiceLink {
    pub fn send(&self, c: Control) {
        // The thread only goes away after Stop, or by a panic, which the
        // UI notices as missing events; there is nothing else to do.
        let _ = self.control.send(c);
    }
}

impl Drop for VoiceLink {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
    }
}

/// Starting state of the thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Start {
    pub muted: bool,
    pub device: Option<String>,
}

/// Starts the voice thread. `notify` is called after each event is sent
/// (the UI wakes its event loop with it).
pub fn spawn(
    loader: EngineLoader,
    source: Box<dyn AudioSource>,
    gate: Arc<dyn CallerGate>,
    start: Start,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> VoiceLink {
    let (control_tx, control_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("voice".into())
        .spawn(move || {
            let out = Out {
                tx: event_tx,
                notify,
            };
            let engine = match loader() {
                Ok(e) => e,
                Err(p) => {
                    out.send(Event::Failed(p));
                    // Keep the channel open until told to stop.
                    while !matches!(control_rx.recv(), Ok(Control::Stop) | Err(_)) {}
                    return;
                }
            };
            out.send(Event::Ready {
                book: engine.book.clone(),
                report: engine.report.clone(),
                model: engine.model.clone(),
                thresholds: engine.thresholds,
            });
            Worker::new(engine.recognizer, source, gate, start, out).run(control_rx);
        });
    if let Err(e) = spawned {
        eprintln!("rusty-darts: cannot start the voice thread: {e}");
    }
    VoiceLink {
        control: control_tx,
        events: event_rx,
    }
}

struct Out {
    tx: Sender<Event>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl Out {
    fn send(&self, e: Event) {
        if self.tx.send(e).is_ok() {
            (self.notify)();
        }
    }
}

struct Worker {
    rec: Box<dyn SpeechRecognizer + Send>,
    source: Box<dyn AudioSource>,
    gate: Arc<dyn CallerGate>,
    out: Out,
    listen: bool,
    muted: bool,
    device: Option<String>,
    generation: u64,
    phrases: Vec<String>,
    mic: Option<OpenMic>,
    status: MicStatus,
    retry_at: Option<Instant>,
    /// Samples fed since the last reset (word times count from there).
    fed: u64,
    /// Someone was talking when the caller gate opened, see
    /// [`SPEECH_LEVEL`]: since when, and how long it has been quiet.
    overlap: Option<(Instant, Duration)>,
    gated: bool,
    last_busy: Option<Instant>,
    level: f32,
    level_at: Option<Instant>,
}

impl Worker {
    fn new(
        rec: Box<dyn SpeechRecognizer + Send>,
        source: Box<dyn AudioSource>,
        gate: Arc<dyn CallerGate>,
        start: Start,
        out: Out,
    ) -> Self {
        Self {
            rec,
            source,
            gate,
            out,
            listen: false,
            muted: start.muted,
            device: start.device,
            generation: 0,
            phrases: Vec::new(),
            mic: None,
            status: MicStatus::Closed,
            retry_at: None,
            fed: 0,
            overlap: None,
            gated: false,
            last_busy: None,
            level: 0.0,
            level_at: None,
        }
    }

    fn run(mut self, control: Receiver<Control>) {
        loop {
            // Controls first, so a grammar change applies before more audio.
            loop {
                match control.try_recv() {
                    Ok(Control::Stop) | Err(TryRecvError::Disconnected) => return,
                    Ok(c) => self.control(c),
                    Err(TryRecvError::Empty) => break,
                }
            }
            self.manage_mic();
            let Some(mic) = &self.mic else {
                // Nothing to hear: wait for a control (or the next retry).
                match control.recv_timeout(Duration::from_millis(100)) {
                    Ok(Control::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    Ok(c) => self.control(c),
                    Err(RecvTimeoutError::Timeout) => {}
                }
                continue;
            };
            let got = mic.chunks.recv_timeout(Duration::from_millis(50));
            let failed = mic.handle.failed();
            match got {
                Ok(chunk) => {
                    // A grammar sent before this audio arrived applies to it.
                    loop {
                        match control.try_recv() {
                            Ok(Control::Stop) | Err(TryRecvError::Disconnected) => return,
                            Ok(c) => self.control(c),
                            Err(TryRecvError::Empty) => break,
                        }
                    }
                    if self.mic.is_some() {
                        self.audio(&chunk, Instant::now());
                    }
                }
                Err(RecvTimeoutError::Timeout) if !failed => {}
                Err(_) => self.lost("the microphone stopped delivering audio".into()),
            }
        }
    }

    fn control(&mut self, c: Control) {
        match c {
            Control::Grammar {
                generation,
                phrases,
            } => {
                self.generation = generation;
                if phrases == self.phrases {
                    return;
                }
                if let Err(e) = self.rec.set_grammar(&phrases) {
                    self.out.send(Event::RecognizerError(format!("{e:#}")));
                }
                // A partial utterance is dropped with the old grammar.
                self.rec.reset();
                self.phrases = phrases;
                self.fed = 0;
            }
            Control::Listen(on) => self.listen = on,
            Control::Mute(on) => self.muted = on,
            Control::Device(d) => {
                if d != self.device {
                    self.device = d;
                    self.close();
                    self.retry_at = None;
                }
            }
            Control::Retry => {
                self.close();
                self.retry_at = None;
            }
            Control::Stop => {}
        }
    }

    fn set_status(&mut self, s: MicStatus) {
        if s != self.status {
            self.status = s.clone();
            self.out.send(Event::Mic(s));
        }
    }

    fn close(&mut self) {
        if self.mic.take().is_some() {
            self.set_status(MicStatus::Closed);
        }
        self.set_level(0.0, None);
    }

    fn lost(&mut self, why: String) {
        self.mic = None;
        self.retry_at = Some(Instant::now() + RETRY);
        self.set_level(0.0, None);
        self.set_status(MicStatus::Lost(why));
    }

    /// Opens or closes the microphone to match listen and mute.
    fn manage_mic(&mut self) {
        let want = self.listen && !self.muted;
        if !want {
            self.close();
            if self.status != MicStatus::Closed {
                self.set_status(MicStatus::Closed);
            }
            self.retry_at = None;
            return;
        }
        if self.mic.is_some() || self.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        match self.source.open(self.device.as_deref()) {
            Ok(mic) => {
                self.rec.reset();
                self.fed = 0;
                self.overlap = None;
                self.retry_at = None;
                let device = mic.name.clone();
                self.mic = Some(mic);
                self.set_status(MicStatus::Listening { device });
            }
            Err(e) => {
                self.retry_at = Some(Instant::now() + RETRY);
                self.set_status(MicStatus::Unavailable(format!("{e:#}")));
            }
        }
    }

    fn set_level(&mut self, level: f32, now: Option<Instant>) {
        let due = match (now, self.level_at) {
            (Some(n), Some(at)) => n.duration_since(at) >= LEVEL_EVERY,
            _ => true,
        };
        if due && (level - self.level).abs() >= 0.06 {
            self.level = level;
            self.level_at = now;
            self.out.send(Event::Level(level));
        }
    }

    fn audio(&mut self, chunk: &[i16], now: Instant) {
        let loud = level(chunk);
        self.set_level(loud, Some(now));
        // The caller gate: drop audio while the caller speaks and for a
        // short tail after; reset when it starts.
        if self.gate.busy(now) {
            self.last_busy = Some(now);
        }
        let gated = self
            .last_busy
            .is_some_and(|t| now.duration_since(t) < GATE_TAIL);
        if gated != self.gated {
            self.gated = gated;
            self.out.send(Event::Caller(gated));
            self.rec.reset();
            self.fed = 0;
            self.overlap = (!gated && loud >= SPEECH_LEVEL).then_some((now, Duration::ZERO));
        }
        if gated {
            return;
        }
        if let Some((since, quiet)) = &mut self.overlap {
            let len = Duration::from_secs_f64(chunk.len() as f64 / f64::from(SAMPLE_RATE));
            *quiet = if loud < QUIET_LEVEL {
                *quiet + len
            } else {
                Duration::ZERO
            };
            if *quiet >= QUIET_RUN || now.duration_since(*since) >= OVERLAP_MAX {
                // Start clean: whatever was heard so far began over the
                // caller.
                self.overlap = None;
                self.rec.reset();
                self.fed = 0;
            }
        }
        self.fed += chunk.len() as u64;
        match self.rec.accept(chunk) {
            Ok(Some(r)) => self.result(r, now),
            Ok(None) => {}
            Err(e) => {
                self.out.send(Event::RecognizerError(format!("{e:#}")));
                self.rec.reset();
                self.fed = 0;
            }
        }
    }

    fn result(&mut self, r: Recognition, received: Instant) {
        if self.overlap.take().is_some() {
            self.out.send(Event::Overlapped);
            return;
        }
        let latency = r.speech_end().map(|end| {
            let after = (self.fed as f64 / f64::from(SAMPLE_RATE) - f64::from(end)).max(0.0);
            let ended = received
                .checked_sub(Duration::from_secs_f64(after))
                .unwrap_or(received);
            ended.elapsed()
        });
        self.out.send(Event::Heard {
            generation: self.generation,
            recognition: r,
            latency,
        });
    }
}

/// Loudness of a chunk, 0 (−60 dBFS or quieter) to 1 (−10 dBFS or
/// louder).
pub fn level(chunk: &[i16]) -> f32 {
    if chunk.is_empty() {
        return 0.0;
    }
    let sum: f64 = chunk.iter().map(|&s| f64::from(s).powi(2)).sum();
    let rms = (sum / chunk.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    (((db + 60.0) / 50.0).clamp(0.0, 1.0)) as f32
}
