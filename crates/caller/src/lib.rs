//! The caller: the app's voice.
//!
//! - [`Phrase`]: everything the caller can say, and its file in a pack.
//! - [`pack`]: voice packs on disk, discovery, validation and the fallback
//!   chain (chosen pack → default pack → text).
//! - [`announce`]: what to say after a visit, from the outcome and settings.
//! - [`Caller`]: playback on its own thread, with the [`SpeechGate`] that
//!   tells the recogniser when the app is hearing its own voice.
//! - [`text`]: every caller text, shown and spoken, in one place.
//!
//! No dependency on the app or the recogniser.

pub mod announce;
pub mod gate;
pub mod pack;
pub mod phrase;
pub mod playback;
mod rodio_out;
pub mod text;

pub use announce::{AnnounceSettings, RemainingMode, VisitOutcome, Win, announce, wants_remaining};
pub use gate::{DEFAULT_TAIL, SpeechGate};
pub use pack::{DEFAULT_PACK_ID, Discovery, Library, PackInfo, PackManifest, Resolved, discover};
pub use phrase::Phrase;
pub use playback::{Caller, CallerConfig, CallerEvent, CallerStatus, Clip, ClipHooks, Output};
