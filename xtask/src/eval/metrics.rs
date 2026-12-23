//! Scoring recognitions against labels, threshold calibration and
//! confusion pairs. Pure functions over stored recognitions, so the
//! recognizer runs once and decisions can be recomputed many times.

use std::collections::BTreeMap;

use darts_voice::decision::{Decision, Thresholds, decide};
use darts_voice::grammar::{Expect, interpret};
use darts_voice::phrases::PhraseBook;
use darts_voice::recognizer::Recognition;
use darts_voice::risk::{confusable_partner, is_high_risk};
use darts_voice::{Dart, Utterance};
use serde::{Deserialize, Serialize};

use crate::dataset::{Condition, Context, Expected};

/// One final result the engine produced while a sample was fed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Final {
    pub recognition: Recognition,
    /// Audio position (s, from the start of the file) at the end of the
    /// chunk that produced the result, or the end of the fed audio for a
    /// flush.
    pub audio_pos_s: f32,
    /// Wall-clock time spent in the call that produced the result.
    pub wall_s: f32,
    /// True if the result only came from the final flush, not from the
    /// engine's endpointer.
    pub at_flush: bool,
}

/// Everything recognized for one sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleRun {
    pub id: String,
    pub expected: Expected,
    pub condition: Condition,
    pub context: Context,
    pub finals: Vec<Final>,
    /// Length of the recording, without the appended silence.
    pub audio_s: f32,
}

/// The decision for a whole sample and which final it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SampleDecision {
    pub decision: Decision,
    pub final_index: Option<usize>,
}

/// Decides a sample the way the live app would: every final is decided on
/// its own and the first one that is not rejected is acted on. If all are
/// rejected, the first non-empty final is reported.
pub fn decide_sample(
    book: &PhraseBook,
    run: &SampleRun,
    thresholds: &Thresholds,
) -> SampleDecision {
    let expect = Expect::from(run.context);
    let mut first_reject = None;
    for (i, f) in run.finals.iter().enumerate() {
        let d = decide(book, &f.recognition, expect, thresholds);
        if !matches!(d, Decision::Reject(_)) {
            return SampleDecision {
                decision: d,
                final_index: Some(i),
            };
        }
        if first_reject.is_none() && !f.recognition.text.is_empty() {
            first_reject = Some((d, i));
        }
    }
    match first_reject {
        Some((decision, i)) => SampleDecision {
            decision,
            final_index: Some(i),
        },
        None => SampleDecision {
            decision: Decision::Reject(darts_voice::decision::Rejection::NotUnderstood),
            final_index: None,
        },
    }
}

/// Seconds from the end of speech to the result being available, as if
/// live: the audio that followed the last word before the engine emitted
/// the result, plus the processing time of that call. `None` without word
/// timings.
pub fn latency_s(f: &Final) -> Option<f32> {
    let end = f.recognition.speech_end()?;
    Some((f.audio_pos_s - end).max(0.0) + f.wall_s)
}

/// Latencies of every sample the app responded to (recorded or asked
/// about). Rejected results produce no response and are left out.
pub fn response_latencies(book: &PhraseBook, runs: &[SampleRun], t: &Thresholds) -> Vec<f64> {
    runs.iter()
        .filter_map(|r| {
            let d = decide_sample(book, r, t);
            if matches!(d.decision, Decision::Reject(_)) {
                return None;
            }
            d.final_index
                .and_then(|i| latency_s(&r.finals[i]))
                .map(f64::from)
        })
        .collect()
}

/// How one sample turned out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Recorded the right meaning without asking.
    CorrectAccepted,
    /// Asked "Sixty?" with the right meaning.
    CorrectAsked,
    /// Speech that must not be scored was ignored.
    CorrectRejected,
    /// Recorded a different meaning without asking.
    WrongAccepted,
    /// Asked about a different meaning (the user would say no).
    WrongAsked,
    /// Expected a meaning, got nothing.
    Missed,
    /// Recorded something from speech that must not be scored.
    FalseAccepted,
    /// Asked about something from speech that must not be scored.
    FalseAsked,
}

pub fn classify(expected: Expected, decision: Decision) -> Outcome {
    match (expected.meaning(), decision) {
        (Some(e), Decision::Accept(m)) if m == e => Outcome::CorrectAccepted,
        (Some(e), Decision::Confirm(m)) if m == e => Outcome::CorrectAsked,
        (Some(_), Decision::Accept(_)) => Outcome::WrongAccepted,
        (Some(_), Decision::Confirm(_)) => Outcome::WrongAsked,
        (Some(_), Decision::Reject(_)) => Outcome::Missed,
        (None, Decision::Reject(_)) => Outcome::CorrectRejected,
        (None, Decision::Accept(_)) => Outcome::FalseAccepted,
        (None, Decision::Confirm(_)) => Outcome::FalseAsked,
    }
}

/// Counts of outcomes for a group of samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub n: usize,
    pub correct_accepted: usize,
    pub correct_asked: usize,
    pub correct_rejected: usize,
    pub wrong_accepted: usize,
    pub wrong_asked: usize,
    pub missed: usize,
    pub false_accepted: usize,
    pub false_asked: usize,
}

impl Stats {
    pub fn add(&mut self, outcome: Outcome) {
        self.n += 1;
        match outcome {
            Outcome::CorrectAccepted => self.correct_accepted += 1,
            Outcome::CorrectAsked => self.correct_asked += 1,
            Outcome::CorrectRejected => self.correct_rejected += 1,
            Outcome::WrongAccepted => self.wrong_accepted += 1,
            Outcome::WrongAsked => self.wrong_asked += 1,
            Outcome::Missed => self.missed += 1,
            Outcome::FalseAccepted => self.false_accepted += 1,
            Outcome::FalseAsked => self.false_asked += 1,
        }
    }

    /// Right meaning (accepted or asked), or a negative ignored.
    pub fn correct(&self) -> usize {
        self.correct_accepted + self.correct_asked + self.correct_rejected
    }

    /// Recorded without asking, but wrong.
    pub fn recorded_wrongly(&self) -> usize {
        self.wrong_accepted + self.false_accepted
    }

    pub fn asked(&self) -> usize {
        self.correct_asked + self.wrong_asked + self.false_asked
    }

    pub fn false_triggers(&self) -> usize {
        self.false_accepted + self.false_asked
    }

    /// Samples not settled correctly without a question.
    pub fn not_handled_silently(&self) -> usize {
        self.n - self.correct_accepted - self.correct_rejected
    }

    pub fn rate(&self, count: usize) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            count as f64 / self.n as f64
        }
    }
}

/// Report groups a sample belongs to (besides "all").
pub fn categories(expected: Expected) -> Vec<&'static str> {
    match expected {
        Expected::Total(t) => {
            if is_high_risk(Utterance::Total(t)) {
                vec!["totals", "totals: high-risk -teen/-ty"]
            } else {
                vec!["totals", "totals: other"]
            }
        }
        Expected::Command(_) => vec!["commands"],
        Expected::Dart(_) => vec!["darts"],
        Expected::None => vec!["negatives"],
    }
}

/// Stats for every sample, per category and per condition.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Breakdown {
    pub all: Stats,
    pub by_category: BTreeMap<&'static str, Stats>,
    pub by_condition: BTreeMap<&'static str, Stats>,
}

pub fn breakdown(book: &PhraseBook, runs: &[SampleRun], thresholds: &Thresholds) -> Breakdown {
    let mut b = Breakdown::default();
    for run in runs {
        let outcome = classify(run.expected, decide_sample(book, run, thresholds).decision);
        b.all.add(outcome);
        for c in categories(run.expected) {
            b.by_category.entry(c).or_default().add(outcome);
        }
        b.by_condition
            .entry(run.condition.name())
            .or_default()
            .add(outcome);
    }
    b
}

/// Wrong accepts that involve a -teen/-ty total on either side.
pub fn high_risk_wrong_accepts(book: &PhraseBook, runs: &[SampleRun], t: &Thresholds) -> usize {
    runs.iter()
        .filter(|run| {
            let d = decide_sample(book, run, t).decision;
            match (run.expected.meaning(), d) {
                (e, Decision::Accept(m)) if e != Some(m) => {
                    is_high_risk(m) || e.is_some_and(is_high_risk)
                }
                _ => false,
            }
        })
        .count()
}

/// The milestone 1 criteria.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Criteria {
    pub totals_correct: f64,
    pub totals_recorded_wrongly: f64,
    pub all_recorded_wrongly: f64,
    pub latency_p95_s: Option<f64>,
    pub pass_correct: bool,
    pub pass_wrong: bool,
    pub pass_latency: bool,
}

impl Criteria {
    pub const MIN_TOTALS_CORRECT: f64 = 0.97;
    pub const MAX_RECORDED_WRONGLY: f64 = 0.01;
    pub const MAX_LATENCY_P95_S: f64 = 1.0;

    pub fn evaluate(b: &Breakdown, latency_p95_s: Option<f64>) -> Self {
        let totals = b.by_category.get("totals").copied().unwrap_or_default();
        let totals_correct = totals.rate(totals.correct());
        let totals_recorded_wrongly = totals.rate(totals.recorded_wrongly());
        let all_recorded_wrongly = b.all.rate(b.all.recorded_wrongly());
        Self {
            totals_correct,
            totals_recorded_wrongly,
            all_recorded_wrongly,
            latency_p95_s,
            pass_correct: totals.n > 0 && totals_correct >= Self::MIN_TOTALS_CORRECT,
            pass_wrong: b.all.n > 0
                && totals_recorded_wrongly <= Self::MAX_RECORDED_WRONGLY
                && all_recorded_wrongly <= Self::MAX_RECORDED_WRONGLY,
            pass_latency: latency_p95_s.is_some_and(|p| p <= Self::MAX_LATENCY_P95_S),
        }
    }

    pub fn pass(&self) -> bool {
        self.pass_correct && self.pass_wrong && self.pass_latency
    }
}

/// p50, p95 and max of `values` (nearest-rank). `None` if empty.
pub fn percentiles(values: &[f64]) -> Option<(f64, f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let rank = |p: f64| {
        let i = ((p * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1;
        v[i]
    };
    Some((rank(0.50), rank(0.95), v[v.len() - 1]))
}

/// The calibration result.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Recommendation {
    pub thresholds: Thresholds,
    /// Recorded-wrongly ≤ 1% was reachable.
    pub wrong_limit_met: bool,
    /// No wrong accepts involving a -teen/-ty total at these thresholds.
    pub zero_high_risk_wrong: bool,
    pub stats: Stats,
}

fn grid(lo: f32, hi: f32, step: f32) -> Vec<f32> {
    let n = ((hi - lo) / step).round() as usize;
    (0..=n)
        .map(|i| ((lo + i as f32 * step) * 1000.0).round() / 1000.0)
        .collect()
}

/// Recommends thresholds from the stored recognitions.
///
/// 1. Over `accept` and `accept_high_risk` in 0.50–1.00 (step 0.01, with
///    `accept_high_risk ≥ accept`): keep the points where recorded-wrongly
///    is at most 1% of all samples and, if any point manages it, no wrong
///    accept involves a -teen/-ty total. Among those, minimise the samples
///    not settled silently (asked, missed or wrong); ties go to the higher
///    thresholds for margin.
/// 2. With those fixed, pick `confirm` in 0.00–`accept` maximising correct
///    results; ties go to fewer false triggers, then fewer questions, then
///    the lower threshold.
pub fn recommend(book: &PhraseBook, runs: &[SampleRun]) -> Recommendation {
    let accepts = grid(0.50, 1.00, 0.01);
    let limit = (runs.len() as f64 * Criteria::MAX_RECORDED_WRONGLY).floor() as usize;
    // (thresholds, stats, high-risk wrong accepts)
    let mut points = Vec::new();
    for &a in &accepts {
        for &ahr in accepts.iter().filter(|&&x| x >= a) {
            let t = Thresholds {
                accept: a,
                accept_high_risk: ahr,
                confirm: 0.0,
            };
            let stats = breakdown(book, runs, &t).all;
            let hr = high_risk_wrong_accepts(book, runs, &t);
            points.push((t, stats, hr));
        }
    }
    let within: Vec<_> = points
        .iter()
        .filter(|(_, s, _)| s.recorded_wrongly() <= limit)
        .collect();
    let wrong_limit_met = !within.is_empty();
    let pool: Vec<_> = if wrong_limit_met {
        within
    } else {
        // Nothing meets the limit: take the least wrong points.
        let least = points
            .iter()
            .map(|(_, s, _)| s.recorded_wrongly())
            .min()
            .unwrap_or(0);
        points
            .iter()
            .filter(|(_, s, _)| s.recorded_wrongly() == least)
            .collect()
    };
    let zero_hr_exists = pool.iter().any(|(_, _, hr)| *hr == 0);
    let best = pool
        .into_iter()
        .filter(|(_, _, hr)| !zero_hr_exists || *hr == 0)
        .min_by(|(ta, sa, _), (tb, sb, _)| {
            sa.not_handled_silently()
                .cmp(&sb.not_handled_silently())
                .then(tb.accept.total_cmp(&ta.accept))
                .then(tb.accept_high_risk.total_cmp(&ta.accept_high_risk))
        });
    let Some(&(mut thresholds, _, hr)) = best else {
        return Recommendation {
            thresholds: Thresholds::default(),
            wrong_limit_met: false,
            zero_high_risk_wrong: false,
            stats: Stats::default(),
        };
    };

    // Most correct, then fewest false triggers, then fewest questions, then
    // the lowest threshold (most lenient towards unseen data).
    let mut best_confirm: Option<(f32, Stats)> = None;
    for c in grid(0.0, thresholds.accept, 0.01) {
        let t = Thresholds {
            confirm: c,
            ..thresholds
        };
        let s = breakdown(book, runs, &t).all;
        let key = |s: &Stats| {
            (
                std::cmp::Reverse(s.correct()),
                s.false_triggers(),
                s.asked(),
            )
        };
        if best_confirm.as_ref().is_none_or(|(_, b)| key(&s) < key(b)) {
            best_confirm = Some((c, s));
        }
    }
    let (confirm, stats) = best_confirm.unwrap_or((0.0, Stats::default()));
    thresholds.confirm = confirm;
    Recommendation {
        thresholds,
        wrong_limit_met,
        zero_high_risk_wrong: hr == 0,
        stats,
    }
}

/// A short label for reports: `60`, `T20`, `D16`, `S5`, `bull`, `undo`.
pub fn label(meaning: Option<Utterance>) -> String {
    match meaning {
        None => "(none)".into(),
        Some(Utterance::Total(t)) => t.to_string(),
        Some(Utterance::Dart(d)) => match d {
            Dart::Miss => "miss".into(),
            Dart::Single(n) => format!("S{n}"),
            Dart::Double(n) => format!("D{n}"),
            Dart::Treble(n) => format!("T{n}"),
            Dart::OuterBull => "outer bull".into(),
            Dart::Bull => "bull".into(),
        },
        Some(Utterance::Command(c)) => format!("{c:?}").to_lowercase(),
    }
}

/// One confusion: what was meant and what the engine heard instead.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Confusion {
    pub expected: String,
    pub recognized: String,
    pub count: usize,
    pub max_confidence: f32,
    /// The pair is a -teen/-ty pair (16 ↔ 60, 114 ↔ 140 …).
    pub teen_ty: bool,
}

/// Every final that parsed to a meaning other than the expected one,
/// regardless of thresholds, grouped and sorted by count.
pub fn confusions(book: &PhraseBook, runs: &[SampleRun]) -> Vec<Confusion> {
    let mut map: BTreeMap<(String, String), Confusion> = BTreeMap::new();
    for run in runs {
        let expect = Expect::from(run.context);
        let expected = run.expected.meaning();
        for f in &run.finals {
            let Some(heard) = interpret(book, &f.recognition.text, expect) else {
                continue;
            };
            if Some(heard) == expected {
                continue;
            }
            let teen_ty = match (expected, heard) {
                (Some(Utterance::Total(e)), Utterance::Total(h)) => {
                    confusable_partner(e) == Some(h)
                }
                _ => false,
            };
            let conf = darts_voice::decision::confidence(&f.recognition);
            let key = (label(expected), label(Some(heard)));
            let entry = map.entry(key.clone()).or_insert(Confusion {
                expected: key.0,
                recognized: key.1,
                count: 0,
                max_confidence: 0.0,
                teen_ty,
            });
            entry.count += 1;
            entry.max_confidence = entry.max_confidence.max(conf);
        }
    }
    let mut out: Vec<Confusion> = map.into_values().collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.expected.cmp(&b.expected)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_voice::Command;
    use darts_voice::decision::Rejection;
    use darts_voice::recognizer::Word;

    fn rec(text: &str, conf: f32) -> Recognition {
        Recognition {
            text: text.into(),
            words: text
                .split(' ')
                .filter(|w| !w.is_empty())
                .enumerate()
                .map(|(i, w)| Word {
                    word: w.into(),
                    confidence: conf,
                    start: 0.5 + i as f32 * 0.3,
                    end: 0.8 + i as f32 * 0.3,
                })
                .collect(),
            alternatives: Vec::new(),
        }
    }

    fn run(expected: Expected, finals: &[(&str, f32)]) -> SampleRun {
        let context = match expected {
            Expected::Dart(_) => Context::Dart { remaining: None },
            Expected::Command(Command::Yes | Command::No) => Context::Confirm,
            _ => Context::Total {
                remaining: Some(501),
            },
        };
        SampleRun {
            id: "x".into(),
            expected,
            condition: Condition::Quiet,
            context,
            finals: finals
                .iter()
                .map(|(t, c)| Final {
                    recognition: rec(t, *c),
                    audio_pos_s: 2.0,
                    wall_s: 0.01,
                    at_flush: false,
                })
                .collect(),
            audio_s: 2.0,
        }
    }

    const T: Thresholds = Thresholds {
        accept: 0.9,
        accept_high_risk: 0.97,
        confirm: 0.5,
    };

    #[test]
    fn outcome_classes() {
        let total = Expected::Total(60);
        let u = Utterance::Total;
        assert_eq!(
            classify(total, Decision::Accept(u(60))),
            Outcome::CorrectAccepted
        );
        assert_eq!(
            classify(total, Decision::Confirm(u(60))),
            Outcome::CorrectAsked
        );
        assert_eq!(
            classify(total, Decision::Accept(u(16))),
            Outcome::WrongAccepted
        );
        assert_eq!(
            classify(total, Decision::Confirm(u(16))),
            Outcome::WrongAsked
        );
        assert_eq!(
            classify(total, Decision::Reject(Rejection::NotUnderstood)),
            Outcome::Missed
        );
        let none = Expected::None;
        assert_eq!(
            classify(none, Decision::Reject(Rejection::NotUnderstood)),
            Outcome::CorrectRejected
        );
        assert_eq!(
            classify(none, Decision::Accept(u(40))),
            Outcome::FalseAccepted
        );
        assert_eq!(
            classify(none, Decision::Confirm(u(40))),
            Outcome::FalseAsked
        );
    }

    #[test]
    fn stats_rates() {
        let mut s = Stats::default();
        for o in [
            Outcome::CorrectAccepted,
            Outcome::CorrectAccepted,
            Outcome::CorrectAsked,
            Outcome::WrongAccepted,
            Outcome::FalseAsked,
            Outcome::CorrectRejected,
            Outcome::Missed,
            Outcome::FalseAccepted,
        ] {
            s.add(o);
        }
        assert_eq!(s.n, 8);
        assert_eq!(s.correct(), 4);
        assert_eq!(s.recorded_wrongly(), 2);
        assert_eq!(s.asked(), 2);
        assert_eq!(s.false_triggers(), 2);
        assert_eq!(s.not_handled_silently(), 5);
        assert!((s.rate(s.correct()) - 0.5).abs() < 1e-9);
        assert_eq!(Stats::default().rate(0), 0.0);
    }

    #[test]
    fn first_acted_final_wins() {
        let book = PhraseBook::full();
        // Noise before the call: "[unk]" then the real phrase.
        let r = run(Expected::Total(45), &[("[unk]", 0.9), ("forty five", 0.95)]);
        let d = decide_sample(&book, &r, &T);
        assert_eq!(d.decision, Decision::Accept(Utterance::Total(45)));
        assert_eq!(d.final_index, Some(1));
        // Nothing acted on: report the first non-empty final.
        let r = run(Expected::None, &[("", 0.0), ("[unk]", 0.9)]);
        let d = decide_sample(&book, &r, &T);
        assert_eq!(d.final_index, Some(1));
        assert_eq!(d.decision, Decision::Reject(Rejection::NotUnderstood));
        let r = run(Expected::None, &[]);
        assert_eq!(decide_sample(&book, &r, &T).final_index, None);
    }

    #[test]
    fn latency_from_last_word() {
        let f = Final {
            recognition: rec("one forty", 1.0),
            audio_pos_s: 1.9,
            wall_s: 0.05,
            at_flush: false,
        };
        // Last word ends at 1.1 s.
        assert!((latency_s(&f).unwrap() - 0.85).abs() < 1e-5);
        let none = Final {
            recognition: rec("", 0.0),
            ..f
        };
        assert_eq!(latency_s(&none), None);
    }

    #[test]
    fn latency_only_for_responses() {
        let book = PhraseBook::full();
        let mut heard = run(Expected::Total(45), &[("forty five", 0.95)]);
        heard.finals[0].audio_pos_s = 1.3; // word ends at 0.8 + 0.3 = 1.1
        let ignored = run(Expected::Total(45), &[("[unk]", 0.95)]);
        let l = response_latencies(&book, &[heard, ignored], &T);
        assert_eq!(l.len(), 1);
        assert!((l[0] - 0.21).abs() < 1e-5, "{l:?}");
    }

    #[test]
    fn percentile_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentiles(&v), Some((50.0, 95.0, 100.0)));
        assert_eq!(percentiles(&[0.3]), Some((0.3, 0.3, 0.3)));
        assert_eq!(percentiles(&[]), None);
    }

    #[test]
    fn breakdown_and_criteria() {
        let book = PhraseBook::full();
        let mut runs = Vec::new();
        for _ in 0..97 {
            runs.push(run(Expected::Total(26), &[("twenty six", 0.99)]));
        }
        for _ in 0..3 {
            runs.push(run(Expected::Total(60), &[("sixteen", 0.99)]));
        }
        runs.push(run(Expected::None, &[("[unk]", 0.99)]));
        runs[0].condition = Condition::Music;
        let b = breakdown(&book, &runs, &T);
        assert_eq!(b.all.n, 101);
        let totals = b.by_category["totals"];
        assert_eq!(totals.correct(), 97);
        assert_eq!(totals.recorded_wrongly(), 3);
        assert_eq!(b.by_category["totals: high-risk -teen/-ty"].n, 3);
        assert_eq!(b.by_category["negatives"].correct_rejected, 1);
        assert_eq!(b.by_condition["music"].n, 1);
        let c = Criteria::evaluate(&b, Some(0.8));
        assert!(c.pass_correct && c.pass_latency && !c.pass_wrong && !c.pass());
        assert_eq!(high_risk_wrong_accepts(&book, &runs, &T), 3);
    }

    #[test]
    fn sweep_recommends_safe_thresholds() {
        let book = PhraseBook::full();
        let mut runs = Vec::new();
        // Plenty of clean, confident non-risky totals.
        for _ in 0..150 {
            runs.push(run(Expected::Total(26), &[("twenty six", 0.93)]));
        }
        // High-risk totals heard right at 0.95…
        for _ in 0..40 {
            runs.push(run(Expected::Total(60), &[("sixty", 0.95)]));
        }
        // …and two misheard as their partner at 0.88: accepting below 0.88
        // would record them wrongly.
        for _ in 0..2 {
            runs.push(run(Expected::Total(60), &[("sixteen", 0.88)]));
        }
        // A negative that parses to a total at low confidence.
        runs.push(run(Expected::None, &[("forty", 0.55)]));
        let r = recommend(&book, &runs);
        assert!(r.wrong_limit_met);
        assert!(r.zero_high_risk_wrong);
        let t = r.thresholds;
        // Everything at ≥ 0.93 is settled silently; the risky pair is not.
        assert!(t.accept <= 0.93, "{t:?}");
        assert!(
            t.accept_high_risk > 0.88 && t.accept_high_risk <= 0.95,
            "{t:?}"
        );
        // The negative at 0.55 must not trigger a question, and asking
        // about the misheard pair at 0.88 gains nothing.
        assert!(t.confirm > 0.88 && t.confirm <= t.accept, "{t:?}");
        assert_eq!(r.stats.recorded_wrongly(), 0);
        assert_eq!(r.stats.correct(), 191);
    }

    #[test]
    fn confusion_pairs_are_flagged() {
        let book = PhraseBook::full();
        let runs = vec![
            run(Expected::Total(60), &[("sixteen", 0.8)]),
            run(Expected::Total(60), &[("sixteen", 0.9)]),
            run(Expected::Total(41), &[("forty", 0.7)]),
            run(Expected::None, &[("forty", 0.6)]),
            run(Expected::Dart(Dart::Treble(20)), &[("treble twenty", 1.0)]),
        ];
        let c = confusions(&book, &runs);
        assert_eq!(c[0].expected, "60");
        assert_eq!(c[0].recognized, "16");
        assert_eq!(c[0].count, 2);
        assert!(c[0].teen_ty);
        assert!((c[0].max_confidence - 0.9).abs() < 1e-6);
        assert!(c.iter().any(|x| x.expected == "41" && !x.teen_ty));
        assert!(
            c.iter()
                .any(|x| x.expected == "(none)" && x.recognized == "40")
        );
        assert_eq!(c.len(), 3);
        assert_eq!(label(Some(Utterance::Dart(Dart::Treble(20)))), "T20");
        assert_eq!(label(Some(Utterance::Command(Command::Undo))), "undo");
    }
}
