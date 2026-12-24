//! Bot levels: a target 3-dart average, a spread and a strategy.
//!
//! The spreads are measured, not guessed: `cargo xtask calibrate-bots`
//! searches each level's spread by bisection over simulated legs of 501
//! (see [`crate::sim`]) and prints the constants below. The comment on each
//! level gives the run that produced it.

use darts_core::dart::Dart;

use crate::strategy::{Leaves, Routes, Strategy};

/// One bot level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    /// Target 3-dart average; also the level's identity in stored players
    /// (`PlayerKind::Bot { level }`).
    pub average: u8,
    /// Standard deviation of the landing point in mm, the same in x and y
    /// (an isotropic 2D normal distribution around the aiming point).
    pub sigma_mm: f64,
    pub strategy: Strategy,
}

/// The averages the levels aim for, weakest first.
pub const AVERAGES: [u8; 6] = [30, 45, 60, 75, 90, 100];

/// How far a level's measured average may be from its target.
pub const TOLERANCE: f64 = 2.0;

const PRO: Strategy = Strategy {
    routes: Routes::Guide,
    leaves: Leaves::Preferred,
    opponent_aware: true,
    scoring: Dart::Treble(20),
};

/// Calibration: `cargo xtask calibrate-bots --legs 10000 --seed 1`.
/// Each spread was found by bisection over 10,000 solo legs of 501 with
/// seed 1; the comment above each level gives the average measured with it.
///
/// Strategies, strongest first (see [`crate::strategy`]):
///
/// - 100, 90: the checkout guide as players see it, aware of an opponent
///   who could finish, and set-ups aimed at favourite doubles.
/// - 75: the guide, but blind to the opponent; set-ups leave any double.
/// - 60: the less favoured published routes where listed; set-ups leave any
///   double.
/// - 45: the less favoured published routes; no set-up planning.
/// - 30: the biggest first dart that still leaves a finish; no set-up
///   planning; scores on the fat single 20 instead of the treble.
pub const LEVELS: [Level; 6] = [
    // Measured average 30.00.
    Level {
        average: 30,
        sigma_mm: 19.763,
        strategy: Strategy {
            routes: Routes::Greedy,
            leaves: Leaves::None,
            opponent_aware: false,
            scoring: Dart::Single(20),
        },
    },
    // Measured average 45.01.
    Level {
        average: 45,
        sigma_mm: 16.861,
        strategy: Strategy {
            routes: Routes::Alternative,
            leaves: Leaves::None,
            opponent_aware: false,
            scoring: Dart::Treble(20),
        },
    },
    // Measured average 59.98.
    Level {
        average: 60,
        sigma_mm: 12.678,
        strategy: Strategy {
            routes: Routes::Alternative,
            leaves: Leaves::AnyFinish,
            opponent_aware: false,
            scoring: Dart::Treble(20),
        },
    },
    // Measured average 74.99.
    Level {
        average: 75,
        sigma_mm: 9.888,
        strategy: Strategy {
            routes: Routes::Guide,
            leaves: Leaves::AnyFinish,
            opponent_aware: false,
            scoring: Dart::Treble(20),
        },
    },
    // Measured average 90.00.
    Level {
        average: 90,
        sigma_mm: 7.599,
        strategy: PRO,
    },
    // Measured average 100.00.
    Level {
        average: 100,
        sigma_mm: 6.328,
        strategy: PRO,
    },
];

/// The level with this target average.
pub fn level(average: u8) -> Option<&'static Level> {
    LEVELS.iter().find(|l| l.average == average)
}

/// The level nearest to `average`: a stored bot whose level is no longer
/// offered still plays.
pub fn nearest(average: u8) -> &'static Level {
    LEVELS
        .iter()
        .min_by_key(|l| l.average.abs_diff(average))
        .expect("there are levels")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_in_order_with_shrinking_spread() {
        let avgs: Vec<u8> = LEVELS.iter().map(|l| l.average).collect();
        assert_eq!(avgs, AVERAGES);
        for w in LEVELS.windows(2) {
            assert!(w[0].sigma_mm > w[1].sigma_mm, "{w:?}");
        }
        assert_eq!(level(60).map(|l| l.average), Some(60));
        assert_eq!(level(61), None);
        assert_eq!(nearest(61).average, 60);
        assert_eq!(nearest(250).average, 100);
        assert_eq!(nearest(0).average, 30);
    }
}
