//! The real [`Output`]: rodio on the default audio device.

use std::num::NonZero;
use std::sync::Arc;
use std::time::Duration;

use rodio::buffer::SamplesBuffer;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::playback::{Clip, ClipHooks, Output};

pub struct RodioOutput {
    // Field order matters: the player must go before the device sink.
    player: Player,
    sink: MixerDeviceSink,
    volume: f32,
}

impl RodioOutput {
    /// Opens the default output device, trying other configurations if the
    /// default one fails. `on_error` receives later stream errors.
    pub fn open(on_error: Box<dyn FnMut(String) + Send + 'static>) -> Result<RodioOutput, String> {
        let on_error = Arc::new(std::sync::Mutex::new(on_error));
        let callback = move |e: rodio::cpal::Error| {
            if let Ok(mut f) = on_error.lock() {
                f(e.to_string());
            }
        };
        let mut sink = DeviceSinkBuilder::from_default_device()
            .map_err(|e| format!("no audio output: {e}"))?
            .with_error_callback(callback)
            .open_sink_or_fallback()
            .map_err(|e| format!("cannot open audio output: {e}"))?;
        sink.log_on_drop(false);
        let player = Player::connect_new(sink.mixer());
        Ok(RodioOutput {
            player,
            sink,
            volume: 1.0,
        })
    }
}

impl Output for RodioOutput {
    fn play(&mut self, clip: Clip, hooks: Arc<ClipHooks>) {
        let (Some(channels), Some(rate)) =
            (NonZero::new(clip.channels), NonZero::new(clip.sample_rate))
        else {
            hooks.started();
            hooks.finished();
            return;
        };
        let buffer = SamplesBuffer::new(channels, rate, clip.samples.to_vec());
        self.player.append(Tracked {
            inner: buffer,
            hooks,
            started: false,
        });
    }

    fn clear(&mut self) {
        // `Player::clear` waits for the audio thread, which would hang the
        // caller on a stalled device. Dropping the player stops its sounds
        // without waiting; a fresh one takes over.
        self.player = Player::connect_new(self.sink.mixer());
        self.player.set_volume(self.volume);
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        self.player.set_volume(volume);
    }
}

/// A clip that reports when the device pulls its first and last sample.
struct Tracked {
    inner: SamplesBuffer,
    hooks: Arc<ClipHooks>,
    started: bool,
}

impl Iterator for Tracked {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if !self.started {
            self.started = true;
            self.hooks.started();
        }
        let sample = self.inner.next();
        if sample.is_none() {
            self.hooks.finished();
        }
        sample
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl Source for Tracked {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        // A clip dropped mid-way (stop) is over as far as the device goes.
        // The worker ignores this for a cleared generation.
        if self.started {
            self.hooks.finished();
        }
    }
}
