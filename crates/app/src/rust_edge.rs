//! The eaten edge on top of the rust fill (DESIGN.md "Layout and shape").
//!
//! The edge is uneven, like corrosion spreading: flat stretches broken by
//! steps and narrow pits. It is not a wave and never moves by itself. It is
//! generated from a fixed seed per leg and player, so the same leg always has
//! the same edge, also after a restart.
//!
//! Coordinates use a view box of [`VIEW_W`] × [`VIEW_H`]: x runs left to
//! right, y from 0 (the highest point of the edge) to [`VIEW_H`] (the bottom of
//! the edge strip, where the solid fill continues).

/// View box width of the edge path.
pub const VIEW_W: f32 = 1000.0;
/// View box height of the edge path.
pub const VIEW_H: f32 = 100.0;

/// SplitMix64: a tiny, well-known deterministic PRNG. Good enough for a
/// decorative edge, and identical on every platform.
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        // 24 random bits fit exactly in an f32 mantissa.
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform in `[lo, hi)`.
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// The seed for one player's edge in one leg of a match.
pub fn edge_seed(match_id: u128, leg: u16, player: usize) -> u64 {
    let folded = (match_id as u64) ^ ((match_id >> 64) as u64);
    let mut mix = SplitMix64::new(folded ^ (u64::from(leg) << 32) ^ player as u64);
    mix.next_u64()
}

/// The top outline of the edge, left to right, from x = 0 to x = [`VIEW_W`].
pub fn edge_points(seed: u64) -> Vec<(f32, f32)> {
    let mut rng = SplitMix64::new(seed);
    let mut points = Vec::with_capacity(96);
    let mut x = 0.0f32;
    let mut y = rng.range(20.0, 60.0);
    points.push((x, y));
    while x < VIEW_W {
        // A flat-ish stretch, slightly tilted.
        let run = rng.range(8.0, 42.0);
        x = (x + run).min(VIEW_W);
        y = (y + rng.range(-6.0, 6.0)).clamp(0.0, VIEW_H - 15.0);
        points.push((x, y));
        if x >= VIEW_W {
            break;
        }
        let roll = rng.next_f32();
        if roll < 0.16 {
            // A narrow pit eaten into the metal.
            let depth = rng.range(30.0, 85.0);
            let w = rng.range(4.0, 14.0);
            let bottom = (y + depth).min(VIEW_H - 2.0);
            let mid = (x + w * 0.5).min(VIEW_W);
            let end = (x + w).min(VIEW_W);
            points.push((mid, bottom));
            x = end;
            y = (y + rng.range(-10.0, 10.0)).clamp(0.0, VIEW_H - 15.0);
            points.push((x, y));
        } else {
            // A near-vertical step up or down.
            let step = rng.range(-28.0, 28.0);
            x = (x + rng.range(0.5, 4.0)).min(VIEW_W);
            y = (y + step).clamp(0.0, VIEW_H - 15.0);
            points.push((x, y));
        }
    }
    points
}

fn fmt(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
}

/// SVG path commands for the filled edge: the outline closed down to the
/// bottom of the strip.
pub fn fill_commands(points: &[(f32, f32)]) -> String {
    let mut s = format!("M 0 {} ", fmt(VIEW_H));
    for &(x, y) in points {
        s.push_str(&format!("L {} {} ", fmt(x), fmt(y)));
    }
    s.push_str(&format!("L {} {} Z", fmt(VIEW_W), fmt(VIEW_H)));
    s
}

/// SVG path commands for the thin line on top of the fill.
pub fn line_commands(points: &[(f32, f32)]) -> String {
    let mut s = String::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        s.push_str(if i == 0 { "M " } else { " L " });
        s.push_str(&format!("{} {}", fmt(x), fmt(y)));
    }
    s
}

/// Both paths for one player and leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub fill: String,
    pub line: String,
}

pub fn edge(match_id: u128, leg: u16, player: usize) -> Edge {
    let points = edge_points(edge_seed(match_id, leg, player));
    Edge {
        fill: fill_commands(&points),
        line: line_commands(&points),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prng_is_deterministic_and_matches_reference() {
        // Reference values of SplitMix64 for seed 0.
        let mut r = SplitMix64::new(0);
        assert_eq!(r.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(r.next_u64(), 0x6E78_9E6A_A1B9_65F4);
        let a: Vec<f32> = (0..50).map(|_| SplitMix64::new(7).next_f32()).collect();
        assert!(a.windows(2).all(|w| w[0] == w[1]));
        let mut r = SplitMix64::new(42);
        for _ in 0..10_000 {
            let v = r.next_f32();
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn same_leg_same_edge_other_leg_other_edge() {
        assert_eq!(edge(5, 0, 0), edge(5, 0, 0));
        assert_ne!(edge(5, 0, 0), edge(5, 1, 0));
        assert_ne!(edge(5, 0, 0), edge(5, 0, 1));
        assert_ne!(edge(5, 0, 0), edge(6, 0, 0));
    }

    #[test]
    fn edge_spans_the_view_box_left_to_right() {
        for seed in 0..200 {
            let p = edge_points(seed);
            assert_eq!(p.first().unwrap().0, 0.0);
            assert_eq!(p.last().unwrap().0, VIEW_W);
            assert!(p.windows(2).all(|w| w[1].0 >= w[0].0), "x never goes back");
            assert!(p.iter().all(|&(_, y)| (0.0..=VIEW_H).contains(&y)));
            assert!(p.len() > 20, "uneven, not a smooth line");
        }
    }

    #[test]
    fn commands_are_closed_and_well_formed() {
        let p = edge_points(1);
        let fill = fill_commands(&p);
        assert!(fill.starts_with("M 0 100 L 0 "));
        assert!(fill.ends_with("L 1000 100 Z"));
        let line = line_commands(&p);
        assert!(line.starts_with("M 0 "));
        assert!(!line.contains('Z'));
        assert!(!fill.contains("NaN"));
    }
}
