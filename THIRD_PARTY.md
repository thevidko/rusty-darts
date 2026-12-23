# Third-party models, libraries and voices

Speech models and the Vosk library are not in git. `cargo xtask fetch-models`
downloads them into `models/`, checks each archive's SHA-256 and refuses
anything that does not match. The URLs and hashes below are the ones in
`xtask/src/fetch.rs`; keep both in step.

## Speech recognition

### Vosk library (libvosk)

| | |
|---|---|
| Component | `libvosk.so` and `vosk_api.h`, Linux x86_64 build |
| Version | 0.3.45 |
| Source | https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-linux-x86_64-0.3.45.zip |
| SHA-256 | `bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2` |
| License | Apache License 2.0 |
| License source | `COPYING` in the vosk-api repository at tag v0.3.45: https://github.com/alphacep/vosk-api/blob/v0.3.45/COPYING |
| Fetched by | `cargo xtask fetch-models` (always) |

The app loads the library at run time (`libloading`); there is no link-time
dependency.

### vosk-model-small-en-us-0.15

| | |
|---|---|
| Component | Small US English Kaldi model with a runtime-grammar (lookahead) graph |
| Version | 0.15 |
| Source | https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip |
| SHA-256 | `30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498` |
| Size | 40 MB (zip) |
| License | Apache License 2.0 |
| License source | Official Vosk model list, https://alphacephei.com/vosk/models (row "vosk-model-small-en-us-0.15", license column "Apache 2.0"), checked 2026-12-23 |
| Fetched by | `cargo xtask fetch-models` (default, or `--small`, `--all`) |

### vosk-model-en-us-0.22-lgraph

| | |
|---|---|
| Component | Large US English Kaldi model with a dynamic (lookahead) graph |
| Version | 0.22-lgraph |
| Source | https://alphacephei.com/vosk/models/vosk-model-en-us-0.22-lgraph.zip |
| SHA-256 | `d9838b4aaa82a75c4a17f5aca300eaca129aaab2a7cbf951bafbb500eb9c4334` |
| Size | 128 MB (zip) |
| License | Apache License 2.0 |
| License source | Official Vosk model list, https://alphacephei.com/vosk/models (row "vosk-model-en-us-0.22-lgraph", license column "Apache 2.0"), checked 2026-12-23 |
| Fetched by | `cargo xtask fetch-models --lgraph` or `--all` |

Used for comparison in Milestone 1 only. Both models support the restricted
grammar the app relies on.

## Fonts

Bundled in `crates/app/fonts/` and compiled into the app. Static TTFs from the
upstream Sofia Sans repository (Google Fonts only ships the variable fonts).
`OFL.txt` next to them is the license file from the same commit.

| | |
|---|---|
| Component | Sofia Sans (Regular, SemiBold) and Sofia Sans Extra Condensed (ExtraBold), static TTF |
| Version | 4.101 (font `name` table) |
| Source | https://github.com/lettersoup/Sofia-Sans at commit `185877d082cebb40facd65143326147431863688` (the commit Google Fonts builds from), files `fonts/ttf/Normal/SofiaSans-Regular.ttf`, `fonts/ttf/Normal/SofiaSans-SemiBold.ttf`, `fonts/ttf/Extra-Condensed/SofiaSansExtraCondensed-ExtraBold.ttf`, `OFL.txt` |
| SHA-256 | `SofiaSans-Regular.ttf` `8b9b68e14433b29223bfa761c48fff29bef07e56b30cc94519f130a4d9604f25`<br>`SofiaSans-SemiBold.ttf` `cdf0f41907190aced199fd508c5b277e430e5cf42305d8608904bf9e5e22dc65`<br>`SofiaSansExtraCondensed-ExtraBold.ttf` `f734e2022d76824b2495cb58ac7c9f3ffc1cb19110123ac784f3e31369c553d1`<br>`OFL.txt` `3e824d5099202de2c98cbd8e5ecba54da7d220c1ad851330726e65f3e60842d1` |
| License | SIL Open Font License 1.1. Bundling and embedding in software are allowed; the fonts may not be sold on their own. Reserved font names are not used for modified versions (none are modified). |
| License source | `OFL.txt` in the repository at the commit above; Google Fonts `ofl/sofiasans/METADATA.pb` lists the license as OFL |
| Copyright | Copyright 2019 The Sofia Sans Project Authors |

## Libraries

### Slint

| | |
|---|---|
| Component | Slint UI toolkit (`slint` crate) |
| Version | 1.19.1 |
| License | Used under the Slint Royalty-free Desktop, Mobile, and Web Applications License; the About dialog shows `AboutSlint` as that license requires. Slint is also available under GPLv3 and a commercial license. |
| Source | https://crates.io/crates/slint |

### rodio

| | |
|---|---|
| Component | rodio audio playback (`rodio` crate), playback feature only; WAV is decoded with `hound`, so no Symphonia codecs are linked |
| Version | 0.23.0 |
| License | MIT OR Apache-2.0 |
| Source | https://crates.io/crates/rodio |

## Caller voices

The caller plays pre-generated WAV files from voice packs
(`$XDG_DATA_HOME/rusty-darts/voices/<id>/`). The two shipped packs are
generated from Piper voices by `cargo xtask voice-pack --shipped`; the audio is
not in git. `cargo xtask fetch-piper` downloads each voice from the official
`rhasspy/piper-voices` repository on Hugging Face, pinned to revision
`97f2183611472245675bc257b5849a85ad0e853e`, and checks every file's SHA-256.
The URLs and hashes below are the ones in `xtask/src/piper.rs`; keep both in
step. Licenses were read from each voice's `MODEL_CARD` (fetched and checked
by the same command, which refuses a card whose license line changed) on
2026-12-23. Voices whose card says non-commercial or "all rights reserved"
(for example `en_GB-alan`, `en_GB-semaine`) or only "see URL"
(`en_GB-jenny_dioco`) were not used.

The `piper-voices` repository itself is MIT-licensed; each voice is licensed
like the dataset it was trained on, and so are the recordings generated from
it. Every generated pack's `pack.toml` carries the author, license and
source.

### en_GB-cori-medium (default pack `en-gb-cori`)

| | |
|---|---|
| Component | Piper voice, British English (RP), female, medium quality, 22,050 Hz |
| Source | https://huggingface.co/rhasspy/piper-voices/resolve/97f2183611472245675bc257b5849a85ad0e853e/en/en_GB/cori/medium/ (`en_GB-cori-medium.onnx`, `.onnx.json`, `MODEL_CARD`) |
| SHA-256 | `en_GB-cori-medium.onnx` `2e0a55e140de672aa19b182602b407607bd2e6c35fc6020c0b1516053c02e995`<br>`en_GB-cori-medium.onnx.json` `7204f5ead17759278419129290e51ebb414f09f7ac6cd0e567532592956bbbac`<br>`MODEL_CARD` `b1cdf93d1b0586941518677eb69c4ebd2db65573c57daeb7e45d3a658aae6cb8` |
| Speaker and dataset | Cori Samuel, LibriVox volunteer reader (Hi-Fi TTS reader 92), from the Hi-Fi Multi-Speaker English TTS Dataset by NVIDIA, https://www.openslr.org/109/ (Bakhturina et al., Interspeech 2021) |
| License | CC BY 4.0 (attribution required; commercial use allowed) |
| License source | `MODEL_CARD`: "License: CC BY 4.0 (Hi-Fi Multi-Speaker English TTS Dataset, NVIDIA Corporation)"; OpenSLR 109 page |
| Generated pack | `en-gb-cori`, 541 phrases, 30.1 MB |

### en_GB-northern_english_male-medium (pack `en-gb-northern-male`)

| | |
|---|---|
| Component | Piper voice, British English (northern), male, medium quality, 22,050 Hz |
| Source | https://huggingface.co/rhasspy/piper-voices/resolve/97f2183611472245675bc257b5849a85ad0e853e/en/en_GB/northern_english_male/medium/ (`en_GB-northern_english_male-medium.onnx`, `.onnx.json`, `MODEL_CARD`) |
| SHA-256 | `en_GB-northern_english_male-medium.onnx` `41199d55776c142c151e018cf77bea80ca5f01b7b834f81cd781df5b751bf2fb`<br>`en_GB-northern_english_male-medium.onnx.json` `0159d481609238e47e31114496d004b86d7b49d1f95a81adfb6e5ff758d99013`<br>`MODEL_CARD` `a27eec63b7d43f040b0a691c15a3d9a2aeceab266768290efcb30584a6af832f` |
| Dataset | Crowdsourced high-quality UK and Ireland English dialect speech data set (Google), http://www.openslr.org/83/ |
| License | CC BY-SA 4.0. Attribution required; the generated recordings are an adaptation and must be shared under CC BY-SA 4.0 too. Commercial use allowed. |
| License source | `MODEL_CARD`: "License: CC-BY-SA 4.0 International"; OpenSLR 83 page |
| Generated pack | `en-gb-northern-male`, 541 phrases, 27.9 MB |

## Caller voice generation (development tools, not shipped)

`cargo xtask fetch-piper` creates a private Python venv in `models/piper/venv`
and installs the wheels pinned by SHA-256 in `xtask/piper/requirements.txt`
(`pip --require-hashes --no-deps --only-binary=:all:`). Nothing here is linked
into or shipped with the app. The older prebuilt Piper binary (rhasspy/piper
release 2023.11.14-2, MIT) cannot load the current voices (they need Piper
1.5 or later), so it is not used.

| Package | Version | License | Notes |
|---|---|---|---|
| piper-tts (https://github.com/OHF-Voice/piper1-gpl) | 1.9.2 | GPL-3.0-or-later | Bundles espeak-ng and its data (GPL-3.0-or-later) for phonemisation |
| onnxruntime | 1.32.0 | MIT | |
| numpy | 2.5.5 | BSD-3-Clause AND 0BSD AND MIT AND Zlib AND CC0-1.0 | |
| protobuf | 7.37.1 | BSD-3-Clause | |
| flatbuffers | 26.12.11 | Apache-2.0 | |
| packaging | 26.4 | Apache-2.0 OR BSD-2-Clause | |
| pathvalidate | 3.3.1 | MIT | |

The GPL applies to Piper as a program; the audio it generates is not covered
by it. The voice licenses above apply to the audio.
