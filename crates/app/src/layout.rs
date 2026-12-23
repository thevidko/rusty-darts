//! Game screen layout decisions (DESIGN.md "Game screen" and "Type").
//!
//! Slint asks for these through a pure callback whenever the window size or
//! the player count changes, so the rules live here and are tested.

/// How the player panels are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrangement {
    /// One player: a single full-width panel.
    Single,
    /// Two players side by side; players keep their side, widths swap.
    Duo,
    /// Three to eight: the active player on the left, the others in a column
    /// on the right in throwing order.
    Column,
    /// Narrow window (portrait or under 800 px wide): the active panel above
    /// the others.
    Stacked,
}

/// Width ratio of one digit cell to the font size. The widest digit of
/// Sofia Sans Extra Condensed ExtraBold advances 0.421 em; the cell adds a
/// little air.
pub const DIGIT_CELL_EM: f32 = 0.44;
/// Cap height of the score font as a fraction of the font size.
pub const CAP_HEIGHT_EM: f32 = 0.655;

/// Active player's remaining score as a share of the window height.
pub const ACTIVE_SCORE_SHARE: f32 = 0.45;

/// Everything the game screen needs to place and size its content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameLayout {
    pub arrangement: Arrangement,
    /// Share of the width (or height, when stacked) for the active panel.
    pub active_share: f32,
    /// Height of the voice strip.
    pub strip_height: f32,
    /// Font size of the active player's remaining score.
    pub active_score: f32,
    /// Font size of every other player's remaining score.
    pub other_score: f32,
    /// Checkout route.
    pub route: f32,
    /// Player names and the heard phrase.
    pub name: f32,
    /// Averages and last visit.
    pub small: f32,
    /// Show averages (dropped first when space is short).
    pub show_averages: bool,
    /// Show the last visit (dropped second).
    pub show_last: bool,
    /// Show legs and sets (dropped third).
    pub show_legs: bool,
}

/// Lays out the game screen for a window of `width` × `height` logical
/// pixels with `players` players.
#[cfg(test)]
pub fn game_layout(width: f32, height: f32, players: usize) -> GameLayout {
    game_layout_in(width, width, height, players)
}

/// Lays out the panels in an `area` that is narrower than the window while
/// the on-screen keypad is open. The arrangement follows the window, so
/// opening the keypad does not reshuffle the panels; sizes follow the area.
pub fn game_layout_in(area: f32, window_width: f32, height: f32, players: usize) -> GameLayout {
    let width = area.max(1.0);
    let height = height.max(1.0);
    let narrow = window_width < 800.0 || height > window_width;
    let arrangement = match players {
        _ if narrow && players > 1 => Arrangement::Stacked,
        0 | 1 => Arrangement::Single,
        2 => Arrangement::Duo,
        _ => Arrangement::Column,
    };
    let active_share = match arrangement {
        Arrangement::Single => 1.0,
        Arrangement::Duo => 0.70,
        Arrangement::Column => 0.65,
        Arrangement::Stacked => 0.62,
    };
    // Heard phrase is 6–7 % of the height; the strip leaves air around it.
    let strip_height = (height * 0.105).max(44.0);
    // Sizes follow the height, but a tall narrow window must not push the
    // strip text or the route out of the panel.
    let name = (height * 0.065).min(width * 0.05);
    let route = (height * 0.10).min(width * 0.09);
    let small = (height * 0.05).min(width * 0.04).max(14.0);
    let body = height - strip_height;

    let three_digits = 3.0 * DIGIT_CELL_EM;
    let (active_w, active_h) = match arrangement {
        Arrangement::Stacked => (width, body * active_share),
        _ => (width * active_share, body),
    };
    // 45 % of the window height (DESIGN.md: 40–48 %), limited by the panel
    // width and by the room left after name, route and the quiet figures.
    let by_width = active_w * 0.88 / three_digits;
    let by_height = (active_h - name * 1.6 - route * 1.3 - small * 1.4) / CAP_HEIGHT_EM / 1.1;
    let active_score = (height * ACTIVE_SCORE_SHARE)
        .min(by_width)
        .min(by_height)
        .max(24.0);

    let others = players.saturating_sub(1).max(1) as f32;
    let other_score = match arrangement {
        Arrangement::Single => 0.0,
        Arrangement::Duo => {
            let w = width * (1.0 - active_share);
            (height * 0.20).min(w * 0.85 / three_digits)
        }
        Arrangement::Column => {
            let w = width * (1.0 - active_share);
            let row = body / others;
            (height * 0.20)
                .min(w * 0.45 / three_digits)
                .min(row * 0.70 / CAP_HEIGHT_EM)
        }
        Arrangement::Stacked => {
            let row = body * (1.0 - active_share) / others;
            (height * 0.20).min(row * 0.75 / CAP_HEIGHT_EM)
        }
    }
    .max(if players > 1 { 16.0 } else { 0.0 });

    let (show_averages, show_last, show_legs) = match arrangement {
        Arrangement::Stacked => (false, players <= 3, players <= 4),
        _ => (height >= 480.0, true, true),
    };
    GameLayout {
        arrangement,
        active_share,
        strip_height,
        active_score,
        other_score,
        route,
        name,
        small,
        show_averages,
        show_last,
        show_legs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrangement_follows_player_count_and_shape() {
        assert_eq!(
            game_layout(1280.0, 720.0, 1).arrangement,
            Arrangement::Single
        );
        assert_eq!(game_layout(1280.0, 720.0, 2).arrangement, Arrangement::Duo);
        assert_eq!(
            game_layout(1280.0, 720.0, 3).arrangement,
            Arrangement::Column
        );
        assert_eq!(
            game_layout(1280.0, 720.0, 8).arrangement,
            Arrangement::Column
        );
        assert_eq!(
            game_layout(720.0, 1280.0, 2).arrangement,
            Arrangement::Stacked
        );
        assert_eq!(
            game_layout(700.0, 600.0, 3).arrangement,
            Arrangement::Stacked
        );
        assert_eq!(
            game_layout(720.0, 1280.0, 1).arrangement,
            Arrangement::Single
        );
    }

    #[test]
    fn active_panel_shares() {
        assert_eq!(game_layout(1280.0, 720.0, 2).active_share, 0.70);
        assert_eq!(game_layout(1280.0, 720.0, 5).active_share, 0.65);
        assert_eq!(game_layout(1280.0, 720.0, 1).active_share, 1.0);
    }

    #[test]
    fn active_score_is_40_to_48_percent_of_the_height_on_a_wide_window() {
        for (w, h) in [
            (1280.0, 720.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
            (1920.0, 1080.0),
        ] {
            let l = game_layout(w, h, 2);
            let share = l.active_score / h;
            assert!((0.40..=0.48).contains(&share), "{w}x{h}: {share}");
            let o = l.other_score / h;
            assert!((0.18..=0.22).contains(&o), "{w}x{h}: opponent {o}");
            assert!((0.09..=0.11).contains(&(l.route / h)));
            assert!((0.06..=0.07).contains(&(l.name / h)));
            assert!(l.small / h >= 0.05);
        }
    }

    #[test]
    fn three_digits_always_fit_their_panel() {
        for &(w, h) in &[
            (800.0, 600.0),
            (1280.0, 1440.0),
            (600.0, 1000.0),
            (3840.0, 2160.0),
        ] {
            for n in 1..=8 {
                let l = game_layout(w, h, n);
                let active_w = match l.arrangement {
                    Arrangement::Stacked => w,
                    _ => w * l.active_share,
                };
                assert!(
                    3.0 * DIGIT_CELL_EM * l.active_score <= active_w,
                    "{w}x{h} n={n}"
                );
                assert!(l.active_score > l.other_score, "{w}x{h} n={n}");
            }
        }
    }

    #[test]
    fn narrow_windows_drop_averages_first_never_the_score() {
        let l = game_layout(600.0, 1000.0, 8);
        assert!(!l.show_averages);
        assert!(!l.show_last);
        assert!(!l.show_legs);
        assert!(l.active_score > 100.0);
        let l = game_layout(600.0, 1000.0, 3);
        assert!(!l.show_averages && l.show_last && l.show_legs);
    }

    #[test]
    fn portrait_text_is_limited_by_width() {
        let l = game_layout(800.0, 1300.0, 2);
        assert!(l.name <= 40.0);
        assert!(l.route <= 72.0);
    }

    #[test]
    fn keypad_area_keeps_the_arrangement_and_fits_the_score() {
        let l = game_layout_in(800.0 - 256.0, 800.0, 600.0, 2);
        assert_eq!(l.arrangement, Arrangement::Duo);
        assert!(3.0 * DIGIT_CELL_EM * l.active_score <= 544.0 * l.active_share);
        let full = game_layout(1280.0, 800.0, 3);
        let squeezed = game_layout_in(1280.0 - 400.0, 1280.0, 800.0, 3);
        assert_eq!(squeezed.arrangement, full.arrangement);
        assert!(squeezed.active_score <= full.active_score);
    }

    #[test]
    fn strip_has_a_fixed_height_for_a_window_size() {
        let a = game_layout(1280.0, 720.0, 2).strip_height;
        let b = game_layout(1280.0, 720.0, 8).strip_height;
        assert_eq!(a, b);
    }
}
