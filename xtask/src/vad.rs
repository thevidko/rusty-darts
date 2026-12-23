//! A simple energy-based voice activity detector used by `record` to stop
//! after the speaker finishes. It only decides when to stop recording; the
//! recognizer has its own endpointer.
//!
//! Audio is split into 20 ms frames. The noise floor is a low percentile of
//! the frame levels over the last few seconds, so it follows fluctuating
//! background (music, a noisy room) and recovers by itself if it was wrong;
//! an utterance is short, so it never dominates the window. Digital silence
//! (stream start-up) is ignored. Speech is a frame clearly above both the
//! floor and an absolute minimum, onset needs a few speech frames in a row,
//! and the end is a long enough run of non-speech after onset.

/// Tuning for [`Vad`]. Times are in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    pub sample_rate: u32,
    pub frame_ms: u32,
    /// Frame level must exceed the noise floor by this much (dB).
    pub margin_db: f32,
    /// Frames quieter than this are never speech (dBFS).
    pub min_speech_dbfs: f32,
    /// Consecutive speech frames needed for onset.
    pub onset_frames: u32,
    /// Silence after speech that ends the utterance.
    pub hangover_ms: u32,
    /// Hard limit on the recording.
    pub max_ms: u32,
    /// Length of the level history the floor is taken from.
    pub floor_window_ms: u32,
    /// Percentile of the history used as the floor, 0.0–1.0.
    pub floor_percentile: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: darts_voice::SAMPLE_RATE,
            frame_ms: 20,
            margin_db: 9.0,
            min_speech_dbfs: -55.0,
            onset_frames: 5,
            hangover_ms: 800,
            max_ms: 6000,
            floor_window_ms: 3000,
            floor_percentile: 0.3,
        }
    }
}

/// What the detector concluded so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VadState {
    /// No speech yet.
    Waiting,
    /// Speech started at this sample index.
    Speaking { onset: usize },
    /// Speech from `onset` ended; enough silence followed.
    Ended { onset: usize, end: usize },
    /// The maximum duration was reached. `onset` is set if speech started.
    TimedOut { onset: Option<usize> },
}

impl VadState {
    pub fn is_finished(self) -> bool {
        matches!(self, VadState::Ended { .. } | VadState::TimedOut { .. })
    }
}

#[derive(Debug, Clone)]
pub struct Vad {
    cfg: VadConfig,
    frame_len: usize,
    pending: Vec<i16>,
    /// Samples consumed into whole frames.
    position: usize,
    floor_db: Option<f32>,
    history: std::collections::VecDeque<f32>,
    run: u32,
    run_start: usize,
    onset: Option<usize>,
    /// End of the last speech frame.
    last_speech: usize,
    state: VadState,
    /// Level of the last frame in dBFS, for a meter.
    last_level: f32,
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        let frame_len = (cfg.sample_rate * cfg.frame_ms / 1000) as usize;
        Self {
            cfg,
            frame_len,
            pending: Vec::with_capacity(frame_len),
            position: 0,
            floor_db: None,
            history: std::collections::VecDeque::new(),
            run: 0,
            run_start: 0,
            onset: None,
            last_speech: 0,
            state: VadState::Waiting,
            last_level: -96.0,
        }
    }

    pub fn state(&self) -> VadState {
        self.state
    }

    /// Level of the most recent frame in dBFS (-96 for silence).
    pub fn level_dbfs(&self) -> f32 {
        self.last_level
    }

    pub fn noise_floor_dbfs(&self) -> Option<f32> {
        self.floor_db
    }

    /// Feeds samples and returns the updated state. Samples after the
    /// detector finished are ignored.
    pub fn push(&mut self, samples: &[i16]) -> VadState {
        for &s in samples {
            if self.state.is_finished() {
                break;
            }
            self.pending.push(s);
            if self.pending.len() == self.frame_len {
                let frame = std::mem::take(&mut self.pending);
                self.frame(&frame);
                self.pending = frame;
                self.pending.clear();
            }
        }
        self.state
    }

    fn ms_to_samples(&self, ms: u32) -> usize {
        (u64::from(self.cfg.sample_rate) * u64::from(ms) / 1000) as usize
    }

    fn frame(&mut self, frame: &[i16]) {
        let start = self.position;
        self.position += frame.len();
        let level = dbfs(frame);
        self.last_level = level;

        // Digital silence says nothing about the room.
        if level > DIGITAL_SILENCE_DBFS {
            let cap = (self.cfg.floor_window_ms / self.cfg.frame_ms).max(1) as usize;
            if self.history.len() == cap {
                self.history.pop_front();
            }
            self.history.push_back(level);
            let mut sorted: Vec<f32> = self.history.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let i = ((sorted.len() - 1) as f32 * self.cfg.floor_percentile).round() as usize;
            self.floor_db = Some(sorted[i]);
        }
        let floor = self.floor_db.unwrap_or(level);
        let is_speech = level > self.cfg.min_speech_dbfs && level > floor + self.cfg.margin_db;

        match self.state {
            VadState::Waiting => {
                if is_speech {
                    if self.run == 0 {
                        self.run_start = start;
                    }
                    self.run += 1;
                    if self.run >= self.cfg.onset_frames {
                        self.onset = Some(self.run_start);
                        self.last_speech = self.position;
                        self.state = VadState::Speaking {
                            onset: self.run_start,
                        };
                    }
                } else {
                    self.run = 0;
                }
            }
            VadState::Speaking { onset } => {
                if is_speech {
                    self.last_speech = self.position;
                } else if self.position - self.last_speech
                    >= self.ms_to_samples(self.cfg.hangover_ms)
                {
                    self.state = VadState::Ended {
                        onset,
                        end: self.last_speech,
                    };
                }
            }
            VadState::Ended { .. } | VadState::TimedOut { .. } => {}
        }

        if !self.state.is_finished() && self.position >= self.ms_to_samples(self.cfg.max_ms) {
            self.state = VadState::TimedOut { onset: self.onset };
        }
    }
}

/// Frames at or below this are treated as digital silence.
const DIGITAL_SILENCE_DBFS: f32 = -90.0;

/// RMS level of a frame in dBFS, floored at -96.
pub fn dbfs(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return -96.0;
    }
    let sum: f64 = frame.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum / frame.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        -96.0
    } else {
        (20.0 * rms.log10()).max(-96.0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prng::Rng;

    const SR: usize = 16_000;

    fn silence(ms: usize) -> Vec<i16> {
        vec![0; SR * ms / 1000]
    }

    fn noise(rng: &mut Rng, ms: usize, amplitude: f64) -> Vec<i16> {
        (0..SR * ms / 1000)
            .map(|_| ((rng.unit() * 2.0 - 1.0) * amplitude) as i16)
            .collect()
    }

    fn tone(ms: usize, amplitude: f64) -> Vec<i16> {
        (0..SR * ms / 1000)
            .map(|i| {
                let t = i as f64 / SR as f64;
                (amplitude * (2.0 * std::f64::consts::PI * 220.0 * t).sin()) as i16
            })
            .collect()
    }

    fn run(signal: &[i16], chunk: usize) -> Vad {
        let mut vad = Vad::new(VadConfig::default());
        for c in signal.chunks(chunk) {
            if vad.push(c).is_finished() {
                break;
            }
        }
        vad
    }

    #[test]
    fn level_of_full_scale_and_silence() {
        assert_eq!(dbfs(&[0; 320]), -96.0);
        let square: Vec<i16> = (0..320)
            .map(|i| if i % 2 == 0 { 32767 } else { -32767 })
            .collect();
        assert!(dbfs(&square) > -0.1);
        assert!((dbfs(&tone(20, 3277.0)) - (-23.0)).abs() < 0.5);
    }

    #[test]
    fn detects_onset_and_end_in_quiet() {
        let mut rng = Rng::new(1);
        let mut signal = noise(&mut rng, 500, 30.0);
        signal.extend(tone(700, 6000.0));
        signal.extend(noise(&mut rng, 2000, 30.0));
        let vad = run(&signal, 1600);
        let VadState::Ended { onset, end } = vad.state() else {
            panic!("{:?}", vad.state());
        };
        let ms = |s: usize| s * 1000 / SR;
        assert!((480..=540).contains(&ms(onset)), "onset {}", ms(onset));
        assert!((1180..=1220).contains(&ms(end)), "end {}", ms(end));
    }

    #[test]
    fn startup_silence_does_not_fake_a_floor() {
        // The stream starts with digital zeros, then a fluctuating room at
        // -40…-30 dBFS: that is background, not speech.
        let mut rng = Rng::new(5);
        let mut signal = silence(200);
        for i in 0..40 {
            let amplitude = if i % 2 == 0 { 600.0 } else { 1200.0 };
            signal.extend(noise(&mut rng, 100, amplitude));
        }
        assert_eq!(run(&signal, 320).state(), VadState::Waiting);
    }

    #[test]
    fn short_click_is_not_speech() {
        let mut rng = Rng::new(2);
        let mut signal = noise(&mut rng, 500, 30.0);
        signal.extend(tone(40, 20000.0));
        signal.extend(noise(&mut rng, 1000, 30.0));
        let vad = run(&signal, 320);
        assert_eq!(vad.state(), VadState::Waiting);
    }

    #[test]
    fn adapts_to_steady_background() {
        let mut rng = Rng::new(3);
        // Loud steady background (music-like), then speech 12 dB above it.
        let mut signal = noise(&mut rng, 1500, 2000.0);
        let speech: Vec<i16> = tone(600, 8000.0)
            .into_iter()
            .zip(noise(&mut rng, 600, 2000.0))
            .map(|(a, b)| a.saturating_add(b))
            .collect();
        signal.extend(speech);
        signal.extend(noise(&mut rng, 1500, 2000.0));
        let vad = run(&signal, 800);
        let VadState::Ended { onset, .. } = vad.state() else {
            panic!("{:?}", vad.state());
        };
        assert!((1480..=1560).contains(&(onset * 1000 / SR)));
    }

    #[test]
    fn quiet_speech_below_absolute_minimum_is_ignored() {
        // Digital silence floor; a -70 dBFS tone is above the floor but too
        // quiet to be speech.
        let mut signal = silence(300);
        signal.extend(tone(500, 10.0));
        signal.extend(silence(300));
        assert_eq!(run(&signal, 320).state(), VadState::Waiting);
    }

    #[test]
    fn times_out_without_end() {
        // Continuous "speech": 150 ms syllables with 150 ms gaps.
        let mut rng = Rng::new(4);
        let mut signal = silence(300);
        for _ in 0..25 {
            signal.extend(tone(150, 6000.0));
            signal.extend(noise(&mut rng, 150, 30.0));
        }
        let vad = run(&signal, 1600);
        assert!(matches!(vad.state(), VadState::TimedOut { onset: Some(_) }));
        let vad = run(&silence(7000), 1600);
        assert_eq!(vad.state(), VadState::TimedOut { onset: None });
    }
}
