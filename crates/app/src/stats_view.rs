//! Plain data for the statistics screen, computed from a player's history.
//! No Slint types here, so it can be tested; `app.rs` converts it.
//!
//! Charts and the dartboard are drawn with Slint `Path`s whose SVG commands
//! come from here.

use std::fmt::Write as _;

use darts_core::dart::Dart;
use darts_core::event::Timestamp;
use darts_core::stats::history::{PersonalBests, PlayerHistory, ProgressPoint};
use darts_core::stats::{OpponentFilter, PlayerTotals, Ratio, SegmentHits};

use crate::view::average_text;

/// Matches in the rolling value of the progress chart.
pub const ROLLING_WINDOW: usize = 5;

const DAY_MS: i64 = 86_400_000;

/// The period filter, in screen order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Period {
    Week,
    #[default]
    Month,
    Quarter,
    Year,
    All,
}

impl Period {
    pub const ALL: [Period; 5] = [
        Period::Week,
        Period::Month,
        Period::Quarter,
        Period::Year,
        Period::All,
    ];

    /// Length in days; `None` for all time.
    pub fn days(self) -> Option<i64> {
        match self {
            Period::Week => Some(7),
            Period::Month => Some(30),
            Period::Quarter => Some(90),
            Period::Year => Some(365),
            Period::All => None,
        }
    }

    /// Start of this period and of the one before it, for a period ending
    /// at `now`. All time has neither.
    pub fn range(self, now: Timestamp) -> Option<(Timestamp, Timestamp)> {
        self.days().map(|d| {
            (
                Timestamp(now.0 - d * DAY_MS),
                Timestamp(now.0 - 2 * d * DAY_MS),
            )
        })
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// Game filter options, in screen order: every game, then each start.
pub const GAMES: [Option<u16>; 4] = [None, Some(301), Some(501), Some(701)];

/// Opponent filter options, in screen order.
pub const OPPONENTS: [OpponentFilter; 4] = [
    OpponentFilter::Any,
    OpponentFilter::Humans,
    OpponentFilter::Bots,
    OpponentFilter::Solo,
];

/// Which value the progress chart shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metric {
    #[default]
    Average,
    First9,
    Checkout,
}

impl Metric {
    pub const ALL: [Metric; 3] = [Metric::Average, Metric::First9, Metric::Checkout];

    fn per_match(self, p: &ProgressPoint) -> Option<f64> {
        match self {
            Metric::Average => p.average,
            Metric::First9 => p.first9,
            Metric::Checkout => p.checkout.percent(),
        }
    }

    fn rolling(self, p: &ProgressPoint) -> Option<f64> {
        match self {
            Metric::Average => p.rolling_average,
            Metric::First9 => p.rolling_first9,
            Metric::Checkout => p.rolling_checkout.percent(),
        }
    }
}

/// How the average moved against the previous period of the same length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Up(f64),
    Down(f64),
    Same,
}

/// The change from `before` to `now`, rounded to one decimal as shown.
/// `None` when either has no average.
pub fn average_change(now: &PlayerTotals, before: &PlayerTotals) -> Option<Change> {
    let (a, b) = (now.three_dart_average()?, before.three_dart_average()?);
    let d = ((a - b) * 10.0).round() / 10.0;
    Some(if d > 0.0 {
        Change::Up(d)
    } else if d < 0.0 {
        Change::Down(-d)
    } else {
        Change::Same
    })
}

/// A horizontal guide line of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    /// 0 at the top of the plot, 1 at the bottom.
    pub y: f32,
    pub label: String,
}

/// One match on the chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    /// 0 at the left, 1 at the right.
    pub x: f32,
    /// 0 at the top, 1 at the bottom.
    pub y: f32,
}

/// Chart view box: the line's commands use 0..`CHART_VIEW` on both axes.
pub const CHART_VIEW: f32 = 1000.0;

/// A line chart of one metric over matches: a dot per match and the
/// rolling value as a line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChartView {
    /// At least two matches with a value: enough for a trend.
    pub enough: bool,
    /// SVG commands of the rolling line in the chart view box.
    pub line: String,
    pub dots: Vec<Dot>,
    pub ticks: Vec<Tick>,
    /// The rolling value at the end of the line, labelled directly.
    pub last_label: String,
    pub last_y: f32,
    pub first: Option<Timestamp>,
    pub last: Option<Timestamp>,
}

/// Guide values: a "nice" step giving 3 to 6 lines over `lo..hi`.
fn nice_range(lo: f64, hi: f64) -> (f64, f64, f64) {
    let span = (hi - lo).max(1.0);
    let step = [1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0]
        .into_iter()
        .find(|s| span / s <= 5.0)
        .unwrap_or(50.0);
    let lo = (lo / step).floor() * step;
    let mut hi = (hi / step).ceil() * step;
    if hi - lo < 2.0 * step {
        hi = lo + 2.0 * step;
    }
    (lo, hi, step)
}

pub fn chart(points: &[ProgressPoint], metric: Metric) -> ChartView {
    let with_value = points
        .iter()
        .filter(|p| metric.per_match(p).is_some())
        .count();
    let values: Vec<f64> = points
        .iter()
        .flat_map(|p| [metric.per_match(p), metric.rolling(p)])
        .flatten()
        .collect();
    if with_value < 2 || values.is_empty() {
        return ChartView {
            first: points.first().map(|p| p.started),
            last: points.last().map(|p| p.started),
            ..ChartView::default()
        };
    }
    let (mut lo, mut hi) = values
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    if metric == Metric::Checkout {
        lo = lo.max(0.0);
        hi = hi.min(100.0);
    }
    let (lo, hi, step) = nice_range(lo, hi);
    let y = |v: f64| (1.0 - (v - lo) / (hi - lo)) as f32;
    let n = points.len();
    let x = |i: usize| i as f32 / (n - 1).max(1) as f32;

    let mut line = String::new();
    let mut pen_down = false;
    let mut last = None;
    for (i, p) in points.iter().enumerate() {
        match metric.rolling(p) {
            Some(v) => {
                let cmd = if pen_down { 'L' } else { 'M' };
                let _ = write!(
                    line,
                    "{cmd} {:.1} {:.1} ",
                    x(i) * CHART_VIEW,
                    y(v) * CHART_VIEW
                );
                pen_down = true;
                last = Some(v);
            }
            None => pen_down = false,
        }
    }
    let dots = points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| metric.per_match(p).map(|v| Dot { x: x(i), y: y(v) }))
        .collect();
    let mut ticks = Vec::new();
    let mut v = lo;
    while v <= hi + 1e-9 {
        ticks.push(Tick {
            y: y(v),
            label: format!("{v:.0}"),
        });
        v += step;
    }
    let last_label = match metric {
        Metric::Checkout => last.map(|v| format!("{v:.0}%")).unwrap_or_default(),
        _ => average_text(last),
    };
    ChartView {
        enough: true,
        line: line.trim_end().to_owned(),
        dots,
        ticks,
        last_label,
        last_y: last.map_or(0.0, y),
        first: points.first().map(|p| p.started),
        last: points.last().map(|p| p.started),
    }
}

/// Board view box: the board is centred at 0, 0 and the paths use
/// `-BOARD_VIEW..BOARD_VIEW` on both axes (room for the numbers outside).
pub const BOARD_VIEW: f32 = 200.0;

/// One field of the board: a ring of a segment, or a bull.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardCell {
    pub commands: String,
    /// Hits relative to the most-hit field: 0 (none) to 1.
    pub shade: f32,
    pub hits: u32,
}

/// A segment number around the board.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardLabel {
    /// 0..1 across the view box, left to right and top to bottom.
    pub x: f32,
    pub y: f32,
    pub text: String,
}

// Radii in mm (AGENTS.md "Bots").
const R_BULL: f32 = 6.35;
const R_OUTER_BULL: f32 = 15.9;
const R_TREBLE: (f32, f32) = (99.0, 107.0);
const R_DOUBLE: (f32, f32) = (162.0, 170.0);
const R_LABEL: f32 = 185.0;

fn polar(r: f32, deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    (r * a.sin(), -r * a.cos())
}

/// An annular sector between radii `r1 < r2` and angles (degrees clockwise
/// from the top) `a1 < a2`.
fn sector(r1: f32, r2: f32, a1: f32, a2: f32) -> String {
    let (x1, y1) = polar(r2, a1);
    let (x2, y2) = polar(r2, a2);
    let (x3, y3) = polar(r1, a2);
    let (x4, y4) = polar(r1, a1);
    format!(
        "M {x1:.2} {y1:.2} A {r2} {r2} 0 0 1 {x2:.2} {y2:.2} L {x3:.2} {y3:.2} \
         A {r1} {r1} 0 0 0 {x4:.2} {y4:.2} Z"
    )
}

/// A ring (or a disc when `r1` is 0), drawn as two half circles.
fn ring(r1: f32, r2: f32) -> String {
    let mut s = format!(
        "M 0 {} A {r2} {r2} 0 1 1 0 {r2} A {r2} {r2} 0 1 1 0 {} Z",
        -r2, -r2
    );
    if r1 > 0.0 {
        // The hole, wound the other way.
        let _ = write!(
            s,
            " M 0 {} A {r1} {r1} 0 1 0 0 {r1} A {r1} {r1} 0 1 0 0 {} Z",
            -r1, -r1
        );
    }
    s
}

/// The board's fields shaded by hits: per segment the inner single,
/// treble, outer single and double, then the outer bull and the bull. 82
/// cells in all.
pub fn board(map: &[SegmentHits]) -> (Vec<BoardCell>, Vec<BoardLabel>) {
    let max = map
        .iter()
        .flat_map(|s| [s.single, s.double, s.treble])
        .max()
        .unwrap_or(0);
    let shade = |hits: u32| {
        if max == 0 {
            0.0
        } else {
            hits as f32 / max as f32
        }
    };
    let mut cells = Vec::new();
    let mut labels = Vec::new();
    for (k, s) in map.iter().filter(|s| s.segment != 25).enumerate() {
        let centre = k as f32 * 18.0;
        let (a1, a2) = (centre - 9.0, centre + 9.0);
        // A single's hits are split evenly between its two fields: the data
        // does not say which one was hit.
        let half = s.single as f32 / 2.0;
        let single_shade = if max == 0 { 0.0 } else { half / max as f32 };
        for (r1, r2, hits, sh) in [
            (R_OUTER_BULL, R_TREBLE.0, s.single, single_shade),
            (R_TREBLE.0, R_TREBLE.1, s.treble, shade(s.treble)),
            (R_TREBLE.1, R_DOUBLE.0, s.single, single_shade),
            (R_DOUBLE.0, R_DOUBLE.1, s.double, shade(s.double)),
        ] {
            cells.push(BoardCell {
                commands: sector(r1, r2, a1, a2),
                shade: sh,
                hits,
            });
        }
        let (x, y) = polar(R_LABEL, centre);
        labels.push(BoardLabel {
            x: (x + BOARD_VIEW) / (2.0 * BOARD_VIEW),
            y: (y + BOARD_VIEW) / (2.0 * BOARD_VIEW),
            text: s.segment.to_string(),
        });
    }
    if let Some(bull) = map.iter().find(|s| s.segment == 25) {
        cells.push(BoardCell {
            commands: ring(R_BULL, R_OUTER_BULL),
            shade: shade(bull.single),
            hits: bull.single,
        });
        cells.push(BoardCell {
            commands: ring(0.0, R_BULL),
            shade: shade(bull.double),
            hits: bull.double,
        });
    }
    (cells, labels)
}

/// A segment in the "most hit" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRow {
    /// "20", or "Bull" for 25 (the word comes from the UI strings).
    pub segment: u8,
    pub total: u32,
    pub single: u32,
    pub double: u32,
    pub treble: u32,
}

/// The `n` most-hit segments, most first (ties by number).
pub fn top_segments(totals: &PlayerTotals, n: usize) -> Vec<SegmentRow> {
    let map = totals.dart_detail.hit_map();
    totals
        .dart_detail
        .most_hit_segments()
        .into_iter()
        .take(n)
        .filter_map(|(segment, total)| {
            let s = map.iter().find(|s| s.segment == segment)?;
            Some(SegmentRow {
                segment,
                total,
                single: s.single,
                double: s.double,
                treble: s.treble,
            })
        })
        .collect()
}

/// Success per double, the most attempted first (ties in board notation
/// order): ("D16", "40% (2/5)").
pub fn doubles(totals: &PlayerTotals, n: usize) -> Vec<(String, Ratio)> {
    let mut list: Vec<(Dart, Ratio)> = totals
        .dart_detail
        .doubles
        .iter()
        .map(|(d, r)| (*d, *r))
        .collect();
    list.sort_by(|a, b| b.1.of.cmp(&a.1.of).then(a.0.cmp(&b.0)));
    list.into_iter()
        .take(n)
        .map(|(d, r)| (d.label(), r))
        .collect()
}

/// Personal bests ready to show: value text and when.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BestsView {
    pub average: Option<(String, Timestamp)>,
    pub best_leg: Option<(u32, Timestamp)>,
    pub highest_checkout: Option<(u16, Timestamp)>,
    pub most_180s: Option<(u32, Timestamp)>,
}

pub fn bests_view(b: &PersonalBests) -> BestsView {
    BestsView {
        average: b.average.map(|x| (average_text(Some(x.value)), x.started)),
        best_leg: b.best_leg.map(|x| (x.value, x.started)),
        highest_checkout: b.highest_checkout.map(|x| (x.value, x.started)),
        most_180s: b.most_180s.map(|x| (x.value, x.started)),
    }
}

/// Everything the statistics screen shows for one player and filter.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsView {
    pub matches: usize,
    pub totals: PlayerTotals,
    pub change: Option<Change>,
    pub chart: ChartView,
    pub bests: BestsView,
}

pub fn stats_view(
    history: &PlayerHistory,
    previous: Option<&PlayerHistory>,
    metric: Metric,
) -> StatsView {
    StatsView {
        matches: history.matches.len(),
        totals: history.totals.clone(),
        change: previous.and_then(|p| average_change(&history.totals, &p.totals)),
        chart: chart(&history.progress(ROLLING_WINDOW), metric),
        bests: bests_view(&history.bests()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_core::event::MatchId;

    fn point(i: i64, avg: Option<f64>, rolling: Option<f64>, co: Ratio) -> ProgressPoint {
        ProgressPoint {
            match_id: MatchId(i as u128),
            started: Timestamp(i * DAY_MS),
            average: avg,
            first9: avg,
            checkout: co,
            rolling_average: rolling,
            rolling_first9: rolling,
            rolling_checkout: co,
        }
    }

    #[test]
    fn periods_and_the_one_before() {
        let now = Timestamp(100 * DAY_MS);
        assert_eq!(
            Period::Month.range(now),
            Some((Timestamp(70 * DAY_MS), Timestamp(40 * DAY_MS)))
        );
        assert_eq!(Period::All.range(now), None);
        assert_eq!(Period::Year.index(), 3);
    }

    #[test]
    fn change_is_rounded_as_shown() {
        // 300 / 9 × 3 = 100 against 285 / 9 × 3 = 95: up 5.0.
        let t = |points, darts| PlayerTotals {
            points,
            darts,
            ..PlayerTotals::default()
        };
        assert_eq!(
            average_change(&t(300, 9), &t(285, 9)),
            Some(Change::Up(5.0))
        );
        assert_eq!(
            average_change(&t(285, 9), &t(300, 9)),
            Some(Change::Down(5.0))
        );
        // 100.02 vs 100.0 shows as the same.
        assert_eq!(
            average_change(&t(30_006, 900), &t(300, 9)),
            Some(Change::Same)
        );
        assert_eq!(average_change(&t(300, 9), &PlayerTotals::default()), None);
    }

    #[test]
    fn chart_scales_to_nice_guides() {
        // Averages 60, 80, 70; rolling 60, 70, 70. Values 60..80, span 20:
        // step 5 (20 / 5 = 4 lines ≤ 5), guides 60, 65, 70, 75, 80.
        // x: 0, 0.5, 1. y: 80 → 0, 70 → 0.5, 60 → 1.
        let r = Ratio::default();
        let pts = [
            point(1, Some(60.0), Some(60.0), r),
            point(2, Some(80.0), Some(70.0), r),
            point(3, Some(70.0), Some(70.0), r),
        ];
        let c = chart(&pts, Metric::Average);
        assert!(c.enough);
        let labels: Vec<&str> = c.ticks.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["60", "65", "70", "75", "80"]);
        assert_eq!(c.ticks[0].y, 1.0);
        assert_eq!(c.line, "M 0.0 1000.0 L 500.0 500.0 L 1000.0 500.0");
        assert_eq!(c.dots[1], Dot { x: 0.5, y: 0.0 });
        assert_eq!(c.last_label, "70.0");
        assert_eq!(c.last_y, 0.5);
        assert_eq!(c.first, Some(Timestamp(DAY_MS)));
    }

    #[test]
    fn chart_needs_two_matches_with_a_value() {
        let r = Ratio::default();
        let one = [point(1, Some(60.0), Some(60.0), r)];
        assert!(!chart(&one, Metric::Average).enough);
        // Checkout unknown in both matches: no trend.
        let two = [
            point(1, Some(60.0), Some(60.0), r),
            point(2, Some(61.0), Some(61.0), r),
        ];
        assert!(!chart(&two, Metric::Checkout).enough);
        assert!(chart(&two, Metric::Average).enough);
    }

    #[test]
    fn checkout_chart_breaks_the_line_where_unknown() {
        // 1/2 = 50%, unknown, 1/1 = 100%: the line starts again after the
        // gap. Range 50..100, span 50: step 10 (5 lines) → 50, 60, …, 100.
        let pts = [
            point(1, None, None, Ratio::new(1, 2)),
            point(2, None, None, Ratio::default()),
            point(3, None, None, Ratio::new(1, 1)),
        ];
        let c = chart(&pts, Metric::Checkout);
        assert!(c.enough);
        assert_eq!(c.line.matches('M').count(), 2);
        assert_eq!(c.dots.len(), 2);
        assert_eq!(c.last_label, "100%");
        assert_eq!(c.ticks.len(), 6);
        assert_eq!(c.ticks.first().unwrap().label, "50");
        assert_eq!(c.ticks.last().unwrap().label, "100");
    }

    #[test]
    fn board_has_every_field_shaded_by_hits() {
        // T20 ×4 is the most-hit field (shade 1). S20 ×2 splits over the
        // two single fields: 1 each, shade 0.25. Bull ×1: 0.25.
        let mut map: Vec<SegmentHits> = darts_core::dart::BOARD_ORDER
            .iter()
            .map(|&n| SegmentHits {
                segment: n,
                ..SegmentHits::default()
            })
            .collect();
        map[0].treble = 4;
        map[0].single = 2;
        map.push(SegmentHits {
            segment: 25,
            single: 0,
            double: 1,
            treble: 0,
        });
        let (cells, labels) = board(&map);
        assert_eq!(cells.len(), 82);
        assert_eq!(labels.len(), 20);
        assert_eq!(labels[0].text, "20");
        // 20 is at the top centre.
        assert!((labels[0].x - 0.5).abs() < 1e-6 && labels[0].y < 0.1);
        let shades: Vec<f32> = cells[..4].iter().map(|c| c.shade).collect();
        assert_eq!(shades, [0.25, 1.0, 0.25, 0.0]);
        assert_eq!(cells[81].shade, 0.25);
        assert!(cells[1].commands.starts_with("M "));
    }
}
