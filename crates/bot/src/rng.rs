//! Randomness, always passed in from outside.
//!
//! The bot never reaches for a global generator: every function that needs
//! randomness takes a `&mut impl Rng`. [`SplitMix64`] is a small seedable
//! generator (the same one `xtask` uses), so simulations and tests repeat
//! exactly from a seed. No randomness crate is needed.

/// A source of uniformly distributed 64-bit numbers.
pub trait Rng {
    fn next_u64(&mut self) -> u64;

    /// Uniform in `0.0..1.0`, 53 bits of precision.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Two independent standard normal numbers (Box–Muller).
    fn normal_pair(&mut self) -> (f64, f64) {
        // 1 - unit() is in (0, 1], so the logarithm is finite.
        let u = 1.0 - self.unit();
        let v = self.unit();
        let r = (-2.0 * u.ln()).sqrt();
        let t = std::f64::consts::TAU * v;
        (r * t.cos(), r * t.sin())
    }
}

/// SplitMix64 (Steele, Lea and Flood, 2014). Fast, tiny and good enough for
/// a dart simulation; passes BigCrush.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// A generator for one throw of a match: the match ID and the sequence
    /// number of the event the visit will become. A visit thrown again after
    /// an undo has a later sequence number and so lands differently.
    pub fn for_visit(match_id: u128, seq: u64) -> Self {
        let mut mix = Self::new((match_id as u64) ^ ((match_id >> 64) as u64).rotate_left(17));
        let a = mix.next_u64();
        Self::new(a ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
}

impl Rng for SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let a: Vec<u64> = {
            let mut r = SplitMix64::new(42);
            (0..8).map(|_| r.next_u64()).collect()
        };
        let b: Vec<u64> = {
            let mut r = SplitMix64::new(42);
            (0..8).map(|_| r.next_u64()).collect()
        };
        assert_eq!(a, b);
        let mut c = SplitMix64::new(43);
        assert_ne!(a[0], c.next_u64());
    }

    #[test]
    fn visit_seeds_differ_by_match_and_sequence() {
        let first = |m: u128, s: u64| SplitMix64::for_visit(m, s).next_u64();
        assert_eq!(first(7, 3), first(7, 3));
        assert_ne!(first(7, 3), first(7, 4));
        assert_ne!(first(7, 3), first(8, 3));
        assert_ne!(first(1 << 64, 3), first(1, 3));
    }

    #[test]
    fn normals_have_mean_zero_and_unit_variance() {
        let mut r = SplitMix64::new(1);
        let n = 200_000;
        let (mut sum, mut sq) = (0.0, 0.0);
        for _ in 0..n / 2 {
            let (a, b) = r.normal_pair();
            sum += a + b;
            sq += a * a + b * b;
        }
        let mean = sum / n as f64;
        let var = sq / n as f64 - mean * mean;
        assert!(mean.abs() < 0.01, "mean {mean}");
        assert!((var - 1.0).abs() < 0.02, "variance {var}");
    }

    #[test]
    fn unit_is_in_range() {
        let mut r = SplitMix64::new(9);
        for _ in 0..10_000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u));
        }
    }
}
