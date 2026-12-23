"""Synthesises many phrases with one Piper voice, loading the model once.

Run by `cargo xtask voice-pack` with the venv's Python:

    python -I synth.py MODEL.onnx [SPEAKER] < jobs.jsonl

Each input line is a JSON object {"text": ..., "out": ..., "length_scale": ...}
("length_scale" optional). Each job writes a 16-bit mono WAV at the voice's
native rate to "out" and prints that path. Post-processing (silence
trimming, loudness) happens in Rust.
"""

import json
import sys
import wave

from piper_tts import PiperVoice, SynthesisConfig


def main() -> None:
    model = sys.argv[1]
    speaker = int(sys.argv[2]) if len(sys.argv) > 2 and sys.argv[2] else None
    voice = PiperVoice.load(model)
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        job = json.loads(line)
        config = SynthesisConfig(
            speaker_id=speaker,
            length_scale=job.get("length_scale"),
        )
        with wave.open(job["out"], "wb") as wav:
            voice.synthesize_wav(job["text"], wav, syn_config=config)
        print(job["out"], flush=True)


if __name__ == "__main__":
    main()
