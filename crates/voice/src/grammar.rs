//! The phrase list the recognizer may choose from, built from the game state.
//!
//! Only phrases that are valid right now are offered; everything else is
//! `[unk]`. A smaller grammar means fewer ways to be wrong.

use darts_core::totals;

use crate::phrases::{PhraseBook, all_darts};
use crate::{Command, Utterance};

/// What the app is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// A visit total. `remaining` is the player's score before the visit,
    /// if known.
    Total { remaining: Option<u16> },
    /// One dart. `remaining` is the score before this dart, if known.
    Dart { remaining: Option<u16> },
    /// "yes" or "no" after "Sixty?".
    Confirm,
    /// A count from `min` to `max`, e.g. darts at a double (0 to `max`,
    /// also "none") or the dart that finished the leg (1 to `max`, also
    /// "first", "second", "third").
    Count { min: u8, max: u8 },
    /// "14 or 40?": one of two easily confused totals, or yes (the first,
    /// the guess) or no (neither).
    Either { first: u16, second: u16 },
}

/// Commands always available while scoring.
const SCORING_COMMANDS: [Command; 5] = [
    Command::Undo,
    Command::Bust,
    Command::Remaining,
    Command::Pause,
    Command::Resume,
];

/// Returns true if `meaning` is a valid thing to say in state `expect`.
pub fn is_valid(meaning: Utterance, expect: Expect) -> bool {
    match (expect, meaning) {
        (Expect::Total { remaining }, Utterance::Total(t)) => total_fits(t, remaining),
        (Expect::Dart { remaining }, Utterance::Dart(d)) => {
            remaining.is_none_or(|r| d.points() <= r)
        }
        (Expect::Total { .. } | Expect::Dart { .. }, Utterance::Command(c)) => {
            SCORING_COMMANDS.contains(&c)
        }
        (Expect::Confirm, Utterance::Command(c)) => {
            matches!(c, Command::Yes | Command::No | Command::Undo)
        }
        (Expect::Count { min, max }, Utterance::Total(t)) => {
            (u16::from(min)..=u16::from(max)).contains(&t)
        }
        (Expect::Count { .. }, Utterance::Command(c)) => matches!(c, Command::Undo),
        (Expect::Either { first, second }, Utterance::Total(t)) => t == first || t == second,
        (Expect::Either { .. }, Utterance::Command(c)) => {
            matches!(c, Command::Yes | Command::No | Command::Undo)
        }
        _ => false,
    }
}

/// A total fits the remaining score if it does not go below zero and, when
/// it reaches exactly zero, a checkout of that score exists. A total that
/// leaves 1 is allowed: it is a bust, which the rules decide.
fn total_fits(total: u16, remaining: Option<u16>) -> bool {
    if !totals::is_possible_total(total) {
        return false;
    }
    match remaining {
        None => true,
        Some(r) if total < r => true,
        Some(r) if total == r => totals::is_checkout(r),
        Some(_) => false,
    }
}

/// Every meaning that can be said in state `expect`.
pub fn valid_meanings(expect: Expect) -> Vec<Utterance> {
    let mut all: Vec<Utterance> = (0..=totals::MAX_VISIT_TOTAL)
        .map(Utterance::Total)
        .collect();
    all.extend(all_darts().into_iter().map(Utterance::Dart));
    all.extend(crate::phrases::ALL_COMMANDS.map(Utterance::Command));
    all.into_iter().filter(|m| is_valid(*m, expect)).collect()
}

/// Every meaning the recognizer should be able to hear in state `expect`.
///
/// This is wider than [`valid_meanings`]: in a scoring state every total
/// 0–180 (or every dart) is offered, including ones that are impossible or
/// do not fit the remaining score. Leaving them out makes the decoder force
/// e.g. "sixty" with 40 left onto "sixteen" with full confidence; keeping
/// them lets [`is_valid`] refuse the call and say why.
pub fn hearable_meanings(expect: Expect) -> Vec<Utterance> {
    let wide = match expect {
        Expect::Total { .. } => Expect::Total { remaining: None },
        Expect::Dart { .. } => Expect::Dart { remaining: None },
        other => other,
    };
    let mut meanings = valid_meanings(wide);
    if matches!(expect, Expect::Total { .. }) {
        meanings.extend(
            totals::IMPOSSIBLE_TOTALS
                .iter()
                .map(|&t| Utterance::Total(t)),
        );
        meanings.sort();
    }
    meanings
}

/// The phrase list for the recognizer in state `expect`. In a [`Expect::Count`]
/// state only the plain number words and the count words ("none" for 0,
/// "first" … "third" when the count starts at 1) are offered, not "no
/// score" or "ton".
pub fn grammar(book: &PhraseBook, expect: Expect) -> Vec<String> {
    let mut phrases = Vec::new();
    for meaning in hearable_meanings(expect) {
        let forms = book.phrases_for(meaning);
        match (expect, meaning) {
            (Expect::Count { min, .. }, Utterance::Total(n)) => {
                if n == 0 {
                    phrases.extend(forms.iter().filter(|f| *f == "zero").cloned());
                } else {
                    phrases.extend(forms.first().cloned());
                }
                let n = n as u8;
                if n == 0 || min >= 1 {
                    phrases.extend(book.count_words_for(n).map(String::from));
                }
            }
            _ => phrases.extend(forms.iter().cloned()),
        }
    }
    phrases
}

/// Interprets a complete recognized text in state `expect`. Returns `None`
/// for anything that is not exactly one phrase of the grammar.
pub fn interpret(book: &PhraseBook, text: &str, expect: Expect) -> Option<Utterance> {
    let normalized = crate::phrases::normalize(text);
    if let Expect::Count { min, max } = expect
        && let Some(n) = book.count_word(&normalized)
        && (min..=max).contains(&n)
        && (n == 0 || min >= 1)
    {
        return Some(Utterance::Total(u16::from(n)));
    }
    book.parse(&normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dart;

    #[test]
    fn totals_without_remaining_are_all_possible_totals() {
        let book = PhraseBook::full();
        let g = grammar(&book, Expect::Total { remaining: None });
        assert!(g.contains(&"ton eighty".to_string()));
        assert!(g.contains(&"undo".to_string()));
        assert!(!g.contains(&"yes".to_string()));
        assert!(!g.contains(&"treble twenty".to_string()));
        assert!(
            g.iter().any(|p| p == "one seventy nine"),
            "heard, then refused"
        );
    }

    #[test]
    fn grammar_keeps_totals_that_do_not_fit() {
        let book = PhraseBook::full();
        let g = grammar(
            &book,
            Expect::Total {
                remaining: Some(40),
            },
        );
        assert!(
            g.contains(&"sixty".to_string()),
            "so it is not forced onto sixteen"
        );
        assert!(!is_valid(
            Utterance::Total(60),
            Expect::Total {
                remaining: Some(40)
            }
        ));
        let g = grammar(
            &book,
            Expect::Dart {
                remaining: Some(32),
            },
        );
        assert!(g.contains(&"treble twenty".to_string()));
    }

    #[test]
    fn totals_respect_remaining() {
        let e = |r| Expect::Total { remaining: Some(r) };
        assert!(is_valid(Utterance::Total(40), e(40)));
        assert!(
            is_valid(Utterance::Total(39), e(40)),
            "leaves 1: a bust, still said"
        );
        assert!(!is_valid(Utterance::Total(41), e(40)));
        assert!(
            !is_valid(Utterance::Total(159), e(159)),
            "159 has no checkout"
        );
        assert!(is_valid(Utterance::Total(170), e(170)));
        assert!(is_valid(Utterance::Total(180), e(501)));
        assert!(!is_valid(Utterance::Total(2), e(1)) && is_valid(Utterance::Total(0), e(1)));
    }

    #[test]
    fn darts_respect_remaining() {
        let e = Expect::Dart {
            remaining: Some(32),
        };
        assert!(is_valid(Utterance::Dart(Dart::Double(16)), e));
        assert!(!is_valid(Utterance::Dart(Dart::Treble(20)), e));
        assert!(!is_valid(Utterance::Total(32), e));
    }

    #[test]
    fn confirm_and_count() {
        let book = PhraseBook::full();
        let mut g = grammar(&book, Expect::Confirm);
        g.sort();
        assert_eq!(g, ["no", "undo", "yes"]);
        let g = grammar(&book, Expect::Count { min: 0, max: 3 });
        assert_eq!(g, ["zero", "none", "one", "two", "three", "undo"]);
        let g = grammar(&book, Expect::Count { min: 1, max: 3 });
        assert_eq!(
            g,
            ["one", "first", "two", "second", "three", "third", "undo"]
        );
        let count = Expect::Count { min: 0, max: 3 };
        assert_eq!(interpret(&book, "none", count), Some(Utterance::Total(0)));
        assert_eq!(interpret(&book, "two", count), Some(Utterance::Total(2)));
        assert_eq!(interpret(&book, "second", count), None, "not a dart order");
        let which = Expect::Count { min: 2, max: 3 };
        assert_eq!(interpret(&book, "third", which), Some(Utterance::Total(3)));
        assert_eq!(interpret(&book, "first", which), None);
    }

    #[test]
    fn either_of_two_totals() {
        let book = PhraseBook::full();
        let e = Expect::Either {
            first: 14,
            second: 40,
        };
        let g = grammar(&book, e);
        for p in ["fourteen", "forty", "yes", "no", "undo"] {
            assert!(g.contains(&p.to_string()), "{p}");
        }
        assert!(!g.contains(&"sixty".to_string()));
        assert!(is_valid(Utterance::Total(40), e));
        assert!(!is_valid(Utterance::Total(41), e));
        assert!(is_valid(Utterance::Command(Command::No), e));
        assert!(!is_valid(Utterance::Command(Command::Bust), e));
    }
}
