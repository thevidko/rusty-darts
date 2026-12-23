//! Live voice recognition test from the oche.
//!
//! Listens on the microphone, recognizes with Vosk restricted to the phrases
//! valid now, and prints one line per utterance: the text, per-word
//! confidences, the decision and the latency from the end of speech. With
//! `--remaining` it simulates a leg. With `--wav` it runs files through the
//! same pipeline instead of the microphone.
//!
//! Ctrl-C exits.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use darts_voice::audio::{self, Microphone};
use darts_voice::decision::{self, Decision, Rejection, Thresholds};
use darts_voice::grammar::{self, Expect};
use darts_voice::phrases::PhraseBook;
use darts_voice::recognizer::{Recognition, SpeechRecognizer};
use darts_voice::risk::is_high_risk;
use darts_voice::vosk::{
    self, ConfidenceMode, Endpoint, ModelOptions, VoskModel, VoskOptions, VoskRecognizer,
};
use darts_voice::{Command, Dart, SAMPLE_RATE, Utterance};

/// Every user-facing string of this program.
mod strings {
    use darts_voice::Utterance;
    use darts_voice::decision::Rejection;
    use darts_voice::phrases::canonical;

    pub const ABOUT: &str = "Try darts voice recognition live from the oche";
    pub const LOADING: &str = "Loading Vosk model";
    pub const VOCAB_OK: &str = "Vocabulary: every word is known to the model.";
    pub const VOCAB_MISSING: &str = "Vocabulary: words missing from the model:";
    pub const VOCAB_FALLBACK: &str = "  using a fallback for";
    pub const VOCAB_UNAVAILABLE: &str = "  cannot be said with this model:";
    pub const DEVICES: &str = "Input devices (default first):";
    pub const NO_DEVICES: &str = "No input devices found.";
    pub const LISTENING: &str = "● listening on";
    pub const MIC_ERROR: &str = "● microphone error:";
    pub const MIC_RETRY: &str = "retrying every second; keyboard scoring would continue";
    pub const RECOGNIZER_ERROR: &str = "● recognizer error (utterance dropped):";
    pub const MIC_LOST: &str = "● microphone stopped delivering audio";
    pub const PAUSED: &str = "● paused; say \"resume\"";
    pub const RESUMED: &str = "● listening again";
    pub const IGNORED_PAUSED: &str = "ignored while paused";
    pub const WAITING_ANSWER: &str = "waiting for yes or no";
    pub const CONFIRMED: &str = "confirmed";
    pub const DISCARDED: &str = "discarded";
    pub const UNDONE: &str = "undone";
    pub const NOTHING_TO_UNDO: &str = "nothing to undo";
    pub const BUST: &str = "BUST";
    pub const LEG_WON: &str = "GAME SHOT, leg won; starting again from";
    pub const REMAINING: &str = "remaining";
    pub const NO_LEG: &str = "(no leg simulated; pass --remaining)";
    pub const ENDPOINT_USAGE: &str = "--endpoint takes three seconds values, e.g. 0.25,0.4,0.6";
    pub const RTF: &str = "Real-time factor";
    pub const NOTHING_HEARD: &str = "nothing recognized";
    pub const UNVERIFIED_LATENCY: &str =
        "latency excludes the audio device buffer (not measurable here)";

    /// "Sixty?"
    pub fn confirm_prompt(meaning: Utterance) -> String {
        let text = canonical(meaning);
        let mut chars = text.chars();
        match chars.next() {
            Some(first) => format!("{}{}?", first.to_uppercase(), chars.as_str()),
            None => "?".to_string(),
        }
    }

    pub fn meaning(meaning: Utterance) -> String {
        match meaning {
            Utterance::Total(t) => t.to_string(),
            other => canonical(other),
        }
    }

    pub fn rejection(r: Rejection) -> String {
        match r {
            Rejection::NotUnderstood => "not understood".to_string(),
            Rejection::NotValidNow(m) => format!("{} is not possible now", meaning(m)),
            Rejection::TooUncertain(m) => format!("{} is too uncertain to ask", meaning(m)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Mode {
    /// The player calls visit totals ("one forty").
    Total,
    /// The player calls single darts ("treble twenty").
    Dart,
}

#[derive(Debug, Parser)]
#[command(about = strings::ABOUT)]
struct Args {
    /// Path to libvosk.so, or the directory containing it.
    #[arg(long, default_value = vosk::DEFAULT_LIB_PATH)]
    lib: PathBuf,
    /// Vosk model directory (must support a runtime grammar).
    #[arg(long, default_value = vosk::DEFAULT_MODEL_DIR)]
    model: PathBuf,
    /// Input device name (see --list-devices); default device if omitted.
    #[arg(long)]
    device: Option<String>,
    /// List input devices and exit.
    #[arg(long)]
    list_devices: bool,
    /// Simulate a leg starting from this score; the grammar then offers only
    /// totals that fit.
    #[arg(long)]
    remaining: Option<u16>,
    /// What the player calls.
    #[arg(long, value_enum, default_value_t = Mode::Total)]
    mode: Mode,
    /// Minimum word confidence to record without asking.
    #[arg(long)]
    accept: Option<f32>,
    /// Minimum word confidence to record a -teen/-ty total without asking.
    #[arg(long)]
    accept_high_risk: Option<f32>,
    /// Below this word confidence an utterance is ignored, not confirmed.
    #[arg(long)]
    confirm: Option<f32>,
    /// Use Vosk's n-best list of this size instead of per-word confidence.
    #[arg(long)]
    alternatives: Option<u32>,
    /// Trailing silence in seconds that ends an utterance, for Kaldi
    /// endpoint rules 2, 3 and 4 (confident, unsure, always), e.g.
    /// "0.25,0.4,0.6". Default: the model's own.
    #[arg(long, value_delimiter = ',')]
    endpoint: Option<Vec<f32>>,
    /// Print Vosk's raw JSON for each result.
    #[arg(long)]
    raw: bool,
    /// Run these WAV files through the pipeline instead of the microphone.
    #[arg(long, num_args = 1..)]
    wav: Vec<PathBuf>,
}

/// A simulated leg so the grammar follows the score like in the real app.
struct Leg {
    mode: Mode,
    start: Option<u16>,
    remaining: Option<u16>,
    /// Score at the start of the current visit (dart mode).
    visit_start: Option<u16>,
    darts_in_visit: u8,
    /// Previous states for "undo".
    history: Vec<(Option<u16>, Option<u16>, u8)>,
    /// Waiting for yes/no about this meaning.
    pending: Option<Utterance>,
    paused: bool,
}

impl Leg {
    fn new(mode: Mode, start: Option<u16>) -> Self {
        Self {
            mode,
            start,
            remaining: start,
            visit_start: start,
            darts_in_visit: 0,
            history: Vec::new(),
            pending: None,
            paused: false,
        }
    }

    fn expect(&self) -> Expect {
        if self.pending.is_some() {
            return Expect::Confirm;
        }
        match self.mode {
            Mode::Total => Expect::Total {
                remaining: self.remaining,
            },
            Mode::Dart => Expect::Dart {
                remaining: self.remaining,
            },
        }
    }

    fn save(&mut self) {
        self.history
            .push((self.remaining, self.visit_start, self.darts_in_visit));
    }

    /// Applies a recorded score and describes the result.
    fn score(&mut self, meaning: Utterance) -> String {
        let Some(r) = self.remaining else {
            return strings::NO_LEG.to_string();
        };
        self.save();
        match meaning {
            Utterance::Total(t) => {
                if t > r || r - t == 1 {
                    format!("{} → {} {r}", strings::BUST, strings::REMAINING)
                } else if r == t {
                    self.new_leg()
                } else {
                    self.remaining = Some(r - t);
                    format!("→ {} {}", strings::REMAINING, r - t)
                }
            }
            Utterance::Dart(d) => self.dart(r, d),
            Utterance::Command(_) => String::new(),
        }
    }

    fn dart(&mut self, r: u16, d: Dart) -> String {
        let points = d.points();
        let visit_start = self.visit_start.unwrap_or(r);
        if points > r || r - points == 1 || (r == points && !d.is_double()) {
            self.remaining = Some(visit_start);
            self.end_visit();
            return format!("{} → {} {visit_start}", strings::BUST, strings::REMAINING);
        }
        if r == points {
            return self.new_leg();
        }
        self.remaining = Some(r - points);
        self.darts_in_visit += 1;
        if self.darts_in_visit == 3 {
            self.end_visit();
        }
        format!("→ {} {}", strings::REMAINING, r - points)
    }

    fn end_visit(&mut self) {
        self.visit_start = self.remaining;
        self.darts_in_visit = 0;
    }

    fn new_leg(&mut self) -> String {
        self.remaining = self.start;
        self.end_visit();
        self.history.clear();
        format!("{} {}", strings::LEG_WON, self.start.unwrap_or(0))
    }

    fn bust(&mut self) -> String {
        let Some(start) = self.visit_start else {
            return strings::BUST.to_string();
        };
        self.save();
        self.remaining = Some(start);
        self.end_visit();
        format!("{} → {} {start}", strings::BUST, strings::REMAINING)
    }

    fn undo(&mut self) -> String {
        match self.history.pop() {
            Some((remaining, visit_start, darts)) => {
                self.remaining = remaining;
                self.visit_start = visit_start;
                self.darts_in_visit = darts;
                match remaining {
                    Some(r) => format!("{} → {} {r}", strings::UNDONE, strings::REMAINING),
                    None => strings::UNDONE.to_string(),
                }
            }
            None => strings::NOTHING_TO_UNDO.to_string(),
        }
    }

    /// Handles a decision and returns what happened, for the output line.
    fn apply(&mut self, decision: Decision) -> String {
        if self.paused {
            return match decision {
                Decision::Accept(Utterance::Command(Command::Resume)) => {
                    self.paused = false;
                    strings::RESUMED.to_string()
                }
                _ => strings::IGNORED_PAUSED.to_string(),
            };
        }
        if let Some(pending) = self.pending {
            return match decision {
                Decision::Accept(Utterance::Command(Command::Yes)) => {
                    self.pending = None;
                    format!("{} {}", strings::CONFIRMED, self.handle(pending))
                }
                Decision::Accept(Utterance::Command(Command::No | Command::Undo)) => {
                    self.pending = None;
                    strings::DISCARDED.to_string()
                }
                _ => strings::WAITING_ANSWER.to_string(),
            };
        }
        match decision {
            Decision::Accept(m) => self.handle(m),
            Decision::Confirm(m) => {
                self.pending = Some(m);
                strings::WAITING_ANSWER.to_string()
            }
            Decision::Reject(_) => String::new(),
        }
    }

    fn handle(&mut self, meaning: Utterance) -> String {
        match meaning {
            Utterance::Command(Command::Undo) => self.undo(),
            Utterance::Command(Command::Bust) => self.bust(),
            Utterance::Command(Command::Remaining) => match self.remaining {
                Some(r) => format!("{} {r}", strings::REMAINING),
                None => strings::NO_LEG.to_string(),
            },
            Utterance::Command(Command::Pause) => {
                self.paused = true;
                strings::PAUSED.to_string()
            }
            Utterance::Command(_) => String::new(),
            score => self.score(score),
        }
    }
}

/// Formats one result line.
fn report(
    recognition: &Recognition,
    decision: Decision,
    latency: Option<Duration>,
    outcome: &str,
) -> String {
    let words: Vec<String> = recognition
        .words
        .iter()
        .map(|w| format!("{} {:.2}", w.word, w.confidence))
        .collect();
    let verdict = match decision {
        Decision::Accept(m) => format!("ACCEPT {}", strings::meaning(m)),
        Decision::Confirm(m) => format!("CONFIRM \"{}\"", strings::confirm_prompt(m)),
        Decision::Reject(r) => format!("REJECT {}", strings::rejection(r)),
    };
    let meaning = match decision {
        Decision::Accept(m) | Decision::Confirm(m) => Some(m),
        Decision::Reject(Rejection::NotValidNow(m) | Rejection::TooUncertain(m)) => Some(m),
        Decision::Reject(Rejection::NotUnderstood) => None,
    };
    let risk = if meaning.is_some_and(is_high_risk) {
        "  HIGH-RISK"
    } else {
        ""
    };
    let alternatives = if recognition.alternatives.len() > 1 {
        let list: Vec<String> = recognition
            .alternatives
            .iter()
            .map(|a| format!("{:?} {:.1}", a.text, a.score))
            .collect();
        format!("  n-best [{}]", list.join(", "))
    } else {
        String::new()
    };
    let latency = latency
        .map(|l| format!("  latency {} ms", l.as_millis()))
        .unwrap_or_default();
    format!(
        "{:?} ({})  {verdict}{risk}{latency}{alternatives}  {outcome}",
        recognition.text,
        words.join(", ")
    )
}

struct Session {
    book: PhraseBook,
    rec: VoskRecognizer,
    thresholds: Thresholds,
    leg: Leg,
    raw: bool,
}

impl Session {
    fn update_grammar(&mut self) -> anyhow::Result<()> {
        let phrases = grammar::grammar(&self.book, self.leg.expect());
        self.rec.set_grammar(&phrases)
    }

    /// Decides, applies and prints one recognition.
    fn handle(
        &mut self,
        recognition: &Recognition,
        latency: Option<Duration>,
    ) -> anyhow::Result<()> {
        if self.raw
            && let Some(json) = self.rec.last_raw_json()
        {
            println!("{json}");
        }
        let expect = self.leg.expect();
        let decision = decision::decide(&self.book, recognition, expect, &self.thresholds);
        let outcome = self.leg.apply(decision);
        println!("{}", report(recognition, decision, latency, &outcome));
        if let Decision::Confirm(m) = decision
            && self.leg.pending == Some(m)
        {
            println!("  {}", strings::confirm_prompt(m));
        }
        self.update_grammar()
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.list_devices {
        let devices = audio::input_devices()?;
        if devices.is_empty() {
            println!("{}", strings::NO_DEVICES);
        } else {
            println!("{}", strings::DEVICES);
            for d in devices {
                println!("  {d}");
            }
        }
        return Ok(());
    }

    println!("{} {}", strings::LOADING, args.model.display());
    let model_options = ModelOptions {
        endpoint: match args.endpoint.as_deref() {
            None => None,
            Some(&[rule2, rule3, rule4]) => Some(Endpoint {
                rule2,
                rule3,
                rule4,
            }),
            Some(_) => anyhow::bail!(strings::ENDPOINT_USAGE),
        },
        ..ModelOptions::default()
    };
    let model = VoskModel::load_with(&args.lib, &args.model, &model_options)?;
    let (book, report) = PhraseBook::build(|w| model.knows_word(w));
    if report.is_clean() {
        println!("{}", strings::VOCAB_OK);
    } else {
        let missing: Vec<&str> = report.missing_words.iter().map(String::as_str).collect();
        println!("{} {}", strings::VOCAB_MISSING, missing.join(", "));
        for (meaning, phrases) in &report.using_fallback {
            println!(
                "{} {}: {}",
                strings::VOCAB_FALLBACK,
                strings::meaning(*meaning),
                phrases.join(" / ")
            );
        }
        for meaning in &report.unavailable {
            println!(
                "{} {}",
                strings::VOCAB_UNAVAILABLE,
                strings::meaning(*meaning)
            );
        }
    }

    let defaults = Thresholds::default();
    let thresholds = Thresholds {
        accept: args.accept.unwrap_or(defaults.accept),
        accept_high_risk: args.accept_high_risk.unwrap_or(defaults.accept_high_risk),
        confirm: args.confirm.unwrap_or(defaults.confirm),
    };
    let options = match args.alternatives {
        Some(n) => VoskOptions {
            max_alternatives: n,
            mode: ConfidenceMode::Alternatives,
        },
        None => VoskOptions::default(),
    };
    let leg = Leg::new(args.mode, args.remaining);
    let phrases = grammar::grammar(&book, leg.expect());
    let rec = VoskRecognizer::with_grammar(&model, options, &phrases)?;
    let mut session = Session {
        book,
        rec,
        thresholds,
        leg,
        raw: args.raw,
    };

    if args.wav.is_empty() {
        run_microphone(&mut session, args.device.as_deref())
    } else {
        run_files(&mut session, &args.wav)
    }
}

/// Feeds WAV files through the pipeline as fast as possible, each as one
/// utterance. Latency is the
/// audio the endpointer needed after the end of speech plus the time to
/// process the chunk that produced the result.
fn run_files(session: &mut Session, files: &[PathBuf]) -> anyhow::Result<()> {
    let mut decode = Duration::ZERO;
    let mut audio_secs = 0.0;
    for path in files {
        let samples = audio::read_wav_16k_mono(path)?;
        audio_secs += samples.len() as f64 / f64::from(SAMPLE_RATE);
        // Each file stands alone: a question raised by the previous file is
        // dropped (the score simulation with --remaining carries on).
        session.leg.pending = None;
        session.update_grammar()?;
        session.rec.reset();
        print!("{}: ", file_label(path));
        let mut heard = false;
        for chunk in samples.chunks(640) {
            let started = Instant::now();
            let result = session.rec.accept(chunk)?;
            let took = started.elapsed();
            decode += took;
            if let Some(r) = result {
                heard = true;
                let latency = file_latency(&r, session.rec.samples_fed(), took);
                session.handle(&r, latency)?;
            }
        }
        let started = Instant::now();
        let result = session.rec.flush()?;
        let took = started.elapsed();
        decode += took;
        if let Some(r) = result {
            heard = true;
            let latency = file_latency(&r, session.rec.samples_fed(), took);
            session.handle(&r, latency)?;
        }
        if !heard {
            println!("{}", strings::NOTHING_HEARD);
        }
    }
    if audio_secs > 0.0 {
        println!(
            "{}: {:.3} ({:.2} s for {audio_secs:.1} s of audio)",
            strings::RTF,
            decode.as_secs_f64() / audio_secs,
            decode.as_secs_f64()
        );
    }
    Ok(())
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn file_latency(r: &Recognition, fed: u64, processing: Duration) -> Option<Duration> {
    let end = r.speech_end()?;
    let after = (fed as f64 / f64::from(SAMPLE_RATE) - f64::from(end)).max(0.0);
    Some(Duration::from_secs_f64(after) + processing)
}

/// Opens the microphone, retrying every second until it works.
fn open_microphone(device: Option<&str>) -> (Microphone, Receiver<Vec<i16>>) {
    loop {
        match Microphone::open(device) {
            Ok((mic, chunks)) => {
                println!("{} {} ({})", strings::LISTENING, mic.name(), mic.format());
                return (mic, chunks);
            }
            Err(e) => {
                println!("{} {e:#} ({})", strings::MIC_ERROR, strings::MIC_RETRY);
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

fn run_microphone(session: &mut Session, device: Option<&str>) -> anyhow::Result<()> {
    println!("{}", strings::UNVERIFIED_LATENCY);
    loop {
        let (mic, chunks) = open_microphone(device);
        session.rec.reset();
        loop {
            match chunks.recv_timeout(Duration::from_millis(200)) {
                Ok(chunk) => {
                    let received = Instant::now();
                    let result = match session.rec.accept(&chunk) {
                        Ok(result) => result,
                        Err(e) => {
                            println!("{} {e:#}", strings::RECOGNIZER_ERROR);
                            session.rec.reset();
                            None
                        }
                    };
                    if let Some(r) = result {
                        let latency = r.speech_end().map(|end| {
                            let after = (session.rec.samples_fed() as f64 / f64::from(SAMPLE_RATE)
                                - f64::from(end))
                            .max(0.0);
                            let speech_end_at = received
                                .checked_sub(Duration::from_secs_f64(after))
                                .unwrap_or(received);
                            speech_end_at.elapsed()
                        });
                        session.handle(&r, latency)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    println!("{}", strings::MIC_LOST);
                    break;
                }
            }
            if let Some(e) = mic.take_error() {
                println!("{} {e}", strings::MIC_ERROR);
            }
            if mic.has_failed() {
                println!("{} ({})", strings::MIC_LOST, strings::MIC_RETRY);
                break;
            }
        }
        drop(mic);
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leg_simulation_follows_bust_rules() {
        let mut leg = Leg::new(Mode::Total, Some(100));
        assert_eq!(
            leg.expect(),
            Expect::Total {
                remaining: Some(100)
            }
        );
        leg.handle(Utterance::Total(60));
        assert_eq!(leg.remaining, Some(40));
        leg.handle(Utterance::Total(39));
        assert_eq!(leg.remaining, Some(40), "leaving 1 is a bust");
        leg.handle(Utterance::Command(Command::Undo));
        leg.handle(Utterance::Command(Command::Undo));
        assert_eq!(leg.remaining, Some(100));
        leg.handle(Utterance::Total(100));
        assert_eq!(leg.remaining, Some(100), "checkout starts a new leg");
    }

    #[test]
    fn darts_bust_back_to_visit_start() {
        let mut leg = Leg::new(Mode::Dart, Some(40));
        leg.handle(Utterance::Dart(Dart::Single(20)));
        assert_eq!(leg.remaining, Some(20));
        leg.handle(Utterance::Dart(Dart::Single(20)));
        assert_eq!(leg.remaining, Some(40), "zero without a double is a bust");
        leg.handle(Utterance::Dart(Dart::Double(20)));
        assert_eq!(leg.remaining, Some(40), "checkout, new leg");
        assert!(leg.history.is_empty());
    }

    #[test]
    fn confirmation_flow() {
        let mut leg = Leg::new(Mode::Total, Some(501));
        leg.apply(Decision::Confirm(Utterance::Total(60)));
        assert_eq!(leg.expect(), Expect::Confirm);
        leg.apply(Decision::Accept(Utterance::Command(Command::No)));
        assert_eq!(leg.remaining, Some(501));
        leg.apply(Decision::Confirm(Utterance::Total(60)));
        leg.apply(Decision::Accept(Utterance::Command(Command::Yes)));
        assert_eq!(leg.remaining, Some(441));
        assert_eq!(
            leg.expect(),
            Expect::Total {
                remaining: Some(441)
            }
        );
    }

    #[test]
    fn pause_ignores_scores_until_resume() {
        let mut leg = Leg::new(Mode::Total, Some(501));
        leg.apply(Decision::Accept(Utterance::Command(Command::Pause)));
        leg.apply(Decision::Accept(Utterance::Total(60)));
        assert_eq!(leg.remaining, Some(501));
        leg.apply(Decision::Accept(Utterance::Command(Command::Resume)));
        leg.apply(Decision::Accept(Utterance::Total(60)));
        assert_eq!(leg.remaining, Some(441));
    }

    #[test]
    fn prompt_text() {
        assert_eq!(strings::confirm_prompt(Utterance::Total(60)), "Sixty?");
        assert_eq!(
            strings::confirm_prompt(Utterance::Total(140)),
            "One hundred and forty?"
        );
    }
}
