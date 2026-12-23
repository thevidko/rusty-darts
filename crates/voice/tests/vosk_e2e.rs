//! End-to-end tests against the real `libvosk.so` and English model.
//!
//! They run only when the library and model exist under `models/` (see
//! `xtask` for the download) and test audio is available; otherwise they
//! print why they were skipped and pass.
//!
//! Test audio comes from either:
//! - `DARTS_VOICE_TEST_WAVS`: a directory with `<phrase_with_underscores>.wav`
//!   files, e.g. `one_hundred_and_forty.wav`, or
//! - Piper: `DARTS_PIPER` (binary, default `piper` on `PATH`) and
//!   `DARTS_PIPER_VOICE` (an `.onnx` voice). Files are synthesized into a
//!   temporary directory and deleted afterwards.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use darts_voice::audio::read_wav_16k_mono;
use darts_voice::decision::{Decision, Thresholds, decide};
use darts_voice::grammar::{Expect, grammar};
use darts_voice::phrases::PhraseBook;
use darts_voice::recognizer::{Recognition, SpeechRecognizer};
use darts_voice::vosk::{ConfidenceMode, VoskModel, VoskOptions, VoskRecognizer};
use darts_voice::{Command as VoiceCommand, Dart, SAMPLE_RATE, Utterance};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_model() -> Option<VoskModel> {
    let root = workspace_root();
    let lib = std::env::var_os("DARTS_VOSK_LIB")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(darts_voice::vosk::DEFAULT_LIB_PATH));
    let model = std::env::var_os("DARTS_VOSK_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(darts_voice::vosk::DEFAULT_MODEL_DIR));
    if !lib.exists() || !model.exists() {
        eprintln!(
            "SKIPPED: Vosk library or model missing ({}, {})",
            lib.display(),
            model.display()
        );
        return None;
    }
    match VoskModel::load(&lib, &model) {
        Ok(m) => Some(m),
        Err(e) => panic!("library and model exist but failed to load: {e:#}"),
    }
}

/// Where test audio comes from.
struct Audio {
    dir: PathBuf,
    temp: bool,
    piper: Option<(PathBuf, PathBuf)>,
}

impl Audio {
    fn find() -> Option<Self> {
        if let Some(dir) = std::env::var_os("DARTS_VOICE_TEST_WAVS") {
            return Some(Self {
                dir: dir.into(),
                temp: false,
                piper: None,
            });
        }
        let voice = std::env::var_os("DARTS_PIPER_VOICE").map(PathBuf::from)?;
        let piper = std::env::var_os("DARTS_PIPER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("piper"));
        let dir = std::env::temp_dir().join(format!(
            "darts-voice-e2e-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).ok()?;
        Some(Self {
            dir,
            temp: true,
            piper: Some((piper, voice)),
        })
    }

    /// 16 kHz mono samples of `phrase`, with half a second of silence after
    /// it so the endpointer can fire.
    fn samples(&self, phrase: &str) -> Vec<i16> {
        let path = self.dir.join(format!("{}.wav", phrase.replace(' ', "_")));
        if !path.exists()
            && let Some((piper, voice)) = &self.piper
        {
            let mut child = Command::new(piper)
                .arg("-m")
                .arg(voice)
                .arg("-f")
                .arg(&path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("cannot run piper");
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("piper stdin")
                .write_all(phrase.as_bytes())
                .expect("write to piper");
            assert!(child.wait().expect("piper").success(), "piper failed");
        }
        let mut samples = read_wav_16k_mono(&path)
            .unwrap_or_else(|e| panic!("no test audio for {phrase:?}: {e:#}"));
        samples.extend(std::iter::repeat_n(0, SAMPLE_RATE as usize / 2));
        samples
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        if self.temp {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn setup() -> Option<(VoskModel, Audio)> {
    let model = load_model()?;
    let Some(audio) = Audio::find() else {
        eprintln!("SKIPPED: no test audio (set DARTS_VOICE_TEST_WAVS or DARTS_PIPER_VOICE)");
        return None;
    };
    Some((model, audio))
}

/// Feeds samples in 40 ms chunks like the microphone does, then flushes.
fn recognize(rec: &mut VoskRecognizer, samples: &[i16]) -> Option<Recognition> {
    let mut result = None;
    for chunk in samples.chunks(640) {
        if let Some(r) = rec.accept(chunk).expect("accept") {
            result = Some(r);
        }
    }
    if result.is_none() {
        result = rec.flush().expect("flush");
    }
    result
}

#[test]
fn vocabulary_is_complete_for_the_small_model() {
    let Some(model) = load_model() else { return };
    let (_, report) = PhraseBook::build(|w| model.knows_word(w));
    eprintln!("vocabulary report: {report:?}");
    assert!(model.knows_word("sixty"));
    assert!(!model.knows_word("qwertzuiopasdf"));
    assert!(report.unavailable.is_empty(), "{report:?}");
    assert!(model.supports_grammar());
}

#[test]
fn totals_darts_and_answers_end_to_end() {
    let Some((model, audio)) = setup() else {
        return;
    };
    let (book, _) = PhraseBook::build(|w| model.knows_word(w));
    let mut rec = VoskRecognizer::new(&model, VoskOptions::default()).expect("recognizer");
    let total = Expect::Total { remaining: None };
    let cases = [
        ("one hundred and forty", total, Utterance::Total(140)),
        ("one forty", total, Utterance::Total(140)),
        ("ton eighty", total, Utterance::Total(180)),
        ("sixty", total, Utterance::Total(60)),
        ("forty five", total, Utterance::Total(45)),
        ("no score", total, Utterance::Total(0)),
        ("undo", total, Utterance::Command(VoiceCommand::Undo)),
        (
            "treble twenty",
            Expect::Dart { remaining: None },
            Utterance::Dart(Dart::Treble(20)),
        ),
        (
            "double sixteen",
            Expect::Dart {
                remaining: Some(32),
            },
            Utterance::Dart(Dart::Double(16)),
        ),
        (
            "yes",
            Expect::Confirm,
            Utterance::Command(VoiceCommand::Yes),
        ),
        ("no", Expect::Confirm, Utterance::Command(VoiceCommand::No)),
    ];
    let lenient = Thresholds {
        accept: 0.0,
        accept_high_risk: 0.0,
        confirm: 0.0,
    };
    let mut decode_secs = 0.0;
    let mut audio_secs = 0.0;
    for (phrase, expect, meaning) in cases {
        let samples = audio.samples(phrase);
        rec.set_grammar(&grammar(&book, expect)).expect("grammar");
        rec.reset();
        let started = Instant::now();
        let r = recognize(&mut rec, &samples);
        decode_secs += started.elapsed().as_secs_f64();
        audio_secs += samples.len() as f64 / f64::from(SAMPLE_RATE);
        let r = r.unwrap_or_else(|| panic!("nothing recognized for {phrase:?}"));
        eprintln!(
            "{phrase:?} -> {:?} conf {:?} end {:?} raw {}",
            r.text,
            r.min_word_confidence(),
            r.speech_end(),
            rec.last_raw_json().unwrap_or("")
        );
        assert_eq!(r.text, phrase);
        assert_eq!(
            decide(&book, &r, expect, &lenient),
            Decision::Accept(meaning),
            "{phrase}"
        );
        let end = r.speech_end().expect("word times");
        assert!(end > 0.0 && end <= audio_secs as f32 + 1.0);
    }
    eprintln!(
        "real-time factor: {:.3} ({decode_secs:.2} s for {audio_secs:.2} s of audio)",
        decode_secs / audio_secs
    );
}

#[test]
fn speech_outside_the_grammar_is_not_scored() {
    let Some((model, audio)) = setup() else {
        return;
    };
    let (book, _) = PhraseBook::build(|w| model.knows_word(w));
    let expect = Expect::Total { remaining: None };
    let mut rec =
        VoskRecognizer::with_grammar(&model, VoskOptions::default(), &grammar(&book, expect))
            .expect("recognizer");
    let samples = audio.samples("what a lovely day it is");
    let r = recognize(&mut rec, &samples);
    eprintln!("junk -> {r:?} raw {:?}", rec.last_raw_json());
    if let Some(r) = r {
        let d = decide(&book, &r, expect, &Thresholds::default());
        assert!(matches!(d, Decision::Reject(_)), "{d:?} for {:?}", r.text);
    }
}

#[test]
fn alternatives_mode_reports_n_best() {
    let Some((model, audio)) = setup() else {
        return;
    };
    let (book, _) = PhraseBook::build(|w| model.knows_word(w));
    let options = VoskOptions {
        max_alternatives: 5,
        mode: ConfidenceMode::Alternatives,
    };
    let g = grammar(&book, Expect::Total { remaining: None });
    let mut rec = VoskRecognizer::with_grammar(&model, options, &g).expect("recognizer");
    for phrase in ["sixty", "sixteen"] {
        let samples = audio.samples(phrase);
        rec.reset();
        let r = recognize(&mut rec, &samples).expect("recognized");
        eprintln!(
            "{phrase:?} -> {r:?}\nraw {}",
            rec.last_raw_json().unwrap_or("")
        );
        assert_eq!(r.text, phrase);
        assert!(!r.alternatives.is_empty());
        assert_eq!(r.alternatives[0].text, phrase);
        let c = r.min_word_confidence().expect("words");
        assert!((0.0..=1.0).contains(&c));
    }
}

#[test]
fn word_times_follow_samples_fed_across_utterances() {
    let Some((model, audio)) = setup() else {
        return;
    };
    let (book, _) = PhraseBook::build(|w| model.knows_word(w));
    let g = grammar(&book, Expect::Total { remaining: None });
    let mut rec =
        VoskRecognizer::with_grammar(&model, VoskOptions::default(), &g).expect("recognizer");
    let first = audio.samples("sixty");
    let second = audio.samples("one forty");
    let r1 = recognize(&mut rec, &first).expect("first");
    let fed_before_second = rec.samples_fed();
    let r2 = recognize(&mut rec, &second).expect("second");
    let origin = fed_before_second as f32 / SAMPLE_RATE as f32;
    eprintln!(
        "first end {:?}, second start {:?} end {:?}, second audio starts at {origin}",
        r1.speech_end(),
        r2.words.first().map(|w| w.start),
        r2.speech_end()
    );
    let start2 = r2.words.first().expect("words").start;
    assert!(
        start2 >= origin - 0.05,
        "word times are relative to the last reset, not the utterance"
    );
    rec.reset();
    assert_eq!(rec.samples_fed(), 0);
    let r3 = recognize(&mut rec, &first).expect("after reset");
    assert!((r3.speech_end().unwrap() - r1.speech_end().unwrap()).abs() < 0.1);
}

#[test]
fn grammar_follows_the_game_state() {
    let Some((model, audio)) = setup() else {
        return;
    };
    let (book, _) = PhraseBook::build(|w| model.knows_word(w));
    let mut rec = VoskRecognizer::new(&model, VoskOptions::default()).expect("recognizer");
    let samples = audio.samples("sixty");
    // With 40 left, 60 is not offered, so it must not be heard as 60.
    rec.set_grammar(&grammar(
        &book,
        Expect::Total {
            remaining: Some(40),
        },
    ))
    .expect("grammar");
    let r = recognize(&mut rec, &samples);
    let expect = Expect::Total {
        remaining: Some(40),
    };
    if let Some(r) = &r {
        eprintln!("sixty with 40 left -> {:?}", r.text);
        assert_ne!(
            decide(&book, r, expect, &Thresholds::default()),
            Decision::Accept(Utterance::Total(60))
        );
    }
    // Switching back between utterances works.
    rec.set_grammar(&grammar(
        &book,
        Expect::Total {
            remaining: Some(501),
        },
    ))
    .expect("grammar");
    let r = recognize(&mut rec, &samples).expect("recognized");
    assert_eq!(r.text, "sixty");
}
