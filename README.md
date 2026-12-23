# Rusty Darts

A native Linux darts scorer. You throw at a real board and call your score
out loud in English; the app keeps score, reads it back and tracks
statistics. Everything runs offline: microphone audio never leaves the
machine and is only saved by the explicit sample recorder below.

Status: Milestone 1, the voice test. See `AGENTS.md` for the brief and the
milestones.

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

## Development

```sh
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## License

MIT OR Apache-2.0 for the code in this repository. Third-party models and
libraries keep their own licenses; see `THIRD_PARTY.md`.
