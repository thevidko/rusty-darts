//! Seeded match history for statistics screenshots. Deterministic: the same
//! seed always writes the same matches. Not a user feature.

use darts_core::dart::Dart;
use darts_core::event::{
    Event, EventId, EventKind, FORMAT_VERSION, Game, InputSource, MatchConfig, MatchEnd,
    MatchFormat, MatchId, PlayerEntry, PlayerId, PlayerKind, Timestamp, Visit,
};
use darts_core::x01::MatchState;
use darts_storage::Store;

use crate::rust_edge::SplitMix64;

const DAY_MS: i64 = 86_400_000;

/// One planned match.
pub struct Plan {
    pub players: Vec<(PlayerId, String, PlayerKind)>,
    pub start: u16,
    pub legs: u8,
    /// Per player, 0 (weak) to 1 (strong).
    pub skill: Vec<f32>,
    /// Throw dart by dart (true) or enter totals (false).
    pub dart_entry: bool,
    /// Stop the match after this many visits, if it is still running.
    pub stop_after: Option<usize>,
    pub started: Timestamp,
}

/// Where one dart lands when aiming at `target`.
fn throw(rng: &mut SplitMix64, target: Dart, skill: f32) -> Dart {
    let r = rng.next_f32();
    match target {
        Dart::Treble(n) => {
            let hit = 0.12 + 0.33 * skill;
            if r < hit {
                Dart::Treble(n)
            } else if r < 0.78 {
                Dart::Single(n)
            } else if r < 0.9 {
                Dart::Single(1)
            } else {
                Dart::Single(5)
            }
        }
        Dart::Double(n) => {
            let hit = 0.2 + 0.3 * skill;
            if r < hit {
                Dart::Double(n)
            } else if r < 0.75 {
                Dart::Single(n)
            } else {
                Dart::Miss
            }
        }
        Dart::Bull => {
            if r < 0.15 + 0.2 * skill {
                Dart::Bull
            } else if r < 0.6 {
                Dart::OuterBull
            } else {
                Dart::Single(20)
            }
        }
        Dart::Single(n) => {
            if r < 0.85 {
                Dart::Single(n)
            } else if r < 0.92 {
                Dart::Treble(n)
            } else {
                Dart::Single(20)
            }
        }
        other => other,
    }
}

/// What a sensible player aims at with `rem` left.
fn aim(rem: u16) -> Dart {
    if let Some(d) = Dart::finishing_double(rem) {
        return d;
    }
    if rem <= 60 {
        for leave in [40, 32, 16, 8, 4, 2] {
            if rem > leave && rem - leave <= 20 {
                return Dart::Single((rem - leave) as u8);
            }
        }
    }
    if rem <= 100 && rem > 60 {
        return Dart::Treble(((rem - 40) / 3).clamp(1, 20) as u8);
    }
    Dart::Treble(20)
}

fn visit_darts(rng: &mut SplitMix64, rem: u16, skill: f32) -> (Vec<Dart>, bool) {
    let mut darts = Vec::new();
    let mut left = rem;
    for _ in 0..3 {
        let d = throw(rng, aim(left), skill);
        darts.push(d);
        let p = d.points();
        if p > left || left - p == 1 || (p == left && !d.is_double()) {
            return (darts, true);
        }
        left -= p;
        if left == 0 {
            break;
        }
    }
    (darts, false)
}

/// Writes one match per plan, with fresh IDs from `rng`.
pub fn seed(store: &Store, plans: &[Plan], rng: &mut SplitMix64) -> anyhow::Result<()> {
    for plan in plans {
        let match_id = MatchId(u128::from(rng.next_u64()) << 64 | u128::from(rng.next_u64()));
        let config = MatchConfig {
            game: Game::X01 { start: plan.start },
            players: plan
                .players
                .iter()
                .map(|(id, name, kind)| PlayerEntry {
                    id: *id,
                    name: name.clone(),
                    kind: *kind,
                })
                .collect(),
            format: MatchFormat {
                legs_to_win: plan.legs,
                sets_to_win: None,
            },
            first_player: 0,
        };
        let mut seq = 0u64;
        let mut next = |kind: EventKind, rng: &mut SplitMix64| {
            let e = Event {
                id: EventId(u128::from(rng.next_u64()) << 64 | u128::from(rng.next_u64())),
                match_id,
                seq,
                timestamp: Timestamp(plan.started.0 + seq as i64 * 25_000),
                version: FORMAT_VERSION,
                kind,
            };
            seq += 1;
            e
        };
        let first = next(EventKind::MatchStarted(config), rng);
        let mut state = MatchState::start(&first)?;
        store.append_event(&first)?;
        let mut visits = 0;
        while let Some(player) = state.current_player() {
            if plan.stop_after.is_some_and(|n| visits >= n) {
                break;
            }
            let rem = state.remaining(player);
            let (darts, bust) = visit_darts(rng, rem, plan.skill[player]);
            let points: u16 = darts.iter().map(|d| d.points()).sum();
            let visit = if plan.dart_entry {
                Visit {
                    player,
                    points: None,
                    darts_thrown: darts.len() as u8,
                    bust,
                    darts: Some(darts),
                    darts_at_double: None,
                    source: Some(InputSource::Keyboard),
                }
            } else {
                let mut left = rem;
                let mut at_double = 0;
                for d in &darts {
                    if Dart::finishing_double(left).is_some() {
                        at_double += 1;
                    }
                    left = left.saturating_sub(d.points());
                }
                Visit {
                    player,
                    // A bust is entered as "bust", without its total.
                    points: (!bust).then_some(points),
                    darts_thrown: darts.len() as u8,
                    bust,
                    darts: None,
                    darts_at_double: Some(at_double),
                    source: Some(InputSource::Keyboard),
                }
            };
            let e = next(EventKind::VisitRecorded(visit), rng);
            state.apply(&e)?;
            store.append_event(&e)?;
            visits += 1;
        }
        let end = if state.winner().is_some() {
            MatchEnd::Completed
        } else {
            MatchEnd::Abandoned
        };
        let e = next(EventKind::MatchEnded(end), rng);
        state.apply(&e)?;
        store.append_event(&e)?;
    }
    Ok(())
}

/// `n` matches for `me` over the last `days` days up to `now`, getting
/// better over time: mostly 501 against `rival`, some 301 alone, a few 701,
/// a few stopped early, and the newest `dart_entry` matches entered dart by
/// dart.
pub fn history_plans(
    me: (PlayerId, String),
    rival: (PlayerId, String),
    n: usize,
    days: i64,
    dart_entry: usize,
    now: Timestamp,
    rng: &mut SplitMix64,
) -> Vec<Plan> {
    (0..n)
        .map(|i| {
            let progress = i as f32 / n.max(1) as f32;
            let me_skill = 0.25 + 0.5 * progress + rng.range(-0.1, 0.1);
            let ago = (days * DAY_MS) as f32 * (1.0 - progress);
            let started = Timestamp(now.0 - ago as i64 - 3_600_000);
            let kind = i % 7;
            let human = PlayerKind::Human;
            let (players, skill, start) = match kind {
                3 => (vec![(me.0, me.1.clone(), human)], vec![me_skill], 301),
                5 => (
                    vec![
                        (me.0, me.1.clone(), human),
                        (rival.0, rival.1.clone(), human),
                    ],
                    vec![me_skill, 0.45],
                    701,
                ),
                _ => (
                    vec![
                        (me.0, me.1.clone(), human),
                        (rival.0, rival.1.clone(), human),
                    ],
                    vec![me_skill, 0.45],
                    501,
                ),
            };
            Plan {
                players,
                start,
                legs: if start == 701 { 1 } else { 2 },
                skill,
                dart_entry: i + dart_entry >= n,
                stop_after: (i % 11 == 10).then_some(9),
                started,
            }
        })
        .collect()
}
