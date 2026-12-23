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

## Caller voices

None yet. Piper voices used to generate caller voice packs will be listed
here, each with its source, version, SHA-256 and license, before a pack is
shipped. Piper itself is a development tool and is not shipped with the app.
