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

## Caller voices

None yet. Piper voices used to generate caller voice packs will be listed
here, each with its source, version, SHA-256 and license, before a pack is
shipped. Piper itself is a development tool and is not shipped with the app.
