//! Where the app meets the caller (the app's own voice).
//!
//! Two small seams, so plugging in real playback is a few lines:
//!
//! - [`Announcer`]: the UI thread asks the caller to say something. The
//!   strip always shows the same thing in words, so the text-only
//!   [`Silent`] announcer loses nothing but the sound.
//! - [`CallerGate`]: the voice thread asks whether the caller is speaking.
//!   Audio heard while it speaks, and for [`GATE_TAIL`] after, is thrown
//!   away and the recognizer is reset, so the app never reacts to its own
//!   voice.
//!
//! [`crate::caller`] implements both with `darts_caller` (which knows when
//! playback really starts and ends) and passes them to
//! [`crate::voice::VoiceHub`].

use std::time::{Duration, Instant};

/// What a winning visit won; the biggest one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Won {
    Leg,
    Set,
    Match,
}

/// What happened, for the caller to say. Facts only: which of them are
/// spoken (scores, remaining, busts, bot visits…) is the caller's setting.
/// `Visit` carries the same fields as `darts_caller::VisitOutcome`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Say {
    /// A visit was recorded.
    Visit {
        /// Points scored; 0 for a bust.
        points: u16,
        /// The player's remaining score after the visit (before it, for a
        /// bust). Not called: "you require" is for the next player, see
        /// [`Say::Require`].
        remaining: u16,
        bust: bool,
        won: Option<Won>,
        /// The player's name.
        player: String,
        /// The player is a bot (its visits can be left unannounced).
        bot: bool,
    },
    /// "remaining": the player to throw has this many left.
    Remaining(u16),
    /// After a visit, after a short pause: "you require N" for the player
    /// who throws next, if the remaining setting wants it.
    Require(u16),
    /// "Sixty?": the app is unsure and waits for yes or no.
    Ask(u16),
    /// "Fourteen or forty?"
    AskEither(u16, u16),
    /// A total that cannot be recorded now.
    NotPossible(u16),
    Undone,
    Paused,
    Resumed,
}

/// Plays caller phrases. Called on the UI thread; must not block.
pub trait Announcer {
    fn announce(&self, phrases: &[Say]);
}

/// Tells the voice thread when the caller is speaking.
pub trait CallerGate: Send + Sync {
    /// True while caller audio is playing at `now`.
    fn busy(&self, now: Instant) -> bool;
}

/// How long after the caller stops before speech counts again: room
/// echo and the audio device's buffer. The caller crate's own figure.
pub const GATE_TAIL: Duration = darts_caller::DEFAULT_TAIL;

/// No caller: nothing is played, nothing is gated. The strip shows every
/// phrase as text anyway.
#[derive(Debug, Default, Clone, Copy)]
pub struct Silent;

impl Announcer for Silent {
    fn announce(&self, _phrases: &[Say]) {}
}

impl CallerGate for Silent {
    fn busy(&self, _now: Instant) -> bool {
        false
    }
}
