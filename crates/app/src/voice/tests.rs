//! The voice flow without a microphone: a fake audio source and a fake
//! recognizer drive the real voice thread, and the real controller drives
//! a real match the way the app's glue does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use darts_core::event::InputSource;
use darts_storage::Store;
use darts_voice::phrases::PhraseBook;
use darts_voice::recognizer::{Recognition, SpeechRecognizer, Word};
use darts_voice::{Command, Utterance};

use super::caller::{CallerGate, GATE_TAIL};
use super::control::{Action, Answer, Context, Dropped, Pending, VoiceCtl};
use super::models;
use super::service::{
    self, AudioSource, Control, Engine, Event, MicHandle, MicStatus, OpenMic, Problem, Start,
    VoiceLink,
};
use crate::session::Session;
use crate::session::tests::{TestSource, config};
use crate::visit_flow::{Entry, Step, VisitFlow};

fn rec(text: &str, conf: f32, start: f32) -> Recognition {
    let mut t = start;
    Recognition {
        text: text.into(),
        words: text
            .split(' ')
            .map(|w| {
                let word = Word {
                    word: w.into(),
                    confidence: conf,
                    start: t,
                    end: t + 0.3,
                };
                t += 0.3;
                word
            })
            .collect(),
        alternatives: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// The voice thread with fakes

/// Returns a scripted result when a chunk starting with its marker is fed.
#[derive(Default)]
struct FakeLog {
    fed: Vec<i16>,
    resets: usize,
    grammars: Vec<Vec<String>>,
}

struct FakeRecognizer {
    script: HashMap<i16, Recognition>,
    log: Arc<Mutex<FakeLog>>,
}

impl SpeechRecognizer for FakeRecognizer {
    fn set_grammar(&mut self, phrases: &[String]) -> anyhow::Result<()> {
        self.log.lock().unwrap().grammars.push(phrases.to_vec());
        Ok(())
    }
    fn accept(&mut self, samples: &[i16]) -> anyhow::Result<Option<Recognition>> {
        let marker = samples.first().copied().unwrap_or(0);
        self.log.lock().unwrap().fed.push(marker);
        Ok(self.script.get(&marker).cloned())
    }
    fn flush(&mut self) -> anyhow::Result<Option<Recognition>> {
        Ok(None)
    }
    fn reset(&mut self) {
        self.log.lock().unwrap().resets += 1;
    }
    fn missing_words(&self, _words: &[&str]) -> Vec<String> {
        Vec::new()
    }
}

struct FakeHandle;
impl MicHandle for FakeHandle {
    fn failed(&self) -> bool {
        false
    }
}

/// Hands the test a sender for each opened stream; fails while `fail`.
struct FakeSource {
    streams: Sender<Sender<Vec<i16>>>,
    opens: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
}

impl AudioSource for FakeSource {
    fn open(&mut self, _device: Option<&str>) -> anyhow::Result<OpenMic> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            anyhow::bail!("no input device");
        }
        let (tx, rx) = mpsc::channel();
        self.streams.send(tx).unwrap();
        Ok(OpenMic {
            name: "Fake mic".into(),
            chunks: rx,
            handle: Box::new(FakeHandle),
        })
    }
}

#[derive(Default)]
struct FakeGate(AtomicBool);
impl CallerGate for FakeGate {
    fn busy(&self, _now: Instant) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

struct Rig {
    link: VoiceLink,
    streams: Receiver<Sender<Vec<i16>>>,
    log: Arc<Mutex<FakeLog>>,
    opens: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
    gate: Arc<FakeGate>,
}

fn rig(script: &[(i16, Recognition)], fail_open: bool) -> Rig {
    let log = Arc::new(Mutex::new(FakeLog::default()));
    let recognizer = FakeRecognizer {
        script: script.iter().cloned().collect(),
        log: log.clone(),
    };
    let (streams_tx, streams) = mpsc::channel();
    let opens = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(fail_open));
    let gate = Arc::new(FakeGate::default());
    let source = FakeSource {
        streams: streams_tx,
        opens: opens.clone(),
        fail: fail.clone(),
    };
    let loader: service::EngineLoader = Box::new(move || {
        Ok(Engine {
            recognizer: Box::new(recognizer),
            book: PhraseBook::full(),
            report: Default::default(),
            model: "fake".into(),
            thresholds: Default::default(),
        })
    });
    let link = service::spawn(
        loader,
        Box::new(source),
        gate.clone(),
        Start::default(),
        Arc::new(|| {}),
    );
    Rig {
        link,
        streams,
        log,
        opens,
        fail,
        gate,
    }
}

const WAIT: Duration = Duration::from_secs(3);

impl Rig {
    /// The next event that is not a level reading.
    fn next(&self) -> Event {
        loop {
            match self.link.events.recv_timeout(WAIT).expect("an event") {
                Event::Level(_) => continue,
                e => return e,
            }
        }
    }

    /// Waits until `f` matches an event; panics on timeout.
    fn until(&self, what: &str, f: impl Fn(&Event) -> bool) -> Event {
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            if let Ok(e) = self.link.events.recv_timeout(Duration::from_millis(50))
                && f(&e)
            {
                return e;
            }
        }
        panic!("no {what} event");
    }

    /// No event other than levels for a while.
    fn quiet(&self) {
        let end = Instant::now() + Duration::from_millis(150);
        while Instant::now() < end {
            if let Ok(e) = self.link.events.recv_timeout(Duration::from_millis(20)) {
                assert!(matches!(e, Event::Level(_)), "unexpected {e:?}");
            }
        }
    }

    fn listen(&self) -> Sender<Vec<i16>> {
        assert!(matches!(self.next(), Event::Ready { .. }));
        self.link.send(Control::Listen(true));
        let stream = self.streams.recv_timeout(WAIT).expect("the mic opens");
        assert!(matches!(
            self.next(),
            Event::Mic(MicStatus::Listening { .. })
        ));
        stream
    }
}

/// 40 ms of silence carrying a marker the fake recognizer reacts to.
fn chunk(marker: i16) -> Vec<i16> {
    let mut c = vec![0i16; 640];
    c[0] = marker;
    c
}

/// The same, loud like speech.
fn loud(marker: i16) -> Vec<i16> {
    let mut c: Vec<i16> = (0..640)
        .map(|i| if i % 2 == 0 { 8000 } else { -8000 })
        .collect();
    c[0] = marker;
    c
}

#[test]
fn thread_hears_with_the_grammar_generation() {
    let r = rig(&[(1, rec("sixty", 0.95, 0.5))], false);
    let mic = r.listen();
    r.link.send(Control::Grammar {
        generation: 7,
        phrases: vec!["sixty".into()],
    });
    mic.send(chunk(1)).unwrap();
    match r.until("heard", |e| matches!(e, Event::Heard { .. })) {
        Event::Heard {
            generation,
            recognition,
            ..
        } => {
            assert_eq!(generation, 7);
            assert_eq!(recognition.text, "sixty");
        }
        _ => unreachable!(),
    }
    assert_eq!(r.log.lock().unwrap().grammars, [vec!["sixty".to_string()]]);
}

#[test]
fn speech_while_the_caller_speaks_is_discarded() {
    let r = rig(
        &[
            (2, rec("forty", 0.99, 0.5)),
            (3, rec("forty", 0.99, 0.0)),
            (4, rec("sixty", 0.99, 0.0)),
        ],
        false,
    );
    let mic = r.listen();
    let resets = r.log.lock().unwrap().resets;
    r.gate.0.store(true, Ordering::SeqCst);
    mic.send(chunk(2)).unwrap();
    assert!(matches!(r.next(), Event::Caller(true)));
    r.quiet();
    assert!(
        !r.log.lock().unwrap().fed.contains(&2),
        "caller audio never reaches the recognizer"
    );
    assert!(
        r.log.lock().unwrap().resets > resets,
        "reset when it starts"
    );
    // The tail: still gated right after the caller stops.
    r.gate.0.store(false, Ordering::SeqCst);
    mic.send(chunk(2)).unwrap();
    r.quiet();
    std::thread::sleep(GATE_TAIL + Duration::from_millis(50));
    // Someone is talking as the gate opens: the end of "one forty" said
    // over the caller is not trusted.
    mic.send(loud(3)).unwrap();
    assert!(matches!(r.next(), Event::Caller(false)));
    assert!(matches!(r.next(), Event::Overlapped));
    // The next utterance counts.
    mic.send(loud(4)).unwrap();
    match r.next() {
        Event::Heard { recognition, .. } => assert_eq!(recognition.text, "sixty"),
        e => panic!("{e:?}"),
    }
}

#[test]
fn a_quiet_moment_after_the_caller_clears_the_overlap() {
    let r = rig(&[(5, rec("eighty", 0.99, 0.0))], false);
    let mic = r.listen();
    r.gate.0.store(true, Ordering::SeqCst);
    mic.send(chunk(0)).unwrap();
    assert!(matches!(r.next(), Event::Caller(true)));
    r.gate.0.store(false, Ordering::SeqCst);
    std::thread::sleep(GATE_TAIL + Duration::from_millis(50));
    mic.send(loud(0)).unwrap();
    assert!(matches!(r.next(), Event::Caller(false)));
    // 160 ms of quiet, then speech: heard.
    for _ in 0..4 {
        mic.send(chunk(0)).unwrap();
    }
    mic.send(loud(5)).unwrap();
    match r.next() {
        Event::Heard { recognition, .. } => assert_eq!(recognition.text, "eighty"),
        e => panic!("{e:?}"),
    }
}

#[test]
fn a_grammar_change_does_not_drop_the_next_utterance() {
    // Vosk often starts the first word at the reset; that is not overlap.
    let r = rig(&[(6, rec("twenty six", 0.99, 0.0))], false);
    let mic = r.listen();
    r.link.send(Control::Grammar {
        generation: 2,
        phrases: vec!["twenty six".into()],
    });
    mic.send(loud(6)).unwrap();
    assert!(matches!(
        r.until("heard", |e| matches!(
            e,
            Event::Heard { .. } | Event::Overlapped
        )),
        Event::Heard { .. }
    ));
}

#[test]
fn mute_closes_the_microphone() {
    let r = rig(&[], false);
    let _mic = r.listen();
    r.link.send(Control::Mute(true));
    assert!(matches!(r.next(), Event::Mic(MicStatus::Closed)));
    r.quiet();
    assert_eq!(r.opens.load(Ordering::SeqCst), 1);
    r.link.send(Control::Mute(false));
    assert!(matches!(r.next(), Event::Mic(MicStatus::Listening { .. })));
    assert_eq!(r.opens.load(Ordering::SeqCst), 2);
    // Leaving the game screen closes it too.
    r.link.send(Control::Listen(false));
    assert!(matches!(r.next(), Event::Mic(MicStatus::Closed)));
}

#[test]
fn missing_microphone_is_reported_and_retried() {
    let r = rig(&[], true);
    assert!(matches!(r.next(), Event::Ready { .. }));
    r.link.send(Control::Listen(true));
    assert!(matches!(r.next(), Event::Mic(MicStatus::Unavailable(_))));
    r.fail.store(false, Ordering::SeqCst);
    r.link.send(Control::Retry);
    assert!(matches!(
        r.until("listening", |e| matches!(e, Event::Mic(_))),
        Event::Mic(MicStatus::Listening { .. })
    ));
    assert_eq!(r.opens.load(Ordering::SeqCst), 2);
}

#[test]
fn a_missing_model_is_reported_not_fatal() {
    let (tx, _streams) = mpsc::channel();
    let source = FakeSource {
        streams: tx,
        opens: Default::default(),
        fail: Default::default(),
    };
    let link = service::spawn(
        Box::new(|| Err(Problem::NoModel)),
        Box::new(source),
        Arc::new(FakeGate::default()),
        Start::default(),
        Arc::new(|| {}),
    );
    match link.events.recv_timeout(WAIT).unwrap() {
        Event::Failed(Problem::NoModel) => {}
        e => panic!("{e:?}"),
    }
}

#[test]
fn level_follows_loudness() {
    assert_eq!(service::level(&[]), 0.0);
    assert_eq!(service::level(&[0; 64]), 0.0);
    assert!(service::level(&[8000; 64]) > 0.8);
    let quiet = service::level(&[150; 64]);
    assert!(quiet > 0.0 && quiet < 0.3, "{quiet}");
}

// ---------------------------------------------------------------------------
// The controller against a real match

/// A match driven the way `voice::ui::apply` drives the app.
struct Game {
    store: Store,
    src: TestSource,
    session: Session,
    flow: Option<VisitFlow>,
    ctl: VoiceCtl,
}

impl Game {
    fn new(start: u16) -> Self {
        let store = Store::open_in_memory().unwrap();
        let mut src = TestSource::default();
        let session = Session::start(&store, &mut src, config(2, start, 3)).unwrap();
        let m = models::measured(models::DEFAULT_MODEL).unwrap();
        let mut g = Game {
            store,
            src,
            session,
            flow: None,
            ctl: VoiceCtl::new(PhraseBook::full(), m.thresholds),
        };
        g.ctl.sync(g.ctx());
        g
    }

    fn ctx(&self) -> Context {
        if let Some(q) = self.flow.as_ref().and_then(|f| f.question()) {
            let r = q.choices();
            return Context::Question {
                min: *r.start(),
                max: *r.end(),
            };
        }
        let st = self.session.state();
        match st.current_player() {
            Some(p) => Context::Scoring {
                remaining: st.remaining(p),
                turn: st.events().len() as u64,
            },
            None => Context::MatchOver,
        }
    }

    fn remaining(&self, player: usize) -> u16 {
        self.session.state().remaining(player)
    }

    fn grammar(&self) -> Vec<String> {
        self.ctl.grammar_for(self.ctx())
    }

    /// Speaks `text` with confidence `conf`; carries out the action.
    fn say(&mut self, text: &str, conf: f32) -> Action {
        let ctx = self.ctx();
        let generation = self.ctl.generation();
        let a = self.ctl.heard(generation, &rec(text, conf, 0.5), ctx);
        self.apply(a.clone());
        a
    }

    /// A visit said with confidence, any darts-at-double question
    /// answered "none".
    fn visit(&mut self, text: &str) {
        assert!(
            matches!(self.say(text, 0.99), Action::Record { .. }),
            "{text}"
        );
        while let Context::Question { min: 0, .. } = self.ctx() {
            assert_eq!(self.say("none", 0.99), Action::Answer(0));
        }
    }

    fn key(&mut self, answer: Answer) -> Action {
        let ctx = self.ctx();
        let a = self.ctl.resolve(answer, ctx, "");
        self.apply(a.clone());
        a
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Record(v) => {
                self.flow = None;
                self.session.record(&self.store, &mut self.src, v).unwrap();
            }
            Step::Ask(_) => {}
            Step::Refuse(r) => panic!("refused {r:?}"),
        }
    }

    fn enter(&mut self, entry: Entry) {
        let st = self.session.state();
        let p = st.current_player().unwrap();
        let (flow, step) = VisitFlow::begin(p, st.remaining(p), entry, InputSource::Voice, true);
        self.flow = flow;
        self.step(step);
    }

    fn apply(&mut self, a: Action) {
        match a {
            Action::Record { total, .. } => self.enter(Entry::Total(total)),
            Action::Bust { .. } => self.enter(Entry::Bust),
            Action::Undo => {
                self.session.undo(&self.store, &mut self.src).unwrap();
            }
            Action::Answer(n) => {
                let step = self.flow.as_mut().unwrap().answer(n);
                self.step(step);
            }
            Action::CancelQuestion => self.flow = None,
            _ => {}
        }
        let ctx = self.ctx();
        self.ctl.sync(ctx);
    }
}

#[test]
fn confident_total_is_recorded() {
    let mut g = Game::new(501);
    assert!(matches!(
        g.say("one forty", 0.95),
        Action::Record { total: 140, .. }
    ));
    assert_eq!(g.remaining(0), 361);
    // A -teen/-ty total needs the high-risk threshold (0.85 for the small
    // model, as measured).
    assert!(matches!(
        g.say("sixty", 0.9),
        Action::Record { total: 60, .. }
    ));
    assert_eq!(g.remaining(1), 441);
}

#[test]
fn unsure_total_asks_then_yes_records() {
    let mut g = Game::new(501);
    let a = g.say("forty five", 0.6);
    assert_eq!(
        a,
        Action::Ask(Pending {
            meaning: Utterance::Total(45),
            either: None
        })
    );
    assert_eq!(g.remaining(0), 501, "nothing changes until answered");
    let mut grammar = g.grammar();
    grammar.sort();
    assert_eq!(grammar, ["no", "undo", "yes"]);
    assert!(matches!(
        g.say("yes", 0.95),
        Action::Record { total: 45, .. }
    ));
    assert_eq!(g.remaining(0), 456);
    assert!(g.ctl.pending.is_none());
}

#[test]
fn unsure_total_then_no_or_timeout_discards() {
    let mut g = Game::new(501);
    g.say("forty five", 0.6);
    assert_eq!(g.say("no", 0.95), Action::Dropped(Dropped::Declined));
    assert_eq!(g.remaining(0), 501);
    g.say("forty five", 0.6);
    // A doubtful "yes" is not an answer: the question stays.
    assert_eq!(g.say("yes", 0.5), Action::Ignore);
    assert!(g.ctl.pending.is_some());
    assert_eq!(g.ctl.expire(), Action::Dropped(Dropped::NoAnswer));
    assert_eq!(g.remaining(0), 501);
    assert_eq!(g.ctl.expire(), Action::Ignore);
}

#[test]
fn teen_ty_guess_asks_either_and_takes_the_spoken_number() {
    let mut g = Game::new(501);
    let a = g.say("sixty", 0.6);
    assert_eq!(
        a,
        Action::Ask(Pending {
            meaning: Utterance::Total(60),
            either: Some((16, 60))
        })
    );
    let grammar = g.grammar();
    assert!(grammar.contains(&"sixteen".to_string()) && grammar.contains(&"sixty".to_string()));
    assert!(matches!(
        g.say("sixteen", 0.95),
        Action::Record { total: 16, .. }
    ));
    assert_eq!(g.remaining(0), 485);
    // Keys: 1 is the lower number, 2 the higher.
    g.say("seventy", 0.6);
    assert!(matches!(
        g.key(Answer::Total(70)),
        Action::Record { total: 70, .. }
    ));
    assert_eq!(g.remaining(1), 431);
}

#[test]
fn either_only_when_the_partner_fits() {
    // 50 left: 16 fits, 60 does not, so the question is just "16?".
    let mut g = Game::new(301);
    for t in [140, 100, 111, 100] {
        g.visit(&darts_voice::phrases::canonical(Utterance::Total(t)));
    }
    assert_eq!(g.remaining(0), 50);
    assert_eq!(
        g.say("sixteen", 0.6),
        Action::Ask(Pending {
            meaning: Utterance::Total(16),
            either: None
        })
    );
}

#[test]
fn impossible_or_contradicting_totals_are_refused_with_the_reason() {
    let mut g = Game::new(501);
    assert_eq!(
        g.say("one seventy nine", 0.99),
        Action::Refused {
            total: 179,
            remaining: Some(501)
        }
    );
    assert_eq!(g.remaining(0), 501);
    // 120 left: 140 is more than that.
    for t in [180, 100, 180, 100] {
        g.say(&darts_voice::phrases::canonical(Utterance::Total(t)), 0.99);
    }
    assert_eq!(g.remaining(0), 141);
    g.say("twenty one", 0.99);
    g.say("one hundred", 0.99);
    assert_eq!(g.remaining(0), 120);
    assert_eq!(
        g.say("one forty", 0.99),
        Action::Refused {
            total: 140,
            remaining: Some(120)
        }
    );
    assert_eq!(g.remaining(0), 120);
}

#[test]
fn undo_by_voice_voids_the_last_visit() {
    let mut g = Game::new(501);
    g.say("one hundred", 0.99);
    assert_eq!(g.remaining(0), 401);
    assert_eq!(g.say("undo", 0.99), Action::Undo);
    assert_eq!(g.remaining(0), 501);
    assert!(matches!(g.ctx(), Context::Scoring { remaining: 501, .. }));
}

#[test]
fn bust_and_remaining_by_voice() {
    let mut g = Game::new(501);
    assert!(matches!(g.say("bust", 0.99), Action::Bust { .. }));
    assert_eq!(g.remaining(0), 501);
    assert!(
        matches!(g.ctx(), Context::Scoring { remaining: 501, .. }),
        "player 2 now"
    );
    assert_eq!(g.say("remaining", 0.99), Action::Remaining);
}

#[test]
fn a_checkout_is_finished_without_the_keyboard() {
    let mut g = Game::new(301);
    for t in ["one eighty", "one hundred", "eighty one", "one hundred"] {
        g.visit(t);
    }
    assert_eq!(g.remaining(0), 40);
    assert!(matches!(
        g.say("forty", 0.99),
        Action::Record { total: 40, .. }
    ));
    // Which dart finished it?
    assert_eq!(g.ctx(), Context::Question { min: 1, max: 3 });
    assert!(g.grammar().contains(&"second".to_string()));
    assert_eq!(g.say("second", 0.95), Action::Answer(2));
    // How many darts at a double?
    assert_eq!(g.ctx(), Context::Question { min: 1, max: 2 });
    assert_eq!(g.say("two", 0.95), Action::Answer(2));
    assert!(g.flow.is_none());
    assert_eq!(g.session.state().legs_won_in_set()[0], 1, "the leg is won");
}

#[test]
fn undo_during_a_question_forgets_the_visit() {
    let mut g = Game::new(301);
    for t in ["one eighty", "one hundred", "eighty one", "one hundred"] {
        g.visit(t);
    }
    g.say("forty", 0.99);
    assert!(matches!(g.ctx(), Context::Question { .. }));
    assert_eq!(g.say("undo", 0.99), Action::CancelQuestion);
    assert!(matches!(g.ctx(), Context::Scoring { remaining: 40, .. }));
    assert_eq!(g.session.state().legs_won_in_set()[0], 0);
}

#[test]
fn pause_listens_only_for_resume() {
    let mut g = Game::new(501);
    assert_eq!(g.say("pause", 0.99), Action::Paused);
    assert_eq!(g.grammar(), ["resume"]);
    assert_eq!(g.say("sixty", 0.99), Action::Ignore);
    assert_eq!(g.remaining(0), 501);
    assert_eq!(g.say("resume", 0.99), Action::Resumed);
    assert!(matches!(g.say("sixty", 0.99), Action::Record { .. }));
    assert_eq!(g.remaining(0), 441);
}

#[test]
fn results_under_an_old_grammar_are_ignored() {
    let mut g = Game::new(501);
    let old = g.ctl.generation();
    g.say("one hundred", 0.99);
    assert!(g.ctl.generation() > old);
    let ctx = g.ctx();
    assert_eq!(
        g.ctl.heard(old, &rec("sixty", 0.99, 0.5), ctx),
        Action::Ignore
    );
}

#[test]
fn background_talk_shows_nothing() {
    let mut g = Game::new(501);
    for text in ["", "[unk]", "[unk] sixty", "sixty please"] {
        assert_eq!(g.say(text, 0.99), Action::Ignore, "{text:?}");
    }
    assert_eq!(
        g.say("forty five", 0.2),
        Action::Ignore,
        "too unsure to ask"
    );
}

#[test]
fn settings_test_acts_on_nothing() {
    let mut ctl = VoiceCtl::new(PhraseBook::full(), Default::default());
    ctl.sync(Context::Test);
    let g = ctl.generation();
    match ctl.heard(g, &rec("ton eighty", 0.99, 0.5), Context::Test) {
        Action::Test { heard, .. } => assert_eq!(heard, "ton eighty"),
        a => panic!("{a:?}"),
    }
    assert!(ctl.grammar_for(Context::Off).is_empty());
    assert_eq!(
        ctl.grammar_for(Context::MatchOver),
        PhraseBook::full()
            .phrases_for(Utterance::Command(Command::Undo))
            .to_vec()
    );
}

// ---------------------------------------------------------------------------
// The real recognizer, from a recording (needs the models and the user's
// samples, which are not in git): `cargo test -p darts-app -- --ignored`.

/// Streams a WAV file like a microphone, then a second of silence.
struct WavSource(std::path::PathBuf);

impl AudioSource for WavSource {
    fn open(&mut self, _device: Option<&str>) -> anyhow::Result<OpenMic> {
        let samples = darts_voice::audio::read_wav_16k_mono(&self.0)?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let silence = vec![0i16; 16_000];
            for c in samples.chunks(640).chain(silence.chunks(640)) {
                if tx.send(c.to_vec()).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        });
        Ok(OpenMic {
            name: "WAV".into(),
            chunks: rx,
            handle: Box::new(FakeHandle),
        })
    }
}

#[test]
#[ignore = "needs models/ and samples/oche-1 from the oche"]
fn real_vosk_hears_a_recording_through_the_whole_pipeline() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let wav = root.join("samples/oche-1/0001.wav"); // "one twenty one", 128 left
    let link = service::spawn(
        super::vosk_loader_in(Some(vec![root.join("models")]), None),
        Box::new(WavSource(wav)),
        Arc::new(FakeGate::default()),
        Start::default(),
        Arc::new(|| {}),
    );
    let mut ctl = match link.events.recv_timeout(Duration::from_secs(30)).unwrap() {
        Event::Ready {
            book,
            report,
            model,
            thresholds,
        } => {
            assert_eq!(model, models::DEFAULT_MODEL);
            assert!(report.is_clean(), "{report:?}");
            VoiceCtl::new(book, thresholds)
        }
        e => panic!("{e:?}"),
    };
    let ctx = Context::Scoring {
        remaining: 128,
        turn: 1,
    };
    let (generation, phrases) = ctl.sync(ctx).unwrap();
    link.send(Control::Grammar {
        generation,
        phrases,
    });
    link.send(Control::Listen(true));
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        match link.events.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Heard {
                generation,
                recognition,
                latency,
            }) => {
                eprintln!("heard {recognition:?} latency {latency:?}");
                let a = ctl.heard(generation, &recognition, ctx);
                assert!(matches!(a, Action::Record { total: 121, .. }), "{a:?}");
                return;
            }
            Ok(e) => eprintln!("{e:?}"),
            Err(_) => {}
        }
    }
    panic!("nothing heard");
}

/// Diagnostic: runs recordings named in `DARTS_WAVS` ("id:remaining,…")
/// through the app's pipeline and prints what the app would do.
#[test]
#[ignore = "diagnostic; needs models/ and samples/oche-1"]
fn real_vosk_diagnose_recordings() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = std::env::var("DARTS_WAVS").unwrap_or_default();
    for item in list.split(',').filter(|s| !s.is_empty()) {
        let (id, rem) = item.split_once(':').unwrap();
        let remaining: u16 = rem.parse().unwrap();
        let wav = root.join(format!("samples/oche-1/{id}.wav"));
        let link = service::spawn(
            super::vosk_loader_in(Some(vec![root.join("models")]), None),
            Box::new(WavSource(wav)),
            Arc::new(FakeGate::default()),
            Start::default(),
            Arc::new(|| {}),
        );
        let mut ctl = match link.events.recv_timeout(Duration::from_secs(30)).unwrap() {
            Event::Ready {
                book, thresholds, ..
            } => VoiceCtl::new(book, thresholds),
            e => panic!("{e:?}"),
        };
        let ctx = Context::Scoring { remaining, turn: 1 };
        let (generation, phrases) = ctl.sync(ctx).unwrap();
        link.send(Control::Grammar {
            generation,
            phrases,
        });
        link.send(Control::Listen(true));
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end {
            if let Ok(Event::Heard {
                generation,
                recognition,
                ..
            }) = link.events.recv_timeout(Duration::from_millis(200))
            {
                let a = ctl.heard(generation, &recognition, ctx);
                eprintln!(
                    "{id} rem {remaining}: heard {:?} -> {a:?}",
                    recognition.text
                );
            }
        }
    }
}

#[test]
fn an_unsure_fifty_asks_fifteen_or_fifty() {
    let mut g = Game::new(501);
    let a = g.say("fifty", 0.6);
    eprintln!("{a:?}");
    assert_eq!(
        a,
        Action::Ask(Pending {
            meaning: Utterance::Total(50),
            either: Some((15, 50))
        })
    );
}
