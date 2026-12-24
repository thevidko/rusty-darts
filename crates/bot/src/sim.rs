//! Simulated legs and level calibration.
//!
//! Every simulated leg is a real solo match of 501 run through
//! `darts_core::x01::MatchState`, and the figures come from
//! `darts_core::stats::PlayerTotals`, so calibration uses the binding
//! definitions of every statistic.

use darts_core::event::{
    Event, EventId, EventKind, FORMAT_VERSION, Game, MatchConfig, MatchFormat, MatchId,
    PlayerEntry, PlayerId, PlayerKind, Timestamp,
};
use darts_core::stats::PlayerTotals;
use darts_core::x01::MatchState;

use crate::level::Level;
use crate::rng::{Rng, SplitMix64};
use crate::throw::throw_visit;

/// Safety net: a leg this long means a bug, not bad luck.
const MAX_VISITS_PER_LEG: usize = 10_000;

/// Plays `legs` solo legs of 501 for `level` and returns the merged totals.
/// The same seed gives the same result.
pub fn simulate(level: &Level, legs: u32, seed: u64) -> PlayerTotals {
    let mut rng = SplitMix64::new(seed);
    let mut totals = PlayerTotals::default();
    for leg in 0..legs {
        let state = play_leg(level, u128::from(leg), &mut rng);
        totals.merge(&PlayerTotals::from_match(&state, 0));
    }
    totals
}

/// One solo leg of 501 as a finished match.
pub fn play_leg(level: &Level, id: u128, rng: &mut impl Rng) -> MatchState {
    let match_id = MatchId(id);
    let event = |seq: u64, kind: EventKind| Event {
        id: EventId((id << 32) | u128::from(seq)),
        match_id,
        seq,
        timestamp: Timestamp(seq as i64),
        version: FORMAT_VERSION,
        kind,
    };
    let config = MatchConfig {
        game: Game::X01 { start: 501 },
        players: vec![PlayerEntry {
            id: PlayerId(1),
            name: "Bot".into(),
            kind: PlayerKind::Bot {
                level: level.average,
            },
        }],
        format: MatchFormat {
            legs_to_win: 1,
            sets_to_win: None,
        },
        first_player: 0,
    };
    let mut state =
        MatchState::start(&event(0, EventKind::MatchStarted(config))).expect("valid config");
    for seq in 1..=MAX_VISITS_PER_LEG as u64 {
        if state.winner().is_some() {
            return state;
        }
        let remaining = state.remaining(0);
        let visit = throw_visit(level, remaining, false, rng).to_visit(0);
        state
            .apply(&event(seq, EventKind::VisitRecorded(visit)))
            .expect("bot visits are legal");
    }
    panic!("a leg did not finish in {MAX_VISITS_PER_LEG} visits");
}

/// The spread that gives `level` its target average over `legs` legs, by
/// bisection. Every step plays the same seeded legs (common random
/// numbers), so the measured average falls steadily as the spread grows.
/// Returns the spread and the totals measured with it.
pub fn calibrate(level: &Level, legs: u32, seed: u64) -> (f64, PlayerTotals) {
    let target = f64::from(level.average);
    let measure = |sigma: f64| {
        let t = simulate(
            &Level {
                sigma_mm: sigma,
                ..*level
            },
            legs,
            seed,
        );
        let avg = t.three_dart_average().unwrap_or(0.0);
        (avg, t)
    };
    let (mut lo, mut hi) = (0.5_f64, 400.0_f64);
    let mut best = (f64::INFINITY, 0.0, PlayerTotals::default());
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        let (avg, t) = measure(mid);
        let err = (avg - target).abs();
        if err < best.0 {
            best = (err, mid, t);
        }
        if err < 0.02 || hi - lo < 0.005 {
            break;
        }
        // A wider spread scores less.
        if avg > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (best.1, best.2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::{LEVELS, TOLERANCE};

    fn check_levels(legs: u32, seed: u64) {
        for level in &LEVELS {
            let t = simulate(level, legs, seed);
            let avg = t.three_dart_average().unwrap();
            assert!(
                (avg - f64::from(level.average)).abs() <= TOLERANCE,
                "level {}: average {avg:.2} over {legs} legs",
                level.average
            );
            assert_eq!(t.legs_finished, legs);
        }
    }

    /// Fast enough for every `cargo test`: each level within its tolerance
    /// over 2,000 legs, with a seed other than the calibration's.
    #[test]
    fn every_level_within_tolerance() {
        check_levels(2_000, 7);
    }

    /// The full check: 10,000 legs per level. Run with
    /// `cargo test --release -p darts-bot -- --ignored`.
    #[test]
    #[ignore = "slow; run in release"]
    fn every_level_within_tolerance_over_10000_legs() {
        check_levels(10_000, 11);
    }

    #[test]
    fn simulation_repeats_from_its_seed() {
        let a = simulate(&LEVELS[3], 50, 3);
        let b = simulate(&LEVELS[3], 50, 3);
        assert_eq!(a, b);
        assert_ne!(a, simulate(&LEVELS[3], 50, 4));
    }

    #[test]
    fn calibration_finds_a_spread_near_the_target() {
        let (sigma, t) = calibrate(&LEVELS[4], 300, 5);
        let avg = t.three_dart_average().unwrap();
        assert!((avg - 90.0).abs() < 0.5, "{avg} at sigma {sigma}");
    }
}
