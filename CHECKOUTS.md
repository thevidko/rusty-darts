# Rusty Darts: checkout guide

This file is binding for checkout suggestions. It replaces any generated or searched route. Rules for double out and busts are in `AGENTS.md`.

Suggest what an experienced player would throw, not just any combination that adds up. Do not compute routes at runtime. Store the tables below as data.

## How to choose the next dart

Look up a new suggestion **after every dart**, from two values: points left and darts left in the visit. Never keep following the old route after a miss.

1. **60 or less:** use the low table for one, two or three darts left. The first target is always the same. The only exception is 50 with one dart, see below.
2. **61 to 170, three darts left:** use the "3 darts" column.
3. **61 to 110, two darts left:** use the "2 darts" column. If it shows "—", there is no finish in this visit.
4. **61 or more, one dart left:** there is no finish in this visit.

Show the whole remaining route only if it can be finished with the darts left. Otherwise:

- **60 or less:** show only the next target and what it leaves, for example 45 with one dart: `S13, leaves 32`.
- **61 or more, two darts left:** show the first target from the "3 darts" column, without a finishing double. For bogey numbers, show nothing.
- **61 or more, one dart left:** show nothing.

### When the opponent matters

From 61 to 70 with two darts left, two different plays make sense:

- **The opponent could finish next visit** (170 or less and not a bogey number): use the "2 darts" column. Hitting only the single still leaves 50, so there is a shot at the bull.
- **The opponent cannot finish next visit:** use the first target from the "3 darts" column, then look up again. It leaves better numbers for the next visit.

Example with 70 left and two darts: `T20 D5` under pressure, `T18 D8` without it. In simulation, T20 finishes about twice as often in that visit, because a single 20 leaves the bull.

With 50 left and one dart, use the same test: `BULL` under pressure, otherwise `S18, leaves 32`.

With several opponents, the test is true if any of them could finish. In solo play, treat it as false.

## Low numbers: 2 to 60

The principles behind the table:

- **Even, 40 or less:** go straight for the double. Never set up a "nicer" double first.
- **Odd, 39 or less:** throw one single that leaves a double from the 32, 16, 8, 4, 2 family. A dart in the single of that double leaves the next double in the family, so the player does not need another setup dart.
- **41 to 52:** leave 32 (D16).
- **53 to 60:** leave 40 (D20).
- **Never suggest a treble or the bull as the first dart in this range**, except the 50 rule above.
- For 48 to 60, the treble of the target number busts. Aim at the wide part of the single between the treble and the double ring.

| Left | Route | Other published route |
|---|---|---|
| 60 | S20 D20 |  |
| 59 | S19 D20 |  |
| 58 | S18 D20 |  |
| 57 | S17 D20 | 25 D16 |
| 56 | S16 D20 | T16 D4 |
| 55 | S15 D20 | S19 D18 |
| 54 | S14 D20 |  |
| 53 | S13 D20 | S17 D18 |
| 52 | S20 D16 | S12 D20 |
| 51 | S19 D16 | S11 D20 |
| 50 | S18 D16 | S10 D20 |
| 49 | S17 D16 | S9 D20 |
| 48 | S16 D16 | S8 D20 |
| 47 | S15 D16 | S7 D20 |
| 46 | S14 D16 | S6 D20 |
| 45 | S13 D16 | S5 D20 |
| 44 | S12 D16 | S4 D20 |
| 43 | S11 D16 | S3 D20 |
| 42 | S10 D16 | S2 D20 |
| 41 | S9 D16 | S1 D20 |
| 40 | D20 |  |
| 39 | S7 D16 |  |
| 38 | D19 |  |
| 37 | S5 D16 |  |
| 36 | D18 |  |
| 35 | S3 D16 |  |
| 34 | D17 |  |
| 33 | S1 D16 | S17 D8 |
| 32 | D16 |  |
| 31 | S15 D8 | S11 D10 |
| 30 | D15 |  |
| 29 | S13 D8 | S9 D10 |
| 28 | D14 |  |
| 27 | S11 D8 | S19 D4 |
| 26 | D13 |  |
| 25 | S9 D8 | S17 D4 |
| 24 | D12 |  |
| 23 | S7 D8 |  |
| 22 | D11 |  |
| 21 | S5 D8 | S13 D4 |
| 20 | D10 |  |
| 19 | S3 D8 | S11 D4 |
| 18 | D9 |  |
| 17 | S1 D8 | S9 D4 |
| 16 | D8 |  |
| 15 | S7 D4 | S11 D2 |
| 14 | D7 |  |
| 13 | S5 D4 |  |
| 12 | D6 |  |
| 11 | S3 D4 |  |
| 10 | D5 |  |
| 9 | S1 D4 |  |
| 8 | D4 |  |
| 7 | S3 D2 |  |
| 6 | D3 |  |
| 5 | S1 D2 | S3 D1 |
| 4 | D2 |  |
| 3 | S1 D1 |  |
| 2 | D1 |  |

`S` means the single, both parts of the segment.

## High numbers: 61 to 170

"Charts" shows how many of the published charts covering that score list this route, in any order of the first two darts. "Other published route" is for reference and must not be shown as the main suggestion.

`25` as a first target means aiming at the center of the board. If it lands in the 50, look up the new score as usual.

| Left | 3 darts | Charts | Other published route | 2 darts |
|---|---|---|---|---|
| 170 | T20 T20 BULL | 6/6 |  | — |
| 169 | no finish | | | |
| 168 | no finish | | | |
| 167 | T20 T19 BULL | 6/6 |  | — |
| 166 | no finish | | | |
| 165 | no finish | | | |
| 164 | T20 T18 BULL | 6/6 |  | — |
| 163 | no finish | | | |
| 162 | no finish | | | |
| 161 | T20 T17 BULL | 6/6 |  | — |
| 160 | T20 T20 D20 | 6/6 |  | — |
| 159 | no finish | | | |
| 158 | T20 T20 D19 | 6/6 |  | — |
| 157 | T20 T19 D20 | 6/6 |  | — |
| 156 | T20 T20 D18 | 6/6 |  | — |
| 155 | T20 T19 D19 | 6/6 |  | — |
| 154 | T20 T18 D20 | 6/6 |  | — |
| 153 | T20 T19 D18 | 6/6 |  | — |
| 152 | T20 T20 D16 | 6/6 |  | — |
| 151 | T20 T17 D20 | 6/6 | T19 T18 D20 | — |
| 150 | T20 T18 D18 | 6/6 | T19 T19 D18 | — |
| 149 | T20 T19 D16 | 6/6 |  | — |
| 148 | T20 T20 D14 | 4/6 | T19 T17 D20 | — |
| 147 | T20 T17 D18 | 6/6 | T19 T18 D18 | — |
| 146 | T20 T18 D16 | 6/6 | T19 T19 D16 | — |
| 145 | T20 T15 D20 | 4/6 | T20 T19 D14 | — |
| 144 | T20 T20 D12 | 6/6 | T18 T18 D18 | — |
| 143 | T20 T17 D16 | 6/6 | T19 T18 D16 | — |
| 142 | T20 T14 D20 | 6/6 | T19 T19 D14 | — |
| 141 | T20 T19 D12 | 5/6 | T17 T18 D18 | — |
| 140 | T20 T20 D10 | 4/6 | T20 T16 D16 | — |
| 139 | T19 T14 D20 | 5/6 | T20 T19 D11 | — |
| 138 | T20 T18 D12 | 6/6 | T19 T19 D12 | — |
| 137 | T20 T19 D10 | 4/6 | T19 T16 D16 | — |
| 136 | T20 T20 D8 | 6/6 |  | — |
| 135 | T20 T17 D12 | 4/6 | BULL T15 D20 | — |
| 134 | T20 T14 D16 | 5/6 | T19 T15 D16 | — |
| 133 | T20 T19 D8 | 6/6 |  | — |
| 132 | T20 T16 D12 | 5/6 | BULL BULL D16 | — |
| 131 | T20 T13 D16 | 6/6 | T19 T14 D16 | — |
| 130 | T20 T20 D5 | 5/6 | T20 S20 BULL | — |
| 129 | T19 T16 D12 | 4/6 | T20 T19 D6 | — |
| 128 | T18 T14 D16 | 5/6 | T20 T20 D4 | — |
| 127 | T20 T17 D8 | 6/6 |  | — |
| 126 | T19 T19 D6 | 5/6 | T19 S19 BULL | — |
| 125 | 25 T20 D20 | 3/6 | T18 T13 D16 | — |
| 124 | T20 T14 D11 | 3/6 | T20 T16 D8 | — |
| 123 | T19 T16 D9 | 4/6 | T19 T10 D18 | — |
| 122 | T18 T18 D7 | 4/6 | T18 T20 D4 | — |
| 121 | T20 T11 D14 | 3/6 | T17 T18 D8 | — |
| 120 | T20 S20 D20 | 6/6 |  | — |
| 119 | T19 T12 D13 | 3/6 | T19 T10 D16 | — |
| 118 | T20 S18 D20 | 5/6 | T18 T16 D8 | — |
| 117 | T20 S17 D20 | 5/6 | T19 S20 D20 | — |
| 116 | T20 S16 D20 | 4/6 | T19 S19 D20 | — |
| 115 | T19 S18 D20 | 5/6 | T20 S15 D20 | — |
| 114 | T20 S14 D20 | 5/6 | T19 S17 D20 | — |
| 113 | T19 S16 D20 | 5/6 | T20 S13 D20 | — |
| 112 | T20 S20 D16 | 2/6 | T18 S18 D20 | — |
| 111 | T20 S19 D16 | 3/6 | T19 S14 D20 | — |
| 110 | T20 S18 D16 | 4/6 | T20 S10 D20 | T20 BULL |
| 109 | T20 S17 D16 | 2/6 | T19 S20 D16 | — |
| 108 | T20 S16 D16 | 5/6 | T19 S19 D16 | — |
| 107 | T19 S18 D16 | 3/6 | T20 S15 D16 | T19 BULL |
| 106 | T20 S14 D16 | 3/6 | T20 S6 D20 | — |
| 105 | T20 S13 D16 | 3/6 | T19 S16 D16 | — |
| 104 | T18 S18 D16 | 3/6 | T19 S15 D16 | T18 BULL |
| 103 | T20 S11 D16 | 2/6 | T19 S6 D20 | — |
| 102 | T20 S10 D16 | 6/6 | T20 S6 D18 | — |
| 101 | T20 S9 D16 | 4/6 | T17 S18 D16 | T17 BULL |
| 100 | T20 D20 | 5/6 | 25 25 BULL | T20 D20 |
| 99 | T19 S10 D16 | 6/6 | T19 S6 D18 | — |
| 98 | T20 D19 | 5/5 |  | T20 D19 |
| 97 | T19 D20 | 5/5 |  | T19 D20 |
| 96 | T20 D18 | 5/5 |  | T20 D18 |
| 95 | T19 D19 | 5/5 | BULL S5 D20 | T19 D19 |
| 94 | T18 D20 | 5/5 |  | T18 D20 |
| 93 | T19 D18 | 5/5 |  | T19 D18 |
| 92 | T20 D16 | 5/5 |  | T20 D16 |
| 91 | T17 D20 | 5/5 |  | T17 D20 |
| 90 | T20 D15 | 5/5 | T18 D18 | T18 D18 |
| 89 | T19 D16 | 5/5 |  | T19 D16 |
| 88 | T20 D14 | 4/5 | T16 D20 | T20 D14 |
| 87 | T17 D18 | 5/5 |  | T17 D18 |
| 86 | T18 D16 | 5/5 |  | T18 D16 |
| 85 | T15 D20 | 5/5 | T19 D14 | T15 D20 |
| 84 | T20 D12 | 5/5 | T16 D18 | T20 D12 |
| 83 | T17 D16 | 5/5 |  | T17 D16 |
| 82 | BULL D16 | 4/5 | T14 D20 | T14 D20 |
| 81 | T19 D12 | 5/5 | T15 D18 | T19 D12 |
| 80 | T20 D10 | 5/5 | T16 D16 | T20 D10 |
| 79 | T19 D11 | 4/5 | T13 D20 | T19 D11 |
| 78 | T18 D12 | 5/5 |  | T18 D12 |
| 77 | T19 D10 | 5/5 |  | T19 D10 |
| 76 | T20 D8 | 5/5 | T16 D14 | T20 D8 |
| 75 | T17 D12 | 5/5 |  | T17 D12 |
| 74 | T14 D16 | 5/5 | T18 D10 | T14 D16 |
| 73 | T19 D8 | 5/5 | T11 D20 | T19 D8 |
| 72 | T16 D12 | 5/5 | T12 D18 | T16 D12 |
| 71 | T13 D16 | 5/5 | T17 D10 | T13 D16 |
| 70 | T18 D8 | 4/5 | T10 D20 | T20 D5 |
| 69 | T19 D6 | 4/5 | T15 D12 | T19 D6 |
| 68 | T20 D4 | 4/5 | T16 D10 | T18 D7 |
| 67 | T17 D8 | 5/5 |  | T17 D8 |
| 66 | T10 D18 | 5/5 | T18 D6 | T16 D9 |
| 65 | 25 D20 | 3/5 | T19 D4 | T15 D10 |
| 64 | T16 D8 | 5/5 | T8 D20 | T14 D11 |
| 63 | T13 D12 | 4/5 | T17 D6 | T13 D12 |
| 62 | T10 D16 | 5/5 |  | T12 D13 |
| 61 | 25 D18 | 3/5 | T15 D8 | T11 D14 |

## Where the data comes from

Compared on 23 December 2026. All transcribed routes were checked to add up and end on a double or the bull.

| Source | Covers | Role |
|---|---|---|
| [World Darts Federation](https://site.dartswdf.com/?p=50) | 99–170 | governing body |
| [Darts501](https://darts501.com/Check.html) | 60–170 | chart |
| [William Hill](https://news.williamhill.com/sport/darts/darts-checkout-table/) | 41–170 | chart |
| [Ken Berman's table, Münster University copy](https://www.uni-muenster.de/IT.GuidoWessendorf/checkout.html) | 41–170 | chart |
| [Dartbase, 3 darts](https://www.dartbase.com/outchart1.htm) and [2 darts](https://dartbase.com/outchart2.htm) | 61–170 | chart, separate 2-dart advice |
| [CyberDarts, Thornton](https://cyberdarts.com/basics/outchart395.html) | 2–170 | only full chart below 41 |
| [Global Darts, lower checkouts](https://www.globaldarts.de/globalDartsEN/misc/steve/steve17.html) | selected scores 5–60 | article on low numbers |

[MyDartpfeil](https://mydartpfeil.com/en/blogs/tipps/dart-checkouts) was also checked. It nearly matches Berman's table, so it was not counted as a separate vote.

How well they agree:

- **61 to 170:** of 103 possible finishes, every chart lists the same first-choice route for 53, and the same first dart for 62. The rest are differences in preference, not errors.
- **41 to 52:** charts split between leaving D16 and D20.
- **Below 41:** only one full chart was found, plus the article. They disagree on several odd numbers.

How disagreements were settled: the most published route wins, unless a simulation showed another choice to be clearly better. The simulation used real board dimensions, normally distributed misses and three skill levels (averages of roughly 60 to 100 when aiming at treble 20). It minimized the expected number of visits to finish.

- The simulation preferred D16 for every score from 41 to 52, at all three levels.
- **27** (`S11 D8`) was chosen by simulation alone. No source checked lists it.
- **17** (`S1 D8`): Global Darts describes it as the common choice but advises against it because of the neighboring 18 and 20. The simulation preferred it anyway.

## Tests

- Every route adds up, ends on a double or the bull, and fits the darts left.
- Every score from 2 to 170 has a "3 darts" route, except 159, 162, 163, 165, 166, 168 and 169.
- The stored data matches the tables in this file.
- No first target from 2 to 60 can be a treble, or a double other than the finishing one.

Fixed examples:

| Left | Darts left | Opponent can finish | Suggestion |
|---|---|---|---|
| 40 | 3 | any | D20 |
| 32 | 1 | any | D16 |
| 45 | 2 | any | S13 D16 |
| 45 | 1 | any | S13, leaves 32 |
| 52 | 3 | any | S20 D16 |
| 25 | 3 | any | S9 D8 |
| 7 | 2 | any | S3 D2 |
| 3 | 3 | any | S1 D1 |
| 50 | 1 | yes | BULL |
| 50 | 1 | no | S18, leaves 32 |
| 50 | 2 | any | S18 D16 |
| 70 | 2 | yes | T20 D5 |
| 70 | 2 | no | T18 D8 |
| 130 | 3 | any | T20 T20 D5 |
| 99 | 2 | any | T19 |
| 169 | 3 | any | nothing |

Sequence: 81 left with three darts shows `T19 D12`. The player hits S19, so 62 are left with two darts. If the opponent can finish, show `T12 D13`; if not, `T10 D16`. The player hits S10, so 52 are left with one dart: show `S20, leaves 32`.
