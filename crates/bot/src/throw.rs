//! Throwing: aim, scatter, score.

use darts_core::dart::Dart;
use darts_core::event::{InputSource, Visit};

use crate::board::{Point, aim_point, score_at};
use crate::level::Level;
use crate::rng::Rng;
use crate::strategy::target;

/// One dart: what the bot aimed at and where it landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throw {
    pub target: Dart,
    pub landed: Dart,
}

/// A whole visit by a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotVisit {
    /// Remaining score before the visit.
    pub remaining: u16,
    pub throws: Vec<Throw>,
    pub bust: bool,
    pub checkout: bool,
}

impl BotVisit {
    /// Where the darts landed, in order.
    pub fn darts(&self) -> Vec<Dart> {
        self.throws.iter().map(|t| t.landed).collect()
    }

    /// Points the darts scored (a bust's darts included; the rules score a
    /// bust as nothing).
    pub fn points(&self) -> u16 {
        self.throws.iter().map(|t| t.landed.points()).sum()
    }

    /// Darts aimed at the double that would have finished the leg. A
    /// finish that came by accident (aimed at S18 on 50, hit the bull)
    /// counts too: the finishing dart is always a dart at a double.
    pub fn darts_at_double(&self) -> u8 {
        let mut left = self.remaining;
        let mut n = 0u8;
        for (i, t) in self.throws.iter().enumerate() {
            let finishing = Dart::finishing_double(left);
            let aimed = finishing.is_some() && finishing == Some(t.target);
            let last = i + 1 == self.throws.len();
            if aimed || (last && self.checkout) {
                n += 1;
            }
            left = left.saturating_sub(t.landed.points());
        }
        n
    }

    /// The visit as recorded in a match: individual darts, darts at a
    /// double and the bot as input source.
    pub fn to_visit(&self, player: usize) -> Visit {
        Visit {
            player,
            points: Some(self.points()),
            darts_thrown: self.throws.len() as u8,
            bust: self.bust,
            darts: Some(self.darts()),
            darts_at_double: Some(self.darts_at_double()),
            source: Some(InputSource::Bot),
        }
    }
}

/// Throws one dart at `target` with a spread of `sigma_mm` (the standard
/// deviation of the landing point in x and in y).
pub fn throw_dart(target: Dart, sigma_mm: f64, rng: &mut impl Rng) -> Dart {
    let aim = aim_point(target).unwrap_or(Point::new(0.0, 0.0));
    let (dx, dy) = rng.normal_pair();
    score_at(Point::new(aim.x + sigma_mm * dx, aim.y + sigma_mm * dy))
}

/// Throws a visit from `remaining`, re-planning before every dart. Stops on
/// a checkout or a bust.
pub fn throw_visit(
    level: &Level,
    remaining: u16,
    opponent_can_finish: bool,
    rng: &mut impl Rng,
) -> BotVisit {
    let mut left = remaining;
    let mut visit = BotVisit {
        remaining,
        throws: Vec::with_capacity(3),
        bust: false,
        checkout: false,
    };
    for darts_left in (1..=3u8).rev() {
        let aim = target(&level.strategy, left, darts_left, opponent_can_finish);
        let landed = throw_dart(aim, level.sigma_mm, rng);
        visit.throws.push(Throw {
            target: aim,
            landed,
        });
        let p = landed.points();
        if p > left || left - p == 1 || (p == left && !landed.is_double()) {
            visit.bust = true;
            break;
        }
        if p == left {
            visit.checkout = true;
            break;
        }
        left -= p;
    }
    visit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::LEVELS;
    use crate::rng::SplitMix64;
    use darts_core::x01::judge_visit;

    #[test]
    fn a_perfect_thrower_hits_what_it_aims_at() {
        let mut rng = SplitMix64::new(1);
        for d in Dart::all() {
            if d == Dart::Miss {
                continue;
            }
            let expect = if d == Dart::OuterBull { Dart::Bull } else { d };
            assert_eq!(throw_dart(d, 0.0, &mut rng), expect);
        }
        let perfect = Level {
            sigma_mm: 0.0,
            ..LEVELS[5]
        };
        let v = throw_visit(&perfect, 501, false, &mut rng);
        assert_eq!(v.darts(), vec![Dart::Treble(20); 3]);
        assert_eq!(v.points(), 180);
        let v = throw_visit(&perfect, 141, false, &mut rng);
        assert_eq!(
            v.darts(),
            vec![Dart::Treble(20), Dart::Treble(19), Dart::Double(12)]
        );
        assert!(v.checkout && !v.bust);
        assert_eq!(v.darts_at_double(), 1);
    }

    #[test]
    fn same_seed_same_visit() {
        let a = throw_visit(&LEVELS[2], 120, false, &mut SplitMix64::new(5));
        let b = throw_visit(&LEVELS[2], 120, false, &mut SplitMix64::new(5));
        assert_eq!(a, b);
    }

    /// Thousands of random visits from every score are accepted by the
    /// rules exactly as the bot judged them.
    #[test]
    fn visits_are_legal_and_judged_the_same_by_the_rules() {
        let mut rng = SplitMix64::new(2024);
        for level in &LEVELS {
            for remaining in (2..=501).step_by(7).chain([2, 3, 32, 50, 170]) {
                for opp in [false, true] {
                    let v = throw_visit(level, remaining, opp, &mut rng);
                    let visit = v.to_visit(0);
                    let out = judge_visit(remaining, &visit)
                        .unwrap_or_else(|e| panic!("{v:?} refused: {e}"));
                    assert_eq!(out.checkout, v.checkout);
                    if v.bust {
                        assert_eq!(out.remaining_after, remaining);
                    } else {
                        assert_eq!(out.remaining_after, remaining - v.points());
                    }
                }
            }
        }
    }

    #[test]
    fn darts_at_double_counts_aimed_and_accidental_finishes() {
        // 32: D16 missed outside, then D16.
        let v = BotVisit {
            remaining: 32,
            throws: vec![
                Throw {
                    target: Dart::Double(16),
                    landed: Dart::Miss,
                },
                Throw {
                    target: Dart::Double(16),
                    landed: Dart::Double(16),
                },
            ],
            bust: false,
            checkout: true,
        };
        assert_eq!(v.darts_at_double(), 2);
        // 50 with one dart, aimed at S18, hit the bull by accident.
        let v = BotVisit {
            remaining: 50,
            throws: vec![Throw {
                target: Dart::Single(18),
                landed: Dart::Bull,
            }],
            bust: false,
            checkout: true,
        };
        assert_eq!(v.darts_at_double(), 1);
        // Scoring visit: none.
        let v = BotVisit {
            remaining: 501,
            throws: vec![
                Throw {
                    target: Dart::Treble(20),
                    landed: Dart::Single(20),
                };
                3
            ],
            bust: false,
            checkout: false,
        };
        assert_eq!(v.darts_at_double(), 0);
    }
}
