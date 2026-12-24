//! Bot players for Rusty Darts.
//!
//! No machine learning. A bot picks a target on the board
//! ([`strategy::target`]), adds a random offset from a 2D normal
//! distribution, and the landing point decides the segment
//! ([`board::score_at`]). Each level has its own spread, calibrated by
//! simulation ([`sim`]) so its 3-dart average lands on its target.
//!
//! Randomness always comes from outside as a `&mut impl Rng`; this crate
//! reads no clock and has no global state, so every result repeats from a
//! seed.

pub mod board;
pub mod level;
pub mod rng;
pub mod sim;
pub mod strategy;
pub mod throw;

pub use level::{LEVELS, Level, level, nearest};
pub use rng::{Rng, SplitMix64};
pub use throw::{BotVisit, Throw, throw_dart, throw_visit};
