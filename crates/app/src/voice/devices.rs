//! Which input devices to offer in Settings › Voice.
//!
//! cpal's ALSA host lists every PCM plugin as an input device: rate
//! converters, JACK, OSS, up- and downmixers, the null device. None of
//! them is a microphone, so they are left out. The system default always
//! stays (cpal lists it first).

/// Name fragments (lowercase) of devices that are not microphones.
const NOISE: &[&str] = &[
    "rate converter",
    "jack audio",
    "open sound system",
    "discard all samples",
    "speex dsp",
    "channel upmix",
    "channel downmix",
    "dmix",
    "dsnoop",
    "null",
];

/// True for a device worth offering.
pub fn is_microphone(name: &str) -> bool {
    let n = name.to_lowercase();
    !NOISE.iter().any(|x| n.contains(x))
}

/// The devices to offer, in cpal's order (default first), without plugin
/// noise and duplicates. The first name is kept even when it looks like
/// noise: it is the system default.
pub fn offered(all: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, name) in all.iter().enumerate() {
        if (i == 0 || is_microphone(name)) && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_noise_is_left_out() {
        // As cpal 0.18 lists them on this machine (PipeWire through ALSA).
        let all: Vec<String> = [
            "Default Audio Device",
            "Discard all samples (playback) or generate zero samples (capture)",
            "Rate Converter Plugin Using Libav/FFmpeg Library",
            "Rate Converter Plugin Using Samplerate Library",
            "Rate Converter Plugin Using Speex Resampler",
            "JACK Audio Connection Kit",
            "Open Sound System",
            "PipeWire Sound Server",
            "PulseAudio Sound Server",
            "Plugin using Speex DSP (resample, agc, denoise, echo, dereverb)",
            "Plugin for channel upmix (4,6,8)",
            "Plugin for channel downmix (stereo) with a simple spacialization",
            "HDA NVidia",
            "HD-Audio Generic, ALCS1200A Analog",
            "USB PnP Audio Device, USB Audio",
            "USB PnP Audio Device, USB Audio",
            "Full HD webcam, USB Audio",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            offered(&all),
            [
                "Default Audio Device",
                "PipeWire Sound Server",
                "PulseAudio Sound Server",
                "HDA NVidia",
                "HD-Audio Generic, ALCS1200A Analog",
                "USB PnP Audio Device, USB Audio",
                "Full HD webcam, USB Audio",
            ]
        );
        assert_eq!(
            offered(&["dmix".to_string()]),
            ["dmix"],
            "the default stays"
        );
        assert!(offered(&[]).is_empty());
    }
}
