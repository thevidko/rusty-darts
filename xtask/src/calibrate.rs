//! `cargo xtask calibrate-bots`: finds each bot level's spread by
//! simulation and prints the measured statistics.
//!
//! For every level, bisection searches the spread (σ, mm) whose simulated
//! 3-dart average over `--legs` solo legs of 501 is closest to the level's
//! target. The figures come from `darts_core::stats::PlayerTotals` over the
//! simulated events, so they follow the binding definitions. Paste the
//! printed constants into `crates/bot/src/level.rs`.

use std::time::Instant;

use clap::Args;
use darts_bot::level::{LEVELS, Level, TOLERANCE};
use darts_bot::sim::{calibrate, simulate};
use darts_core::stats::PlayerTotals;

#[derive(Debug, Args)]
pub struct CalibrateArgs {
    /// Legs of 501 simulated per level and per bisection step.
    #[arg(long, default_value_t = 10_000)]
    legs: u32,
    /// Seed of the simulated legs.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Measure the spreads in level.rs instead of searching new ones.
    #[arg(long)]
    check: bool,
}

pub fn run(args: &CalibrateArgs) -> anyhow::Result<()> {
    let started = Instant::now();
    let mut rows = Vec::new();
    for level in &LEVELS {
        let (sigma, totals) = if args.check {
            (level.sigma_mm, simulate(level, args.legs, args.seed))
        } else {
            calibrate(level, args.legs, args.seed)
        };
        eprintln!(
            "level {:>3}: sigma {sigma:.3} mm, average {:.2}",
            level.average,
            totals.three_dart_average().unwrap_or(0.0)
        );
        rows.push((*level, sigma, totals));
    }
    println!(
        "\n{} legs of 501 per level, seed {}, {}, {:.1} s\n",
        args.legs,
        args.seed,
        if args.check {
            "spreads from level.rs"
        } else {
            "spreads by bisection"
        },
        started.elapsed().as_secs_f64()
    );
    print_table(&rows);
    if !args.check {
        println!("\nConstants for crates/bot/src/level.rs:\n");
        for (level, sigma, t) in &rows {
            println!(
                "    // level {}: sigma_mm {sigma:.3}, measured average {:.2} \
                 ({} legs, seed {})",
                level.average,
                t.three_dart_average().unwrap_or(0.0),
                args.legs,
                args.seed
            );
        }
    }
    let off: Vec<u8> = rows
        .iter()
        .filter(|(l, _, t)| {
            (t.three_dart_average().unwrap_or(0.0) - f64::from(l.average)).abs() > TOLERANCE
        })
        .map(|(l, _, _)| l.average)
        .collect();
    anyhow::ensure!(off.is_empty(), "levels outside ±{TOLERANCE}: {off:?}");
    Ok(())
}

fn pct(hit: u32, of: u32) -> String {
    if of == 0 {
        "—".into()
    } else {
        format!("{:.1}%", 100.0 * f64::from(hit) / f64::from(of))
    }
}

fn print_table(rows: &[(Level, f64, PlayerTotals)]) {
    println!(
        "| Level | σ mm | Average | First 9 | Checkout % | Darts/leg | Best leg | \
         180s/leg | 180s/100 visits | 140+/100 visits | 100+/100 visits | Treble rate | \
         Busts |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (level, sigma, t) in rows {
        let legs = f64::from(t.legs_finished.max(1));
        let per100 = |n: u32| format!("{:.2}", 100.0 * f64::from(n) / f64::from(t.visits.max(1)));
        println!(
            "| {} | {sigma:.2} | {:.2} | {:.2} | {} | {:.1} | {} | {:.3} | {} | {} | {} | {} | {} |",
            level.average,
            t.three_dart_average().unwrap_or(0.0),
            t.first9_average().unwrap_or(0.0),
            pct(t.checkout.hit, t.checkout.of),
            t.darts_per_leg().unwrap_or(0.0),
            t.best_leg.map_or("—".into(), |b| b.to_string()),
            f64::from(t.scores_180) / legs,
            per100(t.scores_180),
            per100(t.scores_140_plus),
            per100(t.scores_100_plus),
            pct(t.dart_detail.trebles, t.dart_detail.darts),
            pct(t.busts, t.visits),
        );
    }
}
