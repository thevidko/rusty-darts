//! Development tasks: `cargo xtask <command>`.

mod dataset;
mod eval;
mod fetch;
mod prng;
mod prompts;
mod record;
mod vad;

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
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Cmd::FetchModels(args) => fetch::run(&args),
        Cmd::Record(args) => record::run(&args),
        Cmd::Eval(args) => eval::run(&args),
    }
}
