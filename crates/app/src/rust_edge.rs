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

/// Points of the eaten edge from left to right in the 1000 × 100 view box
/// (y grows downwards; the rust lies below the edge).
///
/// The contour is smooth value noise in three octaves, so it reads as
/// corrosion spreading through metal rather than as a chart: no straight
/// segments and no sharp spikes. A few rounded bites dip into the rust where
/// it has been eaten deeper.
pub fn edge_points(seed: u64) -> Vec<(f32, f32)> {
    let mut rng = SplitMix64::new(seed);
    let octaves = [
        (Noise::new(&mut rng, 210.0), 20.0),
        (Noise::new(&mut rng, 75.0), 11.0),
        (Noise::new(&mut rng, 24.0), 4.5),
    ];
    let bites: Vec<(f32, f32, f32)> = (0..rng.range(3.0, 7.0) as usize)
        .map(|_| {
            let center = rng.range(30.0, VIEW_W - 30.0);
            let half_width = rng.range(34.0, 64.0);
            let depth = rng.range(16.0, 32.0);
            (center, half_width, depth)
        })
        .collect();
    let base = 40.0;
    let mut points = Vec::with_capacity(SAMPLES + 1);
    for i in 0..=SAMPLES {
        let x = VIEW_W * i as f32 / SAMPLES as f32;
        let mut y = base;
        for (noise, amplitude) in &octaves {
            y += amplitude * noise.at(x);
        }
        for &(center, half_width, depth) in &bites {
            let t = (x - center) / half_width;
            if t.abs() < 1.0 {
                let k = 1.0 - t * t;
                y += depth * k * k;
            }
        }
        points.push((x, y.clamp(2.0, VIEW_H - 8.0)));
    }
    points
}

/// Small islands of rust just above the edge, where corrosion has jumped
/// ahead: (centre x, centre y, radius x, radius y) in the view box.
pub fn islands(seed: u64, edge: &[(f32, f32)]) -> Vec<(f32, f32, f32, f32)> {
    let mut rng = SplitMix64::new(seed ^ 0x5157_4C41_4E44_5321);
    let count = rng.range(4.0, 9.0) as usize;
    (0..count)
        .filter_map(|_| {
            let x = rng.range(20.0, VIEW_W - 20.0);
            // The view box is stretched about 10× wider than tall on
            // screen, so radii are scaled to look round.
            let ry = rng.range(4.0, 12.0);
            let rx = ry * rng.range(0.28, 0.45);
            // Highest point of the edge under the island's whole width.
            let edge_y = edge
                .iter()
                .filter(|&&(px, _)| (px - x).abs() <= rx + VIEW_W / SAMPLES as f32)
                .map(|&(_, y)| y)
                .fold(f32::MAX, f32::min);
            let y = edge_y - ry - rng.range(2.0, 16.0);
            // Leave it out where the edge is too close to the top.
            (y - ry >= 1.0).then_some((x, y, rx, ry))
        })
        .collect()
}

const SAMPLES: usize = 160;

/// One octave of smooth 1-D value noise in -1..1.
struct Noise {
    period: f32,
    values: Vec<f32>,
}

impl Noise {
    fn new(rng: &mut SplitMix64, period: f32) -> Self {
        let n = (VIEW_W / period).ceil() as usize + 2;
        let values = (0..n).map(|_| rng.range(-1.0, 1.0)).collect();
        Self { period, values }
    }

    fn at(&self, x: f32) -> f32 {
        let p = x / self.period;
        let i = p.floor() as usize;
        let t = p - p.floor();
        let s = t * t * (3.0 - 2.0 * t);
        let a = self.values[i.min(self.values.len() - 1)];
        let b = self.values[(i + 1).min(self.values.len() - 1)];
        a + (b - a) * s
    }
}

fn fmt(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
}

/// The closed fill below the edge, drawn as quadratic curves through the
/// midpoints of the samples so it has no corners, plus the islands.
pub fn fill_commands(points: &[(f32, f32)], islands: &[(f32, f32, f32, f32)]) -> String {
    let mut s = format!("M 0 {} L 0 {} ", fmt(VIEW_H), fmt(points[0].1));
    for w in points.windows(2) {
        let (x0, y0) = w[0];
        let (x1, y1) = w[1];
        s.push_str(&format!(
            "Q {} {} {} {} ",
            fmt(x0),
            fmt(y0),
            fmt((x0 + x1) / 2.0),
            fmt((y0 + y1) / 2.0)
        ));
    }
    let (lx, ly) = points[points.len() - 1];
    s.push_str(&format!(
        "L {} {} L {} {} Z",
        fmt(lx),
        fmt(ly),
        fmt(VIEW_W),
        fmt(VIEW_H)
    ));
    for &(cx, cy, rx, ry) in islands {
        // An ellipse from two arcs.
        s.push_str(&format!(
            " M {} {} A {} {} 0 1 0 {} {} A {} {} 0 1 0 {} {} Z",
            fmt(cx - rx),
            fmt(cy),
            fmt(rx),
            fmt(ry),
            fmt(cx + rx),
            fmt(cy),
            fmt(rx),
            fmt(ry),
            fmt(cx - rx),
            fmt(cy)
        ));
    }
    s
}

/// The rust shape of one player's panel in one leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// Path commands for the rust below the edge, islands included. The
    /// same shape, drawn slightly higher in `rust-edge`, forms the rim.
    pub fill: String,
}

/// The edge for a player in a leg: fixed for the whole leg.
pub fn edge(match_id: u128, leg: u16, player: usize) -> Edge {
    let seed = edge_seed(match_id, leg, player);
    let points = edge_points(seed);
    let islands = islands(seed, &points);
    Edge {
        fill: fill_commands(&points, &islands),
    }
}

/// One flake of rust falling off a panel when a leg is won.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flake {
    /// Start position as fractions of the panel width and height.
    pub x: f32,
    pub y: f32,
    /// Size as a fraction of the panel height.
    pub size: f32,
    /// Sideways drift over the fall, as a fraction of the panel width.
    pub drift: f32,
    /// Start delay as a fraction of the flake window, 0 to 0.35.
    pub delay: f32,
    /// Turns over the fall, either way.
    pub spin: f32,
}

/// Number of flakes per won leg: a handful, cheap to draw.
pub const FLAKES: usize = 9;

/// The flakes for a player's panel in a leg: fixed by the same seed as the
/// edge, so a replayed leg drops the same flakes.
pub fn flakes(match_id: u128, leg: u16, player: usize) -> Vec<Flake> {
    let mut rng = SplitMix64::new(edge_seed(match_id, leg, player) ^ 0x464C_414B_4553_2121);
    (0..FLAKES)
        .map(|i| {
            // Spread across the width in even bands so they never clump.
            let band = 1.0 / FLAKES as f32;
            Flake {
                x: (i as f32 + rng.range(0.15, 0.85)) * band,
                y: rng.range(0.04, 0.30),
                size: rng.range(0.010, 0.026),
                drift: rng.range(-0.05, 0.05),
                delay: rng.range(0.0, 0.35),
                spin: rng.range(-0.6, 0.6),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flakes_are_fixed_per_leg_and_inside_the_panel() {
        let a = flakes(7, 1, 0);
        assert_eq!(a, flakes(7, 1, 0));
        assert_ne!(a, flakes(7, 2, 0));
        assert_eq!(a.len(), FLAKES);
        for f in &a {
            assert!((0.0..=1.0).contains(&f.x) && (0.0..=1.0).contains(&f.y));
            assert!((0.0..=0.35).contains(&f.delay));
        }
    }

    #[test]
    fn prng_is_deterministic_and_matches_reference() {
        // Reference values of SplitMix64 for seed 0.
        let mut r = SplitMix64::new(0);
        assert_eq!(r.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(r.next_u64(), 0x6E78_9E6A_A1B9_65F4);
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
    fn edge_spans_the_view_box_and_stays_inside() {
        for seed in 0..200 {
            let p = edge_points(seed);
            assert_eq!(p.first().unwrap().0, 0.0);
            assert_eq!(p.last().unwrap().0, VIEW_W);
            assert!(p.windows(2).all(|w| w[1].0 > w[0].0), "x always advances");
            assert!(p.iter().all(|&(_, y)| (0.0..=VIEW_H).contains(&y)));
        }
    }

    #[test]
    fn edge_is_uneven_but_has_no_spikes() {
        for seed in 0..200 {
            let p = edge_points(seed);
            let ys: Vec<f32> = p.iter().map(|&(_, y)| y).collect();
            let span = ys.iter().cloned().fold(f32::MIN, f32::max)
                - ys.iter().cloned().fold(f32::MAX, f32::min);
            assert!(span > 15.0, "seed {seed}: uneven, not flat ({span})");
            // Neighbouring samples are 6.25 units apart (and drawn as
            // curves): a jump of 15 units or more between them would read
            // as a spike.
            let worst = p
                .windows(2)
                .map(|w| (w[1].1 - w[0].1).abs())
                .fold(0.0, f32::max);
            assert!(worst < 15.0, "seed {seed}: spike of {worst}");
        }
    }

    #[test]
    fn islands_sit_above_the_edge_inside_the_box() {
        for seed in 0..200 {
            let p = edge_points(seed);
            for (x, y, rx, ry) in islands(seed, &p) {
                assert!(x - rx >= 0.0 && x + rx <= VIEW_W);
                assert!(y - ry >= 0.0, "seed {seed}");
                let lowest = p
                    .iter()
                    .filter(|&&(px, _)| (px - x).abs() <= rx)
                    .map(|&(_, py)| py)
                    .fold(f32::MAX, f32::min);
                assert!(y + ry < lowest, "seed {seed}: above the edge");
            }
        }
    }

    #[test]
    fn commands_are_closed_and_well_formed() {
        let e = edge(1, 0, 0);
        assert!(e.fill.starts_with("M 0 100 L 0 "));
        assert!(e.fill.contains(" Q "));
        assert!(!e.fill.contains("NaN"));
        assert_eq!(
            e.fill.matches('Z').count(),
            1 + e.fill.matches(" A ").count() / 2
        );
    }
}
