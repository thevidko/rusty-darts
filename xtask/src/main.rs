//! Development tasks: `cargo xtask <command>`.

mod calibrate;
mod dataset;
mod dist;
mod eval;
mod fetch;
mod piper;
mod prng;
mod prompts;
mod record;
mod sign_release;
mod vad;
mod voicepack;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "xtask", about = "Darts development tasks")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Download and verify the Vosk library and speech models into models/.
    FetchModels(fetch::FetchArgs),
    /// Record labelled voice samples from the oche (opt-in, stays local).
    Record(record::RecordArgs),
    /// Evaluate recognition over recorded samples and calibrate thresholds.
    Eval(eval::EvalArgs),
    /// Install Piper (dev tool) and the pinned caller voices into models/piper/.
    FetchPiper(piper::FetchPiperArgs),
    /// Generate a caller voice pack from a Piper voice (installs it by default).
    VoicePack(voicepack::VoicePackArgs),
    /// Validate voice packs and measure duration, peak, loudness and silence.
    CheckPack(voicepack::CheckPackArgs),
    /// Find each bot level's spread by simulating legs of 501.
    CalibrateBots(calibrate::CalibrateArgs),
    /// Assemble a portable release folder (and a .tar.gz with --archive).
    Dist(dist::DistArgs),
    /// Sign a draft release's update files with your minisign key and
    /// upload the signatures (RELEASING.md).
    SignRelease(sign_release::SignReleaseArgs),
    /// Print the workspace version (for release scripts).
    Version,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Cmd::FetchModels(args) => fetch::run(&args),
        Cmd::Record(args) => record::run(&args),
        Cmd::Eval(args) => eval::run(&args),
        Cmd::FetchPiper(args) => piper::run(&args),
        Cmd::VoicePack(args) => voicepack::run(&args),
        Cmd::CheckPack(args) => voicepack::check(&args),
        Cmd::CalibrateBots(args) => calibrate::run(&args),
        Cmd::Dist(args) => dist::run(&args),
        Cmd::SignRelease(args) => sign_release::run(&args),
        Cmd::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}
