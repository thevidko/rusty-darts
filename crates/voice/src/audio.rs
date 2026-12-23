//! Microphone capture with cpal, converted to 16 kHz mono i16.
//!
//! TODO(agent B): implement. The signatures below are the contract other
//! code (xtask record) relies on; keep them.

use std::sync::mpsc::Receiver;

/// Names of the available input devices, default first.
pub fn input_devices() -> anyhow::Result<Vec<String>> {
    anyhow::bail!("not implemented")
}

/// An open microphone stream. Capture stops when this is dropped.
pub struct Microphone {}

impl Microphone {
    /// Opens `device` (by name) or the default input device. Returns the
    /// microphone and a channel of 16 kHz mono i16 chunks (roughly 20–100 ms
    /// each). Stream errors after opening are reported through
    /// [`Microphone::take_error`], never by panicking.
    pub fn open(_device: Option<&str>) -> anyhow::Result<(Self, Receiver<Vec<i16>>)> {
        anyhow::bail!("not implemented")
    }

    /// The device's name.
    pub fn name(&self) -> &str {
        ""
    }

    /// The last stream error, if any, cleared on read.
    pub fn take_error(&self) -> Option<String> {
        None
    }
}
