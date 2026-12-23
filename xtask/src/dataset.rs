//! The labelled voice sample format shared by `record` and `eval`.
//!
//! A session is a folder:
//!
//! ```text
//! samples/<session>/session.json     seed, count, skipped prompt ids
//! samples/<session>/manifest.jsonl   one `Sample` per line
//! samples/<session>/<id>.wav         16 kHz mono 16-bit PCM
//! ```

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use darts_voice::grammar::Expect;
use darts_voice::{Command, Dart, Utterance};
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "manifest.jsonl";
pub const SESSION: &str = "session.json";

/// What the speaker meant. `None` is speech that must never be scored,
/// such as conversation or "I need sixty for the board".
///
/// JSON: `{"total":140}`, `{"dart":{"Treble":20}}`, `{"dart":"Bull"}`,
/// `{"command":"Undo"}` or `"none"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expected {
    Total(u16),
    Dart(Dart),
    Command(Command),
    None,
}

impl Expected {
    pub fn meaning(self) -> Option<Utterance> {
        match self {
            Expected::Total(t) => Some(Utterance::Total(t)),
            Expected::Dart(d) => Some(Utterance::Dart(d)),
            Expected::Command(c) => Some(Utterance::Command(c)),
            Expected::None => None,
        }
    }
}

impl From<Utterance> for Expected {
    fn from(u: Utterance) -> Self {
        match u {
            Utterance::Total(t) => Expected::Total(t),
            Utterance::Dart(d) => Expected::Dart(d),
            Utterance::Command(c) => Expected::Command(c),
        }
    }
}

/// The grammar context the sample was recorded for, mirroring
/// [`darts_voice::grammar::Expect`] in a stable serialized form.
///
/// JSON: `{"expect":"total","remaining":501}`, `{"expect":"confirm"}`, …
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "expect", rename_all = "snake_case")]
pub enum Context {
    Total {
        #[serde(default)]
        remaining: Option<u16>,
    },
    Dart {
        #[serde(default)]
        remaining: Option<u16>,
    },
    Confirm,
    Count {
        min: u8,
        max: u8,
    },
}

impl From<Context> for Expect {
    fn from(c: Context) -> Self {
        match c {
            Context::Total { remaining } => Expect::Total { remaining },
            Context::Dart { remaining } => Expect::Dart { remaining },
            Context::Confirm => Expect::Confirm,
            Context::Count { min, max } => Expect::Count { min, max },
        }
    }
}

/// Background condition while recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Quiet,
    Music,
    /// Another person, a TV or a podcast talking in the room.
    Conversation,
    Tv,
}

impl Condition {
    pub fn name(self) -> &'static str {
        match self {
            Condition::Quiet => "quiet",
            Condition::Music => "music",
            Condition::Conversation => "conversation",
            Condition::Tv => "tv",
        }
    }

    /// What the user should set up before recording in this condition.
    pub fn setup(self) -> &'static str {
        match self {
            Condition::Quiet => "Quiet room: turn off music and TV.",
            Condition::Music => "Music: play music at the volume you normally have during a game.",
            Condition::Conversation => {
                "Conversation: have someone talk, or play a podcast/talk show, at normal volume."
            }
            Condition::Tv => "TV: have a TV programme running at normal volume.",
        }
    }
}

/// One labelled recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub id: String,
    /// WAV file name relative to the session folder.
    pub file: String,
    pub expected: Expected,
    /// The instruction shown to the speaker.
    pub prompt: String,
    /// The exact phrase the speaker was asked to say, if one was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
    pub condition: Condition,
    pub context: Context,
    /// UTC, RFC 3339.
    pub recorded_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// Session metadata so `record` can resume with the same prompt list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub seed: u64,
    pub count: usize,
    pub created_at: String,
    #[serde(default)]
    pub skipped: Vec<String>,
}

impl Session {
    pub fn load(dir: &Path) -> anyhow::Result<Option<Self>> {
        let path = dir.join(SESSION);
        if !path.exists() {
            return Ok(None);
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?,
        ))
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        let path = dir.join(SESSION);
        let tmp = dir.join(format!("{SESSION}.tmp"));
        fs::write(&tmp, serde_json::to_string_pretty(self)? + "\n")?;
        fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }
}

/// Reads every sample of a manifest. Blank lines are ignored; a malformed
/// line is an error naming its line number.
pub fn read_manifest(dir: &Path) -> anyhow::Result<Vec<Sample>> {
    let path = dir.join(MANIFEST);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = fs::File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    parse_manifest(BufReader::new(file)).with_context(|| format!("in {}", path.display()))
}

pub fn parse_manifest(reader: impl BufRead) -> anyhow::Result<Vec<Sample>> {
    let mut samples = Vec::new();
    for (i, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let sample: Sample =
            serde_json::from_str(&line).with_context(|| format!("line {}", i + 1))?;
        samples.push(sample);
    }
    Ok(samples)
}

/// Appends one sample to the manifest and syncs it to disk.
pub fn append_sample(dir: &Path, sample: &Sample) -> anyhow::Result<()> {
    let path = dir.join(MANIFEST);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    writeln!(file, "{}", serde_json::to_string(sample)?)?;
    file.sync_data()?;
    Ok(())
}

pub fn write_wav(path: &Path, samples: &[i16]) -> anyhow::Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: darts_voice::SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .with_context(|| format!("creating {}", path.display()))?;
    for &s in samples {
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Reads a 16 kHz mono 16-bit WAV file.
pub fn read_wav(path: &Path) -> anyhow::Result<Vec<i16>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("opening {}", path.display()))?;
    let spec = reader.spec();
    if spec.channels != 1
        || spec.sample_rate != darts_voice::SAMPLE_RATE
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
    {
        bail!(
            "{}: expected 16 kHz mono 16-bit PCM, got {} Hz, {} channel(s), {} bit {:?}",
            path.display(),
            spec.sample_rate,
            spec.channels,
            spec.bits_per_sample,
            spec.sample_format
        );
    }
    reader
        .samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("reading {}", path.display()))
}

pub fn sample_path(dir: &Path, sample: &Sample) -> PathBuf {
    dir.join(&sample.file)
}

/// Formats a time as RFC 3339 UTC, e.g. `2026-12-23T18:47:05Z`.
pub fn rfc3339(time: std::time::SystemTime) -> String {
    let secs = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem / 60) % 60,
        rem % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(expected: Expected, context: Context) -> Sample {
        Sample {
            id: "0001".into(),
            file: "0001.wav".into(),
            expected,
            prompt: "Say: one forty".into(),
            phrase: Some("one forty".into()),
            condition: Condition::Music,
            context,
            recorded_at: "2026-12-23T18:00:00Z".into(),
            duration_s: Some(1.5),
            distance_m: Some(2.37),
            device: None,
            notes: String::new(),
        }
    }

    #[test]
    fn expected_json_shape() {
        let j = |e: Expected| serde_json::to_string(&e).unwrap();
        assert_eq!(j(Expected::Total(140)), r#"{"total":140}"#);
        assert_eq!(
            j(Expected::Dart(Dart::Treble(20))),
            r#"{"dart":{"Treble":20}}"#
        );
        assert_eq!(j(Expected::Dart(Dart::Bull)), r#"{"dart":"Bull"}"#);
        assert_eq!(j(Expected::Command(Command::Undo)), r#"{"command":"Undo"}"#);
        assert_eq!(j(Expected::None), r#""none""#);
    }

    #[test]
    fn context_json_shape() {
        let j = |c: Context| serde_json::to_string(&c).unwrap();
        assert_eq!(
            j(Context::Total {
                remaining: Some(501)
            }),
            r#"{"expect":"total","remaining":501}"#
        );
        assert_eq!(j(Context::Confirm), r#"{"expect":"confirm"}"#);
        let c: Context = serde_json::from_str(r#"{"expect":"dart"}"#).unwrap();
        assert_eq!(c, Context::Dart { remaining: None });
        assert_eq!(
            Expect::from(Context::Count { min: 0, max: 3 }),
            Expect::Count { min: 0, max: 3 }
        );
    }

    #[test]
    fn manifest_round_trip() {
        let a = sample(
            Expected::Total(140),
            Context::Total {
                remaining: Some(301),
            },
        );
        let b = sample(Expected::None, Context::Total { remaining: None });
        let text = format!(
            "{}\n\n{}\n",
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        let parsed = parse_manifest(text.as_bytes()).unwrap();
        assert_eq!(parsed, vec![a, b]);
        let err = parse_manifest("{\"id\":1}\n".as_bytes()).unwrap_err();
        assert!(format!("{err:#}").contains("line 1"));
    }

    #[test]
    fn utc_formatting() {
        use std::time::{Duration, UNIX_EPOCH};
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        // 2024-02-29T12:34:56Z
        let t = UNIX_EPOCH + Duration::from_secs(1_709_210_096);
        assert_eq!(rfc3339(t), "2024-02-29T12:34:56Z");
    }

    #[test]
    fn wav_round_trip() {
        let dir = std::env::temp_dir().join(format!("xtask-wav-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let data: Vec<i16> = (0..1600).map(|i| (i * 7 % 2000) as i16 - 1000).collect();
        write_wav(&path, &data).unwrap();
        assert_eq!(read_wav(&path).unwrap(), data);
        fs::remove_dir_all(&dir).unwrap();
    }
}
