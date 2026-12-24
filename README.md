# Rusty Darts

A native darts scorer for Linux and Windows. You throw at a real board and call your score
out loud in English; the app keeps score, reads it back and tracks
statistics. Everything runs offline: microphone audio never leaves the
machine and is only saved by the explicit sample recorder below.

See `AGENTS.md` for the brief and the milestones.

## Setup

Rust (stable) is all you need to build. Speech models are not in git; fetch
them once:

```sh
cargo xtask fetch-models          # libvosk + small English model (~45 MB)
cargo xtask fetch-models --all    # also the large lgraph model (~130 MB more)
```

Every archive is checked against a pinned SHA-256 before it is unpacked into
`models/`. Sources and licenses are in `THIRD_PARTY.md`. If you already have
the zips, `--from <dir>` uses them instead of the network (hashes are still
checked).

## Voice test

Live recognition from the microphone, one line per utterance with the text,
word confidences, the decision and the latency:

```sh
cargo run -p darts-voice --bin voice-test -- --remaining 501
```

Use `--list-devices` and `--device <name>` to pick a microphone and `--help`
for everything else.

## Recording samples

Milestone 1 is measured on about 200 utterances recorded by you, from the
oche, in your normal game conditions.

```sh
cargo xtask record --list-devices     # optional: find your microphone
cargo xtask record --session oche-1   # add --device <name> if needed
```

The recorder shows one prompt at a time. Press Enter, say it, and it stops by
itself after a short pause (or press Enter again). Then press Enter to keep
it, `r` to record again, `s` to skip or `q` to save and stop. Run the same
command again later to continue where you left off.

How to record:

- **Put the microphone where it will be during games**, typically next to the
  screen or on the wall beside the board, and keep it there.
- **Stand at the oche** (2.37 m from the board) and face the board, as when
  you call a score. Do not lean towards the microphone.
- **Speak as you would during a game**: your normal volume and pace, not
  slower or more carefully than usual. Don't correct your accent.
- When a prompt shows a phrase in quotes, say exactly that phrase. When it
  says "the way you usually would", use your own wording.
- Some prompts are **not scores** (for example "I need forty to finish").
  Say them naturally; they check that the app ignores conversation.
- The prompts come in **blocks**. Before each block the recorder says what to
  set up:
  - *quiet*: no music or TV;
  - *music*: music at the volume you normally play during a game;
  - *conversation*: someone talking in the room, or a podcast or talk show
    at normal volume.
- If something goes wrong (a cough, a door slam, you misspoke), press `r`.
- It takes about 20–30 minutes. You can stop with `q` at any time.

Recordings are stored in `samples/oche-1/` (ignored by git) as 16 kHz mono WAV
files plus `manifest.jsonl`, which holds one JSON line per sample: the id,
file, expected meaning (`{"total":140}`, `{"dart":{"Treble":20}}`,
`{"command":"Undo"}` or `"none"` for speech that must not be scored), the
prompt and phrase shown, the background condition, the game context the
grammar was built from, and the time. See `xtask/src/dataset.rs`.

`--count` and `--seed` choose a different prompt list for a new session;
`--list-prompts` prints it without recording.

## Evaluating recognition

```sh
cargo xtask eval --samples samples/oche-1 \
    --model models/vosk-model-small-en-us-0.15 \
    --model models/vosk-model-en-us-0.22-lgraph \
    --json reports/oche-1.json
```

For each model, eval runs every sample through the recognizer with the
grammar of its stored game context and prints:

- correct / recorded wrongly / asked / missed / false triggers, overall, per
  category (totals, -teen/-ty totals, commands, darts, negatives) and per
  background condition;
- latency from the end of speech to the result, as it would be live (silence
  is appended so the recognizer's endpointer fires), and the real-time factor;
- the Milestone 1 criteria as PASS/FAIL: at least 97% of totals correct, at
  most 1% recorded wrongly, latency p95 at most 1.0 s;
- recommended confidence thresholds, a trade-off table and the list of
  confusions (expected → heard), with -teen/-ty pairs marked.

Further options: `--mode both` compares per-word confidence with n-best
scores, `--endpoint 0.25,0.4,0.6` (repeatable, `model` for the model's own)
compares endpointer settings, and `--reanalyse reports/oche-1.json`
recomputes everything from a saved report without running the recognizer.

## Caller voice packs

The app's voice plays pre-generated WAV files; there is no speech synthesis
at run time. A voice pack is a folder in
`$XDG_DATA_HOME/rusty-darts/voices/<id>/` (usually
`~/.local/share/rusty-darts/voices/`):

```
pack.toml            name, language, author, license, version
                     (optional: gender, description, [source])
score/0.wav … 180.wav        "one hundred and forty"; 0 is "no score"
remaining/2.wav … 170.wav    "you require one hundred and forty one"
ask/0.wav … 180.wav          the confirmation question, "sixty?"
event/ton_eighty.wav         the celebratory 180
event/bust.wav  leg.wav  set.wav  match.wav  ("game shot, and the leg")
event/undo.wav  repeat.wav  not_possible.wav  game_on.wav  paused.wav
```

Any folder with a `pack.toml` appears in settings without recompiling. A
missing file is taken from the default pack (`en-gb-cori`); if that lacks it
too, the app shows the text and carries on. The wording of every phrase is in
`crates/caller/src/text.rs`.

The two shipped packs are generated from Piper voices (licenses in
`THIRD_PARTY.md`). Piper is a development tool; the app never runs it.
Generating needs Python 3.12–3.14 with the `venv` module, once:

```sh
cargo xtask fetch-piper              # Piper venv (~210 MB) + both voices (~120 MB), hash-checked
cargo xtask voice-pack --shipped     # writes en-gb-cori and en-gb-northern-male (~30 MB each)
cargo xtask check-pack ~/.local/share/rusty-darts/voices/*   # completeness, levels, silence
```

`voice-pack` installs into the user voices folder; `--out <dir>` writes
elsewhere. Any other Piper voice works too, given its `.onnx` (with the
`.onnx.json` and `MODEL_CARD` beside it):

```sh
cargo xtask voice-pack --voice path/to/en_GB-foo-medium.onnx --id my-voice --name "My voice"
```

Each file is trimmed to the speech (15 ms before, 60 ms after), normalised to
−18 dBFS speech RMS with peaks at most −1 dBFS, and written as 16-bit mono at
the voice's native rate. To record your own voice, copy a pack, replace the
WAVs and edit `pack.toml`.

## Where things live

| | Linux | Windows |
|---|---|---|
| User data (database, downloaded models, own voice packs) | `$XDG_DATA_HOME/rusty-darts` (usually `~/.local/share/rusty-darts`) | `%APPDATA%\rusty-darts` |
| Downloaded models | `<user data>/models/` | same |
| Unfinished downloads | `<user data>/downloads/` | same |
| Bundled resources | `resources/` next to the `rusty-darts` binary | `resources\` in the install folder |

`resources/` holds `models/` (the small English model), `voices/` (both
caller packs) and `vosk/` (the Vosk library; on Windows `libvosk.dll` and its
MinGW runtime DLLs). Speech models, voice packs and the Vosk library are each
searched in this order, the first folder of a name winning:

1. `RUSTY_DARTS_MODELS` / `RUSTY_DARTS_VOICES` (folders separated like `PATH`),
2. the user data folder,
3. the bundled resources,
4. `./models` (development checkouts; models and the library only).

`RUSTY_DARTS_DB` overrides the database file. The rules are in
`crates/paths/src/lib.rs`.

Larger speech models are optional downloads from inside the app
(`crates/app/src/downloads.rs`): HTTPS from alphacephei.com, resumable,
checked against a pinned SHA-256 and unpacked safely. The app works fully
without them.

## Updates

The only other network use is the update check (`crates/update`). At most
once a day, in the background, the app asks the GitHub API for the latest
release of this repository: no token, no user data, a generic User-Agent.
Offline, it stays quiet. Settings has "Check for updates" and an on/off
switch; a newer version appears as a notice on the home screen (Update,
What's new, Later; Later hides that version for 7 days). Pre-releases are
offered only to copies that run a pre-release themselves.

Every update file must carry a minisign signature from the maintainer's key
whose signed comment names the expected version, platform and file;
anything else is deleted and not run. The app never installs an older or
equal version.

- **Windows:** the installer runs silently, the app closes, and the new
  version starts by itself. An install for all users asks for administrator
  rights (UAC).
- **Linux:** an unpacked release folder you can write to is replaced and
  the app restarts. Otherwise (a read-only folder, a development build) the
  notice only links to the release page.
- Before a new version upgrades the database, it saves a copy beside it,
  `darts.db.bak-v<old schema>-<time>` (the newest five are kept).

How releases are signed is in [RELEASING.md](RELEASING.md).

## Building a release

Everything a release needs:

```sh
cargo xtask fetch-models                  # libvosk (Linux or Windows build) + small model
cargo xtask fetch-piper                   # once, Linux only: Piper for the voice packs
cargo xtask voice-pack --shipped --out target/voices
cargo xtask dist --voices target/voices --archive
```

`dist` builds `target/release/rusty-darts` and assembles
`dist/rusty-darts-<version>-<os>-x86_64/` (binary, `resources/`, licences,
README) and, with `--archive`, a `.tar.gz` of it. Without `--voices` it takes
the packs from the user voices folder. It refuses an unverified model or an
incomplete voice pack.

The Windows installer is built from the dist folder with Inno Setup 6.6 or
later (`packaging/windows/rusty-darts.iss`):

```bat
cargo xtask dist --voices target\voices
ISCC /DAppVersion=0.1.0 /DDistDir=%CD%\dist\rusty-darts-0.1.0-windows-x86_64 /DOutputDir=%CD%\dist packaging\windows\rusty-darts.iss
```

It installs per user by default (no administrator rights; all users is an
option on the first page), adds a Start menu entry and optionally a desktop
icon, and on uninstall asks before deleting the user data (default: keep).
On Windows, building needs Visual Studio's C++ tools; NASM is not needed
(`.cargo/config.toml` uses aws-lc's prebuilt objects).

### Releasing on GitHub

The full procedure, including the signing key, is in
[RELEASING.md](RELEASING.md). In short:

1. Set the version in `Cargo.toml` (`[workspace.package]`), commit.
2. Tag and push: `git tag v0.1.0 && git push origin v0.1.0`.
3. The Release workflow builds the Linux tarball and the Windows installer
   and attaches both, with `SHA256SUMS.txt`, to a **draft** release.
4. Sign them locally: `cargo xtask sign-release v0.1.0` (needs `gh` and
   `minisign`; uploads the `.minisig` files).
5. Check the draft and publish it: `gh release edit v0.1.0 --draft=false`.

The workflow can also be run by hand (Actions → Release); the files are then
workflow artifacts, and a draft release only if "draft" is ticked. The voice
packs are generated with Piper on the Linux runner (the pinned wheels are
Linux-only), cached, and passed to the Windows job. If Piper generation ever
breaks in CI, generate the packs locally, zip `target/voices`, and pass the
folder to `cargo xtask dist --voices` on each platform.

The builds are not code-signed, so Windows SmartScreen warns on first run
("Windows protected your PC" → More info → Run anyway).

`ci.yml` runs fmt, clippy and the tests on Linux and Windows for every push
and pull request.

## Development

```sh
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## License

The code is licensed under MIT OR Apache-2.0. The name "Rusty Darts", the
logo and the artwork are not; see [LICENSE.md](LICENSE.md). Third-party
models, voices, fonts and libraries keep their own licenses; see
[THIRD_PARTY.md](THIRD_PARTY.md).
