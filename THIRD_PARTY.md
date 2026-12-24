# Third-party models, libraries and voices

Speech models and the Vosk library are not in git. `cargo xtask fetch-models`
downloads them into `models/`, checks each archive's SHA-256 and refuses
anything that does not match. The URLs and hashes below are the ones in
`xtask/src/fetch.rs`; keep both in step. The app's optional downloads
(`crates/app/src/downloads.rs`) use the same URLs and hashes.

## What a release contains

`cargo xtask dist` (and the release workflow) bundles, under `resources/`
next to the executable:

| Item | Licence | Section below |
|---|---|---|
| Vosk library 0.3.45 (`libvosk.so` on Linux; `libvosk.dll` and three MinGW runtime DLLs on Windows) | Apache-2.0; MinGW runtime GPL-3.0 with the GCC Runtime Library Exception, and MIT | Vosk library |
| `vosk-model-small-en-us-0.15` | Apache-2.0 | vosk-model-small-en-us-0.15 |
| Caller packs `en-gb-cori` and `en-gb-northern-male` | CC BY 4.0 and CC BY-SA 4.0 | Caller voices |
| Microsoft Visual C++ runtime (`msvcp140*.dll`, `vcruntime140*.dll`, `concrt140.dll`, …; Windows only) | Microsoft Visual Studio license terms, "Distributable Code" | Visual C++ runtime |

The app binary links the Sofia Sans fonts (OFL-1.1), Slint (royalty-free
licence), Skia (BSD-3-Clause) and the Rust crates in `Cargo.lock` (mostly
MIT and/or Apache-2.0). A release carries `LICENSE.md`, `LICENSE-MIT`,
`LICENSE-APACHE`, this file, and a `licenses/` folder with the full texts:
the OFL, Apache-2.0 for Vosk, the voice attribution (`VOICES.txt`), Skia's
licence, every Rust crate's licence text (`RUST-CRATES.txt`, generated from
`Cargo.lock` by `cargo xtask dist`) and, on Windows, the MinGW runtime
licences. The source texts live in `packaging/licenses/`.

The larger model `vosk-model-en-us-0.22-lgraph` is not bundled; the user
can download it from inside the app, only when they start it. The only
other network access is the update check against GitHub Releases (see
README.md, "Updates").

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
| Fetched by | `cargo xtask fetch-models` when run on Linux; bundled in Linux releases |

The app loads the library at run time (`libloading`); there is no link-time
dependency.

### Vosk library for Windows (libvosk.dll)

| | |
|---|---|
| Component | `libvosk.dll` (Windows x86_64, built with MinGW-w64) and the runtime DLLs shipped beside it in the same zip: `libgcc_s_seh-1.dll`, `libstdc++-6.dll`, `libwinpthread-1.dll`. `libvosk.lib` and `vosk_api.h` are not shipped. |
| Version | 0.3.45 |
| Source | https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-win64-0.3.45.zip |
| SHA-256 | `f1dcc9cca460630f81ea8f71794f69c80bed6556d2a4e6237b5785e1d2dff34b` (computed on download, 2026-12-24; the release page publishes no digest) |
| License | Vosk: Apache License 2.0 (as above). `libgcc_s_seh-1.dll` and `libstdc++-6.dll`: GCC 10 runtime libraries, GPL-3.0 with the GCC Runtime Library Exception 3.1. `libwinpthread-1.dll`: mingw-w64 8.0.0 winpthreads, MIT-style licence. |
| License source | `COPYING3` and `COPYING.RUNTIME` from GCC 10.2.0 (https://github.com/gcc-mirror/gcc/tree/releases/gcc-10.2.0), `mingw-w64-libraries/winpthreads/COPYING` from mingw-w64 v8.0.0; copies in `packaging/licenses/` with a summary in `MINGW-RUNTIME.txt`. The compiler versions were read from the DLLs (`GCC: (GNU) 10-win32 20200525`, `10-posix 20210110`, Debian mingw-w64 8.0.0 build paths). |
| Fetched by | `cargo xtask fetch-models` when run on Windows |

The DLLs are redistributed unchanged. The GCC runtime is GPL-3.0; the
Runtime Library Exception covers programs compiled with GCC, and the DLLs
themselves stay under the GPL, so their licence texts ship with the
installer and their source is the public GCC 10 and Debian `gcc-mingw-w64`
/ `mingw-w64` sources named in `MINGW-RUNTIME.txt`.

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
| Fetched by | `cargo xtask fetch-models` (default, or `--small`, `--all`); bundled in releases |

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
| Fetched by | `cargo xtask fetch-models --lgraph` or `--all`; in the app, an optional download (not bundled) |

Measured in Milestone 1 and offered as an optional download in the app.
Both models support the restricted grammar the app relies on.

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
| License | Used under the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0. Its one condition for distributing a desktop app is attribution: the `AboutSlint` widget in an About screen reachable from the app's top-level menu (what the app does), or the "Made with Slint" badge on the public download page. It also forbids embedded-system use and exposing Slint's APIs, and asks that licence notices in Slint's source are kept. Slint is also available under GPLv3 and a commercial license. |
| License source | `LICENSES/LicenseRef-Slint-Royalty-free-2.0.md` in the slint 1.19.1 crate |
| Source | https://crates.io/crates/slint |

### Skia

| | |
|---|---|
| Component | Skia 2D graphics library, linked statically into the app through Slint's Skia renderer (`skia-safe` / `skia-bindings`, prebuilt binaries from rust-skia) |
| License | BSD-3-Clause. Binary redistributions must reproduce the copyright notice, conditions and disclaimer: shipped as `licenses/Skia-BSD-3-Clause.txt`. |
| License source | `LICENSE` in https://github.com/google/skia (copy in `packaging/licenses/`) |

### rustls, aws-lc-rs and ureq

| | |
|---|---|
| Component | HTTPS for the optional model downloads and the update check (`ureq` 3 with rustls and the aws-lc-rs crypto provider, Mozilla root certificates from `webpki-roots`) |
| License | ureq: MIT OR Apache-2.0; rustls: Apache-2.0 OR ISC OR MIT; aws-lc-rs: ISC AND (Apache-2.0 OR ISC); aws-lc-sys: ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause (per its Cargo.toml); webpki-roots: CDLA-Permissive-2.0 |
| License source | each crate's licence files, collected into `licenses/RUST-CRATES.txt` |

### Updates: minisign-verify, semver, tar, flate2

| | |
|---|---|
| Component | Update verification and install (`crates/update`): `minisign-verify` 0.3 checks the signatures (Ed25519 and SLH-DSA), `semver` 1 compares versions, `tar` 0.4 and `flate2` 1 (pure-Rust `miniz_oxide` backend) unpack the Linux release archive |
| License | minisign-verify: MIT (Frank Denis); semver: MIT OR Apache-2.0; tar: MIT OR Apache-2.0; flate2: MIT OR Apache-2.0; miniz_oxide: MIT OR Zlib OR Apache-2.0 |
| Source | https://crates.io/crates/minisign-verify, https://crates.io/crates/semver, https://crates.io/crates/tar, https://crates.io/crates/flate2 |

`ed25519-dalek` (BSD-3-Clause) and `blake2` (MIT OR Apache-2.0) are
used only by the tests, to sign fixtures with a throwaway key; they are not
shipped. The fixtures in `crates/update/src/fixtures/` were signed with
`rsign2` (MIT) and throwaway test keys.

### Other Rust crates

Every crate compiled into the app, with its licence text, is listed in
`licenses/RUST-CRATES.txt` in a release (generated by `cargo xtask dist`
from `Cargo.lock` with `cargo metadata`). Build-time tools (`slint-build`,
`winresource`, proc macros' build scripts) are not shipped.

### rodio

| | |
|---|---|
| Component | rodio audio playback (`rodio` crate), playback feature only; WAV is decoded with `hound`, so no Symphonia codecs are linked |
| Version | 0.23.0 |
| License | MIT OR Apache-2.0 |
| Source | https://crates.io/crates/rodio |

## Caller voices

The caller plays pre-generated WAV files from voice packs
(`$XDG_DATA_HOME/rusty-darts/voices/<id>/`, and `resources/voices/` in a
release, which bundles both packs). The two shipped packs are generated from
Piper voices by `cargo xtask voice-pack --shipped` (in CI, by the release
workflow's Linux job); the audio is not in git. A release carries the
attribution for both in `licenses/VOICES.txt`. `cargo xtask fetch-piper` downloads each voice from the official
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

## Windows installer

The Windows installer is built with Inno Setup 6
(https://jrsoftware.org/isinfo.php), whose licence allows any use including
commercial, and asks that binary redistributions keep its copyright notice
(the setup stub carries it). Inno Setup itself is a build tool and is not
installed on the user's machine. The installer artwork and the app icon in
`packaging/windows/` are the project's own (see `LICENSE.md`).

### Visual C++ runtime (Windows)

| | |
|---|---|
| Component | The `Microsoft.VC14x.CRT` DLLs from the Visual Studio redistributable folder (`VC\Redist\MSVC\<version>\x64`) of the build machine |
| Why | Skia (drawing) and the Rust MSVC build link against them; without them the app does not start on a PC that never installed the Visual C++ Redistributable |
| How | Copied next to `rusty-darts.exe` by the Windows release job (app-local deployment) |
| Licence | Microsoft Visual Studio license terms; these files are listed as redistributable ("Distributable Code") and may be shipped with an application |
| Source | https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files |
