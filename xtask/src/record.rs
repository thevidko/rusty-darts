//! `cargo xtask record`: records labelled utterances for `eval`.
//!
//! This is the explicit opt-in sample recorder. Audio is written only to
//! the local session folder and never leaves the machine.

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, bail};
use darts_voice::audio::{Microphone, input_devices};

use crate::dataset::{self, Condition, Sample, Session, rfc3339};
use crate::prompts::{self, Prompt};
use crate::vad::{Vad, VadConfig, VadState};

const SAMPLE_RATE: usize = darts_voice::SAMPLE_RATE as usize;
/// Audio kept from before the detected speech onset.
const PRE_ROLL_MS: usize = 300;

#[derive(Debug, clap::Args)]
pub struct RecordArgs {
    /// Session name; files go to <samples-dir>/<session>/. Re-run with the
    /// same name to continue.
    #[arg(long)]
    pub session: Option<String>,
    /// Number of prompts in a new session.
    #[arg(long, default_value_t = 200)]
    pub count: usize,
    /// Seed for the prompt list of a new session.
    #[arg(long, default_value_t = 2026)]
    pub seed: u64,
    /// Input device name (see --list-devices). Default: system default.
    #[arg(long)]
    pub device: Option<String>,
    /// List input devices and exit.
    #[arg(long)]
    pub list_devices: bool,
    /// Print the prompt list (JSON lines) for --count/--seed, or for the
    /// session if it exists, and exit.
    #[arg(long)]
    pub list_prompts: bool,
    #[arg(long, default_value = "samples")]
    pub samples_dir: PathBuf,
    /// Distance from the microphone in metres, stored with each sample.
    #[arg(long, default_value_t = 2.37)]
    pub distance: f32,
    /// Silence after speech that stops the recording, in milliseconds.
    #[arg(long, default_value_t = 800)]
    pub hangover_ms: u32,
}

/// What the user typed after a take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Keep,
    Retry,
    Skip,
    Quit,
}

fn parse_choice(line: &str) -> Option<Choice> {
    match line.trim().to_lowercase().as_str() {
        "" | "k" => Some(Choice::Keep),
        "r" => Some(Choice::Retry),
        "s" => Some(Choice::Skip),
        "q" => Some(Choice::Quit),
        _ => None,
    }
}

pub fn run(args: &RecordArgs) -> anyhow::Result<()> {
    if args.list_devices {
        let devices = input_devices()?;
        if devices.is_empty() {
            println!("No input devices found.");
        }
        for (i, d) in devices.iter().enumerate() {
            println!("{}{d}", if i == 0 { "* " } else { "  " });
        }
        return Ok(());
    }
    if args.list_prompts {
        let (count, seed) = match &args.session {
            Some(name) => match Session::load(&args.samples_dir.join(name))? {
                Some(s) => (s.count, s.seed),
                None => (args.count, args.seed),
            },
            None => (args.count, args.seed),
        };
        let mut out = io::stdout().lock();
        for p in prompts::generate(count, seed) {
            if let Err(e) = writeln!(out, "{}", serde_json::to_string(&p)?) {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    break;
                }
                return Err(e.into());
            }
        }
        return Ok(());
    }
    let Some(session_name) = &args.session else {
        bail!("give a session name, e.g. --session oche-1");
    };
    if session_name.is_empty()
        || session_name.contains(['/', '\\'])
        || session_name.starts_with('.')
    {
        bail!("session name must be a plain folder name");
    }
    let dir = args.samples_dir.join(session_name);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut session = match Session::load(&dir)? {
        Some(s) => {
            if s.seed != args.seed || s.count != args.count {
                println!(
                    "Continuing session {session_name} (seed {}, {} prompts from its session.json).",
                    s.seed, s.count
                );
            }
            s
        }
        None => {
            let s = Session {
                seed: args.seed,
                count: args.count,
                created_at: rfc3339(SystemTime::now()),
                skipped: Vec::new(),
            };
            s.save(&dir)?;
            s
        }
    };
    let prompts = prompts::generate(session.count, session.seed);
    let done: BTreeSet<String> = dataset::read_manifest(&dir)?
        .into_iter()
        .map(|s| s.id)
        .collect();
    let todo: Vec<&Prompt> = prompts
        .iter()
        .filter(|p| !done.contains(&p.id) && !session.skipped.contains(&p.id))
        .collect();

    println!();
    println!("Recording session '{session_name}' into {}", dir.display());
    println!(
        "{} prompts: {} recorded, {} skipped, {} to go.",
        prompts.len(),
        done.len(),
        session.skipped.len(),
        todo.len()
    );
    println!("Audio stays on this computer. Only kept takes are saved.");
    if todo.is_empty() {
        println!("Nothing left to record. Evaluate with:");
        println!("  cargo xtask eval --samples {}", dir.display());
        return Ok(());
    }

    let (mic, mic_rx) = Microphone::open(args.device.as_deref())
        .context("opening the microphone (use --list-devices and --device to pick one)")?;
    println!("Microphone: {}", mic.name());
    println!();
    println!("Stand at the oche and speak as you would during a game.");
    println!("For each prompt: press Enter, then say it. Recording stops after a short");
    println!("silence, or when you press Enter again.");

    let stdin = spawn_stdin();
    let mut ring = PreRoll::new(SAMPLE_RATE * PRE_ROLL_MS / 1000);
    let mut condition: Option<Condition> = None;
    let total = prompts.len();
    let mut recorded = done.len();

    'prompts: for prompt in todo {
        if condition != Some(prompt.condition) {
            condition = Some(prompt.condition);
            let left = prompts
                .iter()
                .skip_while(|p| p.id != prompt.id)
                .take_while(|p| p.condition == prompt.condition)
                .count();
            println!();
            println!("────────────────────────────────────────────────────────────");
            println!(
                "  Next block: {} ({left} prompts)",
                prompt.condition.name().to_uppercase()
            );
            println!("  {}", prompt.condition.setup());
            println!("  Press Enter when ready.");
            println!("────────────────────────────────────────────────────────────");
            if wait_line(&stdin, &mic_rx, &mut ring)?.is_none() {
                break;
            }
        }
        loop {
            show_prompt(prompt, recorded + 1, total);
            let Some(line) = wait_line(&stdin, &mic_rx, &mut ring)? else {
                break 'prompts;
            };
            match parse_choice(&line) {
                Some(Choice::Quit) => break 'prompts,
                Some(Choice::Skip) => {
                    session.skipped.push(prompt.id.clone());
                    session.save(&dir)?;
                    println!("  skipped");
                    continue 'prompts;
                }
                _ => {}
            }
            let take = record_take(&stdin, &mic_rx, &mic, &mut ring, args.hangover_ms)?;
            let Some(take) = take else {
                println!("  Nothing heard. Press Enter to try again, s to skip, q to quit.");
                continue;
            };
            println!(
                "  {:.1} s recorded{}",
                take.samples.len() as f32 / SAMPLE_RATE as f32,
                if take.speech {
                    ""
                } else {
                    " (no clear speech detected)"
                }
            );
            print!("  [Enter] keep   r re-record   s skip   q quit > ");
            io::stdout().flush().ok();
            let choice = loop {
                let Some(line) = wait_line(&stdin, &mic_rx, &mut ring)? else {
                    break Choice::Quit;
                };
                match parse_choice(&line) {
                    Some(c) => break c,
                    None => {
                        print!("  Enter, r, s or q > ");
                        io::stdout().flush().ok();
                    }
                }
            };
            match choice {
                Choice::Retry => continue,
                Choice::Skip => {
                    session.skipped.push(prompt.id.clone());
                    session.save(&dir)?;
                    continue 'prompts;
                }
                Choice::Keep | Choice::Quit => {
                    save_take(&dir, prompt, &take, mic.name(), args.distance)?;
                    recorded += 1;
                    if choice == Choice::Quit {
                        break 'prompts;
                    }
                    continue 'prompts;
                }
            }
        }
    }
    println!();
    println!("Saved {recorded} of {total} samples in {}", dir.display());
    println!("Run the same command again to continue. Evaluate with:");
    println!("  cargo xtask eval --samples {}", dir.display());
    Ok(())
}

fn show_prompt(p: &Prompt, n: usize, total: usize) {
    println!();
    println!("  [{n}/{total}]  {}", p.condition.name());
    match &p.phrase {
        Some(phrase) => println!("\n      \x1b[1m\"{}\"\x1b[0m\n", phrase.to_uppercase()),
        None => println!("\n      \x1b[1m{}\x1b[0m\n", p.text),
    }
    if p.expected == dataset::Expected::None {
        println!("  (Not a score: this checks the app ignores conversation.)");
    }
    print!("  Press Enter, then speak (s skip, q quit) > ");
    io::stdout().flush().ok();
}

/// Lines from stdin on a channel, so the main loop can keep draining the
/// microphone while it waits. `None` on end of input.
fn spawn_stdin() -> Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            if tx.send(line.ok()).is_err() {
                return;
            }
        }
        let _ = tx.send(None);
    });
    rx
}

/// Keeps the most recent audio so speech that starts right at Enter is not
/// cut.
struct PreRoll {
    buf: VecDeque<i16>,
    cap: usize,
}

impl PreRoll {
    fn new(cap: usize) -> Self {
        Self {
            buf: VecDeque::with_capacity(cap),
            cap,
        }
    }

    fn push(&mut self, samples: &[i16]) {
        for &s in samples {
            if self.buf.len() == self.cap {
                self.buf.pop_front();
            }
            self.buf.push_back(s);
        }
    }

    fn take(&mut self) -> Vec<i16> {
        self.buf.drain(..).collect()
    }
}

/// Waits for a line while feeding microphone audio into the pre-roll.
fn wait_line(
    stdin: &Receiver<Option<String>>,
    mic: &Receiver<Vec<i16>>,
    ring: &mut PreRoll,
) -> anyhow::Result<Option<String>> {
    loop {
        while let Ok(chunk) = mic.try_recv() {
            ring.push(&chunk);
        }
        match stdin.recv_timeout(Duration::from_millis(20)) {
            Ok(line) => return Ok(line),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

struct Take {
    samples: Vec<i16>,
    speech: bool,
}

fn record_take(
    stdin: &Receiver<Option<String>>,
    mic_rx: &Receiver<Vec<i16>>,
    mic: &Microphone,
    ring: &mut PreRoll,
    hangover_ms: u32,
) -> anyhow::Result<Option<Take>> {
    let mut vad = Vad::new(VadConfig {
        hangover_ms,
        ..VadConfig::default()
    });
    // Seed the noise floor and keep the audio from just before Enter.
    let mut audio = ring.take();
    vad.push(&audio);
    println!("  ● recording…");
    let mut stopped_by_user = false;
    loop {
        if let Some(e) = mic.take_error() {
            println!();
            bail!("microphone error: {e}");
        }
        match mic_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                audio.extend_from_slice(&chunk);
                vad.push(&chunk);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("the microphone stream ended"),
        }
        print!(
            "\r  {}",
            meter(vad.level_dbfs(), vad.noise_floor_dbfs(), vad.state())
        );
        io::stdout().flush().ok();
        if vad.state().is_finished() {
            break;
        }
        if let Ok(_line) = stdin.try_recv() {
            stopped_by_user = true;
            break;
        }
    }
    println!();
    let state = vad.state();
    let onset = match state {
        VadState::Speaking { onset } | VadState::Ended { onset, .. } => Some(onset),
        VadState::TimedOut { onset } => onset,
        VadState::Waiting => None,
    };
    if onset.is_none() && !stopped_by_user {
        return Ok(None);
    }
    // Trim leading silence but keep a pre-roll before the onset.
    let start = onset
        .map(|o| o.saturating_sub(SAMPLE_RATE * PRE_ROLL_MS / 1000))
        .unwrap_or(0)
        .min(audio.len());
    Ok(Some(Take {
        samples: audio[start..].to_vec(),
        speech: onset.is_some(),
    }))
}

fn meter(level_dbfs: f32, floor_dbfs: Option<f32>, state: VadState) -> String {
    const WIDTH: usize = 30;
    let filled = (((level_dbfs + 60.0) / 60.0).clamp(0.0, 1.0) * WIDTH as f32) as usize;
    let label = match state {
        VadState::Waiting => "waiting for speech",
        VadState::Speaking { .. } => "speech          ",
        VadState::Ended { .. } => "done            ",
        VadState::TimedOut { .. } => "time limit      ",
    };
    format!(
        "[{}{}] {:>4.0} dB (noise {:>4.0} dB)  {label}",
        "█".repeat(filled),
        " ".repeat(WIDTH - filled),
        level_dbfs,
        floor_dbfs.unwrap_or(-96.0)
    )
}

fn save_take(
    dir: &std::path::Path,
    prompt: &Prompt,
    take: &Take,
    device: &str,
    distance: f32,
) -> anyhow::Result<()> {
    let file = format!("{}.wav", prompt.id);
    let path = dir.join(&file);
    dataset::write_wav(&path, &take.samples)?;
    let sample = Sample {
        id: prompt.id.clone(),
        file,
        expected: prompt.expected,
        prompt: prompt.text.clone(),
        phrase: prompt.phrase.clone(),
        condition: prompt.condition,
        context: prompt.context,
        recorded_at: rfc3339(SystemTime::now()),
        duration_s: Some(take.samples.len() as f32 / SAMPLE_RATE as f32),
        distance_m: Some(distance),
        device: Some(device.to_string()).filter(|d| !d.is_empty()),
        notes: if take.speech {
            String::new()
        } else {
            "no clear speech detected by the recorder".to_string()
        },
    };
    dataset::append_sample(dir, &sample)?;
    println!("  saved {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices() {
        assert_eq!(parse_choice(""), Some(Choice::Keep));
        assert_eq!(parse_choice(" R "), Some(Choice::Retry));
        assert_eq!(parse_choice("s"), Some(Choice::Skip));
        assert_eq!(parse_choice("q"), Some(Choice::Quit));
        assert_eq!(parse_choice("x"), None);
    }

    #[test]
    fn pre_roll_keeps_the_latest_audio() {
        let mut r = PreRoll::new(4);
        r.push(&[1, 2, 3]);
        r.push(&[4, 5, 6]);
        assert_eq!(r.take(), vec![3, 4, 5, 6]);
        assert!(r.take().is_empty());
    }

    #[test]
    fn meter_is_bounded() {
        assert!(meter(-120.0, None, VadState::Waiting).starts_with("[ "));
        assert!(meter(10.0, Some(-50.0), VadState::Waiting).contains(&"█".repeat(30)));
    }
}
