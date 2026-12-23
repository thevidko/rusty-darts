//! Microphone capture with cpal, converted to 16 kHz mono i16.
//!
//! The signatures of [`input_devices`] and [`Microphone`] are the contract
//! other code (xtask record) relies on.
//!
//! A cpal `Stream` is not `Send` on every platform, so the stream lives on a
//! dedicated thread for its whole life. [`Microphone`] is only a handle: it
//! carries the device name and the error slot, and dropping it tells the
//! thread to drop the stream and exit.
//!
//! Any device sample format, channel count and rate is converted here:
//! channels are averaged to mono and the rate is changed by a windowed-sinc
//! [`Resampler`] (with an anti-aliasing low-pass when downsampling).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::SAMPLE_RATE;

/// Samples per chunk sent to the consumer: 40 ms at 16 kHz.
const CHUNK_SAMPLES: usize = (SAMPLE_RATE as usize) / 25;

/// How long [`Microphone::open`] waits for the audio thread to start the
/// stream.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// The display name of a device, falling back to its ID.
fn device_name(device: &cpal::Device) -> String {
    match device.description() {
        Ok(d) if !d.name().is_empty() => d.name().to_string(),
        _ => device
            .id()
            .map(|id| id.to_string())
            .unwrap_or_else(|_| "unknown device".to_string()),
    }
}

/// Names of the available input devices, default first.
pub fn input_devices() -> anyhow::Result<Vec<String>> {
    let host = cpal::default_host();
    let default = host.default_input_device();
    let mut names = Vec::new();
    if let Some(d) = &default {
        names.push(device_name(d));
    }
    let devices = host
        .input_devices()
        .map_err(|e| anyhow!("cannot list input devices: {e}"))?;
    for device in devices {
        if default.as_ref() == Some(&device) {
            continue;
        }
        let name = device_name(&device);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// Finds a device by display name, ID (`host:id`, as cpal prints it) or,
/// failing both, a unique case-insensitive substring of the name.
fn find_device(host: &cpal::Host, wanted: &str) -> anyhow::Result<cpal::Device> {
    let devices: Vec<cpal::Device> = host
        .input_devices()
        .map_err(|e| anyhow!("cannot list input devices: {e}"))?
        .collect();
    if let Some(d) = devices.iter().find(|d| device_name(d) == wanted) {
        return Ok(d.clone());
    }
    if let Some(d) = devices.iter().find(|d| {
        d.id()
            .is_ok_and(|id| id.to_string() == wanted || id.id() == wanted)
    }) {
        return Ok(d.clone());
    }
    let needle = wanted.to_lowercase();
    let matching: Vec<&cpal::Device> = devices
        .iter()
        .filter(|d| device_name(d).to_lowercase().contains(&needle))
        .collect();
    match matching.as_slice() {
        [one] => Ok((*one).clone()),
        [] => bail!("no input device named {wanted:?}"),
        _ => bail!("{wanted:?} matches several input devices; use the full name"),
    }
}

/// An open microphone stream. Capture stops when this is dropped.
pub struct Microphone {
    name: String,
    format: String,
    error: Arc<Mutex<Option<String>>>,
    failed: Arc<AtomicBool>,
    /// Dropping this sender stops the audio thread.
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Microphone {
    /// Opens `device` (by name) or the default input device. Returns the
    /// microphone and a channel of 16 kHz mono i16 chunks (roughly 20–100 ms
    /// each). Stream errors after opening are reported through
    /// [`Microphone::take_error`], never by panicking.
    pub fn open(device: Option<&str>) -> anyhow::Result<(Self, Receiver<Vec<i16>>)> {
        let (chunk_tx, chunk_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let error = Arc::new(Mutex::new(None));
        let failed = Arc::new(AtomicBool::new(false));
        let wanted = device.map(str::to_string);
        let thread = {
            let error = Arc::clone(&error);
            let failed = Arc::clone(&failed);
            std::thread::Builder::new()
                .name("microphone".into())
                .spawn(move || {
                    audio_thread(wanted, chunk_tx, ready_tx, stop_rx, error, failed);
                })
                .context("cannot start the microphone thread")?
        };
        let (name, format) = match ready_rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(opened)) => opened,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(anyhow!(e));
            }
            Err(_) => {
                // The thread is stuck in the audio backend; detach it.
                drop(stop_tx);
                bail!("the microphone did not start within {OPEN_TIMEOUT:?}");
            }
        };
        Ok((
            Self {
                name,
                format,
                error,
                failed,
                stop: Some(stop_tx),
                thread: Some(thread),
            },
            chunk_rx,
        ))
    }

    /// The device's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The device's native format before conversion, e.g.
    /// "48000 Hz, 2 ch, f32".
    pub fn format(&self) -> &str {
        &self.format
    }

    /// The last stream error, if any, cleared on read.
    pub fn take_error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|mut e| e.take())
    }

    /// True once the stream has hit an error it cannot recover from (the
    /// device disappeared or the stream was invalidated). The caller should
    /// drop this microphone and open it again.
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Owns the cpal stream: opens it, reports readiness, then waits until the
/// [`Microphone`] is dropped.
fn audio_thread(
    wanted: Option<String>,
    chunks: Sender<Vec<i16>>,
    ready: SyncSender<Result<(String, String), String>>,
    stop: Receiver<()>,
    error: Arc<Mutex<Option<String>>>,
    failed: Arc<AtomicBool>,
) {
    let stream = match start_stream(wanted.as_deref(), chunks, error, failed) {
        Ok((stream, name, format)) => {
            let _ = ready.send(Ok((name, format)));
            stream
        }
        Err(e) => {
            let _ = ready.send(Err(format!("{e:#}")));
            return;
        }
    };
    // Blocks until the sender is dropped (no message is ever sent).
    let _ = stop.recv();
    drop(stream);
}

fn start_stream(
    wanted: Option<&str>,
    chunks: Sender<Vec<i16>>,
    error: Arc<Mutex<Option<String>>>,
    failed: Arc<AtomicBool>,
) -> anyhow::Result<(cpal::Stream, String, String)> {
    let host = cpal::default_host();
    let device = match wanted {
        Some(name) => find_device(&host, name)?,
        None => host
            .default_input_device()
            .context("no default input device")?,
    };
    let name = device_name(&device);
    let supported = device
        .default_input_config()
        .map_err(|e| anyhow!("{name}: no usable input configuration: {e}"))?;
    let config = supported.config();
    let format = format!(
        "{} Hz, {} ch, {}",
        config.sample_rate,
        config.channels,
        supported.sample_format()
    );
    let converter = Converter::new(config.channels, config.sample_rate);

    let on_error = move |e: cpal::Error| {
        use cpal::ErrorKind as K;
        if matches!(
            e.kind(),
            K::DeviceNotAvailable | K::StreamInvalidated | K::DeviceChanged | K::PermissionDenied
        ) {
            failed.store(true, Ordering::Relaxed);
        }
        if let Ok(mut slot) = error.lock() {
            *slot = Some(e.to_string());
        }
    };

    let stream = match supported.sample_format() {
        SampleFormat::I8 => build::<i8>(&device, config, converter, chunks, on_error),
        SampleFormat::I16 => build::<i16>(&device, config, converter, chunks, on_error),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, converter, chunks, on_error),
        SampleFormat::I32 => build::<i32>(&device, config, converter, chunks, on_error),
        SampleFormat::I64 => build::<i64>(&device, config, converter, chunks, on_error),
        SampleFormat::U8 => build::<u8>(&device, config, converter, chunks, on_error),
        SampleFormat::U16 => build::<u16>(&device, config, converter, chunks, on_error),
        SampleFormat::U24 => build::<cpal::U24>(&device, config, converter, chunks, on_error),
        SampleFormat::U32 => build::<u32>(&device, config, converter, chunks, on_error),
        SampleFormat::U64 => build::<u64>(&device, config, converter, chunks, on_error),
        SampleFormat::F32 => build::<f32>(&device, config, converter, chunks, on_error),
        SampleFormat::F64 => build::<f64>(&device, config, converter, chunks, on_error),
        other => bail!("{name}: unsupported sample format {other}"),
    }
    .map_err(|e| anyhow!("{name}: cannot open the input stream: {e}"))?;
    stream
        .play()
        .map_err(|e| anyhow!("{name}: cannot start the input stream: {e}"))?;
    Ok((stream, name, format))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut converter: Converter,
    chunks: Sender<Vec<i16>>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut pending: Vec<i16> = Vec::with_capacity(CHUNK_SAMPLES * 2);
    device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            converter.push(data.iter().map(|s| s.to_sample::<f32>()), &mut pending);
            while pending.len() >= CHUNK_SAMPLES {
                let rest = pending.split_off(CHUNK_SAMPLES);
                let chunk = std::mem::replace(&mut pending, rest);
                // The receiver may be gone while we shut down; that is fine.
                let _ = chunks.send(chunk);
            }
        },
        on_error,
        None,
    )
}

/// Streams interleaved samples of any channel count and rate into 16 kHz
/// mono i16.
pub struct Converter {
    channels: usize,
    frame: Vec<f32>,
    resampler: Resampler,
    mono: Vec<f32>,
}

impl Converter {
    pub fn new(channels: u16, sample_rate: u32) -> Self {
        Self {
            channels: usize::from(channels.max(1)),
            frame: Vec::new(),
            resampler: Resampler::new(sample_rate, SAMPLE_RATE),
            mono: Vec::new(),
        }
    }

    /// Converts interleaved samples in -1.0..=1.0 and appends the result to
    /// `out`. A frame split across calls is completed on the next call.
    pub fn push(&mut self, interleaved: impl IntoIterator<Item = f32>, out: &mut Vec<i16>) {
        self.mono.clear();
        for s in interleaved {
            self.frame.push(s);
            if self.frame.len() == self.channels {
                let sum: f32 = self.frame.iter().sum();
                self.mono.push(sum / self.channels as f32);
                self.frame.clear();
            }
        }
        let mono = std::mem::take(&mut self.mono);
        self.resampler.process(&mono, out);
        self.mono = mono;
    }

    /// Emits the samples still held back for the resampler's look-ahead.
    pub fn finish(&mut self, out: &mut Vec<i16>) {
        self.resampler.finish(out);
    }
}

/// Converts a whole interleaved buffer to 16 kHz mono i16.
pub fn convert_to_16k_mono(interleaved: &[f32], channels: u16, sample_rate: u32) -> Vec<i16> {
    let mut converter = Converter::new(channels, sample_rate);
    let mut out = Vec::with_capacity(
        (interleaved.len() as u64 * u64::from(SAMPLE_RATE)
            / u64::from(sample_rate.max(1))
            / u64::from(channels.max(1))) as usize
            + 16,
    );
    converter.push(interleaved.iter().copied(), &mut out);
    converter.finish(&mut out);
    out
}

/// Reads a WAV file of any format hound supports and converts it to 16 kHz
/// mono i16.
pub fn read_wav_16k_mono(path: &Path) -> anyhow::Result<Vec<i16>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .with_context(|| format!("corrupt WAV {}", path.display()))?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 * scale))
                .collect::<Result<_, _>>()
                .with_context(|| format!("corrupt WAV {}", path.display()))?
        }
    };
    if spec.channels == 1 && spec.sample_rate == SAMPLE_RATE {
        return Ok(samples.iter().map(|&s| to_i16(s)).collect());
    }
    Ok(convert_to_16k_mono(
        &samples,
        spec.channels,
        spec.sample_rate,
    ))
}

fn to_i16(s: f32) -> i16 {
    (s * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

/// Zero crossings of the sinc on each side of the kernel center (at the
/// output rate when downsampling).
const ZERO_CROSSINGS: f64 = 8.0;
/// Kernel table entries per input sample.
const TABLE_RESOLUTION: usize = 64;

/// A streaming sample rate converter using a Blackman-windowed sinc kernel.
///
/// When downsampling, the kernel's cutoff is 90% of the output Nyquist
/// frequency, so content that would alias into the speech band is removed.
/// Output samples are normalized by the kernel weight, so DC passes exactly.
pub struct Resampler {
    in_rate: u64,
    out_rate: u64,
    /// Kernel half width in input samples.
    half_width: usize,
    /// Kernel values at offsets 0, 1/R, 2/R, … input samples (symmetric).
    table: Vec<f32>,
    history: Vec<f32>,
    /// Position of the next output sample in `history`, in units of
    /// 1/`out_rate` input samples. Exact integer arithmetic keeps streaming
    /// output identical to one-shot output.
    pos: u64,
    passthrough: bool,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        let in_rate = in_rate.max(1);
        let out_rate = out_rate.max(1);
        let step = f64::from(in_rate) / f64::from(out_rate);
        // Cutoff as a fraction of the input Nyquist frequency.
        let cutoff = if step > 1.0 { 0.9 / step } else { 0.95 };
        let half_width = (ZERO_CROSSINGS / cutoff).ceil() as usize;
        let table_len = half_width * TABLE_RESOLUTION + 2;
        let table = (0..table_len)
            .map(|i| {
                let t = i as f64 / TABLE_RESOLUTION as f64;
                let sinc = if t == 0.0 {
                    1.0
                } else {
                    let x = std::f64::consts::PI * cutoff * t;
                    x.sin() / x
                };
                // Blackman window over -half_width..=half_width.
                let w = if t >= half_width as f64 {
                    0.0
                } else {
                    let p = std::f64::consts::PI * (t / half_width as f64 + 1.0);
                    0.42 - 0.5 * p.cos() + 0.08 * (2.0 * p).cos()
                };
                (sinc * w) as f32
            })
            .collect();
        Self {
            in_rate: u64::from(in_rate),
            out_rate: u64::from(out_rate),
            half_width,
            table,
            // Zero history so the first output sample has a full window.
            history: vec![0.0; half_width],
            pos: half_width as u64 * u64::from(out_rate),
            passthrough: in_rate == out_rate,
        }
    }

    fn kernel(&self, offset: f64) -> f32 {
        let x = offset.abs() * TABLE_RESOLUTION as f64;
        let i = x as usize;
        if i + 1 >= self.table.len() {
            return 0.0;
        }
        let frac = (x - i as f64) as f32;
        self.table[i] + (self.table[i + 1] - self.table[i]) * frac
    }

    /// Converts `input` and appends to `out`. Output lags the input by the
    /// kernel half width until [`Resampler::finish`].
    pub fn process(&mut self, input: &[f32], out: &mut Vec<i16>) {
        if self.passthrough {
            out.extend(input.iter().map(|&s| to_i16(s)));
            return;
        }
        self.history.extend_from_slice(input);
        let hw = self.half_width;
        loop {
            let center = (self.pos / self.out_rate) as usize;
            if center + hw >= self.history.len() {
                break;
            }
            let frac = (self.pos % self.out_rate) as f64 / self.out_rate as f64;
            let mut acc = 0.0f32;
            let mut weight = 0.0f32;
            for n in center + 1 - hw..=center + hw {
                let k = self.kernel(frac + center as f64 - n as f64);
                acc += self.history[n] * k;
                weight += k;
            }
            let value = if weight.abs() > 1e-6 {
                acc / weight
            } else {
                0.0
            };
            out.push(to_i16(value));
            self.pos += self.in_rate;
        }
        // Drop input that no future output sample can reach.
        let keep_from = ((self.pos / self.out_rate) as usize + 1).saturating_sub(hw);
        if keep_from > 0 {
            self.history.drain(..keep_from);
            self.pos -= keep_from as u64 * self.out_rate;
        }
    }

    /// Flushes the samples held back for look-ahead by padding with silence.
    pub fn finish(&mut self, out: &mut Vec<i16>) {
        if self.passthrough {
            return;
        }
        let pad = vec![0.0; self.half_width];
        self.process(&pad, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, seconds: f64, amp: f64) -> Vec<f32> {
        let n = (f64::from(rate) * seconds) as usize;
        (0..n)
            .map(|i| {
                (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin())
                    as f32
            })
            .collect()
    }

    fn rms(x: &[i16]) -> f64 {
        let sum: f64 = x.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum / x.len().max(1) as f64).sqrt()
    }

    /// Amplitude of `freq` in `x` (16 kHz) by correlation.
    fn tone_amplitude(x: &[i16], freq: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &s) in x.iter().enumerate() {
            let p = 2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(SAMPLE_RATE);
            re += f64::from(s) * p.cos();
            im += f64::from(s) * p.sin();
        }
        2.0 * (re * re + im * im).sqrt() / x.len() as f64
    }

    #[test]
    fn output_length_matches_rate_ratio() {
        for rate in [8_000, 16_000, 22_050, 44_100, 48_000, 96_000] {
            let input = sine(440.0, rate, 1.0, 0.5);
            let out = convert_to_16k_mono(&input, 1, rate);
            let expected = 16_000i64;
            assert!(
                (out.len() as i64 - expected).abs() <= 2,
                "{rate}: {} samples",
                out.len()
            );
        }
    }

    #[test]
    fn speech_band_tone_passes_and_keeps_amplitude() {
        for rate in [22_050, 44_100, 48_000, 8_000] {
            let input = sine(1000.0, rate, 1.0, 0.5);
            let out = convert_to_16k_mono(&input, 1, rate);
            // Skip the edges where the kernel sees padding.
            let mid = &out[1600..out.len() - 1600];
            let amp = tone_amplitude(mid, 1000.0) / 32767.0;
            assert!((amp - 0.5).abs() < 0.01, "{rate}: amplitude {amp}");
        }
    }

    #[test]
    fn content_above_output_nyquist_is_removed() {
        // 12 kHz would alias to 4 kHz with naive decimation from 48 kHz.
        let input = sine(12_000.0, 48_000, 1.0, 0.5);
        let out = convert_to_16k_mono(&input, 1, 48_000);
        let mid = &out[1600..out.len() - 1600];
        assert!(rms(mid) < 0.005 * 32767.0, "rms {}", rms(mid));
        assert!(tone_amplitude(mid, 4000.0) < 0.005 * 32767.0);
    }

    #[test]
    fn dc_passes_exactly() {
        let input = vec![0.25f32; 48_000];
        let out = convert_to_16k_mono(&input, 1, 48_000);
        let mid = &out[1600..out.len() - 1600];
        assert!(mid.iter().all(|&s| (i32::from(s) - 8192).abs() <= 1));
    }

    #[test]
    fn channels_are_averaged() {
        // Left 0.5, right -0.5 cancels; left 0.5, right 0.5 stays.
        let cancel: Vec<f32> = (0..3200).flat_map(|_| [0.5, -0.5]).collect();
        assert!(
            convert_to_16k_mono(&cancel, 2, 16_000)
                .iter()
                .all(|&s| s == 0)
        );
        let same: Vec<f32> = (0..3200).flat_map(|_| [0.5, 0.5]).collect();
        assert!(
            convert_to_16k_mono(&same, 2, 16_000)
                .iter()
                .all(|&s| s == 16384)
        );
    }

    #[test]
    fn streaming_equals_one_shot() {
        let input = sine(700.0, 44_100, 0.5, 0.3);
        let whole = convert_to_16k_mono(&input, 1, 44_100);
        let mut conv = Converter::new(1, 44_100);
        let mut out = Vec::new();
        for piece in input.chunks(333) {
            conv.push(piece.iter().copied(), &mut out);
        }
        conv.finish(&mut out);
        assert_eq!(out, whole);
    }

    #[test]
    fn frames_split_across_callbacks() {
        let stereo: Vec<f32> = (0..1000).flat_map(|i| [i as f32 / 2000.0, 0.0]).collect();
        let whole = convert_to_16k_mono(&stereo, 2, 16_000);
        let mut conv = Converter::new(2, 16_000);
        let mut out = Vec::new();
        for piece in stereo.chunks(7) {
            conv.push(piece.iter().copied(), &mut out);
        }
        assert_eq!(out, whole);
    }

    #[test]
    fn clipping_is_clamped() {
        let out = convert_to_16k_mono(&[2.0, -2.0], 1, 16_000);
        assert_eq!(out, [32767, -32768]);
    }

    #[test]
    fn reads_and_converts_wav() {
        let dir = std::env::temp_dir().join(format!("darts-voice-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stereo48k.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for s in sine(500.0, 48_000, 0.5, 0.5) {
            let v = (s * 32767.0) as i16;
            w.write_sample(v).unwrap();
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        let out = read_wav_16k_mono(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!((out.len() as i64 - 8000).abs() <= 2);
        let amp = tone_amplitude(&out[800..7200], 500.0) / 32767.0;
        assert!((amp - 0.5).abs() < 0.01, "{amp}");
    }
}

/// Needs a real input device, so it runs only on request:
/// `cargo test -p darts-voice microphone_delivers -- --ignored`.
/// It counts samples and keeps no audio.
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore = "needs a microphone"]
    fn microphone_delivers_16k_chunks() {
        let (mic, chunks) = Microphone::open(None).expect("open default microphone");
        eprintln!("opened {:?} ({})", mic.name(), mic.format());
        let started = std::time::Instant::now();
        let mut samples = 0usize;
        while started.elapsed() < Duration::from_secs(2) {
            if let Ok(chunk) = chunks.recv_timeout(Duration::from_millis(500)) {
                assert_eq!(chunk.len(), CHUNK_SAMPLES);
                samples += chunk.len();
            }
        }
        let rate = samples as f64 / started.elapsed().as_secs_f64();
        eprintln!(
            "{samples} samples in 2 s ≈ {rate:.0} Hz, error: {:?}",
            mic.take_error()
        );
        assert!((12_000.0..20_000.0).contains(&rate), "{rate}");
        drop(mic);
    }
}
