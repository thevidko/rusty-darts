//! The seeded prompt list for a recording session.
//!
//! The mix is weighted towards what goes wrong in practice: -teen/-ty totals
//! (a native Czech speaker saying "sixteen" vs "sixty"), alternative spoken
//! forms of totals, and speech that must not be scored. Prompts are grouped
//! by background condition so the speaker sets up music or conversation once
//! per block, not per utterance.

use darts_core::totals;
use darts_voice::phrases::{self, ALL_COMMANDS};
use darts_voice::risk::is_high_risk;
use darts_voice::{Command, Dart, Utterance};

use crate::dataset::{Condition, Context, Expected};
use crate::prng::Rng;

/// One thing for the speaker to say.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Prompt {
    /// Stable within a session: the position in the list, 1-based, padded.
    pub id: String,
    pub expected: Expected,
    /// What to show. For scripted prompts this is the phrase itself.
    pub text: String,
    /// The exact phrase to say, if prescribed.
    pub phrase: Option<String>,
    pub condition: Condition,
    pub context: Context,
}

/// Shares of the prompt list. Totals take the rest.
const COMMAND_SHARE: f64 = 0.15;
const DART_SHARE: f64 = 0.10;
const NEGATIVE_SHARE: f64 = 0.10;
/// Share of totals drawn from the -teen/-ty high-risk set.
const HIGH_RISK_SHARE: f64 = 0.60;
/// Share of totals where the speaker picks their own wording.
const FREE_FORM_SHARE: f64 = 0.20;

/// Background condition blocks, in recording order, as shares of the list.
const CONDITION_BLOCKS: [(Condition, f64); 4] = [
    (Condition::Quiet, 0.40),
    (Condition::Music, 0.20),
    (Condition::Conversation, 0.20),
    (Condition::Quiet, 0.20),
];

/// Everyday totals that are not -teen/-ty pairs.
const COMMON_TOTALS: [u16; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 20, 22, 24, 25, 26, 28, 41, 43, 45, 55, 57, 81, 83,
    85, 95, 100, 121, 125, 177,
];

const DARTS: [Dart; 20] = [
    Dart::Treble(20),
    Dart::Treble(20),
    Dart::Treble(19),
    Dart::Treble(18),
    Dart::Treble(17),
    Dart::Double(16),
    Dart::Double(20),
    Dart::Double(8),
    Dart::Double(10),
    Dart::Double(18),
    Dart::Double(3),
    Dart::Bull,
    Dart::Bull,
    Dart::OuterBull,
    Dart::Miss,
    Dart::Single(5),
    Dart::Single(1),
    Dart::Single(20),
    Dart::Single(14),
    Dart::Single(19),
];

/// Speech containing numbers or darts words that must not be scored.
const NEGATIVES: [&str; 24] = [
    "I need forty to finish",
    "Sixty, that's terrible",
    "Did you hit the treble?",
    "I'm on one hundred and forty one",
    "Throw for the bull",
    "Nice darts, mate",
    "That was close to a ton",
    "Sixty one left, I think",
    "What's the score?",
    "Turn the music down a bit",
    "Shall we play another leg?",
    "I always miss double sixteen",
    "Pass me the darts",
    "Is it my throw?",
    "He needs eighty one",
    "No way, that's in",
    "Twenty, twenty, one",
    "Oh come on",
    "Let me get a drink first",
    "Best of five legs",
    "Hit the twenty, not the one",
    "Hundred and eighty, nearly",
    "Say any sentence you like, with a number in it",
    "Say any short remark you'd make during a game",
];

/// Generates `count` prompts from `seed`. The same arguments always give
/// the same list.
pub fn generate(count: usize, seed: u64) -> Vec<Prompt> {
    let mut rng = Rng::new(seed);
    let n_commands = share(count, COMMAND_SHARE);
    let n_darts = share(count, DART_SHARE);
    let n_negatives = share(count, NEGATIVE_SHARE);
    let n_totals = count - n_commands - n_darts - n_negatives;
    let n_high_risk = share(n_totals, HIGH_RISK_SHARE);

    let mut items: Vec<(Expected, Context, Option<String>, String)> = Vec::with_capacity(count);

    // High-risk totals: cycle through every pair member so both sides of
    // each pair are covered before any repeats.
    let high_risk: Vec<u16> = (0..=totals::MAX_VISIT_TOTAL)
        .filter(|&t| totals::is_possible_total(t) && is_high_risk(Utterance::Total(t)))
        .collect();
    for t in cycle(&mut rng, &high_risk, n_high_risk) {
        items.push(total_item(&mut rng, t));
    }
    // Everyday totals, with a quarter drawn from all possible totals.
    let all_possible: Vec<u16> = (0..=totals::MAX_VISIT_TOTAL)
        .filter(|&t| totals::is_possible_total(t))
        .collect();
    let common = cycle(&mut rng, &COMMON_TOTALS, n_totals - n_high_risk);
    for t in common {
        let t = if rng.chance(0.25) {
            *rng.choose(&all_possible)
        } else {
            t
        };
        items.push(total_item(&mut rng, t));
    }
    for c in cycle(&mut rng, &ALL_COMMANDS, n_commands) {
        items.push(command_item(&mut rng, c));
    }
    for d in cycle(&mut rng, &DARTS, n_darts) {
        items.push(dart_item(&mut rng, d));
    }
    for text in cycle(&mut rng, &NEGATIVES, n_negatives) {
        let context = Context::Total {
            remaining: Some(rng.range(41, 501) as u16),
        };
        items.push((Expected::None, context, None, text.to_string()));
    }

    rng.shuffle(&mut items);
    let conditions = condition_sequence(count);
    items
        .into_iter()
        .zip(conditions)
        .enumerate()
        .map(
            |(i, ((expected, context, phrase, text), condition))| Prompt {
                id: format!("{:04}", i + 1),
                expected,
                text,
                phrase,
                condition,
                context,
            },
        )
        .collect()
}

fn share(n: usize, p: f64) -> usize {
    (n as f64 * p).round() as usize
}

/// `n` items drawn by repeatedly shuffling `pool` and taking it in order.
fn cycle<T: Clone>(rng: &mut Rng, pool: &[T], n: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let mut round = pool.to_vec();
        rng.shuffle(&mut round);
        out.extend(round.into_iter().take(n - out.len()));
    }
    out
}

fn condition_sequence(count: usize) -> Vec<Condition> {
    let mut out = Vec::with_capacity(count);
    for (i, (condition, p)) in CONDITION_BLOCKS.iter().enumerate() {
        let n = if i + 1 == CONDITION_BLOCKS.len() {
            count - out.len()
        } else {
            share(count, *p).min(count - out.len())
        };
        out.extend(std::iter::repeat_n(*condition, n));
    }
    out
}

/// A remaining score before the visit for which `total` is a valid call.
/// Mostly a mid-leg score above 180, sometimes a lower one close to the
/// total, as late in a leg.
fn remaining_for(rng: &mut Rng, total: u16) -> u16 {
    if rng.chance(0.7) {
        rng.range(181, 501) as u16
    } else {
        // Leave at least 2 so the total is valid whether or not it checks out.
        let lo = u64::from(total) + 2;
        rng.range(lo, (lo + 120).min(501)) as u16
    }
}

fn total_item(rng: &mut Rng, total: u16) -> (Expected, Context, Option<String>, String) {
    let context = Context::Total {
        remaining: Some(remaining_for(rng, total)),
    };
    let expected = Expected::Total(total);
    if rng.chance(FREE_FORM_SHARE) {
        let text = format!("Say {total} the way you usually would");
        return (expected, context, None, text);
    }
    let phrase = pick_total_form(rng, total);
    (expected, context, Some(phrase.clone()), phrase)
}

/// Picks a spoken form, favouring the forms players actually use.
fn pick_total_form(rng: &mut Rng, total: u16) -> String {
    let forms = phrases::total_forms(total);
    if total > 100 {
        // Weighted by how often players use each style; chosen by text, not
        // by position, so adding forms to the phrase table is safe.
        let styles: [fn(&str) -> bool; 10] = [
            |f| f.starts_with("one hundred and "),
            |f| f.starts_with("one hundred and "),
            |f| f.starts_with("one hundred ") && !f.contains(" and "),
            |f| f.starts_with("a hundred and "),
            |f| f.starts_with("a hundred ") && !f.contains(" and "),
            |f| f.starts_with("one ") && !f.contains("hundred"),
            |f| f.starts_with("one ") && !f.contains("hundred"),
            |f| f.starts_with("hundred "),
            |f| f.starts_with("ton "),
            |f| f.starts_with("ton "),
        ];
        let style = *rng.choose(&styles);
        forms.iter().find(|f| style(f)).unwrap_or(&forms[0]).clone()
    } else {
        rng.choose(&forms).clone()
    }
}

fn command_item(rng: &mut Rng, command: Command) -> (Expected, Context, Option<String>, String) {
    let context = match command {
        Command::Yes | Command::No => Context::Confirm,
        _ => Context::Total {
            remaining: Some(rng.range(41, 501) as u16),
        },
    };
    let phrase = phrases::canonical(Utterance::Command(command));
    (
        Expected::Command(command),
        context,
        Some(phrase.clone()),
        phrase,
    )
}

fn dart_item(rng: &mut Rng, dart: Dart) -> (Expected, Context, Option<String>, String) {
    let context = Context::Dart {
        remaining: Some(rng.range(u64::from(dart.points()).max(60), 501) as u16),
    };
    let forms = phrases::dart_forms(dart);
    let phrase = if forms.len() > 1 && rng.chance(0.3) {
        forms[1].clone()
    } else {
        forms[0].clone()
    };
    (Expected::Dart(dart), context, Some(phrase.clone()), phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_voice::grammar::{Expect, is_valid};
    use darts_voice::phrases::PhraseBook;
    use std::collections::BTreeSet;

    #[test]
    fn deterministic_for_a_seed() {
        assert_eq!(generate(200, 5), generate(200, 5));
        assert_ne!(generate(200, 5), generate(200, 6));
    }

    #[test]
    fn distribution_of_200() {
        let prompts = generate(200, 1);
        assert_eq!(prompts.len(), 200);
        let count = |f: &dyn Fn(&Prompt) -> bool| prompts.iter().filter(|p| f(p)).count();
        let totals = count(&|p| matches!(p.expected, Expected::Total(_)));
        let high_risk = count(
            &|p| matches!(p.expected, Expected::Total(t) if is_high_risk(Utterance::Total(t))),
        );
        let commands = count(&|p| matches!(p.expected, Expected::Command(_)));
        let darts = count(&|p| matches!(p.expected, Expected::Dart(_)));
        let negatives = count(&|p| p.expected == Expected::None);
        assert_eq!((commands, darts, negatives), (30, 20, 20));
        assert_eq!(totals, 130);
        // At least the planned share; random "any total" picks can add more.
        assert!(high_risk >= 78, "{high_risk}");
        let music = count(&|p| p.condition == Condition::Music);
        let conversation = count(&|p| p.condition == Condition::Conversation);
        assert_eq!((music, conversation), (40, 40));
    }

    #[test]
    fn every_teen_ty_partner_is_covered() {
        let prompts = generate(200, 3);
        let said: BTreeSet<u16> = prompts
            .iter()
            .filter_map(|p| match p.expected {
                Expected::Total(t) => Some(t),
                _ => None,
            })
            .collect();
        for t in 0..=180 {
            if totals::is_possible_total(t) && is_high_risk(Utterance::Total(t)) {
                assert!(said.contains(&t), "{t} missing");
            }
        }
        for c in ALL_COMMANDS {
            assert!(prompts.iter().any(|p| p.expected == Expected::Command(c)));
        }
    }

    #[test]
    fn conditions_come_in_blocks() {
        let prompts = generate(200, 9);
        let changes = prompts
            .windows(2)
            .filter(|w| w[0].condition != w[1].condition)
            .count();
        assert_eq!(changes, 3);
        assert_eq!(prompts[0].condition, Condition::Quiet);
    }

    #[test]
    fn prompts_are_valid_and_phrases_parse() {
        let book = PhraseBook::full();
        for p in generate(400, 11) {
            if let Some(meaning) = p.expected.meaning() {
                assert!(
                    is_valid(meaning, Expect::from(p.context)),
                    "{p:?} not valid in its context"
                );
            }
            if let Some(phrase) = &p.phrase {
                assert_eq!(book.parse(phrase), p.expected.meaning(), "{p:?}");
            }
        }
    }

    #[test]
    fn alternative_total_forms_are_prompted() {
        let phrases: BTreeSet<String> = (1..=4)
            .flat_map(|seed| generate(400, seed))
            .filter_map(|p| p.phrase)
            .collect();
        assert!(phrases.iter().any(|p| p.starts_with("ton ")));
        assert!(phrases.iter().any(|p| p.contains(" hundred and ")));
        assert!(
            phrases
                .iter()
                .any(|p| p.starts_with("one ") && !p.contains("hundred"))
        );
    }
}
