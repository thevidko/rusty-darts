//! Board geometry: where a point on the board scores.
//!
//! Coordinates are millimetres from the centre of the bull, `x` to the
//! right and `y` up, as the thrower sees the board. Segment 20 is at the
//! top; the order runs clockwise (AGENTS.md "Bots"). Wires have no
//! thickness: a point exactly on a ring's outer edge belongs to that ring,
//! a point exactly on a segment's clockwise edge to the next segment.

use darts_core::dart::{BOARD_ORDER, Dart};

/// Radius of the inner bull (50).
pub const INNER_BULL: f64 = 6.35;
/// Outer radius of the outer bull (25).
pub const OUTER_BULL: f64 = 15.9;
/// Inner and outer radius of the treble ring.
pub const TREBLE_INNER: f64 = 99.0;
pub const TREBLE_OUTER: f64 = 107.0;
/// Inner and outer radius of the double ring. Beyond it is a miss.
pub const DOUBLE_INNER: f64 = 162.0;
pub const DOUBLE_OUTER: f64 = 170.0;

/// Width of one segment in degrees.
pub const SEGMENT_DEG: f64 = 18.0;

/// A point on the board, in mm from the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// The point at `radius` mm and `angle` degrees clockwise from the top.
    pub fn polar(radius: f64, angle_deg: f64) -> Self {
        let a = angle_deg.to_radians();
        Self {
            x: radius * a.sin(),
            y: radius * a.cos(),
        }
    }

    pub fn radius(self) -> f64 {
        self.x.hypot(self.y)
    }

    /// Degrees clockwise from the top, in `0.0..360.0`.
    pub fn angle_deg(self) -> f64 {
        let a = self.x.atan2(self.y).to_degrees();
        if a < 0.0 { a + 360.0 } else { a }
    }
}

/// The segment number (1–20) at `angle_deg` clockwise from the top.
pub fn segment_at_angle(angle_deg: f64) -> u8 {
    let a = angle_deg.rem_euclid(360.0);
    let i = ((a + SEGMENT_DEG / 2.0) / SEGMENT_DEG).floor() as usize % BOARD_ORDER.len();
    BOARD_ORDER[i]
}

/// The centre angle of segment `n` (1–20), degrees clockwise from the top.
pub fn segment_angle(n: u8) -> Option<f64> {
    BOARD_ORDER
        .iter()
        .position(|&s| s == n)
        .map(|i| i as f64 * SEGMENT_DEG)
}

/// What a dart landing at `p` scores.
pub fn score_at(p: Point) -> Dart {
    let r = p.radius();
    if r <= INNER_BULL {
        return Dart::Bull;
    }
    if r <= OUTER_BULL {
        return Dart::OuterBull;
    }
    if r > DOUBLE_OUTER {
        return Dart::Miss;
    }
    let n = segment_at_angle(p.angle_deg());
    if (TREBLE_INNER..=TREBLE_OUTER).contains(&r) {
        Dart::Treble(n)
    } else if r >= DOUBLE_INNER {
        Dart::Double(n)
    } else {
        Dart::Single(n)
    }
}

/// Radius of the middle of the inner single bed, between the outer bull and
/// the treble ring. A single is aimed here: missing in or out stays away
/// from trebles and doubles that could bust a checkout.
pub const SINGLE_AIM: f64 = (OUTER_BULL + TREBLE_INNER) / 2.0;

/// Where to aim for `dart`: the centre of its bed. The bull and outer bull
/// are aimed at the centre of the board (the outer bull is a ring around
/// it). `None` for a miss, which nobody aims at.
pub fn aim_point(dart: Dart) -> Option<Point> {
    let ring = |n: u8, radius: f64| segment_angle(n).map(|a| Point::polar(radius, a));
    match dart {
        Dart::Miss => None,
        Dart::Bull | Dart::OuterBull => Some(Point::new(0.0, 0.0)),
        Dart::Single(n) => ring(n, SINGLE_AIM),
        Dart::Treble(n) => ring(n, (TREBLE_INNER + TREBLE_OUTER) / 2.0),
        Dart::Double(n) => ring(n, (DOUBLE_INNER + DOUBLE_OUTER) / 2.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Just inside and just outside an edge.
    const E: f64 = 1e-6;

    #[test]
    fn every_segment_spans_nine_degrees_either_side_of_its_centre() {
        for (i, &n) in BOARD_ORDER.iter().enumerate() {
            let centre = i as f64 * SEGMENT_DEG;
            let next = BOARD_ORDER[(i + 1) % 20];
            let prev = BOARD_ORDER[(i + 19) % 20];
            assert_eq!(segment_angle(n), Some(centre));
            for offset in [-9.0 + E, -4.5, 0.0, 4.5, 9.0 - E] {
                assert_eq!(segment_at_angle(centre + offset), n, "{n} at {offset}");
                // The same through `score_at`, in every ring.
                for r in [40.0, 103.0, 130.0, 166.0] {
                    let d = score_at(Point::polar(r, centre + offset));
                    assert_eq!(segment_of(d), Some(n), "{d:?} at r={r}, {offset}");
                }
            }
            assert_eq!(segment_at_angle(centre + 9.0 + E), next, "past {n}");
            assert_eq!(segment_at_angle(centre - 9.0 - E), prev, "before {n}");
            // The clockwise edge belongs to the next segment.
            assert_eq!(segment_at_angle(centre + 9.0), next);
        }
    }

    fn segment_of(d: Dart) -> Option<u8> {
        match d {
            Dart::Single(n) | Dart::Double(n) | Dart::Treble(n) => Some(n),
            _ => None,
        }
    }

    #[test]
    fn segment_order_clockwise_from_the_top() {
        assert_eq!(score_at(Point::new(0.0, 130.0)), Dart::Single(20));
        assert_eq!(score_at(Point::new(130.0, 0.0)), Dart::Single(6));
        assert_eq!(score_at(Point::new(0.0, -130.0)), Dart::Single(3));
        assert_eq!(score_at(Point::new(-130.0, 0.0)), Dart::Single(11));
        // Angles wrap around.
        assert_eq!(segment_at_angle(360.0), 20);
        assert_eq!(segment_at_angle(-18.0), 5);
        assert_eq!(segment_at_angle(720.0 + 18.0), 1);
    }

    #[test]
    fn ring_boundaries() {
        // Along every segment centre and a point near each edge.
        for &n in &BOARD_ORDER {
            let c = segment_angle(n).unwrap();
            for a in [c, c - 8.0, c + 8.0] {
                let at = |r: f64| score_at(Point::polar(r, a));
                assert_eq!(at(OUTER_BULL + E), Dart::Single(n));
                assert_eq!(at(TREBLE_INNER - E), Dart::Single(n));
                assert_eq!(at(TREBLE_INNER + E), Dart::Treble(n));
                assert_eq!(at(TREBLE_OUTER - E), Dart::Treble(n));
                assert_eq!(at(TREBLE_OUTER + E), Dart::Single(n));
                assert_eq!(at(DOUBLE_INNER - E), Dart::Single(n));
                assert_eq!(at(DOUBLE_INNER + E), Dart::Double(n));
                assert_eq!(at(DOUBLE_OUTER - E), Dart::Double(n));
                assert_eq!(at(DOUBLE_OUTER + E), Dart::Miss);
            }
        }
    }

    /// Exactly on a wire, where the coordinates are exact: the outer edge
    /// belongs to the ring inside it.
    #[test]
    fn points_on_the_wires() {
        let up = |r: f64| score_at(Point::new(0.0, r));
        assert_eq!(up(INNER_BULL), Dart::Bull);
        assert_eq!(up(OUTER_BULL), Dart::OuterBull);
        assert_eq!(up(TREBLE_INNER), Dart::Treble(20));
        assert_eq!(up(TREBLE_OUTER), Dart::Treble(20));
        assert_eq!(up(DOUBLE_INNER), Dart::Double(20));
        assert_eq!(up(DOUBLE_OUTER), Dart::Double(20));
        assert_eq!(score_at(Point::new(-DOUBLE_OUTER, 0.0)), Dart::Double(11));
        assert_eq!(score_at(Point::new(0.0, -TREBLE_OUTER)), Dart::Treble(3));
    }

    #[test]
    fn bulls_in_every_direction() {
        for k in 0..72 {
            let a = f64::from(k) * 5.0;
            let at = |r: f64| score_at(Point::polar(r, a));
            assert_eq!(at(0.0), Dart::Bull);
            assert_eq!(at(INNER_BULL - E), Dart::Bull);
            assert_eq!(at(INNER_BULL + E), Dart::OuterBull);
            assert_eq!(at(OUTER_BULL - E), Dart::OuterBull);
            assert!(matches!(at(OUTER_BULL + E), Dart::Single(_)));
        }
    }

    #[test]
    fn misses_beyond_the_double_ring() {
        for k in 0..36 {
            let a = f64::from(k) * 10.0;
            for r in [170.0 + E, 171.0, 200.0, 1000.0] {
                assert_eq!(score_at(Point::polar(r, a)), Dart::Miss);
            }
        }
    }

    #[test]
    fn aim_points_score_what_they_aim_at() {
        for d in Dart::all() {
            match aim_point(d) {
                None => assert_eq!(d, Dart::Miss),
                Some(p) if d == Dart::OuterBull => assert_eq!(score_at(p), Dart::Bull),
                Some(p) => assert_eq!(score_at(p), d, "{d:?}"),
            }
        }
        let t20 = aim_point(Dart::Treble(20)).unwrap();
        assert!((t20.x).abs() < 1e-9 && (t20.y - 103.0).abs() < 1e-9);
        let d6 = aim_point(Dart::Double(6)).unwrap();
        assert!((d6.x - 166.0).abs() < 1e-9 && d6.y.abs() < 1e-9);
    }
}
