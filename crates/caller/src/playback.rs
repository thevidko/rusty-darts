//! Playback on its own thread. No method of [`Caller`] blocks on audio; an
//! audio failure becomes a status and text events, never a panic.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::gate::SpeechGate;
use crate::pack::{Library, Resolved};
use crate::phrase::{PREVIEW, Phrase};

/// Decoded audio, ready for the output.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Interleaved samples in -1.0..=1.0.
    pub samples: Arc<[f32]>,
    pub sample_rate: u32,
    pub channels: u16,
}

impl Clip {
    pub fn duration(&self) -> Duration {
        let frames = self.samples.len() / usize::from(self.channels.max(1));
        Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate.max(1)))
    }

    /// Silence of `length`, used for the pause between parts of a call.
    pub fn silence(length: Duration) -> Clip {
        const RATE: u32 = 22_050;
        let frames = (length.as_secs_f64() * f64::from(RATE)).round() as usize;
        Clip {
            samples: vec![0.0; frames].into(),
            sample_rate: RATE,
            channels: 1,
        }
    }

    /// Reads a WAV file (8/16/24/32-bit integer or 32-bit float).
    pub fn load_wav(path: &Path) -> Result<Clip, String> {
        let reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        if spec.channels == 0 || spec.sample_rate == 0 {
            return Err("invalid WAV header".into());
        }
        let samples: Result<Vec<f32>, hound::Error> = match spec.sample_format {
            hound::SampleFormat::Float => reader.into_samples::<f32>().collect(),
            hound::SampleFormat::Int => {
                let scale = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
                reader
                    .into_samples::<i32>()
                    .map(|s| s.map(|v| v as f32 * scale))
                    .collect()
            }
        };
        Ok(Clip {
            samples: samples.map_err(|e| e.to_string())?.into(),
            sample_rate: spec.sample_rate,
            channels: spec.channels,
        })
    }
}

/// Called by an [`Output`] when a clip's first sample is handed to the
/// device and when its last one is. Both are idempotent and cheap (safe on
/// a real-time audio thread: a timestamp and a channel send).
pub struct ClipHooks {
    tx: Sender<Msg>,
    generation: u64,
    started: AtomicBool,
    finished: AtomicBool,
}

impl ClipHooks {
    pub fn started(&self) {
        if !self.started.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Msg::ClipStarted {
                generation: self.generation,
            });
        }
    }

    pub fn finished(&self) {
        if !self.finished.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Msg::ClipFinished {
                generation: self.generation,
                at: Instant::now(),
            });
        }
    }
}

/// An audio output. Clips play one after another in the order given.
/// Implemented with rodio for the sound card, and by a fake in tests.
pub trait Output {
    /// Queues `clip`. Call `hooks.started()` / `hooks.finished()` as it
    /// actually plays.
    fn play(&mut self, clip: Clip, hooks: Arc<ClipHooks>);
    /// Drops everything queued or playing. Hooks of dropped clips need not
    /// be called.
    fn clear(&mut self);
    /// 0.0 is silent, 1.0 is the file's level.
    fn set_volume(&mut self, volume: f32);
}

/// Opens an output. Runs on the playback thread, because audio streams
/// need not be `Send`. The callback reports a later device failure.
pub type OutputFactory<O> =
    Box<dyn FnMut(Box<dyn FnMut(String) + Send + 'static>) -> Result<O, String> + Send>;

/// The caller's state, for the voice strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerStatus {
    Idle,
    Speaking,
    Muted,
    /// The audio output failed. The caller keeps going with text.
    Error(String),
}

/// Something the UI may want to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerEvent {
    /// The caller started speaking.
    Started,
    /// The caller finished (or was stopped).
    Finished,
    /// A phrase could not be played (no recording, or no audio output):
    /// show this text instead.
    Text(String),
    /// The status changed.
    Status(CallerStatus),
}

/// How a [`Caller`] starts.
#[derive(Debug, Clone)]
pub struct CallerConfig {
    pub library: Library,
    /// The chosen pack's id.
    pub pack: String,
    /// 0.0–1.0.
    pub volume: f32,
    pub muted: bool,
}

/// Talks to the playback thread.
pub struct Caller {
    tx: Sender<Msg>,
    gate: SpeechGate,
    status: Arc<Mutex<CallerStatus>>,
    thread: Option<JoinHandle<()>>,
}

enum Msg {
    Say(Vec<Phrase>),
    Pause(Duration),
    Stop,
    Volume(f32),
    Muted(bool),
    Pack(String),
    Library(Library),
    Preview(String),
    ClipStarted { generation: u64 },
    ClipFinished { generation: u64, at: Instant },
    DeviceError(String),
    Shutdown,
}

impl Caller {
    /// Starts the playback thread on the default audio output. Never fails:
    /// without an output the caller reports an error status and sends text.
    /// `on_event` runs on the playback thread; keep it short.
    pub fn new(config: CallerConfig, on_event: impl Fn(CallerEvent) + Send + 'static) -> Caller {
        Caller::with_output(
            config,
            Box::new(crate::rodio_out::RodioOutput::open),
            on_event,
        )
    }

    /// Starts the playback thread with any output.
    pub fn with_output<O: Output + 'static>(
        config: CallerConfig,
        open: OutputFactory<O>,
        on_event: impl Fn(CallerEvent) + Send + 'static,
    ) -> Caller {
        let (tx, rx) = mpsc::channel();
        let gate = SpeechGate::new();
        let status = Arc::new(Mutex::new(if config.muted {
            CallerStatus::Muted
        } else {
            CallerStatus::Idle
        }));
        let worker_tx = tx.clone();
        let worker_gate = gate.clone();
        let worker_status = status.clone();
        let thread = thread::Builder::new()
            .name("darts-caller".into())
            .spawn(move || {
                // Built on the thread: the output need not be `Send`.
                Worker {
                    tx: worker_tx,
                    rx,
                    open,
                    output: None,
                    next_open: Instant::now(),
                    library: config.library,
                    pack: config.pack,
                    volume: config.volume.clamp(0.0, 1.0),
                    muted: config.muted,
                    generation: 0,
                    pending: 0,
                    speaking: false,
                    deadline: None,
                    cache: HashMap::new(),
                    gate: worker_gate,
                    status: worker_status,
                    on_event: Box::new(on_event),
                }
                .run()
            })
            .ok();
        if thread.is_none() {
            *status.lock().unwrap_or_else(|e| e.into_inner()) =
                CallerStatus::Error("could not start the playback thread".into());
        }
        Caller {
            tx,
            gate,
            status,
            thread,
        }
    }

    /// Queues phrases; they play in order after anything already queued.
    pub fn say(&self, phrases: &[Phrase]) {
        if !phrases.is_empty() {
            self.send(Msg::Say(phrases.to_vec()));
        }
    }

    /// Queues a pause after the phrases already queued, e.g. between the
    /// score and "you require". Ignored when nothing is queued. The
    /// self-hearing gate stays closed through it.
    pub fn pause(&self, length: Duration) {
        if !length.is_zero() {
            self.send(Msg::Pause(length));
        }
    }

    /// Stops speaking and drops the queue.
    pub fn stop(&self) {
        self.send(Msg::Stop);
    }

    /// 0.0–1.0.
    pub fn set_volume(&self, volume: f32) {
        self.send(Msg::Volume(volume));
    }

    /// Muting stops current speech; nothing is said or shown while muted.
    pub fn set_muted(&self, muted: bool) {
        self.send(Msg::Muted(muted));
    }

    /// Switches to another pack. Unknown ids fall back to the default pack.
    pub fn set_pack(&self, id: &str) {
        self.send(Msg::Pack(id.to_string()));
    }

    /// Replaces the installed packs, after a new scan.
    pub fn set_library(&self, library: Library) {
        self.send(Msg::Library(library));
    }

    /// Stops current speech and plays a sample of pack `id`, even when
    /// muted.
    pub fn preview(&self, id: &str) {
        self.send(Msg::Preview(id.to_string()));
    }

    /// The self-hearing gate. Clone it into the recogniser.
    pub fn gate(&self) -> SpeechGate {
        self.gate.clone()
    }

    pub fn status(&self) -> CallerStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn send(&self, msg: Msg) {
        // The thread only ends on shutdown; a send error means it is gone,
        // and there is nothing better to do than stay quiet.
        let _ = self.tx.send(msg);
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How long to wait before trying to reopen a failed output.
const REOPEN_AFTER: Duration = Duration::from_secs(3);
/// Slack on top of the queued audio before the caller is assumed stuck and
/// the gate is released anyway, so a stalled device cannot deafen the
/// microphone for good.
const STALL_SLACK: Duration = Duration::from_secs(2);

struct Worker<O: Output> {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    open: OutputFactory<O>,
    output: Option<O>,
    next_open: Instant,
    library: Library,
    pack: String,
    volume: f32,
    muted: bool,
    /// Bumped on every stop, so hooks of dropped clips are ignored.
    generation: u64,
    /// Clips of this generation queued and not yet finished.
    pending: usize,
    speaking: bool,
    /// When the queued audio should be over at the latest.
    deadline: Option<Instant>,
    cache: HashMap<PathBuf, Clip>,
    gate: SpeechGate,
    status: Arc<Mutex<CallerStatus>>,
    on_event: Box<dyn Fn(CallerEvent) + Send>,
}

impl<O: Output> Worker<O> {
    fn run(mut self) {
        loop {
            let msg = match self.deadline {
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    match self.rx.recv_timeout(wait) {
                        Ok(msg) => msg,
                        Err(RecvTimeoutError::Timeout) => {
                            self.halt(Instant::now());
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                None => match self.rx.recv() {
                    Ok(msg) => msg,
                    Err(_) => return,
                },
            };
            match msg {
                Msg::Say(phrases) => {
                    if !self.muted {
                        let pack = self.pack.clone();
                        self.play(&pack, &phrases);
                    }
                }
                Msg::Pause(length) => {
                    // Only between phrases: a pause with nothing before it
                    // would hold the gate closed for no reason.
                    if !self.muted && self.pending > 0 && self.output.is_some() {
                        self.enqueue(Clip::silence(length));
                    }
                }
                Msg::Preview(id) => {
                    self.halt(Instant::now());
                    self.play(&id, PREVIEW);
                }
                Msg::Stop => self.halt(Instant::now()),
                Msg::Volume(v) => {
                    self.volume = v.clamp(0.0, 1.0);
                    if let Some(out) = self.output.as_mut() {
                        out.set_volume(self.volume);
                    }
                }
                Msg::Muted(muted) => {
                    self.muted = muted;
                    if muted {
                        self.halt(Instant::now());
                        self.set_status(CallerStatus::Muted);
                    } else {
                        self.set_status(CallerStatus::Idle);
                    }
                }
                Msg::Pack(id) => self.pack = id,
                Msg::Library(library) => {
                    self.library = library;
                    self.cache.clear();
                }
                Msg::ClipStarted { generation } => {
                    if generation == self.generation && !self.speaking {
                        self.speaking = true;
                        self.gate.mark_started();
                        self.set_status(CallerStatus::Speaking);
                        (self.on_event)(CallerEvent::Started);
                    }
                }
                Msg::ClipFinished { generation, at } => {
                    if generation == self.generation && self.pending > 0 {
                        self.pending -= 1;
                        if self.pending == 0 {
                            self.finish(at);
                        }
                    }
                }
                Msg::DeviceError(message) => {
                    self.halt(Instant::now());
                    self.output = None;
                    self.next_open = Instant::now() + REOPEN_AFTER;
                    self.set_status(CallerStatus::Error(message));
                }
                Msg::Shutdown => {
                    self.halt(Instant::now());
                    return;
                }
            }
        }
    }

    fn play(&mut self, pack: &str, phrases: &[Phrase]) {
        let have_output = self.ensure_output();
        for &phrase in phrases {
            let clip = match self.library.resolve(pack, phrase) {
                Resolved::File(path) => self.load(&path),
                Resolved::Text(_) => None,
            };
            match (clip, have_output) {
                (Some(clip), true) => self.enqueue(clip),
                _ => (self.on_event)(CallerEvent::Text(phrase.display_text())),
            }
        }
    }

    fn enqueue(&mut self, clip: Clip) {
        let Some(out) = self.output.as_mut() else {
            return;
        };
        let now = Instant::now();
        let start = self
            .deadline
            .map_or(now, |d| d.checked_sub(STALL_SLACK).unwrap_or(now).max(now));
        self.deadline = Some(start + clip.duration() + STALL_SLACK);
        self.pending += 1;
        let hooks = Arc::new(ClipHooks {
            tx: self.tx.clone(),
            generation: self.generation,
            started: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        });
        out.play(clip, hooks);
    }

    fn load(&mut self, path: &Path) -> Option<Clip> {
        if let Some(clip) = self.cache.get(path) {
            return Some(clip.clone());
        }
        let clip = Clip::load_wav(path).ok()?;
        self.cache.insert(path.to_path_buf(), clip.clone());
        Some(clip)
    }

    /// Opens the output if needed. False if there is none.
    fn ensure_output(&mut self) -> bool {
        if self.output.is_some() {
            return true;
        }
        if Instant::now() < self.next_open {
            return false;
        }
        let tx = self.tx.clone();
        let on_error = Box::new(move |message: String| {
            let _ = tx.send(Msg::DeviceError(message));
        });
        match (self.open)(on_error) {
            Ok(mut out) => {
                out.set_volume(self.volume);
                self.output = Some(out);
                if matches!(self.current_status(), CallerStatus::Error(_)) {
                    self.set_status(if self.muted {
                        CallerStatus::Muted
                    } else {
                        CallerStatus::Idle
                    });
                }
                true
            }
            Err(message) => {
                self.next_open = Instant::now() + REOPEN_AFTER;
                self.set_status(CallerStatus::Error(message));
                false
            }
        }
    }

    /// Drops everything queued and releases the gate.
    fn halt(&mut self, at: Instant) {
        if let Some(out) = self.output.as_mut() {
            out.clear();
        }
        self.generation += 1;
        self.pending = 0;
        self.finish(at);
    }

    fn finish(&mut self, at: Instant) {
        self.deadline = None;
        if self.speaking {
            self.speaking = false;
            self.gate.mark_finished(at);
            if self.current_status() == CallerStatus::Speaking {
                self.set_status(CallerStatus::Idle);
            }
            (self.on_event)(CallerEvent::Finished);
        }
    }

    fn current_status(&self) -> CallerStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_status(&self, status: CallerStatus) {
        let mut current = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if *current != status {
            *current = status.clone();
            drop(current);
            (self.on_event)(CallerEvent::Status(status));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::tests::{TempDir, write_pack};
    use crate::pack::{DEFAULT_PACK_ID, discover};

    #[derive(Default)]
    struct FakeState {
        queue: Vec<(Clip, Arc<ClipHooks>)>,
        cleared: usize,
        volume: f32,
        opened: usize,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<FakeState>>);

    struct FakeOutput(Fake);

    impl Output for FakeOutput {
        fn play(&mut self, clip: Clip, hooks: Arc<ClipHooks>) {
            self.0.0.lock().unwrap().queue.push((clip, hooks));
        }
        fn clear(&mut self) {
            let mut s = self.0.0.lock().unwrap();
            s.queue.clear();
            s.cleared += 1;
        }
        fn set_volume(&mut self, volume: f32) {
            self.0.0.lock().unwrap().volume = volume;
        }
    }

    impl Fake {
        fn factory(&self) -> OutputFactory<FakeOutput> {
            let fake = self.clone();
            Box::new(move |_on_error| {
                fake.0.lock().unwrap().opened += 1;
                Ok(FakeOutput(fake.clone()))
            })
        }
        fn queued(&self) -> usize {
            self.0.lock().unwrap().queue.len()
        }
        fn hooks(&self, i: usize) -> Arc<ClipHooks> {
            self.0.lock().unwrap().queue[i].1.clone()
        }
        fn clip(&self, i: usize) -> Clip {
            self.0.lock().unwrap().queue[i].0.clone()
        }
    }

    fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn write_wav(path: &Path, samples: &[i16], rate: u32) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for &s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
    }

    /// A default pack with score/60 (one sample of value 60), score/140 and
    /// remaining/141, each 0.1 s long.
    fn library(tmp: &TempDir) -> Library {
        let dir = write_pack(&tmp.0, DEFAULT_PACK_ID, "Default", &[]);
        for (rel, v) in [
            ("score/60.wav", 60),
            ("score/140.wav", 140),
            ("remaining/141.wav", 141),
        ] {
            write_wav(&dir.join(rel), &vec![v; 1600], 16_000);
        }
        Library::new(discover(std::slice::from_ref(&tmp.0)).packs)
    }

    fn config(library: Library) -> CallerConfig {
        CallerConfig {
            library,
            pack: DEFAULT_PACK_ID.into(),
            volume: 0.8,
            muted: false,
        }
    }

    fn events() -> (Arc<Mutex<Vec<CallerEvent>>>, impl Fn(CallerEvent) + Send) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        (log, move |e| sink.lock().unwrap().push(e))
    }

    fn first_sample(clip: &Clip) -> i32 {
        (clip.samples[0] * 32768.0).round() as i32
    }

    #[test]
    fn loads_16_bit_wav() {
        let tmp = TempDir::new("wav");
        let path = tmp.0.join("a.wav");
        write_wav(&path, &[0, 16384, -32768, 32767], 22_050);
        let clip = Clip::load_wav(&path).unwrap();
        assert_eq!(clip.sample_rate, 22_050);
        assert_eq!(clip.channels, 1);
        assert_eq!(clip.samples.len(), 4);
        assert_eq!(clip.samples[1], 0.5);
        assert_eq!(clip.samples[2], -1.0);
        assert!(Clip::load_wav(&tmp.0.join("missing.wav")).is_err());
    }

    #[test]
    fn plays_phrases_in_order_and_drives_the_gate() {
        let tmp = TempDir::new("order");
        let fake = Fake::default();
        let (log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        let gate = caller.gate();

        caller.say(&[Phrase::Score(60), Phrase::Remaining(141)]);
        wait_until("two clips", || fake.queued() == 2);
        assert_eq!(first_sample(&fake.clip(0)), 60);
        assert_eq!(first_sample(&fake.clip(1)), 141);
        assert_eq!(fake.0.lock().unwrap().volume, 0.8);
        assert!(!gate.is_speaking(), "queued is not playing yet");

        fake.hooks(0).started();
        wait_until("speaking", || gate.is_speaking());
        assert_eq!(caller.status(), CallerStatus::Speaking);

        // Between clips of one sequence the gate stays closed.
        fake.hooks(0).finished();
        fake.hooks(1).started();
        thread::sleep(Duration::from_millis(20));
        assert!(gate.is_speaking());

        fake.hooks(1).finished();
        wait_until("quiet", || !gate.is_speaking());
        let end = gate.last_finished().unwrap();
        assert!(gate.is_busy(end + Duration::from_millis(100), Duration::from_millis(400)));
        assert!(!gate.is_busy(end + Duration::from_millis(500), Duration::from_millis(400)));
        wait_until("idle", || caller.status() == CallerStatus::Idle);

        let log = log.lock().unwrap().clone();
        assert_eq!(
            log,
            [
                CallerEvent::Status(CallerStatus::Speaking),
                CallerEvent::Started,
                CallerEvent::Status(CallerStatus::Idle),
                CallerEvent::Finished,
            ]
        );
    }

    #[test]
    fn a_pause_sits_between_parts_and_needs_something_before_it() {
        let tmp = TempDir::new("pause");
        let fake = Fake::default();
        let (_log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        // Nothing queued yet: the pause is dropped.
        caller.pause(Duration::from_millis(500));
        caller.say(&[Phrase::Score(60)]);
        caller.pause(Duration::from_millis(500));
        caller.say(&[Phrase::Remaining(141)]);
        wait_until("three clips", || fake.queued() == 3);
        assert_eq!(first_sample(&fake.clip(0)), 60);
        let gap = fake.clip(1);
        assert!(gap.samples.iter().all(|&x| x == 0.0));
        assert!((gap.duration().as_secs_f64() - 0.5).abs() < 0.001);
        assert_eq!(first_sample(&fake.clip(2)), 141);
    }

    #[test]
    fn missing_recordings_become_text_in_place() {
        let tmp = TempDir::new("text");
        let fake = Fake::default();
        let (log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        caller.say(&[Phrase::Score(60), Phrase::Bust, Phrase::Remaining(301)]);
        wait_until("text", || log.lock().unwrap().len() == 2);
        assert_eq!(fake.queued(), 1);
        assert_eq!(
            *log.lock().unwrap(),
            [
                CallerEvent::Text("Bust".into()),
                CallerEvent::Text("You require 301".into())
            ]
        );
    }

    #[test]
    fn stop_clears_the_queue_and_ignores_late_hooks() {
        let tmp = TempDir::new("stop");
        let fake = Fake::default();
        let (_log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        let gate = caller.gate();
        caller.say(&[Phrase::Score(60), Phrase::Remaining(141)]);
        wait_until("queued", || fake.queued() == 2);
        let old = fake.hooks(1);
        fake.hooks(0).started();
        wait_until("speaking", || gate.is_speaking());

        caller.stop();
        wait_until("stopped", || !gate.is_speaking());
        assert_eq!(fake.queued(), 0);
        assert_eq!(fake.0.lock().unwrap().cleared, 1);

        // A hook from before the stop must not reopen the gate.
        old.started();
        thread::sleep(Duration::from_millis(20));
        assert!(!gate.is_speaking());
    }

    #[test]
    fn muted_says_nothing_but_preview_still_plays() {
        let tmp = TempDir::new("mute");
        let fake = Fake::default();
        let (log, on_event) = events();
        let mut cfg = config(library(&tmp));
        cfg.muted = true;
        let caller = Caller::with_output(cfg, fake.factory(), on_event);
        assert_eq!(caller.status(), CallerStatus::Muted);
        caller.say(&[Phrase::Score(60), Phrase::Bust]);
        caller.preview(DEFAULT_PACK_ID);
        wait_until("preview", || fake.queued() == 1);
        assert_eq!(first_sample(&fake.clip(0)), 140);
        assert!(log.lock().unwrap().is_empty(), "no text while muted");

        caller.set_muted(false);
        wait_until("unmuted", || caller.status() == CallerStatus::Idle);
        caller.stop();
        wait_until("cleared", || fake.queued() == 0);
        caller.say(&[Phrase::Score(60)]);
        wait_until("say", || fake.queued() == 1);
        assert_eq!(first_sample(&fake.clip(0)), 60);
    }

    #[test]
    fn volume_is_passed_on_and_clamped() {
        let tmp = TempDir::new("vol");
        let fake = Fake::default();
        let (_log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        caller.say(&[Phrase::Score(60)]);
        wait_until("open", || fake.queued() == 1);
        caller.set_volume(3.0);
        wait_until("volume", || fake.0.lock().unwrap().volume == 1.0);
    }

    #[test]
    fn no_output_means_error_status_and_text() {
        let tmp = TempDir::new("noout");
        let (log, on_event) = events();
        let attempts = Arc::new(Mutex::new(0));
        let counter = attempts.clone();
        let open: OutputFactory<FakeOutput> = Box::new(move |_| {
            *counter.lock().unwrap() += 1;
            Err("no audio device".into())
        });
        let caller = Caller::with_output(config(library(&tmp)), open, on_event);
        caller.say(&[Phrase::Score(60)]);
        caller.say(&[Phrase::Remaining(141)]);
        wait_until("texts", || {
            log.lock()
                .unwrap()
                .iter()
                .filter(|e| matches!(e, CallerEvent::Text(_)))
                .count()
                == 2
        });
        assert_eq!(
            caller.status(),
            CallerStatus::Error("no audio device".into())
        );
        assert!(!caller.gate().is_speaking());
        // Reopening is throttled, not attempted on every phrase.
        assert_eq!(*attempts.lock().unwrap(), 1);
    }

    #[test]
    fn device_failure_releases_the_gate_and_reports() {
        let tmp = TempDir::new("devfail");
        let fake = Fake::default();
        let (_log, on_event) = events();
        type OnError = Box<dyn FnMut(String) + Send>;
        let errors: Arc<Mutex<Option<OnError>>> = Arc::default();
        let slot = errors.clone();
        let inner = fake.clone();
        let open: OutputFactory<FakeOutput> = Box::new(move |on_error| {
            *slot.lock().unwrap() = Some(on_error);
            Ok(FakeOutput(inner.clone()))
        });
        let caller = Caller::with_output(config(library(&tmp)), open, on_event);
        let gate = caller.gate();
        caller.say(&[Phrase::Score(60)]);
        wait_until("queued", || fake.queued() == 1);
        fake.hooks(0).started();
        wait_until("speaking", || gate.is_speaking());

        (errors.lock().unwrap().as_mut().unwrap())("device unplugged".into());
        wait_until("released", || !gate.is_speaking());
        wait_until("error", || {
            caller.status() == CallerStatus::Error("device unplugged".into())
        });
    }

    #[test]
    fn a_stalled_output_cannot_hold_the_gate_forever() {
        let tmp = TempDir::new("stall");
        let fake = Fake::default();
        let (_log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        let gate = caller.gate();
        caller.say(&[Phrase::Score(60)]);
        wait_until("queued", || fake.queued() == 1);
        fake.hooks(0).started();
        wait_until("speaking", || gate.is_speaking());
        // The clip is 0.1 s; with the slack the gate opens within ~2.1 s
        // even though `finished` is never called.
        let t = Instant::now();
        wait_until("released", || !gate.is_speaking());
        assert!(t.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn drop_joins_the_thread() {
        let tmp = TempDir::new("drop");
        let fake = Fake::default();
        let (_log, on_event) = events();
        let caller = Caller::with_output(config(library(&tmp)), fake.factory(), on_event);
        caller.say(&[Phrase::Score(60)]);
        drop(caller);
        assert!(fake.0.lock().unwrap().opened <= 1);
    }
}
