# Darts: agent brief

A native Linux darts scoring app. The player throws at a real board and calls scores out loud in English. The app keeps score, reads it back and tracks statistics. It supports bots and local multiplayer, with online play later.

Target machine: Arch Linux, Hyprland (Wayland), NVIDIA RTX 4060 Ti, PipeWire.

## How to work

- Work through the milestones at the end. Start the next one only when the current one meets its "Done when" conditions.
- Write tests first for rules and statistics.
- Check library versions and APIs in current documentation. Do not guess them.
- Code, commits, UI and voice are in English. Keep UI strings and voice phrases in one place each, so another language can be added later.
- Before finishing a milestone, this must pass:
  `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Work and commit on the `develop` branch. `master` holds only released versions and is moved only by `scripts/release.sh` (RELEASING.md).
- Ask before changing the stack, adding a network dependency or breaking the data format.
- Report anything you could not verify (microphone, audio, visuals) as unverified.

## Stack

| Area | Choice |
|---|---|
| Language | Rust, Cargo workspace |
| UI | Slint |
| Microphone | cpal |
| Speech recognition | Vosk, English model, restricted grammar |
| Playback | rodio |
| Data | SQLite through rusqlite, versioned migrations |
| Online (later) | axum + WebSockets |

Do not use Tauri, Electron or any other webview. WebKitGTK has known problems on NVIDIA with Wayland.

The app must work fully offline. Microphone audio never leaves the machine and is not saved unless the user explicitly turns on sample recording.

Approved network features (decided with the user; nothing else may use the network):

- **Optional downloads** of larger speech models, verified by SHA-256. The small model and the voice packs are bundled, so the app works offline right after install.
- **Updates from GitHub Releases.** At startup, at most once every 24 hours and in the background, the app asks for the latest release. It sends no user data and fails silently when offline. Settings has "Check for updates" and an on/off switch. A notice appears only on the home screen: Update, What's new, Later ("Later" hides that version for 7 days). Every update file is verified with a minisign signature against a public key embedded in the app; the signed trusted comment must name the expected version, and an older version is never installed. HTTPS only. The private signing key never goes into the repository or CI; the maintainer signs locally (RELEASING.md).
  - Windows: download the Inno Setup installer and its `.minisig` with progress, verify, run it silently, exit, and start the new version afterwards. Every release keeps the same AppId.
  - Linux: download the release archive and its `.minisig`, verify, replace the installed folder only when it is writable by the user (otherwise show a link to the release), and restart.
  - Back up the SQLite database before running migrations.

Keep speech models out of git. A script downloads them and checks their SHA-256. Record the source and license of every model and voice in `THIRD_PARTY.md`.

## Structure

```
crates/
  core/     rules, events, statistics, checkouts; no I/O, UI or clock
  bot/      throw simulation and bot strategy
  voice/    microphone, recognition, text to commands
  caller/   voice packs and playback
  storage/  SQLite
  paths/    user data, bundled resources and search order
  download/ resumable, hash-checked downloads
  update/   update check, signature verification and install
  app/      Slint UI and wiring
  server/   online milestone only
xtask/      model download, voice generation, recognition evaluation
```

`core` depends on no other workspace crate. `core` and `bot` receive randomness and time from outside, so tests are repeatable.

## Game data

A match is an immutable list of events. Game state and statistics can always be recomputed from it.

- Events: match started, visit recorded, visit voided, match ended.
- Every event has an ID, match ID, sequence number, timestamp and format version.
- A correction deletes nothing. It adds an event that voids the visit.
- A visit stores the player, points, number of darts thrown and a bust flag. Optional: individual darts, darts at double and input source (voice, keyboard, bot).
- Store an unknown value as unknown, never as zero.

## Rules

First version: 501, 301 and 701, straight in, double out, legs and optional sets. Cricket comes later.

- A visit is at most three darts. The starting player alternates each leg.
- A leg ends on exactly zero, and the last dart must be a double. The inner bull (50) counts as a double.
- A visit is a bust if it would leave less than 0, exactly 1, or 0 without a double. The score returns to its value before the visit.
- A three-dart total is 0 to 180, except these impossible totals: 163, 166, 169, 172, 173, 175, 176, 178, 179.
- No checkout exists above 170, or for 159, 162, 163, 165, 166, 168, 169.
- Verify both lists in tests by enumerating all combinations.
- When a checkout exists, suggest a route that fits the darts left in the visit.

The player enters either a visit total or individual darts. In total mode, ask after the visit only for what cannot be inferred:

- on a checkout: which dart finished the leg,
- if at least one dart could have been thrown at a double: how many were.

Double prompts can be turned off. Checkout percentage then shows "—".

## Voice input

Hide recognition behind a `SpeechRecognizer` trait so Vosk can be replaced.

- The grammar contains only phrases valid in the current game state, plus `[unk]` for other speech.
- Totals 0–180 in common spoken forms: "one hundred and forty", "one hundred forty", "one forty", "ton forty". Also "ton", "ton eighty" and "no score".
- Commands: "undo", "bust", "yes", "no", "remaining", "pause", "resume".
- Individual darts: "treble twenty" and "triple twenty", "double sixteen", "single five", "bull", "outer bull", "miss".
- "Bull" means 50 and "outer bull" means 25.
- At startup, check that the model knows every word. Report missing words and use a synonym. Never let a command fail silently.
- Accept only a complete utterance that matches a phrase. Never score a number picked out of conversation.
- Do not record an impossible total or one that contradicts the game state. Say why.
- When recognition is confident, record the score and read it back. When it is not, ask "Sixty?" and wait for yes or no. Set the threshold from measured data.
- Treat -teen/-ty pairs as high risk: 13/30, 14/40 and so on up to 19/90, and the same pairs above 100. Require higher confidence for them, otherwise ask. The user is a native Czech speaker, so measure these pairs separately.
- "Undo" voids the last human visit and any bot visits after it.
- Discard recognized speech while the caller is talking and briefly afterwards.
- The microphone can be selected and muted. Always show its state: listening, caller speaking, muted, error.
- Everything also works from the keyboard. A microphone failure must not interrupt a match.

## Caller (the app's voice)

The caller's voice is configurable. The set of phrases is finite, so the app plays pre-generated files and does no speech synthesis at runtime.

A voice pack is a folder in `$XDG_DATA_HOME/<app>/voices/<id>/`:

```
pack.toml            name, language, author, license, version
score/0.wav … 180.wav
remaining/2.wav … 170.wav
event/bust.wav, leg.wav, set.wav, match.wav, undo.wav, repeat.wav, …
```

- A new pack appears in settings without recompiling. Users can also record their own voice.
- If a file is missing, use the default pack. If it is missing there too, show the text and continue.
- `xtask` generates a pack from any Piper voice. Piper is a development tool, not an app dependency.
- Ship at least two English voices, preferably one male and one female, with British English as the default. Check each voice's license first.
- 180 can have its own celebratory call.

Settings: voice with a preview, volume, mute, and what is announced: score, remaining (always / only when a checkout exists / never), busts and leg wins, bot visits.

## Statistics

These definitions are binding.

| Statistic | Calculation |
|---|---|
| 3-dart average | valid points / darts thrown × 3; a bust scores 0 and counts as 3 darts |
| First 9 average | the same, using only the first 9 darts of each leg; a shorter leg counts in full |
| Checkout % | doubles hit to win legs / darts thrown at a double |
| Highest checkout | highest remaining score finished in one visit |
| 100+ checkouts | number of checkouts of 100 or more |
| 180s | count |
| 140+, 100+, 60+ | visits of 140–179, 100–139, 60–99; the bands do not overlap |
| Best leg | fewest darts in a won leg |
| Darts per leg | average over won legs |
| Legs and matches | wins, losses, win % |
| Breaks | legs won when the opponent started; two-player games only |
| Busts | count and share of visits |

Only with individual dart entry: treble hit rate, most-hit segments, success rate per double and a hit map by segment.

Later, for Cricket: MPR = marks / darts thrown × 3.

Where they appear:

- during play: match average, leg average, last visit, darts thrown,
- after a match: player comparison and leg-by-leg progress,
- player profile: average, first 9 and checkout % over time, personal bests,
- filters: period, game type, human or bot opponent,
- CSV export.

Show counts beside percentages, for example "33% (4/12)". Compute averages from raw totals, never as an average of averages. Keep bot statistics separate from human ones.

## Bots

No machine learning. A bot picks a target on the board, adds a random offset from a 2D normal distribution, and the landing point decides the segment.

- Segment order, clockwise from the top: 20, 1, 18, 4, 13, 6, 10, 15, 2, 17, 3, 19, 7, 16, 8, 11, 14, 9, 12, 5.
- Dimensions in mm from the center: inner bull 6.35; outer bull 15.9; treble 99–107; double 162–170.
- Levels by 3-dart average: 30, 45, 60, 75, 90, 100.
- Find each level's spread by simulating at least 10,000 legs of 501, within ±2 of the target average. Store the results as constants and include the calibration tool.
- Weaker bots also choose worse checkout routes. A bot never cheats based on the state of the match.
- Bot throwing speed is adjustable.

## Visual design

A modern, calm app that is readable from the oche (2.37 m). Not an admin panel full of tables.

- Game screen: the current player's remaining score dominates, at least a quarter of the window height. The opponent's score comes second, then the checkout suggestion. Everything else is subdued.
- Whose turn it is must be obvious at a glance, and not by color alone.
- Dark and light mode, one accent color, tabular figures.
- Keep colors, type sizes and spacing as tokens in one file.
- Animate only score changes and player changes, up to 200 ms, with an option to turn it off.
- Works tiled from 800 × 600 up to full-screen 4K.
- Handle empty states, long names and a missing microphone.
- Screens: home, new match, game, summary, statistics, players, settings.
- Follow the Slint license: under the Royalty-free license, show `AboutSlint` in the About dialog.

After a visual change, run the app, take a screenshot and check it.

## Milestones

1. **Voice test.** A terminal program plus a tool to record and evaluate samples. Stop and ask the user for about 200 utterances recorded from the oche, some with music and conversation. Include plenty of -teen/-ty pairs.
   *Done when:* at least 97% of totals are correct, at most 1% are recorded wrongly, and the response comes within 1 s of the end of speech. If the small Vosk model falls short, test a larger one that supports a restricted grammar, then Parakeet TDT 0.6B v3, and show the results.
2. **Core.** X01 rules, events, corrections, checkouts, statistics.
   *Done when:* tests cover busts, 1 remaining, a bull finish, undo across the end of a leg and alternating starts. Replaying events always gives the same state.
3. **Playable version.** UI, storage, local play for 1–8 players, keyboard input.
   *Done when:* a full match can be played without voice and resumed after a crash.
4. **Voice and caller.** Voice integration, voice packs, settings.
   *Done when:* a leg can be played without touching the keyboard, and the app does not react to its own voice.
5. **Statistics.** Screens, filters, export.
   *Done when:* every statistic has a test with a hand-calculated example.
6. **Bots.**
   *Done when:* every level is within its average tolerance.
7. **Cricket.**
8. **Online.** Submit a design for approval first. The server validates events with `core` and decides their order. After a dropped connection, the client requests the events it missed.

## Out of scope

Camera-based dart detection, a mobile version, accounts before the online milestone, cloud speech recognition, telemetry.
