# Rusty Darts: UI/UX guideline

This file is binding for everything the user sees and hears. Game rules, data and voice recognition are defined in `AGENTS.md`.

## The idea

Blue-grey steel with one warm accent: rust. The steel is the calm surface; rust is the brand and marks what matters now: who is throwing, the current tab, a won leg.

The game screen comes in **styles** (Settings › Appearance › Game screen style). The default, **Cards**, shows each player as a clearly delimited card; the thrower's card is framed in rust. **Scoreboard** is a board of large numbers with a rust underline under the thrower. **Rust (classic)** is the original idea: players start a leg as clean steel and rust their way down to zero, the rust climbing each panel as its score falls. More styles can be added (see "Game screen styles").

Everything else stays quiet: flat surfaces, plain type, few controls.

The name is about metal and about being out of practice. Do not use Rust language logos, gears or crabs. No pub clichés either: no wood, chalk, beer or neon.

## Principles

1. **Two distances.** During play, the user stands 2.37 m away with darts in hand. In menus, they sit at a keyboard. Design the game screen for the first and the other screens for the second.
2. **One question at a time.** The game screen answers: whose turn, how many left, what to aim at. Everything else waits.
3. **Always show what was heard.** Voice input is only trustworthy when the user sees the result and knows how to undo it.
4. **Rust is the accent.** Use `accent` (the rust edge) for one thing at a time: the thrower's frame, tag or underline, the current tab, the brand. Never for errors or decoration. A score-driven rust fill appears only in the Rust (classic) style, and only for points scored in a leg. (Changed with the user: the score-driven fill did not look good, so it is no longer the default.)
5. **Hands are optional.** A match can be played from start to finish without touching the computer.

## Color

Define these as tokens in `theme.slint`. No raw color values elsewhere.

| Token | Dark | Light | Use |
|---|---|---|---|
| `steel` | `#1B2E35` | `#DCE3E2` | app background, bare player panel |
| `plate` | `#25404A` | `#C9D3D2` | raised surfaces, inputs, selected rows |
| `text` | `#EFE6D8` | `#14252A` | text, numerals, primary button fill |
| `text-muted` | `#A9BABC` | `#43575C` | secondary text on `steel` and `plate` |
| `rust` | `#9C3D1A` | `#DF915C` | rust level fill |
| `rust-edge` | `#E8834A` | `#A8431D` | the thin edge on top of the fill |
| `verdigris` | `#6CC2AC` | `#1C6354` | microphone listening, confirmed, selected |
| `alarm` | `#FFB3A7` | `#96201B` | errors and busts, always with an icon or word |
| `accent` | = `rust-edge` | = `rust-edge` | the brand accent: thrower's frame, tag and underline, current tab (graphics) |
| `on-accent` | = `steel` | = `steel` | text on an `accent` fill (the “Throwing” tag), 5:1 in both themes |
| `slate` | `#122127` | `#B7C4C3` | the board behind the Scoreboard style's cells |
| `card-line` | `text` at 12% | `text` at 12% | hairline around a card that is not throwing |
| `card-idle` | `plate`/`steel` mix | `plate`/`steel` mix | a card that is not throwing sinks back a little |

- `text` is readable on both `steel` and `rust`, so numerals keep one color while the rust passes behind them. All text pairs above reach at least 4.5:1.
- Never put `text-muted`, `verdigris` or `alarm` on `rust`. Use `text` there.
- `rust-edge` is for graphics only, not text.
- Primary buttons: `text` fill with a `steel` label. Secondary buttons: `plate` fill with a `text` label.
- Follow the system theme by default, with a manual override.

## Type

One family in two widths, bundled with the app as static font files. Check that the license (expected: SIL OFL) covers bundling and list it in `THIRD_PARTY.md`.

- **Sofia Sans Extra Condensed**, ExtraBold: scores, checkout routes, large player names.
- **Sofia Sans**, Regular and SemiBold: everything else.

The condensed width lets three digits fill a panel at great height. Draw each score digit in its own fixed-width cell so the number does not shift when it changes.

Sizes on the game screen follow the window height. They must stay readable from the oche:

| Role | Font size |
|---|---|
| Active player's remaining score | 40–48% of window height, limited by panel width |
| Opponent's remaining score | 18–22% |
| Checkout route | 9–11% |
| Heard phrase, player name | 6–7% |
| Averages, last visit | at least 5% |

Anything smaller on the game screen is for keyboard use only, such as shortcuts.

Other screens use fixed sizes: 14, 16, 20, 28 and 44 px, with 16 px for body text. Use sentence case. No all-caps labels.

## Layout and shape

- Spacing steps: 4, 8, 12, 20, 32, 52 px.
- Player panels follow the game screen style: Cards have a gutter (1.8% of the window height, 8–32 px) around and between them and a radius of 2% (10–36 px); the Scoreboard a thin gutter (3–12 px) and 3 px corners; Rust (classic) runs edge to edge with square corners. No shadows in any style.
- Buttons and inputs have a 4 px radius. Dialogs have square corners.
- Separate content with space or a change of surface, not with boxes around everything.
- Left-align text and right-align numbers in tables.
- Panels stay flat. Do not use rust photos, scratches, gradients or glass effects.

The top of the rust fill has an uneven, eaten edge, like corrosion spreading. It is not a wave and does not move by itself. Generate it as a path from a fixed seed per leg, 2–4% of panel height, with a thin `rust-edge` line.

## Game screen

Two players:

```
┌──────────────────────────────────────────┬──────────────────┐
│   Jiří    legs 2                         │   Honed    legs  │
│                                          │                  │
│▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│                  │
│▒▒▒▒▒▒▒▒▒▒▒▒▒ 1 2 7   (huge) ▒▒▒▒▒▒▒▒▒▒▒▒▒│       284        │
│▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│
│▒▒ T19  T18  D8 ▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│
│▒▒ last 60    average 58.4 ▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒│▒▒ last 85 ▒▒▒▒▒▒▒│
├──────────────────────────────────────────┴──────────────────┤
│  ● Listening     Heard “sixty”     Say “undo”               │
└─────────────────────────────────────────────────────────────┘
```

(Shaded areas are rust. The diagram shows position, not exact fill height.)

- The diagram shows the classic style. In Cards and Scoreboard the panels are cards with gaps; positions and sizes are the same.
- Rust height (classic style only) = (starting score − remaining) / starting score.
- The active player's panel is about 70% of the width. On a change of turn, the widths swap. Players keep their side.
- The active player is shown by panel width, score size and the checkout route, so color is never the only cue. Cards and Scoreboard add a rust frame (Cards) or bar across the top (Scoreboard) and a “Throwing” tag with an arrow before the name; the tag stays until the turn swaps and goes at the middle of the swap.
- Show the checkout route only when one exists. The next dart is full strength; later darts are at 70% opacity. Without a route, leave the space empty.
- Averages are quiet. Extra statistics open with `S` and close by themselves on the next visit.
- **Panel statistics are configurable** in Settings › Game: choose which quiet figures each panel shows, for example match average, leg average, first 9, last visit, darts thrown in the leg, visit (round) number, checkout %. Default: last visit, match average, darts thrown. They stay at the quiet size and are dropped first in narrow windows.

### Game screen styles

Settings › Appearance › “Game screen style”, saved as `appearance.game_style` (`cards`, `scoreboard`, `rust`; an unknown value falls back to Cards). Each choice shows a miniature of the style. The game is the same in every style: sizes, the counting score, the sequence of a visit and its moments, input, the keypad, the menu, questions, the voice strip and bot darts. Only the surfaces and the turn and moment decorations differ.

| | Cards (default) | Scoreboard | Rust (classic) |
|---|---|---|---|
| Behind the players | `steel` | `slate` | `steel` |
| A player | a `plate` card; not throwing: `card-idle` with a `card-line` hairline | a `steel` cell; the name row on a `plate` band | a `steel` panel, edge to edge |
| Thrower | `accent` frame (8.5% of the name size, 3–10 px) and a pill “▶ Throwing” tag | `accent` bar across the top, a square “▶ Throwing” tag and a rust underline under the score (the eaten edge as a stroke) | a `text` bar across the top |
| Extra | — | this leg's last five visits as small plates beside the figures, newest on the right (“B” in `alarm` for a bust) | the rust level |
| 180 | the frame flares and an `accent` ring bursts out from the middle with the number | the bar flares, the same ring | as before |
| Bust | shake and the word; the card tints towards `alarm` and its frame turns `alarm` while the word shows | the same with the bar | the rust jumps and falls back |
| Leg won | the card turns to `rust` with the words and the flakes, and lets go with them | the same | rust fills the panel |

How it is built: `GameStyle` in `types.slint`, the style tokens in `ui/styles.slint` (`GameStyles`: backdrop, surface, gutter, radius, frame, and which decorations a style has), read by `PlayerPanel` and `GameScreen` in `game.slint`. A new style is a value in `GameStyle` and `prefs::GameStyle`, its name and line in `strings.slint`, its tokens in `styles.slint` and, only if it needs one, a decoration of its own in `PlayerPanel`.

### Bot turns

A bot throws by itself, dart by dart, once the visit before it has played its sequence and the panels have swapped (`Theme.turn-shown-ms`). The strip says “Honed · 90 to throw”, then each dart as it lands: “Honed · 90: T20 · S20”. On the bot's panel the darts take the checkout route's place, all at full strength, in the route notation (`T20`, `S20`, `D16`, `25`, `BULL`, `MISS`; singles keep their `S` so a dart never reads as a score). One interval after the last dart the visit is recorded like any other and plays the same sequence; the strip says “Honed · 90 scored 140 · T20 · T20 · S20” with the undo hint, and the caller announces it if “Bot visits” is on.

The time per dart is Settings › Game › “Bot throwing speed”: slow 1.1 s, normal 0.7 s (default), fast 0.35 s, instant (the whole visit at once). The tokens are `Theme.bot-dart-ms`.

Humans can always act. `U` or “undo” during a bot's turn cancels the throw and voids the last human visit (and any bot visits after it). The in-game menu, a question, leaving the game or the summary pause the bot; when nothing stops it any more it starts its visit again from the first dart, with the same darts. A score typed or said during a bot's turn is not recorded: the strip says “Honed · 90 is throwing. Press U to undo your last visit.” A match resumed on a bot's turn: the bot simply throws.

### On-screen keypad

For mouse or touch, and keyboards whose number keys do not send digits, a numeric keypad slides in from the right edge of the game screen: 0–9, delete, Enter, Bust and Undo, with large keys. A tab on the edge or the `K` key opens it; it slides back after a visit is recorded unless pinned. It never covers the active player's remaining score: the panels make room while it is open.

### In-game menu

A small menu for what is not needed between darts. It opens from the menu tab in the voice strip (three bars and “Tab”), from `Tab`, or from `Esc` when nothing else is open. It is a compact sheet above the strip on the side away from the active score (over the other player's panel in a two-player match), as narrow as that panel allows, 280–360 px. Clicking outside it closes it.

- **Figures under each score:** the same seven switches as Settings › Game, applied at once and saved to the same setting, so both places stay in sync.
- **On-screen keypad** (`K`) and **Keep the keypad open** (pin).
- **Shortcuts** (`?`).
- **Save and leave:** the match stays unfinished and is listed on the home screen.
- **End match now:** asks in place (“End the match now? Legs played so far count. Nobody wins.”, with “End match” and “Keep playing”; the rest of the menu hides while asking). Ending appends a stopped end to the match and opens the summary, titled “Match ended early” with the leg it stopped in. Won legs count; the unfinished leg's visits count toward averages; there is no winner.

Every row works with one click. From the keyboard: arrows move, `Home`/`End` jump, `Enter` or `Space` picks, `Esc` closes (or backs out of the question), `Tab` closes. Typing a digit closes the menu and starts the score, so input is never blocked.

Other player counts:

- **One player:** a single full-width panel.
- **Three to eight:** the active player's panel on the left at 65%; the others in a column on the right in throwing order, each row with its own rust level.

In narrow windows (portrait or under 800 px wide), stack the active panel above the others. Drop content in this order: averages, last visit, legs. Never drop the remaining score, turn, checkout route or microphone state.

## Voice strip

The strip at the bottom has a fixed height, so the layout never jumps. On the left is the microphone control: an icon and a word, never colour alone. Clicking it, or `M`, mutes and unmutes; after an error it tries again. The rest of the strip says what was entered or heard; when there is nothing to say, it says what the microphone state means. A long message gets smaller type (down to a floor) rather than being cut.

Microphone states:

| State | Icon and word | Message when idle |
|---|---|---|
| Starting | hollow dot, “Starting” | “Starting voice input. Type scores meanwhile.” |
| Listening | `verdigris` dot that reacts to microphone volume, “Listening” | “Say a score, or type it and press Enter” |
| Caller speaking | hollow `verdigris` dot, “Caller speaking”, from the moment playback starts until it ends and for 0.4 s after; what the microphone hears is ignored | as Listening |
| Muted | hollow dot struck through, “Muted”; the microphone is closed | “Microphone muted. Press M to turn it on.” |
| Paused | two bars, “Paused”; only “resume” is listened for | “Voice paused. Say “resume” to go on.” |
| No microphone | `alarm` “!”, “No microphone” | “No microphone found. Type scores, or choose one in settings.” |
| Microphone lost | `alarm` “!”, “Microphone lost” | “The microphone stopped. Trying again; type scores meanwhile.” |
| No model / library, or it failed to load | `alarm` “!”, “Voice off” or “Voice error” | “No speech model found. Type scores, or see Settings › Voice.” (and the like) |

The microphone is open only on the game screen, the match summary (for “undo”) and in Settings (for the voice test). A missing or failed microphone is tried again every 2 s; keyboard play never stops.

Messages:

| Event | Shows |
|---|---|
| Heard and recorded | “140 · heard “one hundred and forty”” with “Say “undo” or press U” |
| Not possible | “179 can't be scored with three darts. Say it again.”; “140 is not possible now: 120 left. Say it again.”; “159 has no checkout. Say the score again.” |
| Unsure | the question takes over the active panel (below); the strip says “Say yes or no, or press 1 or 2” |
| No, or no answer in 8 s | “Nothing recorded. Say the score again.” / “No answer, so nothing was recorded. Say the score again.” |
| “Remaining” | “Jiří: 120 left” |
| Question after a visit | “Heard “fifty six”. Say or press the number.” |
| “Pause” / “resume” | “Voice paused. Say “resume” to go on.” / “Listening again” |

Ignored background talk shows nothing, and so does speech that overlapped the caller.

**The caller and the strip.** The call for a visit starts the moment the visit is recorded, together with the score's motion; it does not wait for animations. A new call cuts off the one still playing, so calls never lag behind the game. “You require N” is for the player who throws next, never the one who just threw, and it follows the visit's call after a pause of about 0.7 s, like a caller turning to the next player; the remaining setting (always / when a checkout exists / never) applies to that player's score. When the caller cannot play a phrase (no recording in the chosen or the default voice, or no sound device), the strip adds it as text after the message: “Caller: “60, You require 141””. A muted caller says and shows nothing. Answers to the player (“Sixty?”, “14? 40?”, “remaining”, “undo”, “pause”, “resume”) are always said; the announce settings only choose what is said after a visit.

**Unsure:** the active panel shows “Did you say” and the guess at score size with a question mark, `45?`, and below it “Yes” (`1`) and “No” (`2`). `Y`/`Enter` and `N` work too. For easily confused numbers whose partner is also possible now, show both: “14 or 40?” with buttons “14” (`1`), “40” (`2`) and “Neither” (`Esc`). The user can say “yes”, “no” or the number. The score does not change until they answer; any other key closes the question and works as usual.

**After a checkout:** ask “Which dart finished it?” with three large choices, 1, 2 and 3. Ask about darts at a double in the same way, but only when Settings › Game › “Ask about darts at a double” is on; it is off by default (decided with the user: the question after almost every visit on a finish was tiring). With it off, checkout % shows “—” and the statistics show checkout chances taken instead; the panel's checkout figure shows the chances taken (legs won / visits that started on a finish). Spoken answers work too: “one/two/three” or “first/second/third” for the dart, “zero/none/one…” for darts at a double. “Undo” during a question forgets the visit, like `Esc`.

## Motion

Motion shows what changed in the game, and it should feel playful: springy, alive, a little physical, like metal reacting. It stays on the game's events. Nothing moves while the user is aiming, except the microphone dot.

One visit plays one sequence, one step after another: the visit is recorded, the active panel counts down and its rust rises and settles, any moment (180, bust, won leg) plays and exits, and only then the panels swap. The swap delay is worked out per visit from what actually plays (`Theme.sequence-ms` and `Theme.swap-delay-ms` in `theme.slint`); Rust's timers read the same tokens, so they cannot drift apart. Every moment has an exit, not just an entrance.

| Event | Motion |
|---|---|
| Score recorded | the remaining score counts down from the old value to the new one, 420 ms, fast at first and slowing into place; the rust rises with it and settles with a small overshoot |
| Turn change | after a beat of 100 ms once the visit's sequence is over, the panel widths swap with a soft spring, 260 ms; the new active score grows into place |
| Bust | the panel shakes briefly, the rust jumps to the top and falls back (650 ms; Cards and Scoreboard: the card tints towards `alarm` and its frame or bar turns `alarm` instead); the word “Bust” drops in, holds and fades out by 900 ms |
| Undo | the number counts back up and the rust falls back, 220 ms; the turn swaps back at once |
| 180 | (Cards and Scoreboard: the frame or bar flares and an `accent` ring bursts out from the middle, 40–660 ms.) “180” bursts in edge to edge with a bounce and holds; from 900 ms it shrinks towards the score's place and fades out completely (240 ms); only then the score fades in, counts down and the rust rises, done at 1560 ms. The two numbers never overlap |
| Leg won | rust fills the panel (in Cards and Scoreboard: the card turns to rust) and the words drop in; small rust flakes fall off as it holds; at 1220 ms the words fade (250 ms), the rust falls away to bare steel (450 ms) and, once the words have gone, the new leg's scores fade in. The other panels keep the last leg's score and rust until then, and clear with it |
| Match won | as a won leg; the words stay until the summary opens at 2400 ms |
| Typed or tapped digit | the digit pops into the voice strip |

Turn change, ms from recording (start → end of the swap): ordinary visit 520 → 780; bust 1000 → 1260; 180 1660 → 1920; won leg 1770 → 2030.

The final number is always readable within the animation time; the counting never delays recording. Input is never blocked by an animation: a visit typed during another visit's sequence is recorded at once, the pending sequence jumps to its end state (its words go, a held count shows its final value, a won leg's rust lets go) and the new visit plays. With reduced motion on, every change is instant, the turn swaps at once, and a moment's words remain for 1.5 s.

## Other screens

**Home.** Built around the **main profile**: the player who owns this copy of the app, saved as the setting `profile.main` (the player ID as a 32-digit hex string, as everywhere else; the first-run wizard sets it too). Top to bottom:

- The wordmark (`wordmark-dark.svg` in the dark theme, `wordmark-light.svg` in the light one), with quiet Statistics, Players, Settings and Quit on the right. Quit closes the app at once: every visit is already saved.
- **The profile card** on `plate`: the name (28 px, elided), then the 3-dart average over the last 30 days in the score face with “N matches” below (“No matches in the last 30 days”, average “—”), the form of the last five results against others as letters on plates (a win “W” filled in `text`, a loss “L” outlined, oldest first; stopped and solo matches are left out; “No results yet”), and the best checkout of all time (“—” when none).
- **No main profile:** in the card's place a calm outlined plate asks “Who are you?” with “Pick your player, and Home shows your average, form and best checkout.”, the human players as buttons, and “Or add yourself:” with a name field and “That's me”. Picking or adding sets the main profile; it can be changed later on Players (“Set as main profile”; the main profile's row says “Main profile”).
- **Actions:** one large primary “Play again” with the last setup (“New match” when there is none), “New match”, and with a main profile “Quick game vs Loose · 60” with the bot's badge: 501 against the bot level nearest the profile's average (the last 30 days, else all time; Stiff · 45 without an average; a tie goes to the weaker bot), in the last setup's legs and sets. The last setup's line is below.
- **Unfinished matches** as before: each row shows the game and players (“501 · Jiří vs Honza”), where it stands (“Leg 2 · 141 – 256 · legs 1–0”) and when it was last played, with “Continue” and a quiet “Discard”. Discard asks in the row (“End this match? It stays in your history as stopped.” with “End match” and “Keep”) and then ends the match as stopped; nothing is deleted. More than three rows scroll inside the list. With none, the list and its title are not shown. Keyboard focus starts on the first “Continue”, else on the primary action.
- **Recent matches**, finished ones, newest first.
- **Update notice** (only on Home, never during a match): one slim outlined card under the profile card, see “Updates”.

**Updates.** The check itself is in `AGENTS.md`. What the user sees:

- **Available:** “Version 0.2.0 is available” with “Updates come from the project's GitHub releases.” and Update, What's new, Later. “Later” hides that version for 7 days (and for the rest of the run).
- **Update** downloads with a thin progress bar (`text` on `plate`) and “17.3 of 41.8 MB”, with Cancel; then “Checking the download's signature”. When the app cannot install it itself (a read-only folder, a portable copy, no signed file), Update opens the release page in the browser and the card says why.
- **Ready:** “Version 0.2.0 is ready”, “Rusty Darts closes and opens again in the new version.” and “Restart to update”.
- **Failed:** the card's outline and title turn `alarm` (“The update did not work” and the reason), with Try again, Release page and Later. A failed *check* shows only in Settings.
- **What's new:** the release notes as plain text (headings without `#`, bullets as “•”, no link targets) in a square dialog over Home; Esc, Close or a click outside closes it.

**First-run setup.** Full window, one step per page: the wordmark, “Step 2 of 6 · Game screen” over six short bars (the current one `accent`, done ones `text-muted`), “Skip setup” on the right; Back and a primary Next at the bottom. Enter is Next, Esc is Back. Every choice is saved at once; skipping keeps the defaults.

1. **Welcome:** the app icon, “Welcome to Rusty Darts”, one sentence, a name field (Next makes it the main profile) and the existing human players as buttons (picking one sets it and moves on).
2. **Game screen:** the three style choices with the Appearance miniatures (Cards preselected) and the theme.
3. **Speech model:** a table of name and “best for” line, size, right, wrong, asks back and reaction time (p95), from the same measurements as Settings › Voice. Bundled models say “Included”; others have Download (progress, Cancel, resume) and, when a download stops, “Download stopped” in `alarm` with the reason and Try again. The user can go on while it runs; a finished download becomes the model in use.
4. **Caller:** the installed voices with Play sample, and the volume.
5. **Microphone:** the device list as in Settings › Voice, a level meter in `verdigris`, and “Stand at the line and say “sixty””: what was heard and its confidence; success is a `verdigris` outline and “✓ That works.”, anything else (or 10 s of nothing) “Not quite.” with three tips. “Use keyboard only” mutes the microphone. Without a microphone: “No microphone found” and the user goes on.
6. **Done:** what was chosen, “Start playing” (Home) and the quick game.

It opens by itself only on a first start: no main profile and the setting `wizard.done` never written. Opening writes `false`, so a quit part-way shows it again; finishing or skipping writes `true`. Settings › About has “Run setup again”.

**Statistics** opens on the main profile until another player is picked.

**New match.** One screen, not a wizard. Players, game, legs, start. Remember the last choices. Everything beyond that sits under “More options”.

Bots are named by condition, with their average always visible:

| Average | 30 | 45 | 60 | 75 | 90 | 100 |
|---|---|---|---|---|---|---|
| Name | Seized | Stiff | Loose | Oiled | Honed | Mirror |

As built: below the human players and “Add player”, “Bots” with “Add a bot to play against. The number is its 3-dart average.”, then the six levels in two rows of three, weakest first. Each is a plate-outlined choice with its badge (40 px) and the condition over “avg 60” and the same order badge as a player row; picking one adds it to the throwing order, picking it again takes it out. Any mix of humans and bots from 1 to 8 players works, bots only too (a demo). One bot player is kept per level and reused, saved under “Loose · 60”, so its average shows wherever its name does (panels, strip, summary, statistics). Bots never appear on the Players screen.

**Match summary.** The winner and result, then a player comparison: legs, average, first 9, checkout %, highest checkout, 180s, 140+, 100+ and best leg, players as columns with numbers right-aligned. Below it, a leg-by-leg chart: per leg the number, the winner, the winner's darts and the checkout, then one row per player with a bar for their leg average, measured against the best leg average of the match, and the number at its end. The leg winner's bar is `text`, the others `text-muted`. Actions: “Play again” and “Done”.

**Statistics.** Start with one answer: is the user improving? Show the 3-dart average over time as a large line chart, with the change against the previous period in words. Then checkout %, scoring bands and personal bests. Filters stay on one row.

- Charts use `text` for the selected player and `text-muted` for comparisons. Label lines directly instead of using a legend.
- The dartboard hit map is drawn as a real board. Darker means more hits, with exact numbers on selection.
- Show “—” with a reason when data is missing: “Turn on double tracking to see this.”

As built, top to bottom:

- **Player:** a row of humans (archived ones included: their statistics stay), the chosen one in `verdigris`; long names elide at 260 px and the row scrolls sideways. Bots that have played follow in their own row labelled “Bots”, so their numbers never mix with a human's.
- **Filters:** period (7 days, 30 days, 90 days, year, all time; default 30 days), game (any, 301, 501, 701) and opponents (anyone, humans, bots, alone). One row of compact buttons from 1100 px; below that the period gets its own row. A match counts once it is closed or won; one still being played does not.
- **Headline:** the 3-dart average at 96 px in the score face, “3-dart average” and the number of matches beside it, then the change in words against the period of the same length just before (“Up 2.4 on the previous 30 days”, “Down …”, “The same as …”, or “Nothing to compare with in the period before.”).
- **Chart:** a switch for average, first 9 and checkout %. One `text-muted` dot per match, oldest left, evenly spaced; a 3 px `text` line for the last five matches together (from summed raw totals), labelled at its end with its value. Guides at round values, the first and last dates below. With fewer than two matches with a value: a plate with “One match so far. Play another to see a trend.” (or, for checkout %, how to turn on double tracking). Where checkout % is unknown for a stretch the line breaks.
- **Figures:** four equal columns of value (28 px, 20 px under 1000 px) over label: first 9, checkout % (with “from 8 of 10 legs” when not every leg is known, “Turn on double tracking to see this.” when none is, “No dart at a double yet.”), matches won (“53% (42/79)”, with “8 stopped”), legs won. Then **Scoring** (180s, 140+, 100+, 60+), **Legs and finishing** (highest checkout, 100+ checkouts, best leg, darts per leg; busts, breaks, checkout chances taken), **Personal bests** (best match average, best leg, highest checkout, most 180s in a match, each with its date, or “Not yet”). Counts always stand beside percentages; unknown is “—”.
- **Dart by dart**, only when darts were entered one by one: the board (360 px at most), fields from `plate` towards `text` by hits (a single's hits are split over its two fields), numbers around it; beside it trebles hit with misses, the five most-hit segments with exact counts per ring, and the six most-tried doubles with their success.
- **Export:** “Add a row per leg” and “Export CSV”. The file goes to the documents folder (`XDG_DOCUMENTS_DIR`, else `~/Documents`, else home) as `rusty-darts-<name>-<date>.csv`, never overwriting (“ (2)” is added); the line below says “Saved to …” or, in `alarm`, why it failed. No file dialog: it would need a heavy dependency.
- **Empty states:** no players: “No players yet. Add players and play a match, and your statistics show up here.” with “New match”; no match at all: “No matches yet. Play one and your average shows up here.”; nothing in the filters: “No matches for these filters. Try a longer period or any game.”

**Players.** Add, rename and archive players (archived ones stay in statistics). Each row also has a quiet “Export profile”: it writes `<name>-<date>.dartsprofile.json` (never overwriting) to the documents folder, the same one the CSV export uses, and the line under the list says “Saved Jiří's profile to …”. Below the list, “Import profile…” opens a plate in place: a short note on what a profile is, the profile files found in that folder (newest first, at most eight, each with its date and a primary “Import”), and a field for the path of any other file with “Import” and “Cancel”. After an import the plate closes and the line says what happened: “Imported: 2 players added, 0 already here; 20 matches added.”, plus ““Jiří” was taken, so the new player is “Jiří (2)”.” when a name was in use, or “Everything in that profile is already here. Nothing changed.” A file that cannot be imported changes nothing and says why in `alarm`: not a profile, made by a newer version (update the app), damaged, or a match stored here with different visits.

Bots that have played are listed on Statistics with their badge (40 px). Badges never appear on the game screen.

**Settings › Game** also has “Bot throwing speed” (slow / normal / fast / instant) with “How long a bot takes for each dart. Instant records its whole visit at once.”

**Settings.** Tabs: Game, Voice, Caller, Appearance, About. Changes apply at once, with no save button. The tab row is one keyboard stop: ←/→ (and Home/End) switch tabs, Tab moves into the page; the first click on a tab works. The current tab has a 4 px `accent` bar under it and semibold text, not colour alone. Keyboard focus starts on the tab row; the open tab is kept while the app runs.

- **Game:** darts-at-double questions, bot throwing speed, figures under each score.
- **Appearance:** theme (system, dark, light), window (Window, Maximized, Full screen; applied at start and at once; in a match F toggles full screen for the moment), game screen style (three choices, each with a miniature, its name and one line), reduced motion.
- **About:** the wordmark, version, a line on privacy, **Updates** (“Check for updates automatically”, “Check for updates” and a status line: checking, up to date, version available, or the failure in `alarm`), **First-run setup** with “Run setup again”, a licence summary of `THIRD_PARTY.md` (fonts, Slint, Vosk, the caller voices, rodio), who made the logo and badges, and `AboutSlint` as the Slint Royalty-free license requires. It replaces the old About dialog.

- **Voice:** the microphone state as in the strip, with the device in use, the technical reason after an error and “Try again”. “Mute the microphone”. A live **Test**: say a score or command and see “Heard “ton forty” (confidence 93%) after 640 ms” and what it would do in a match; nothing is recorded. **Microphone:** “System default (…)” first, then real input devices (ALSA plugin entries such as rate converters, JACK, OSS, up/downmix and the null device are left out); a chosen device that is not connected stays listed as “not connected”. **Speech model:** the same table as first-run setup (measured figures, “best for” line, Included/Installed, Download with progress, Cancel, resume and Try again), so larger models can be added at any time. Below, whether the model knows every word the app listens for, or which words are missing and what is said instead.
- **Caller:** **Voice:** every installed voice pack (found in the user's voices folder each time Settings opens, so a new pack appears without a restart), each with its name, description and license, “N recordings missing; the default voice fills in” for an incomplete pack, and its own “Play sample” (plays even when the caller is muted). A chosen pack that is no longer installed shows the default (Cori, British English) as chosen. Below the list, in `alarm`: “The caller cannot play sound (…). Calls are shown as text.” and “Voices that could not be read: …”. **Volume** 25 / 50 / 75 / 100% (default 75%). “Mute the caller”. **What the caller says:** scores, remaining score (always / when a checkout exists (default) / never), busts and won legs, bot visits.

## Keyboard

| Key | Action |
|---|---|
| `0`–`9`, `Enter` | type and record a total |
| `Backspace` | delete a digit |
| `U` | undo the last visit |
| `B` | bust |
| `M` | mute or unmute the microphone (after an error: try again) |
| `1`/`2`, `Y`/`N` | answer “Sixty?” |
| `S` | match statistics |
| `F` | full screen |
| `K` | show or hide the on-screen keypad |
| `?` | show all shortcuts |
| `Tab` | open or close the in-game menu |
| `Esc` | close or go back; on the game screen with nothing open, open the in-game menu |

Number pad keys work with Num Lock off too: on the game screen their navigation meanings (End = 1, Down = 2 …) are read as digits.

Typed digits appear in the voice strip, so voice and keyboard feel like the same input. The focus outline is 2 px in `text` with a 2 px gap and is always visible.

## Wording

Short, plain and calm. Humor belongs in names and rare moments, never in errors.

- Say what happened and what to do next.
- Buttons name the action: “Start match”, “Delete player”. Never “OK” or “Submit”.
- Use the same word everywhere: visit, leg, set, checkout, bust, treble, double.
- Empty states invite action: “No matches yet. Play one and your average shows up here.”
- Do not praise ordinary visits. Only a 180, a won leg and a personal best get a reaction.

## Assets

The user's own artwork, kept as originals in `assets/`; what the app uses is copied to `crates/app/icons/`:

- `rusty-darts.svg`: the app and window icon. A steel square with an eaten rust edge and a dart. `rusty-darts-small.svg` is the simplified small size (packaging).
- `wordmark-dark.svg` / `wordmark-light.svg` (from `rusty-darts-wordmark-*.svg`): Home and About, by theme.
- `badges/<condition>.svg`: the six bot badges (Seized 30, Stiff 45, Loose 60, Oiled 75, Honed 90, Mirror 100), drawn in the dark tokens; `badges/<condition>-light.svg` are the same files recoloured to the light tokens (`#25404A`→`#C9D3D2`, `#EFE6D8`→`#14252A`, `#E8834A`→`#A8431D`). `BotBadge` in `widgets.slint` picks by level and theme. Never smaller than 40 px (`Theme.badge-size`).

## Check before finishing

Run the app and take screenshots in dark and light mode of:

- 501, about 250, and a checkout below 60, for two players,
- all voice strip states and the “14 or 40?” question,
- bust, 180 and leg won,
- one, three and eight players,
- each game screen style (Cards, Scoreboard, Rust (classic)),
- home with and without a main profile, and empty; every settings tab,
- the update notice in each state, and every step of the first-run setup,
- 800 × 600, half a 1440p screen, portrait and full-screen 4K,
- a 25-character player name with Czech diacritics,
- empty statistics and statistics with 100 matches.

For each one, answer: Is it obvious in one second whose turn it is and how many are left? Is all game text readable at normal viewing distance? Does anything compete with the score? If so, remove it.
