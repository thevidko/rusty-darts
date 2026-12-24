//! The statistics screen: picking a player and filters, loading their
//! matches and showing them (DESIGN.md "Statistics"), and CSV export.

use darts_core::event::{PlayerId, PlayerKind, Timestamp};
use darts_core::stats::history::{PlayerHistory, StatsFilter};
use darts_core::x01::MatchState;
use darts_storage::MatchFilter;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::{App, date_text};
use crate::export;
use crate::session::now;
use crate::stats_view::{
    self, Change, GAMES, Metric, OPPONENTS, Period, StatsView, board, doubles, top_segments,
};
use crate::view::average_text;
use crate::{
    AppWindow, BoardCell, BoardLabel, ChartDot, ChartTick, DoubleRow, Screen, SegmentRow,
    StatsData, StatsPick,
};

/// What the statistics screen shows. Kept while the app runs.
#[derive(Debug, Default, Clone)]
pub struct StatsState {
    pub player: Option<PlayerId>,
    pub period: Period,
    /// Index into [`GAMES`].
    pub game: usize,
    /// Index into [`OPPONENTS`].
    pub opponents: usize,
    pub metric: Metric,
    pub export_legs: bool,
    pub message: Option<(String, bool)>,
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// Players with at least one counting match, humans and bots apart.
struct Pickable {
    /// (id, name, bot level or 0)
    humans: Vec<(PlayerId, String, u8)>,
    bots: Vec<(PlayerId, String, u8)>,
}

fn pickable(app: &App) -> Pickable {
    let mut humans = Vec::new();
    let mut bots = Vec::new();
    for p in app.store.players(true).unwrap_or_default() {
        match p.kind {
            // Archived humans stay pickable: their statistics stay.
            PlayerKind::Human => humans.push((p.id, p.name, 0)),
            PlayerKind::Bot { level } => {
                let played = app
                    .store
                    .matches_for_player(p.id)
                    .is_ok_and(|m| !m.is_empty());
                if played {
                    bots.push((p.id, p.name, level));
                }
            }
        }
    }
    Pickable { humans, bots }
}

/// The player's matches in the filter's game, from `since` on, replayed.
/// Matches that no longer replay are left out.
fn load(
    app: &App,
    player: PlayerId,
    since: Option<Timestamp>,
    start: Option<u16>,
) -> Vec<MatchState> {
    let filter = MatchFilter {
        since,
        start_score: start,
        player: Some(player),
        include_open: true,
        ..MatchFilter::default()
    };
    app.store
        .match_streams(&filter)
        .unwrap_or_default()
        .iter()
        .filter_map(|events| MatchState::replay(events).ok())
        .collect()
}

/// The current history, the previous period's (when the period is not all
/// time) and the replayed matches behind the current one.
fn histories(
    app: &App,
    player: PlayerId,
) -> (PlayerHistory, Option<PlayerHistory>, Vec<MatchState>) {
    let st = &app.st;
    let start = GAMES[st.game];
    let opponents = OPPONENTS[st.opponents];
    let range = st.period.range(now());
    let states = load(app, player, range.map(|r| r.1), start);
    let filter = |since, until| StatsFilter {
        since,
        until,
        start,
        opponents,
    };
    let current = PlayerHistory::build(player, &states, &filter(range.map(|r| r.0), None));
    let previous = range.map(|(from, before)| {
        PlayerHistory::build(player, &states, &filter(Some(before), Some(from)))
    });
    (current, previous, states)
}

pub fn show_statistics(ui: &AppWindow, app: &mut App) {
    app.st.message = None;
    // Opens on the main profile until another player is picked.
    if app.st.player.is_none() {
        app.st.player = crate::main_profile::main_profile(&app.store);
    }
    refresh(ui, app);
    ui.set_screen(Screen::Statistics);
}

pub fn refresh(ui: &AppWindow, app: &mut App) {
    let picks = pickable(app);
    let all: Vec<PlayerId> = picks
        .humans
        .iter()
        .chain(&picks.bots)
        .map(|p| p.0)
        .collect();
    if app.st.player.is_none_or(|p| !all.contains(&p)) {
        app.st.player = all.first().copied();
    }
    let selected = app.st.player;
    let pick_model = |list: &[(PlayerId, String, u8)]| {
        model(
            list.iter()
                .map(|(id, name, level)| StatsPick {
                    id: ss(id.to_string()),
                    name: ss(name),
                    selected: Some(*id) == selected,
                    level: i32::from(*level),
                })
                .collect(),
        )
    };
    let mut data = StatsData {
        humans: pick_model(&picks.humans),
        bots: pick_model(&picks.bots),
        period: app.st.period.index() as i32,
        game: app.st.game as i32,
        opponents: app.st.opponents as i32,
        metric: Metric::ALL
            .iter()
            .position(|m| *m == app.st.metric)
            .unwrap_or(0) as i32,
        export_legs: app.st.export_legs,
        ..StatsData::default()
    };
    if let Some((text, error)) = &app.st.message {
        data.export_message = ss(text);
        data.export_error = *error;
    }
    if let Some(player) = selected {
        let name = picks
            .humans
            .iter()
            .chain(&picks.bots)
            .find(|p| p.0 == player)
            .map(|p| p.1.clone())
            .unwrap_or_default();
        data.name = ss(name);
        let (current, previous, _) = histories(app, player);
        let view = stats_view::stats_view(&current, previous.as_ref(), app.st.metric);
        fill(ui, &mut data, &view);
    }
    ui.set_st_data(data);
}

fn ratio_text(r: darts_core::stats::Ratio) -> SharedString {
    ss(r.to_string())
}

fn fill(ui: &AppWindow, d: &mut StatsData, v: &StatsView) {
    let t = &v.totals;
    let date = |ts: Timestamp| ss(date_text(ui, ts.0));
    d.matches = v.matches as i32;
    d.average = ss(average_text(t.three_dart_average()));
    match v.change {
        None => d.change = 0,
        Some(Change::Up(x)) => {
            d.change = 1;
            d.change_amount = ss(format!("{x:.1}"));
        }
        Some(Change::Down(x)) => {
            d.change = 2;
            d.change_amount = ss(format!("{x:.1}"));
        }
        Some(Change::Same) => d.change = 3,
    }
    d.first9 = ss(average_text(t.first9_average()));
    d.checkout = ratio_text(t.checkout_percentage());
    let coverage = t.checkout_coverage();
    d.checkout_known = coverage.hit as i32;
    d.checkout_legs = coverage.of as i32;
    d.checkout_chances = ratio_text(t.checkout_chances());
    d.won = t.matches.won as i32;
    d.lost = t.matches.lost as i32;
    d.stopped = t.matches_abandoned as i32;
    d.win_ratio = ratio_text(t.matches.win_ratio());
    d.legs_won = t.legs.won as i32;
    d.legs_lost = t.legs.lost as i32;
    d.legs_ratio = ratio_text(t.legs.win_ratio());
    d.highest_checkout = ss(t
        .highest_checkout
        .map_or_else(|| "—".to_owned(), |c| c.to_string()));
    d.tons_out = t.checkouts_100_plus as i32;
    d.s180 = t.scores_180 as i32;
    d.s140 = t.scores_140_plus as i32;
    d.s100 = t.scores_100_plus as i32;
    d.s60 = t.scores_60_plus as i32;
    d.best_leg = ss(t.best_leg.map_or_else(|| "—".to_owned(), |b| b.to_string()));
    d.darts_per_leg = ss(average_text(t.darts_per_leg()));
    d.busts = ratio_text(t.bust_rate());
    d.breaks = ratio_text(t.breaks);

    let b = &v.bests;
    if let Some((avg, at)) = &b.average {
        d.best_average = ss(avg);
        d.best_average_date = date(*at);
    }
    if let Some((n, at)) = b.best_leg {
        d.best_leg_value = ss(n.to_string());
        d.best_leg_date = date(at);
    }
    if let Some((n, at)) = b.highest_checkout {
        d.best_checkout = ss(n.to_string());
        d.best_checkout_date = date(at);
    }
    if let Some((n, at)) = b.most_180s {
        d.best_180s = ss(n.to_string());
        d.best_180s_date = date(at);
    }

    let c = &v.chart;
    d.chart_enough = c.enough;
    d.chart_line = ss(&c.line);
    d.chart_dots = model(c.dots.iter().map(|p| ChartDot { x: p.x, y: p.y }).collect());
    d.chart_ticks = model(
        c.ticks
            .iter()
            .map(|t| ChartTick {
                y: t.y,
                label: ss(&t.label),
            })
            .collect(),
    );
    d.chart_last = ss(&c.last_label);
    d.chart_last_y = c.last_y;
    d.chart_first_date = c.first.map(date).unwrap_or_default();
    d.chart_last_date = c.last.map(date).unwrap_or_default();

    let dd = &t.dart_detail;
    d.has_darts = dd.has_data();
    if d.has_darts {
        d.treble_rate = ratio_text(dd.treble_rate());
        d.darts_entered = dd.darts as i32;
        d.misses = dd.misses() as i32;
        let (cells, labels) = board(&dd.hit_map());
        d.board = model(
            cells
                .into_iter()
                .map(|c| BoardCell {
                    commands: ss(c.commands),
                    shade: c.shade,
                    hits: c.hits as i32,
                })
                .collect(),
        );
        d.board_labels = model(
            labels
                .into_iter()
                .map(|l| BoardLabel {
                    x: l.x,
                    y: l.y,
                    text: ss(l.text),
                })
                .collect(),
        );
        d.top = model(
            top_segments(t, 5)
                .into_iter()
                .map(|r| SegmentRow {
                    segment: i32::from(r.segment),
                    total: r.total as i32,
                    single: r.single as i32,
                    double: r.double as i32,
                    treble: r.treble as i32,
                })
                .collect(),
        );
        d.doubles = model(
            doubles(t, 6)
                .into_iter()
                .map(|(label, r)| DoubleRow {
                    label: ss(label),
                    ratio: ratio_text(r),
                })
                .collect(),
        );
    }
}

pub fn pick(ui: &AppWindow, app: &mut App, id: &str) {
    if let Ok(id) = id.parse() {
        app.st.player = Some(id);
        app.st.message = None;
        refresh(ui, app);
    }
}

pub fn set_period(ui: &AppWindow, app: &mut App, i: i32) {
    app.st.period = Period::ALL[(i.max(0) as usize).min(Period::ALL.len() - 1)];
    refresh(ui, app);
}

pub fn set_game(ui: &AppWindow, app: &mut App, i: i32) {
    app.st.game = (i.max(0) as usize).min(GAMES.len() - 1);
    refresh(ui, app);
}

pub fn set_opponents(ui: &AppWindow, app: &mut App, i: i32) {
    app.st.opponents = (i.max(0) as usize).min(OPPONENTS.len() - 1);
    refresh(ui, app);
}

pub fn set_metric(ui: &AppWindow, app: &mut App, i: i32) {
    app.st.metric = Metric::ALL[(i.max(0) as usize).min(Metric::ALL.len() - 1)];
    refresh(ui, app);
}

pub fn set_export_legs(ui: &AppWindow, app: &mut App, on: bool) {
    app.st.export_legs = on;
    refresh(ui, app);
}

/// Writes the CSV of the matches shown to the export folder and says where.
pub fn export_csv(ui: &AppWindow, app: &mut App) {
    let Some(player) = app.st.player else { return };
    let name = app
        .store
        .player(player)
        .ok()
        .flatten()
        .map(|p| p.name)
        .unwrap_or_default();
    let (current, _, states) = histories(app, player);
    let rows: Vec<_> = current
        .matches
        .iter()
        .filter_map(|m| {
            states
                .iter()
                .find(|s| s.match_id() == m.match_id)
                .map(|s| (m, s))
        })
        .collect();
    let text = export::csv(&rows, app.st.export_legs);
    let dir = export::export_dir();
    let stem = format!(
        "rusty-darts-{}-{}",
        export::name_slug(&name),
        export::iso_date(now())
    );
    let path = export::free_path(&dir, &stem, "csv");
    let strings = ui.global::<crate::Strings>();
    app.st.message = Some(match std::fs::write(&path, text) {
        Ok(()) => (
            strings
                .invoke_exported_to(ss(path.display().to_string()))
                .to_string(),
            false,
        ),
        Err(e) => (
            strings.invoke_export_failed(ss(e.to_string())).to_string(),
            true,
        ),
    });
    refresh(ui, app);
}
