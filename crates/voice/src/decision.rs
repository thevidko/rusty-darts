//! What to do with a recognition: record it, ask "Sixty?", or reject it and
//! say why.

use crate::grammar::{Expect, interpret, is_valid};
use crate::phrases::PhraseBook;
use crate::recognizer::Recognition;
use crate::risk::is_high_risk;
use crate::{Command, Utterance};

/// Confidence thresholds. Set them from measured data (`xtask eval` prints
/// a recommendation); the defaults are placeholders until then.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Thresholds {
    /// Minimum word confidence to record without asking.
    pub accept: f32,
    /// Minimum word confidence to record a -teen/-ty total without asking.
    pub accept_high_risk: f32,
    /// Below this, the utterance is ignored rather than confirmed.
    pub confirm: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            accept: 0.90,
            accept_high_risk: 0.97,
            confirm: 0.50,
        }
    }
}

/// Why an utterance was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Rejection {
    /// Silence, `[unk]` or not exactly one known phrase.
    NotUnderstood,
    /// A known phrase that is not valid now, e.g. 60 with 40 remaining.
    NotValidNow(Utterance),
    /// Matched a phrase but confidence was too low even to ask.
    TooUncertain(Utterance),
}

/// The outcome for one recognition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Decision {
    /// Record it and read it back.
    Accept(Utterance),
    /// Ask "Sixty?" and wait for yes or no.
    Confirm(Utterance),
    Reject(Rejection),
}

/// The confidence used for a decision: the lowest word confidence, or 0
/// when the engine gave no word data (so we ask rather than guess).
pub fn confidence(recognition: &Recognition) -> f32 {
    recognition.min_word_confidence().unwrap_or(0.0)
}

/// Decides what to do with `recognition` in state `expect`.
pub fn decide(
    book: &PhraseBook,
    recognition: &Recognition,
    expect: Expect,
    thresholds: &Thresholds,
) -> Decision {
    let Some(meaning) = interpret(book, &recognition.text, expect) else {
        return Decision::Reject(Rejection::NotUnderstood);
    };
    if !is_valid(meaning, expect) {
        return Decision::Reject(Rejection::NotValidNow(meaning));
    }
    let conf = confidence(recognition);
    let accept_at = if is_high_risk(meaning) {
        thresholds.accept_high_risk
    } else {
        thresholds.accept
    };
    if conf >= accept_at {
        return Decision::Accept(meaning);
    }
    // Answers to a question are never themselves confirmed: a doubtful
    // "yes" is ignored and the question stays open.
    let is_answer = matches!(expect, Expect::Confirm | Expect::Either { .. })
        || matches!(meaning, Utterance::Command(Command::Yes | Command::No));
    if conf >= thresholds.confirm && !is_answer {
        Decision::Confirm(meaning)
    } else {
        Decision::Reject(Rejection::TooUncertain(meaning))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recognizer::Word;

    fn rec(text: &str, conf: f32) -> Recognition {
        Recognition {
            text: text.into(),
            words: text
                .split(' ')
                .filter(|w| !w.is_empty())
                .map(|w| Word {
                    word: w.into(),
                    confidence: conf,
                    start: 0.0,
                    end: 0.5,
                })
                .collect(),
            alternatives: Vec::new(),
        }
    }

    const ANY_TOTAL: Expect = Expect::Total { remaining: None };

    #[test]
    fn confident_total_is_accepted() {
        let book = PhraseBook::full();
        let d = decide(
            &book,
            &rec("one twenty one", 0.95),
            ANY_TOTAL,
            &Thresholds::default(),
        );
        assert_eq!(d, Decision::Accept(Utterance::Total(121)));
    }

    #[test]
    fn high_risk_total_needs_more_confidence() {
        let book = PhraseBook::full();
        let t = Thresholds::default();
        assert_eq!(
            decide(&book, &rec("sixty", 0.95), ANY_TOTAL, &t),
            Decision::Confirm(Utterance::Total(60))
        );
        assert_eq!(
            decide(&book, &rec("sixty", 0.99), ANY_TOTAL, &t),
            Decision::Accept(Utterance::Total(60))
        );
        assert_eq!(
            decide(&book, &rec("twenty six", 0.95), ANY_TOTAL, &t),
            Decision::Accept(Utterance::Total(26))
        );
    }

    #[test]
    fn junk_and_low_confidence_are_rejected() {
        let book = PhraseBook::full();
        let t = Thresholds::default();
        for text in ["", "[unk]", "[unk] sixty", "sixty [unk]"] {
            assert_eq!(
                decide(&book, &rec(text, 1.0), ANY_TOTAL, &t),
                Decision::Reject(Rejection::NotUnderstood),
                "{text:?}"
            );
        }
        assert_eq!(
            decide(&book, &rec("forty five", 0.3), ANY_TOTAL, &t),
            Decision::Reject(Rejection::TooUncertain(Utterance::Total(45)))
        );
    }

    #[test]
    fn total_contradicting_state_is_rejected() {
        let book = PhraseBook::full();
        let d = decide(
            &book,
            &rec("sixty", 1.0),
            Expect::Total {
                remaining: Some(40),
            },
            &Thresholds::default(),
        );
        assert_eq!(
            d,
            Decision::Reject(Rejection::NotValidNow(Utterance::Total(60)))
        );
    }

    #[test]
    fn doubtful_yes_is_ignored_not_confirmed() {
        let book = PhraseBook::full();
        let t = Thresholds::default();
        assert_eq!(
            decide(&book, &rec("yes", 0.7), Expect::Confirm, &t),
            Decision::Reject(Rejection::TooUncertain(Utterance::Command(Command::Yes)))
        );
        assert_eq!(
            decide(&book, &rec("yes", 0.95), Expect::Confirm, &t),
            Decision::Accept(Utterance::Command(Command::Yes))
        );
    }

    #[test]
    fn no_word_data_means_ask() {
        let book = PhraseBook::full();
        let r = Recognition {
            text: "forty five".into(),
            words: Vec::new(),
            alternatives: Vec::new(),
        };
        let t = Thresholds {
            confirm: 0.0,
            ..Thresholds::default()
        };
        assert_eq!(
            decide(&book, &r, ANY_TOTAL, &t),
            Decision::Confirm(Utterance::Total(45))
        );
    }
}
