//! `cargo xtask voice-pack`: generates a caller voice pack from a Piper
//! voice, and `cargo xtask check-pack`: measures one.
//!
//! The wording comes from `darts_caller::text::spoken`, so the pack always
//! matches the phrases the app asks for. Piper writes raw WAVs; this module
//! trims silence, normalises loudness and writes 16-bit mono WAV at the
//! voice's native rate.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use darts_caller::pack::{MANIFEST, PackInfo, PackManifest, PackSource, user_voices_dir};
use darts_caller::{Phrase, text};

use crate::piper::{self, Layout, SYNTH_SCRIPT, Voice};

/// Loudness of the speech itself (RMS over non-silent frames).
pub const TARGET_RMS_DBFS: f32 = -18.0;
/// No sample louder than this after normalising.
pub const PEAK_CEILING_DBFS: f32 = -1.0;
/// A frame quieter than this is silence...
const SILENCE_ABS_DBFS: f32 = -45.0;
/// ...and so is one this far below the loudest frame.
const SILENCE_REL_DB: f32 = 38.0;
const FRAME_MS: u32 = 10;
/// Kept before the first and after the last voiced frame, so consonants
/// and the natural decay survive.
const PAD_START_MS: u32 = 15;
const PAD_END_MS: u32 = 60;
/// Fade at both ends against clicks.
const FADE_MS: u32 = 4;

/// The generator recorded in pack.toml.
const GENERATOR: &str = "Piper (piper-tts 1.9.2) via cargo xtask voice-pack";

#[derive(Debug, clap::Args)]
pub struct VoicePackArgs {
    /// A shipped voice name (en_GB-northern_english_male-medium,
    /// en_GB-cori-medium), its pack id, or a path to any Piper .onnx.
    #[arg(long, required_unless_present = "shipped")]
    pub voice: Option<String>,
    /// Build every shipped voice.
    #[arg(long, conflicts_with = "voice")]
    pub shipped: bool,
    /// Pack id (the folder name). Defaults to the shipped id, else the
    /// voice file name.
    #[arg(long)]
    pub id: Option<String>,
    /// Name shown in settings.
    #[arg(long)]
    pub name: Option<String>,
    /// Speaker of a multi-speaker voice.
    #[arg(long)]
    pub speaker: Option<u32>,
    /// Folder the pack folder is written into. Default: the user voices
    /// folder ($XDG_DATA_HOME/rusty-darts/voices), i.e. installed.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Where `fetch-piper` installed Piper and the voices.
    #[arg(long, default_value = "models/piper")]
    pub piper_dir: PathBuf,
    /// For a voice that is not shipped: the author for pack.toml.
    #[arg(long)]
    pub author: Option<String>,
    /// For a voice that is not shipped: the license (default: the
    /// MODEL_CARD's License line).
    #[arg(long)]
    pub license: Option<String>,
    /// For a voice that is not shipped: male, female, ...
    #[arg(long)]
    pub gender: Option<String>,
}

#[derive(Debug, clap::Args)]
pub struct CheckPackArgs {
    /// Pack folders to measure.
    #[arg(required = true)]
    pub packs: Vec<PathBuf>,
    /// Print every file, not just the summary.
    #[arg(long)]
    pub verbose: bool,
}

/// Everything needed to build one pack.
struct Plan {
    model: PathBuf,
    id: String,
    manifest: PackManifest,
    speaker: Option<u32>,
}

pub fn run(args: &VoicePackArgs) -> anyhow::Result<()> {
    let layout = Layout::new(&args.piper_dir);
    if !layout.python().is_file() {
        bail!(
            "Piper is not installed in {}; run `cargo xtask fetch-piper` first",
            layout.dir.display()
        );
    }
    let out = match &args.out {
        Some(out) => out.clone(),
        None => user_voices_dir().context("cannot find the user data folder; pass --out")?,
    };
    let plans = if args.shipped {
        piper::VOICES
            .iter()
            .map(|v| shipped_plan(&layout, v, None, None, args.speaker))
            .collect()
    } else {
        let voice = args.voice.as_deref().unwrap_or_default();
        vec![match piper::find_voice(voice) {
            Some(v) => shipped_plan(
                &layout,
                &v,
                args.id.clone(),
                args.name.clone(),
                args.speaker,
            ),
            None => custom_plan(args, Path::new(voice))?,
        }]
    };
    for plan in plans {
        build(&layout, &plan, &out)?;
    }
    Ok(())
}

fn shipped_plan(
    layout: &Layout,
    voice: &Voice,
    id: Option<String>,
    name: Option<String>,
    speaker: Option<u32>,
) -> Plan {
    Plan {
        model: layout.voice_model(voice),
        id: id.unwrap_or_else(|| voice.pack_id.to_string()),
        speaker,
        manifest: PackManifest {
            name: name.unwrap_or_else(|| voice.pack_name.to_string()),
            language: voice.language.to_string(),
            author: voice.author.to_string(),
            license: voice.license.to_string(),
            version: "1.0.0".into(),
            gender: Some(voice.gender.to_string()),
            description: Some(voice.description.to_string()),
            source: Some(PackSource {
                voice: Some(voice.name.to_string()),
                url: Some(voice.url(&format!("{}.onnx", voice.name))),
                license_url: Some(voice.license_url.to_string()),
                generator: Some(GENERATOR.to_string()),
            }),
        },
    }
}

fn custom_plan(args: &VoicePackArgs, model: &Path) -> anyhow::Result<Plan> {
    if !model.is_file() {
        bail!(
            "{} is neither a shipped voice nor an .onnx file",
            model.display()
        );
    }
    let stem = model
        .file_stem()
        .and_then(|s| s.to_str())
        .context("voice file name is not UTF-8")?
        .to_string();
    let card = fs::read_to_string(model.with_file_name("MODEL_CARD")).unwrap_or_default();
    let license = match (&args.license, piper::model_card_license(&card)) {
        (Some(l), _) => l.clone(),
        (None, Some(l)) => l,
        (None, None) => bail!("no MODEL_CARD next to the voice; pass --license"),
    };
    let dataset = card
        .lines()
        .find_map(|l| l.trim().strip_prefix("* URL:"))
        .map(|u| u.trim().to_string());
    let author = match (&args.author, &dataset) {
        (Some(a), _) => a.clone(),
        (None, Some(url)) => format!("Dataset {url} (from the voice's MODEL_CARD)"),
        (None, None) => bail!("no dataset in MODEL_CARD; pass --author"),
    };
    let config_path = PathBuf::from(format!("{}.json", model.display()));
    let config: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(&config_path)
            .with_context(|| format!("reading {}", config_path.display()))?,
    )?;
    let language = config["language"]["code"]
        .as_str()
        .unwrap_or("en")
        .replace('_', "-");
    Ok(Plan {
        model: model.to_path_buf(),
        id: args
            .id
            .clone()
            .unwrap_or_else(|| stem.to_ascii_lowercase().replace('_', "-")),
        speaker: args.speaker,
        manifest: PackManifest {
            name: args.name.clone().unwrap_or_else(|| stem.clone()),
            language,
            author,
            license,
            version: "1.0.0".into(),
            gender: args.gender.clone(),
            description: Some("Generated with Piper.".into()),
            source: Some(PackSource {
                voice: Some(stem),
                url: None,
                license_url: dataset,
                generator: Some(GENERATOR.to_string()),
            }),
        },
    })
}

/// Speech rate per phrase; the celebratory 180 is drawn out.
fn length_scale(phrase: Phrase) -> Option<f32> {
    match phrase {
        Phrase::TonEighty => Some(1.35),
        Phrase::Score(180) => Some(1.1),
        _ => None,
    }
}

fn build(layout: &Layout, plan: &Plan, out: &Path) -> anyhow::Result<()> {
    if !plan.model.is_file() {
        bail!(
            "{} is missing; run `cargo xtask fetch-piper`",
            plan.model.display()
        );
    }
    if plan.id.is_empty() || plan.id.contains(['/', '\\']) || plan.id.starts_with('.') {
        bail!("invalid pack id {:?}", plan.id);
    }
    fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let staging = out.join(format!(".{}.tmp", plan.id));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let raw = staging.join("raw");
    fs::create_dir_all(&raw)?;

    let phrases = Phrase::all();
    println!(
        "Synthesising {} phrases with {} into {}",
        phrases.len(),
        plan.model.display(),
        out.join(&plan.id).display()
    );
    let jobs: Vec<(Phrase, PathBuf)> = phrases
        .iter()
        .enumerate()
        .map(|(i, &p)| (p, raw.join(format!("{i}.wav"))))
        .collect();
    synthesise(layout, plan, &jobs)?;

    let mut stats = Vec::new();
    for (phrase, raw_path) in &jobs {
        let rel = phrase.file().expect("all phrases have files");
        let (samples, rate) = read_mono(raw_path)?;
        let processed = process(&samples, rate);
        if processed.is_empty() {
            bail!(
                "{rel}: Piper produced only silence for {:?}",
                text::spoken(*phrase)
            );
        }
        let dest = staging.join(&rel);
        fs::create_dir_all(dest.parent().expect("files are in folders"))?;
        write_mono16(&dest, &processed, rate)?;
        stats.push(measure(&processed, rate));
    }
    fs::remove_dir_all(&raw)?;
    fs::write(staging.join(MANIFEST), plan.manifest.to_toml())?;

    let pack = PackInfo::load(&staging).map_err(anyhow::Error::msg)?;
    if !pack.is_complete() {
        bail!("generated pack misses {:?}", pack.missing);
    }
    let target = out.join(&plan.id);
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(&staging, &target)?;
    let size = dir_size(&target)?;
    println!(
        "✓ {} ({}) — {} files, {:.1} MB",
        plan.id,
        plan.manifest.name,
        stats.len() + 1,
        size as f64 / 1e6
    );
    print_summary(&stats);
    Ok(())
}

fn synthesise(layout: &Layout, plan: &Plan, jobs: &[(Phrase, PathBuf)]) -> anyhow::Result<()> {
    let mut cmd = Command::new(layout.python());
    cmd.arg("-I")
        .arg(SYNTH_SCRIPT)
        .arg(&plan.model)
        .arg(plan.speaker.map(|s| s.to_string()).unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = cmd.spawn().context("starting Piper")?;
    let mut stdin = child.stdin.take().expect("piped");
    let input: String = jobs
        .iter()
        .map(|(phrase, out)| {
            let mut job = serde_json::json!({
                "text": text::spoken(*phrase),
                "out": out.to_string_lossy(),
            });
            if let Some(scale) = length_scale(*phrase) {
                job["length_scale"] = scale.into();
            }
            format!("{job}\n")
        })
        .collect();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stdout = BufReader::new(child.stdout.take().expect("piped"));
    let mut done = 0;
    for line in stdout.lines() {
        line?;
        done += 1;
        if done % 100 == 0 {
            println!("  {done} / {}", jobs.len());
        }
    }
    writer
        .join()
        .expect("writer thread")
        .context("feeding Piper")?;
    let status = child.wait()?;
    if !status.success() || done != jobs.len() {
        bail!(
            "Piper failed ({status}) after {done} of {} phrases",
            jobs.len()
        );
    }
    Ok(())
}

/// Reads a WAV as mono f32 (channels averaged).
pub fn read_mono(path: &Path) -> anyhow::Result<(Vec<f32>, u32)> {
    let clip = darts_caller::Clip::load_wav(path)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let ch = usize::from(clip.channels.max(1));
    let mono = clip
        .samples
        .chunks(ch)
        .map(|frame| frame.iter().sum::<f32>() / ch as f32)
        .collect();
    Ok((mono, clip.sample_rate))
}

pub fn write_mono16(path: &Path, samples: &[f32], rate: u32) -> anyhow::Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        w.write_sample((s.clamp(-1.0, 1.0) * 32767.0).round() as i16)?;
    }
    w.finalize()?;
    Ok(())
}

pub fn db(x: f32) -> f32 {
    if x <= 0.0 {
        f32::NEG_INFINITY
    } else {
        20.0 * x.log10()
    }
}

fn from_db(d: f32) -> f32 {
    10f32.powf(d / 20.0)
}

fn frame_len(rate: u32) -> usize {
    (rate * FRAME_MS / 1000).max(1) as usize
}

fn frame_rms(samples: &[f32], rate: u32) -> Vec<f32> {
    samples
        .chunks(frame_len(rate))
        .map(|f| (f.iter().map(|s| s * s).sum::<f32>() / f.len() as f32).sqrt())
        .collect()
}

/// Frames louder than the silence threshold.
fn voiced(frames: &[f32]) -> Vec<bool> {
    let loudest = frames.iter().copied().fold(0.0, f32::max);
    let threshold = from_db(SILENCE_ABS_DBFS).max(loudest * from_db(-SILENCE_REL_DB));
    frames.iter().map(|&r| r > threshold && r > 0.0).collect()
}

/// The range of `samples` that holds speech, with padding.
pub fn speech_range(samples: &[f32], rate: u32) -> Option<std::ops::Range<usize>> {
    let voiced = voiced(&frame_rms(samples, rate));
    let first = voiced.iter().position(|&v| v)?;
    let last = voiced.iter().rposition(|&v| v)?;
    let flen = frame_len(rate);
    let pad = |ms: u32| (rate * ms / 1000) as usize;
    let start = (first * flen).saturating_sub(pad(PAD_START_MS));
    let end = ((last + 1) * flen + pad(PAD_END_MS)).min(samples.len());
    Some(start..end)
}

/// RMS over voiced frames only, so pauses do not lower the measure.
pub fn speech_rms(samples: &[f32], rate: u32) -> f32 {
    let frames = frame_rms(samples, rate);
    let voiced = voiced(&frames);
    let (sum, n) = frames
        .iter()
        .zip(&voiced)
        .filter(|(_, v)| **v)
        .fold((0.0, 0usize), |(s, n), (r, _)| (s + r * r, n + 1));
    if n == 0 { 0.0 } else { (sum / n as f32).sqrt() }
}

pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Normalise, trim, fade. Empty if there is no speech.
///
/// Normalising first means the absolute silence threshold applies at the
/// final level, so low synthesiser noise before the speech is trimmed
/// whatever the raw level was.
pub fn process(samples: &[f32], rate: u32) -> Vec<f32> {
    let rms = speech_rms(samples, rate);
    let pk = peak(samples);
    if rms <= 0.0 || pk <= 0.0 {
        return Vec::new();
    }
    let gain = (from_db(TARGET_RMS_DBFS) / rms).min(from_db(PEAK_CEILING_DBFS) / pk);
    let gained: Vec<f32> = samples.iter().map(|s| s * gain).collect();
    let Some(range) = speech_range(&gained, rate) else {
        return Vec::new();
    };
    let mut out = gained[range].to_vec();
    let fade = ((rate * FADE_MS / 1000) as usize).min(out.len() / 2);
    let n = out.len();
    for i in 0..fade {
        let g = i as f32 / fade as f32;
        out[i] *= g;
        out[n - 1 - i] *= g;
    }
    out
}

/// Measurements of one file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub seconds: f32,
    pub peak_dbfs: f32,
    pub speech_rms_dbfs: f32,
    /// Silence before the first and after the last voiced frame.
    pub lead_ms: f32,
    pub tail_ms: f32,
}

pub fn measure(samples: &[f32], rate: u32) -> Stats {
    let seconds = samples.len() as f32 / rate as f32;
    let ms = |n: usize| n as f32 * 1000.0 / rate as f32;
    let lead_ms = ms(first_voiced(samples, rate));
    let tail_ms = ms(samples.len().saturating_sub(last_voiced_end(samples, rate)));
    Stats {
        seconds,
        peak_dbfs: db(peak(samples)),
        speech_rms_dbfs: db(speech_rms(samples, rate)),
        lead_ms,
        tail_ms,
    }
}

fn first_voiced(samples: &[f32], rate: u32) -> usize {
    voiced(&frame_rms(samples, rate))
        .iter()
        .position(|&v| v)
        .map_or(samples.len(), |f| f * frame_len(rate))
}

fn last_voiced_end(samples: &[f32], rate: u32) -> usize {
    voiced(&frame_rms(samples, rate))
        .iter()
        .rposition(|&v| v)
        .map_or(0, |f| ((f + 1) * frame_len(rate)).min(samples.len()))
}

fn print_summary(stats: &[Stats]) {
    if stats.is_empty() {
        return;
    }
    let range = |f: fn(&Stats) -> f32| {
        let mut v: Vec<f32> = stats.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        (v[0], v[v.len() / 2], v[v.len() - 1])
    };
    let line = |label: &str, (lo, med, hi): (f32, f32, f32), unit: &str| {
        println!("  {label:<16} min {lo:>7.2}  median {med:>7.2}  max {hi:>7.2} {unit}");
    };
    line("duration", range(|s| s.seconds), "s");
    line("peak", range(|s| s.peak_dbfs), "dBFS");
    line("speech RMS", range(|s| s.speech_rms_dbfs), "dBFS");
    line("leading silence", range(|s| s.lead_ms), "ms");
    line("trailing silence", range(|s| s.tail_ms), "ms");
}

fn dir_size(dir: &Path) -> anyhow::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        total += if meta.is_dir() {
            dir_size(&entry.path())?
        } else {
            meta.len()
        };
    }
    Ok(total)
}

pub fn check(args: &CheckPackArgs) -> anyhow::Result<()> {
    let mut failed = false;
    for dir in &args.packs {
        let pack = PackInfo::load(dir).map_err(|e| anyhow::anyhow!("{}: {e}", dir.display()))?;
        println!(
            "{} — {} ({}, {}), {:.1} MB",
            pack.id,
            pack.manifest.name,
            pack.manifest.language,
            pack.manifest.license,
            dir_size(dir)? as f64 / 1e6
        );
        if pack.missing.is_empty() {
            println!("  all {} phrases present", Phrase::all().len());
        } else {
            failed = true;
            println!("  missing {}: {:?}", pack.missing.len(), pack.missing);
        }
        let mut stats = Vec::new();
        let mut rates = BTreeMap::new();
        for phrase in Phrase::all() {
            let Some(path) = pack.file_for(phrase) else {
                continue;
            };
            let (samples, rate) = read_mono(&path)?;
            *rates.entry(rate).or_insert(0) += 1;
            let s = measure(&samples, rate);
            if args.verbose {
                println!(
                    "  {:<24} {:>5.2} s  peak {:>6.1}  rms {:>6.1}  lead {:>4.0} ms  tail {:>4.0} ms",
                    phrase.file().unwrap_or_default(),
                    s.seconds,
                    s.peak_dbfs,
                    s.speech_rms_dbfs,
                    s.lead_ms,
                    s.tail_ms
                );
            }
            stats.push(s);
        }
        println!("  sample rates: {rates:?}");
        print_summary(&stats);
    }
    if failed {
        bail!("some packs are incomplete");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 22_050;

    /// `lead` s of silence, `tone` s of a 220 Hz sine at `amp`, `tail` s of
    /// silence.
    fn signal(lead: f32, tone: f32, tail: f32, amp: f32) -> Vec<f32> {
        let n = |s: f32| (s * RATE as f32) as usize;
        let mut v = vec![0.0; n(lead)];
        v.extend(
            (0..n(tone))
                .map(|i| amp * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / RATE as f32).sin()),
        );
        v.extend(vec![0.0; n(tail)]);
        v
    }

    #[test]
    fn trims_leading_and_trailing_silence_with_padding() {
        let s = signal(0.5, 0.4, 0.7, 0.3);
        let out = process(&s, RATE);
        let secs = out.len() as f32 / RATE as f32;
        // 0.4 s of tone plus at most a frame of rounding and the pads.
        assert!((0.41..=0.49).contains(&secs), "{secs}");
        let m = measure(&out, RATE);
        assert!(m.lead_ms <= PAD_START_MS as f32 + 10.0, "{m:?}");
        assert!(m.tail_ms <= PAD_END_MS as f32 + 10.0, "{m:?}");
    }

    #[test]
    fn normalises_loudness_within_the_peak_ceiling() {
        for amp in [0.01, 0.1, 0.9] {
            let out = process(&signal(0.1, 0.5, 0.1, amp), RATE);
            let m = measure(&out, RATE);
            // A sine's RMS is 3 dB below its peak, so the ceiling (-1 dBFS)
            // is what limits it at -4 dBFS... unless the target is lower.
            assert!(m.peak_dbfs <= PEAK_CEILING_DBFS + 0.01, "{m:?}");
            assert!(
                (m.speech_rms_dbfs - TARGET_RMS_DBFS).abs() < 0.5,
                "{amp}: {m:?}"
            );
        }
    }

    #[test]
    fn a_peaky_signal_is_limited_by_the_ceiling() {
        let mut s = signal(0.1, 0.5, 0.1, 0.05);
        s[3000] = 0.9;
        let out = process(&s, RATE);
        assert!(db(peak(&out)) <= PEAK_CEILING_DBFS + 0.01);
    }

    #[test]
    fn silence_gives_nothing() {
        assert!(process(&vec![0.0; 10_000], RATE).is_empty());
        assert!(process(&[], RATE).is_empty());
    }

    #[test]
    fn ends_are_faded() {
        let out = process(&signal(0.0, 0.3, 0.0, 0.5), RATE);
        assert_eq!(out[0], 0.0);
        assert!(out.last().unwrap().abs() < 1e-3);
    }

    #[test]
    fn writes_and_reads_back_16_bit_mono() {
        let dir = std::env::temp_dir().join(format!("xtask-vp-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        write_mono16(&path, &[0.0, 0.5, -0.5, 1.5], RATE).unwrap();
        let (s, rate) = read_mono(&path).unwrap();
        assert_eq!(rate, RATE);
        assert_eq!(s.len(), 4);
        assert!((s[1] - 0.5).abs() < 1e-3);
        assert!((s[3] - 1.0).abs() < 1e-3, "clipped, not wrapped");
        let spec = hound::WavReader::open(&path).unwrap().spec();
        assert_eq!((spec.channels, spec.bits_per_sample), (1, 16));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_maximum_is_slowed_down() {
        assert_eq!(length_scale(Phrase::Score(60)), None);
        assert!(length_scale(Phrase::TonEighty).unwrap() > 1.0);
    }
}
