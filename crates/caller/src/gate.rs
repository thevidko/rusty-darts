//! The self-hearing gate: is the caller speaking, or did it stop only a
//! moment ago? Speech recognised in that window is the app's own voice and
//! must be discarded.
//!
//! The playback thread marks the start when the first sample of a sequence
//! reaches the audio device and the end when the last one has been handed
//! over, so the gate follows actual playback rather than a guess. Device
//! output latency comes on top of the end mark; the tail covers it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long after the caller stops the microphone stays deaf by default.
/// Covers device latency and room echo.
pub const DEFAULT_TAIL: Duration = Duration::from_millis(400);

/// A cheap, cloneable, thread-safe view of whether the caller is speaking.
#[derive(Debug, Clone)]
pub struct SpeechGate {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// Reference point for `last_end`.
    base: Instant,
    speaking: AtomicBool,
    /// Nanoseconds after `base` plus one when playback last ended; 0 means
    /// never.
    last_end: AtomicU64,
}

impl Default for SpeechGate {
    fn default() -> Self {
        SpeechGate::new()
    }
}

impl SpeechGate {
    pub fn new() -> SpeechGate {
        SpeechGate {
            inner: Arc::new(Inner {
                base: Instant::now(),
                speaking: AtomicBool::new(false),
                last_end: AtomicU64::new(0),
            }),
        }
    }

    /// True while the caller is playing a sequence of phrases.
    pub fn is_speaking(&self) -> bool {
        self.inner.speaking.load(Ordering::Acquire)
    }

    /// When the caller last stopped speaking; `None` if it never has.
    pub fn last_finished(&self) -> Option<Instant> {
        match self.inner.last_end.load(Ordering::Acquire) {
            0 => None,
            n => Some(self.inner.base + Duration::from_nanos(n - 1)),
        }
    }

    /// When the caller has been quiet since: `None` while it speaks or if it
    /// has never spoken.
    pub fn quiet_since(&self) -> Option<Instant> {
        if self.is_speaking() {
            None
        } else {
            self.last_finished()
        }
    }

    /// True if speech heard at `now` may be the caller's own voice: it is
    /// speaking, or it stopped less than `tail` ago.
    pub fn is_busy(&self, now: Instant, tail: Duration) -> bool {
        self.is_speaking()
            || self
                .last_finished()
                .is_some_and(|end| now.saturating_duration_since(end) < tail)
    }

    /// For an utterance that began at `start` and has just ended: true if
    /// the caller spoke at any point since `start`, or within `tail` before
    /// it. Use this rather than [`is_busy`](Self::is_busy) when the
    /// recogniser reports the start of speech.
    pub fn overlaps(&self, start: Instant, tail: Duration) -> bool {
        self.is_speaking() || self.last_finished().is_some_and(|end| end + tail > start)
    }

    /// Playback of a sequence began.
    pub fn mark_started(&self) {
        self.inner.speaking.store(true, Ordering::Release);
    }

    /// Playback ended (or was stopped) at `at`.
    pub fn mark_finished(&self, at: Instant) {
        let nanos = at.saturating_duration_since(self.inner.base).as_nanos();
        let stamp = u64::try_from(nanos).unwrap_or(u64::MAX - 1) + 1;
        self.inner.last_end.store(stamp, Ordering::Release);
        self.inner.speaking.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAIL: Duration = Duration::from_millis(400);

    #[test]
    fn quiet_before_anything_was_said() {
        let gate = SpeechGate::new();
        assert!(!gate.is_speaking());
        assert_eq!(gate.last_finished(), None);
        assert_eq!(gate.quiet_since(), None);
        assert!(!gate.is_busy(Instant::now(), TAIL));
    }

    #[test]
    fn busy_while_speaking_and_for_the_tail() {
        let gate = SpeechGate::new();
        let t0 = Instant::now();
        gate.mark_started();
        assert!(gate.is_speaking());
        assert_eq!(gate.quiet_since(), None);
        assert!(gate.is_busy(t0 + Duration::from_secs(5), TAIL));

        let end = t0 + Duration::from_millis(900);
        gate.mark_finished(end);
        assert!(!gate.is_speaking());
        assert_eq!(gate.quiet_since(), Some(end));
        assert!(gate.is_busy(end, TAIL));
        assert!(gate.is_busy(end + Duration::from_millis(399), TAIL));
        assert!(!gate.is_busy(end + Duration::from_millis(400), TAIL));
        assert!(!gate.is_busy(end + Duration::from_secs(3), TAIL));
        // A zero tail opens the gate right at the end.
        assert!(!gate.is_busy(end, Duration::ZERO));
    }

    #[test]
    fn utterance_overlap() {
        let gate = SpeechGate::new();
        let t0 = Instant::now();
        gate.mark_started();
        gate.mark_finished(t0 + Duration::from_secs(1));
        // Started while the caller was still talking.
        assert!(gate.overlaps(t0 + Duration::from_millis(500), TAIL));
        // Started inside the tail.
        assert!(gate.overlaps(t0 + Duration::from_millis(1300), TAIL));
        // Started well after.
        assert!(!gate.overlaps(t0 + Duration::from_millis(1500), TAIL));
    }

    #[test]
    fn clones_share_state_across_threads() {
        let gate = SpeechGate::new();
        let other = gate.clone();
        std::thread::spawn(move || other.mark_started())
            .join()
            .unwrap();
        assert!(gate.is_speaking());
    }
}
