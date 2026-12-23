//! `cargo xtask eval`: offline recognition evaluation over a recorded
//! dataset, per model, with threshold calibration.

pub mod metrics;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, bail};
use darts_voice::decision::Thresholds;
use darts_voice::grammar::{Expect, grammar, is_valid};
use darts_voice::phrases::{PhraseBook, VocabularyReport};
use darts_voice::recognizer::SpeechRecognizer;
use darts_voice::vosk::{
    ConfidenceMode, Endpoint, ModelOptions, VoskModel, VoskOptions, VoskRecognizer,
};
use serde::{Deserialize, Serialize};

use crate::dataset::{self, rfc3339};
use metrics::{
    Breakdown, Confusion, Criteria, Final, Outcome, Recommendation, SampleDecision, SampleRun,
    Stats, breakdown, classify, confusions, decide_sample, latency_s, percentiles, recommend,
};

const SAMPLE_RATE: usize = darts_voice::SAMPLE_RATE as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ModeArg {
    /// Per-word confidence (what the app uses).
    Words,
    /// N-best list; confidence is the best hypothesis' posterior.
    Alternatives,
    /// Run both.
    Both,
}

#[derive(Debug, clap::Args)]
pub struct EvalArgs {
    /// Session folder with manifest.jsonl.
    #[arg(long, required_unless_present = "reanalyse")]
    pub samples: Option<PathBuf>,
    /// Vosk model folder. Repeat to compare models in one run.
    #[arg(long = "model")]
    pub models: Vec<PathBuf>,
    /// libvosk.so, or the folder containing it.
    #[arg(long, default_value = darts_voice::vosk::DEFAULT_LIB_PATH)]
    pub lib: PathBuf,
    /// Which confidence the recognizer reports.
    #[arg(long, value_enum, default_value = "words")]
    pub mode: ModeArg,
    /// Endpoint trailing-silence rules 2,3,4 in seconds (e.g. 0.25,0.4,0.6),
    /// or `model` for the model's own. Repeat to compare.
    #[arg(long = "endpoint", value_parser = parse_endpoint)]
    pub endpoints: Vec<EndpointArg>,
    /// Write per-sample results and summaries to this JSON file.
    #[arg(long)]
    pub json: Option<PathBuf>,
    /// Re-analyse a JSON report from an earlier run instead of recognizing.
    #[arg(long, conflicts_with_all = ["samples", "models"])]
    pub reanalyse: Option<PathBuf>,
    /// Override the accept threshold for the "current" results.
    #[arg(long)]
    pub accept: Option<f32>,
    /// Override the high-risk accept threshold.
    #[arg(long)]
    pub accept_high_risk: Option<f32>,
    /// Override the confirm threshold.
    #[arg(long)]
    pub confirm: Option<f32>,
    /// Audio chunk size fed to the recognizer.
    #[arg(long, default_value_t = 100)]
    pub chunk_ms: u32,
    /// Digital silence appended to each file so the endpointer can fire
    /// as it would live.
    #[arg(long, default_value_t = 1000)]
    pub tail_silence_ms: u32,
}

/// An `--endpoint` value: the model's own rules or explicit ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndpointArg(pub Option<Endpoint>);

impl EndpointArg {
    fn name(&self) -> String {
        match self.0 {
            None => "model endpoint".into(),
            Some(e) => format!("endpoint {}/{}/{}", e.rule2, e.rule3, e.rule4),
        }
    }
}

fn parse_endpoint(s: &str) -> Result<EndpointArg, String> {
    if s == "model" {
        return Ok(EndpointArg(None));
    }
    let v: Vec<f32> = s
        .split(',')
        .map(|x| x.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{e}"))?;
    match v[..] {
        [rule2, rule3, rule4] if v.iter().all(|x| *x > 0.0) => Ok(EndpointArg(Some(Endpoint {
            rule2,
            rule3,
            rule4,
        }))),
        _ => Err("expected `model` or three positive seconds values, e.g. 0.25,0.4,0.6".into()),
    }
}

impl EvalArgs {
    fn thresholds(&self) -> Thresholds {
        let d = Thresholds::default();
        Thresholds {
            accept: self.accept.unwrap_or(d.accept),
            accept_high_risk: self.accept_high_risk.unwrap_or(d.accept_high_risk),
            confirm: self.confirm.unwrap_or(d.confirm),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabularyJson {
    pub missing_words: Vec<String>,
    pub using_fallback: Vec<(String, Vec<String>)>,
    pub unavailable: Vec<String>,
}

impl From<&VocabularyReport> for VocabularyJson {
    fn from(r: &VocabularyReport) -> Self {
        Self {
            missing_words: r.missing_words.iter().cloned().collect(),
            using_fallback: r
                .using_fallback
                .iter()
                .map(|(m, p)| (metrics::label(Some(*m)), p.clone()))
                .collect(),
            unavailable: r
                .unavailable
                .iter()
                .map(|m| metrics::label(Some(*m)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Latency {
    pub p50_s: f64,
    pub p95_s: f64,
    pub max_s: f64,
    pub n: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Evaluated {
    pub thresholds: Thresholds,
    pub breakdown: Breakdown,
    pub criteria: Criteria,
    pub latency: Option<Latency>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TradeoffRow {
    pub thresholds: Thresholds,
    pub stats: Stats,
}

#[derive(Debug, Clone, Serialize)]
pub struct SampleJson {
    #[serde(flatten)]
    pub run: SampleRun,
    pub decision: SampleDecision,
    pub outcome: Outcome,
    pub latency_s: Option<f32>,
    pub recommended_decision: SampleDecision,
    pub recommended_outcome: Outcome,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelReport {
    pub model: String,
    pub mode: String,
    pub vocabulary: VocabularyJson,
    pub audio_s: f64,
    pub wall_s: f64,
    pub real_time_factor: f64,
    /// Samples whose acted-on result came only from the final flush.
    pub results_only_at_flush: usize,
    /// Samples for which the engine emitted more than one final result.
    pub multiple_finals: usize,
    pub current: Evaluated,
    pub recommendation: Recommendation,
    pub recommended: Evaluated,
    pub tradeoffs: Vec<TradeoffRow>,
    pub confusions: Vec<Confusion>,
    pub samples: Vec<SampleJson>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub generated_at: String,
    pub samples_dir: String,
    pub chunk_ms: u32,
    pub tail_silence_ms: u32,
    pub models: Vec<ModelReport>,
}

pub fn run(args: &EvalArgs) -> anyhow::Result<()> {
    if let Some(path) = &args.reanalyse {
        return reanalyse(args, path);
    }
    let Some(samples_dir) = &args.samples else {
        bail!("--samples is required");
    };
    let samples = dataset::read_manifest(samples_dir)?;
    if samples.is_empty() {
        bail!(
            "no samples in {}; record some with `cargo xtask record`",
            samples_dir.join(dataset::MANIFEST).display()
        );
    }
    let models = if args.models.is_empty() {
        vec![PathBuf::from(darts_voice::vosk::DEFAULT_MODEL_DIR)]
    } else {
        args.models.clone()
    };
    let modes: &[ConfidenceMode] = match args.mode {
        ModeArg::Words => &[ConfidenceMode::Words],
        ModeArg::Alternatives => &[ConfidenceMode::Alternatives],
        ModeArg::Both => &[ConfidenceMode::Words, ConfidenceMode::Alternatives],
    };

    let mut audio = Vec::with_capacity(samples.len());
    for s in &samples {
        audio.push(dataset::read_wav(&dataset::sample_path(samples_dir, s))?);
    }
    println!(
        "{} samples from {} ({:.1} s of audio)",
        samples.len(),
        samples_dir.display(),
        audio.iter().map(Vec::len).sum::<usize>() as f64 / SAMPLE_RATE as f64
    );
    let chunk = SAMPLE_RATE * args.chunk_ms as usize / 1000;
    let tail = SAMPLE_RATE * args.tail_silence_ms as usize / 1000;

    let endpoints = if args.endpoints.is_empty() {
        vec![EndpointArg(None)]
    } else {
        args.endpoints.clone()
    };
    let mut reports = Vec::new();
    warn_invalid_labels(&samples);
    for model_dir in &models {
        for endpoint in &endpoints {
            println!("\nLoading {} ({})", model_dir.display(), endpoint.name());
            let model_options = ModelOptions {
                endpoint: endpoint.0,
                ..ModelOptions::default()
            };
            let model = VoskModel::load_with(&args.lib, model_dir, &model_options)
                .with_context(|| format!("loading Vosk model {}", model_dir.display()))?;
            let (book, vocab) = PhraseBook::build(|w| model.knows_word(w));
            for &mode in modes {
                let options = VoskOptions {
                    mode,
                    ..VoskOptions::default()
                };
                let mut recognizer = VoskRecognizer::new(&model, options)?;
                let mut runs = Vec::with_capacity(samples.len());
                let mut wall = 0.0f64;
                for (i, (s, pcm)) in samples.iter().zip(&audio).enumerate() {
                    let phrases = grammar(&book, Expect::from(s.context));
                    recognizer.reset();
                    recognizer.set_grammar(&phrases)?;
                    let started = Instant::now();
                    let finals = recognize(&mut recognizer, pcm, chunk, tail)
                        .with_context(|| format!("recognizing {}", s.file))?;
                    wall += started.elapsed().as_secs_f64();
                    runs.push(SampleRun {
                        id: s.id.clone(),
                        expected: s.expected,
                        condition: s.condition,
                        context: s.context,
                        finals,
                        audio_s: pcm.len() as f32 / SAMPLE_RATE as f32,
                    });
                    if (i + 1) % 25 == 0 {
                        eprint!("\r  {}/{}", i + 1, samples.len());
                    }
                }
                eprintln!("\r  {}/{} done", samples.len(), samples.len());
                let fed_s = audio
                    .iter()
                    .map(|a| (a.len() + tail) as f64 / SAMPLE_RATE as f64)
                    .sum::<f64>();
                let report = analyse(
                    &book,
                    &VocabularyJson::from(&vocab),
                    model_dir,
                    &format!("{}, {}", mode_name(mode), endpoint.name()),
                    runs,
                    fed_s,
                    wall,
                    &args.thresholds(),
                );
                print_report(&report, args.tail_silence_ms);
                reports.push(report);
            }
        }
    }
    print_comparison(&reports);
    if let Some(path) = &args.json {
        let report = Report {
            generated_at: rfc3339(std::time::SystemTime::now()),
            samples_dir: samples_dir.display().to_string(),
            chunk_ms: args.chunk_ms,
            tail_silence_ms: args.tail_silence_ms,
            models: reports,
        };
        write_json(path, &report)?;
    }
    Ok(())
}

fn mode_name(mode: ConfidenceMode) -> &'static str {
    match mode {
        ConfidenceMode::Words => "words",
        ConfidenceMode::Alternatives => "alternatives",
    }
}

fn write_json(path: &Path, report: &impl Serialize) -> anyhow::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(report)? + "\n")
        .with_context(|| format!("writing {}", path.display()))?;
    println!("\nFull results written to {}", path.display());
    Ok(())
}

fn warn_invalid_labels(samples: &[dataset::Sample]) {
    for s in samples {
        if let Some(m) = s.expected.meaning()
            && !is_valid(m, Expect::from(s.context))
        {
            eprintln!(
                "warning: sample {} expects {} which is not valid in its context {:?}",
                s.id,
                metrics::label(Some(m)),
                s.context
            );
        }
    }
}

/// Feeds a recording in `chunk`-sample pieces followed by `tail` samples of
/// silence, then flushes. Returns every final result with its timing.
pub fn recognize(
    rec: &mut dyn SpeechRecognizer,
    audio: &[i16],
    chunk: usize,
    tail: usize,
) -> anyhow::Result<Vec<Final>> {
    let chunk = chunk.max(1);
    let silence = vec![0i16; chunk];
    let mut finals = Vec::new();
    let mut fed = 0usize;
    let mut feed = |rec: &mut dyn SpeechRecognizer, piece: &[i16]| -> anyhow::Result<()> {
        let started = Instant::now();
        let result = rec.accept(piece)?;
        let wall = started.elapsed().as_secs_f32();
        fed += piece.len();
        if let Some(recognition) = result {
            finals.push(Final {
                recognition,
                audio_pos_s: fed as f32 / SAMPLE_RATE as f32,
                wall_s: wall,
                at_flush: false,
            });
        }
        Ok(())
    };
    for piece in audio.chunks(chunk) {
        feed(rec, piece)?;
    }
    let mut left = tail;
    while left > 0 {
        let n = left.min(chunk);
        feed(rec, &silence[..n])?;
        left -= n;
    }
    let started = Instant::now();
    let result = rec.flush()?;
    let wall = started.elapsed().as_secs_f32();
    if let Some(recognition) = result {
        finals.push(Final {
            recognition,
            audio_pos_s: (audio.len() + tail) as f32 / SAMPLE_RATE as f32,
            wall_s: wall,
            at_flush: true,
        });
    }
    Ok(finals)
}

fn evaluate(book: &PhraseBook, runs: &[SampleRun], thresholds: &Thresholds) -> Evaluated {
    let b = breakdown(book, runs, thresholds);
    let latencies = metrics::response_latencies(book, runs, thresholds);
    let latency = percentiles(&latencies).map(|(p50, p95, max)| Latency {
        p50_s: p50,
        p95_s: p95,
        max_s: max,
        n: latencies.len(),
    });
    let criteria = Criteria::evaluate(&b, latency.map(|l| l.p95_s));
    Evaluated {
        thresholds: *thresholds,
        breakdown: b,
        criteria,
        latency,
    }
}

#[allow(clippy::too_many_arguments)]
fn analyse(
    book: &PhraseBook,
    vocabulary: &VocabularyJson,
    model_dir: &Path,
    mode: &str,
    runs: Vec<SampleRun>,
    audio_s: f64,
    wall_s: f64,
    thresholds: &Thresholds,
) -> ModelReport {
    let current = evaluate(book, &runs, thresholds);
    let recommendation = recommend(book, &runs);
    let recommended = evaluate(book, &runs, &recommendation.thresholds);
    let mut tradeoffs = Vec::new();
    for a in [0.50, 0.60, 0.70, 0.80, 0.85, 0.90, 0.95, 0.98, 1.00] {
        let t = Thresholds {
            accept: a,
            accept_high_risk: a,
            confirm: recommendation.thresholds.confirm.min(a),
        };
        tradeoffs.push(TradeoffRow {
            thresholds: t,
            stats: breakdown(book, &runs, &t).all,
        });
    }
    let confusions = confusions(book, &runs);
    let mut results_only_at_flush = 0;
    let multiple_finals = runs.iter().filter(|r| r.finals.len() > 1).count();
    let samples = runs
        .into_iter()
        .map(|run| {
            let decision = decide_sample(book, &run, thresholds);
            let recommended_decision = decide_sample(book, &run, &recommendation.thresholds);
            let chosen = decision.final_index.map(|i| &run.finals[i]);
            if chosen.is_some_and(|f| f.at_flush) {
                results_only_at_flush += 1;
            }
            SampleJson {
                outcome: classify(run.expected, decision.decision),
                latency_s: chosen.and_then(latency_s),
                recommended_outcome: classify(run.expected, recommended_decision.decision),
                decision,
                recommended_decision,
                run,
            }
        })
        .collect();
    ModelReport {
        model: model_dir.display().to_string(),
        mode: mode.to_string(),
        vocabulary: vocabulary.clone(),
        audio_s,
        wall_s,
        real_time_factor: if audio_s > 0.0 { wall_s / audio_s } else { 0.0 },
        results_only_at_flush,
        multiple_finals,
        current,
        recommendation,
        recommended,
        tradeoffs,
        confusions,
        samples,
    }
}

fn pct(s: &Stats, count: usize) -> String {
    format!("{:5.1}% ({count}/{})", 100.0 * s.rate(count), s.n)
}

fn print_stats_table(b: &Breakdown) {
    println!(
        "  {:<28} {:>16} {:>16} {:>16} {:>16} {:>16}",
        "group", "correct", "recorded wrongly", "asked", "missed", "false triggers"
    );
    let row = |name: &str, s: &Stats| {
        println!(
            "  {:<28} {:>16} {:>16} {:>16} {:>16} {:>16}",
            name,
            pct(s, s.correct()),
            pct(s, s.recorded_wrongly()),
            pct(s, s.asked()),
            pct(s, s.missed),
            pct(s, s.false_triggers()),
        );
    };
    row("all", &b.all);
    for (name, s) in &b.by_category {
        row(name, s);
    }
    for (name, s) in &b.by_condition {
        row(&format!("condition: {name}"), s);
    }
}

fn fmt_t(t: &Thresholds) -> String {
    format!(
        "accept {:.2}, high-risk {:.2}, confirm {:.2}",
        t.accept, t.accept_high_risk, t.confirm
    )
}

fn pass(ok: bool) -> &'static str {
    if ok { "PASS" } else { "FAIL" }
}

fn print_criteria(c: &Criteria) {
    println!(
        "  [{}] totals correct ≥ 97%: {:.1}%",
        pass(c.pass_correct),
        100.0 * c.totals_correct
    );
    println!(
        "  [{}] recorded wrongly ≤ 1%: totals {:.1}%, all samples {:.1}%",
        pass(c.pass_wrong),
        100.0 * c.totals_recorded_wrongly,
        100.0 * c.all_recorded_wrongly
    );
    match c.latency_p95_s {
        Some(p) => println!("  [{}] latency p95 ≤ 1.0 s: {p:.2} s", pass(c.pass_latency)),
        None => println!("  [FAIL] latency p95 ≤ 1.0 s: no word timings"),
    }
    println!("  => milestone 1: {}", pass(c.pass()));
}

fn print_evaluated(title: &str, e: &Evaluated) {
    println!("\n {title}: {}", fmt_t(&e.thresholds));
    print_stats_table(&e.breakdown);
    if let Some(l) = e.latency {
        println!(
            "  latency, end of speech → result (n={}): p50 {:.2} s, p95 {:.2} s, max {:.2} s",
            l.n, l.p50_s, l.p95_s, l.max_s
        );
    }
    print_criteria(&e.criteria);
}

fn print_report(r: &ModelReport, tail_silence_ms: u32) {
    println!("\n=== {} ({}) ===", r.model, r.mode);
    if r.vocabulary.missing_words.is_empty() {
        println!(" vocabulary: every phrase word is known");
    } else {
        println!(
            " vocabulary: missing {}",
            r.vocabulary.missing_words.join(", ")
        );
        for (m, p) in &r.vocabulary.using_fallback {
            println!("   {m} uses fallback {}", p.join(" / "));
        }
        if !r.vocabulary.unavailable.is_empty() {
            println!(
                "   cannot be said at all: {}",
                r.vocabulary.unavailable.join(", ")
            );
        }
    }
    println!(
        " processing: {:.1} s for {:.1} s of audio (real-time factor {:.3})",
        r.wall_s, r.audio_s, r.real_time_factor
    );
    println!(
        " latency is measured as if live: {:.1} s of silence follows each file so Vosk's \
         endpointer fires; it is the audio after the last word until the result plus the \
         processing time of that chunk. {} acted-on result(s) came only at the final flush \
         (endpointer did not fire). {} sample(s) produced more than one final result; the \
         first one not rejected is used, as live.",
        f64::from(tail_silence_ms) / 1000.0,
        r.results_only_at_flush,
        r.multiple_finals
    );
    print_evaluated("Current thresholds", &r.current);

    let rec = &r.recommendation;
    println!(
        "\n Recommended thresholds{}{}",
        if rec.wrong_limit_met {
            ""
        } else {
            " (WARNING: recorded-wrongly ≤ 1% not reachable)"
        },
        if rec.zero_high_risk_wrong {
            ""
        } else {
            " (WARNING: some -teen/-ty totals still recorded wrongly)"
        }
    );
    print_evaluated("At recommended thresholds", &r.recommended);

    println!(
        "\n Trade-offs (accept = high-risk accept; confirm as recommended, capped at accept):"
    );
    println!(
        "  {:>6} {:>7}  {:>16} {:>16} {:>16} {:>16}",
        "accept", "confirm", "correct", "recorded wrongly", "asked", "missed"
    );
    for row in &r.tradeoffs {
        let s = &row.stats;
        println!(
            "  {:>6.2} {:>7.2}  {:>16} {:>16} {:>16} {:>16}",
            row.thresholds.accept,
            row.thresholds.confirm,
            pct(s, s.correct()),
            pct(s, s.recorded_wrongly()),
            pct(s, s.asked()),
            pct(s, s.missed)
        );
    }

    if r.confusions.is_empty() {
        println!("\n No confusions: every parsed result matched its label.");
    } else {
        println!("\n Confusions (expected → heard, any confidence):");
        for c in &r.confusions {
            println!(
                "  {:>10} → {:<10} ×{:<3} max confidence {:.2}{}",
                c.expected,
                c.recognized,
                c.count,
                c.max_confidence,
                if c.teen_ty {
                    "   ← -teen/-ty pair"
                } else {
                    ""
                }
            );
        }
    }
    let teen_ty: BTreeSet<_> = r
        .confusions
        .iter()
        .filter(|c| c.teen_ty)
        .map(|c| format!("{}→{}", c.expected, c.recognized))
        .collect();
    if !teen_ty.is_empty() {
        println!(
            " -teen/-ty confusions: {}",
            teen_ty.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
}

fn print_comparison(reports: &[ModelReport]) {
    if reports.len() < 2 {
        return;
    }
    println!("\n=== Comparison at each model's recommended thresholds ===");
    println!(
        "  {:<62} {:>9} {:>9} {:>9} {:>9} {:>8} {:>6}",
        "model", "totals ✓", "wrong", "asked", "p95 s", "RTF", "M1"
    );
    for r in reports {
        let e = &r.recommended;
        let s = &e.breakdown.all;
        println!(
            "  {:<62} {:>8.1}% {:>8.1}% {:>8.1}% {:>9} {:>8.3} {:>6}",
            format!(
                "{} ({})",
                Path::new(&r.model)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| r.model.clone()),
                r.mode
            ),
            100.0 * e.criteria.totals_correct,
            100.0 * e.criteria.all_recorded_wrongly,
            100.0 * s.rate(s.asked()),
            e.latency
                .map(|l| format!("{:.2}", l.p95_s))
                .unwrap_or_else(|| "—".into()),
            r.real_time_factor,
            pass(e.criteria.pass())
        );
    }
}

/// Recomputes decisions, metrics and recommendations from a JSON report.
/// The phrase book is rebuilt from the recorded missing words.
fn reanalyse(args: &EvalArgs, path: &Path) -> anyhow::Result<()> {
    #[derive(Deserialize)]
    struct OldModel {
        model: String,
        mode: String,
        vocabulary: VocabularyJson,
        audio_s: f64,
        wall_s: f64,
        samples: Vec<SampleRun>,
    }
    #[derive(Deserialize)]
    struct OldReport {
        samples_dir: String,
        chunk_ms: u32,
        tail_silence_ms: u32,
        models: Vec<OldModel>,
    }
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let old: OldReport =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let mut reports = Vec::new();
    for m in old.models {
        let missing: BTreeSet<String> = m.vocabulary.missing_words.iter().cloned().collect();
        let (book, _) = PhraseBook::build(|w| !missing.contains(w));
        let report = analyse(
            &book,
            &m.vocabulary,
            Path::new(&m.model),
            &m.mode,
            m.samples,
            m.audio_s,
            m.wall_s,
            &args.thresholds(),
        );
        print_report(&report, old.tail_silence_ms);
        reports.push(report);
    }
    print_comparison(&reports);
    if let Some(out) = &args.json {
        write_json(
            out,
            &Report {
                generated_at: rfc3339(std::time::SystemTime::now()),
                samples_dir: old.samples_dir,
                chunk_ms: old.chunk_ms,
                tail_silence_ms: old.tail_silence_ms,
                models: reports,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_voice::recognizer::{Recognition, Word};

    /// Emits a result once it has seen `after` samples, then nothing.
    struct Fake {
        fed: usize,
        after: usize,
        emitted: bool,
        text: &'static str,
    }

    impl SpeechRecognizer for Fake {
        fn set_grammar(&mut self, _: &[String]) -> anyhow::Result<()> {
            Ok(())
        }
        fn accept(&mut self, samples: &[i16]) -> anyhow::Result<Option<Recognition>> {
            self.fed += samples.len();
            if !self.emitted && self.fed >= self.after {
                self.emitted = true;
                return Ok(Some(Recognition {
                    text: self.text.into(),
                    words: vec![Word {
                        word: self.text.into(),
                        confidence: 1.0,
                        start: 0.2,
                        end: 0.6,
                    }],
                    alternatives: vec![],
                }));
            }
            Ok(None)
        }
        fn flush(&mut self) -> anyhow::Result<Option<Recognition>> {
            Ok(None)
        }
        fn reset(&mut self) {
            self.fed = 0;
        }
        fn missing_words(&self, _: &[&str]) -> Vec<String> {
            vec![]
        }
    }

    #[test]
    fn endpoint_values() {
        assert_eq!(parse_endpoint("model").unwrap(), EndpointArg(None));
        let e = parse_endpoint("0.25, 0.4,0.6").unwrap().0.unwrap();
        assert_eq!((e.rule2, e.rule3, e.rule4), (0.25, 0.4, 0.6));
        assert!(parse_endpoint("0.25,0.4").is_err());
        assert!(parse_endpoint("0,0.4,0.6").is_err());
        assert!(parse_endpoint("a,b,c").is_err());
    }

    #[test]
    fn recognize_times_results_from_audio_position() {
        // 1 s of audio, endpointer fires 0.5 s into the trailing silence.
        let mut fake = Fake {
            fed: 0,
            after: 24_000,
            emitted: false,
            text: "sixty",
        };
        let audio = vec![0i16; 16_000];
        let finals = recognize(&mut fake, &audio, 1600, 16_000).unwrap();
        assert_eq!(finals.len(), 1);
        let f = &finals[0];
        assert!(!f.at_flush);
        assert!((f.audio_pos_s - 1.5).abs() < 1e-6);
        let latency = latency_s(f).unwrap();
        assert!((0.9..0.95).contains(&latency), "{latency}");
    }
}
