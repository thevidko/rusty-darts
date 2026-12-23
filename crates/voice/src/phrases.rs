//! Every English phrase the player may say, and what it means.
//!
//! This is the only place that knows spoken English words. Another language
//! would add a sibling table with the same shape.
//!
//! Each meaning has *forms* (all accepted) and *fallbacks* (used only when
//! the model lacks a word in every form). [`PhraseBook::build`] checks the
//! vocabulary and reports what it had to drop, so nothing fails silently.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Command, Dart, Utterance};

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// The plain English words for 1–99, e.g. "forty", "twenty six".
pub fn number_words(n: u16) -> String {
    assert!((1..100).contains(&n), "number_words takes 1–99, got {n}");
    let n = usize::from(n);
    if n < 20 {
        ONES[n].to_string()
    } else if n % 10 == 0 {
        TENS[n / 10].to_string()
    } else {
        format!("{} {}", TENS[n / 10], ONES[n % 10])
    }
}

/// All accepted spoken forms of a visit total 0–180, most common first.
pub fn total_forms(total: u16) -> Vec<String> {
    let mut forms = Vec::new();
    match total {
        0 => forms.extend(["no score".to_string(), "zero".to_string()]),
        1..=99 => forms.push(number_words(total)),
        100 => forms.extend(["ton", "one hundred", "a hundred", "hundred"].map(String::from)),
        101..=180 => {
            let rest = total - 100;
            let words = number_words(rest);
            for hundred in ["one hundred", "a hundred", "hundred"] {
                forms.push(format!("{hundred} and {words}"));
                forms.push(format!("{hundred} {words}"));
            }
            if rest >= 10 {
                // "one forty", "one twenty six"
                forms.push(format!("one {words}"));
            } else {
                // "one oh five"
                forms.push(format!("one oh {words}"));
            }
            forms.push(format!("ton {words}"));
        }
        _ => {}
    }
    forms
}

/// Spoken forms of a dart, most common first.
pub fn dart_forms(dart: Dart) -> Vec<String> {
    match dart {
        Dart::Miss => vec!["miss".into(), "missed".into()],
        Dart::Single(n) => vec![format!("single {}", number_words(n.into()))],
        Dart::Double(n) => vec![format!("double {}", number_words(n.into()))],
        Dart::Treble(n) => {
            let w = number_words(n.into());
            vec![format!("treble {w}"), format!("triple {w}")]
        }
        Dart::OuterBull => vec!["outer bull".into(), "single bull".into()],
        Dart::Bull => vec!["bull".into(), "bullseye".into(), "double bull".into()],
    }
}

/// Forms and fallbacks of a command.
pub fn command_forms(command: Command) -> (Vec<&'static str>, Vec<&'static str>) {
    match command {
        Command::Undo => (vec!["undo"], vec!["take back", "go back", "cancel"]),
        Command::Bust => (vec!["bust"], vec!["busted"]),
        Command::Yes => (vec!["yes"], vec!["yeah", "correct"]),
        Command::No => (vec!["no"], vec!["nope", "wrong"]),
        Command::Remaining => (vec!["remaining"], vec!["what's left", "how many left"]),
        Command::Pause => (vec!["pause"], vec!["stop listening"]),
        Command::Resume => (vec!["resume"], vec!["start listening"]),
    }
}

pub const ALL_COMMANDS: [Command; 7] = [
    Command::Undo,
    Command::Bust,
    Command::Yes,
    Command::No,
    Command::Remaining,
    Command::Pause,
    Command::Resume,
];

/// Extra words that answer a count question: "none" for 0 (darts at a
/// double) and the ordinals for "which dart finished it?" (1–3). They are
/// not totals, so they live beside the phrase table, vocabulary-checked
/// like everything else.
pub const COUNT_WORDS: [(&str, u8); 4] = [("none", 0), ("first", 1), ("second", 2), ("third", 3)];

/// Every dart a player can call.
pub fn all_darts() -> Vec<Dart> {
    let mut darts = vec![Dart::Miss, Dart::OuterBull, Dart::Bull];
    for n in 1..=20 {
        darts.extend([Dart::Single(n), Dart::Double(n), Dart::Treble(n)]);
    }
    darts
}

/// A meaning with its accepted forms and its fallback forms.
#[derive(Debug, Clone)]
struct Entry {
    meaning: Utterance,
    forms: Vec<String>,
    fallbacks: Vec<String>,
}

fn all_entries() -> Vec<Entry> {
    let mut entries = Vec::new();
    for total in 0..=darts_core::totals::MAX_VISIT_TOTAL {
        // Impossible totals are kept so the recognizer can hear them and the
        // app can say why they are refused, instead of forcing the speech
        // onto a similar-sounding valid total.
        entries.push(Entry {
            meaning: Utterance::Total(total),
            forms: total_forms(total),
            fallbacks: Vec::new(),
        });
    }
    for dart in all_darts() {
        entries.push(Entry {
            meaning: Utterance::Dart(dart),
            forms: dart_forms(dart),
            fallbacks: Vec::new(),
        });
    }
    for command in ALL_COMMANDS {
        let (forms, fallbacks) = command_forms(command);
        entries.push(Entry {
            meaning: Utterance::Command(command),
            forms: forms.into_iter().map(String::from).collect(),
            fallbacks: fallbacks.into_iter().map(String::from).collect(),
        });
    }
    entries
}

/// What [`PhraseBook::build`] found while checking the vocabulary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VocabularyReport {
    /// Words the model does not know.
    pub missing_words: BTreeSet<String>,
    /// Meanings that use a fallback because every normal form had a missing
    /// word, with the fallback phrases now used.
    pub using_fallback: Vec<(Utterance, Vec<String>)>,
    /// Meanings that cannot be spoken at all with this model.
    pub unavailable: Vec<Utterance>,
}

impl VocabularyReport {
    pub fn is_clean(&self) -> bool {
        self.missing_words.is_empty()
    }
}

/// The table from spoken phrase to meaning, restricted to words the model
/// knows.
#[derive(Debug, Clone)]
pub struct PhraseBook {
    by_phrase: BTreeMap<String, Utterance>,
    by_meaning: BTreeMap<Utterance, Vec<String>>,
    /// [`COUNT_WORDS`] the model knows.
    count_words: BTreeMap<String, u8>,
}

impl PhraseBook {
    /// Builds the book with every phrase, assuming every word is known.
    pub fn full() -> Self {
        Self::build(|_| true).0
    }

    /// Builds the book, keeping only phrases whose every word satisfies
    /// `knows_word`.
    pub fn build(knows_word: impl Fn(&str) -> bool) -> (Self, VocabularyReport) {
        let mut report = VocabularyReport::default();
        let mut by_phrase = BTreeMap::new();
        let mut by_meaning: BTreeMap<Utterance, Vec<String>> = BTreeMap::new();
        let usable = |phrase: &str, report: &mut VocabularyReport| {
            let mut ok = true;
            for word in phrase.split(' ') {
                if !knows_word(word) {
                    report.missing_words.insert(word.to_string());
                    ok = false;
                }
            }
            ok
        };
        for entry in all_entries() {
            let mut kept: Vec<String> = entry
                .forms
                .iter()
                .filter(|f| usable(f, &mut report))
                .cloned()
                .collect();
            if kept.is_empty() && !entry.fallbacks.is_empty() {
                kept = entry
                    .fallbacks
                    .iter()
                    .filter(|f| usable(f, &mut report))
                    .cloned()
                    .collect();
                if !kept.is_empty() {
                    report.using_fallback.push((entry.meaning, kept.clone()));
                }
            }
            if kept.is_empty() {
                report.unavailable.push(entry.meaning);
                continue;
            }
            for phrase in &kept {
                let previous = by_phrase.insert(phrase.clone(), entry.meaning);
                assert!(previous.is_none(), "phrase {phrase:?} has two meanings");
            }
            by_meaning.insert(entry.meaning, kept);
        }
        let count_words = COUNT_WORDS
            .iter()
            .filter(|(w, _)| usable(w, &mut report))
            .map(|(w, n)| (w.to_string(), *n))
            .collect();
        (
            Self {
                by_phrase,
                by_meaning,
                count_words,
            },
            report,
        )
    }

    /// Looks up a complete utterance. Only an exact phrase matches; a number
    /// inside longer speech never does.
    pub fn parse(&self, text: &str) -> Option<Utterance> {
        let normalized = normalize(text);
        self.by_phrase.get(&normalized).copied()
    }

    /// The phrases that say `meaning`, preferred first. Empty if the model
    /// cannot say it.
    pub fn phrases_for(&self, meaning: Utterance) -> &[String] {
        self.by_meaning
            .get(&meaning)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The number a count word ("none", "first" …) stands for.
    pub fn count_word(&self, text: &str) -> Option<u8> {
        self.count_words.get(&normalize(text)).copied()
    }

    /// The known count words for `n`, e.g. "first" for 1.
    pub fn count_words_for(&self, n: u8) -> impl Iterator<Item = &str> {
        self.count_words
            .iter()
            .filter(move |(_, v)| **v == n)
            .map(|(w, _)| w.as_str())
    }

    /// Every distinct word used by any phrase (before vocabulary filtering
    /// when built with [`PhraseBook::full`]).
    pub fn words(&self) -> BTreeSet<&str> {
        self.by_phrase.keys().flat_map(|p| p.split(' ')).collect()
    }
}

/// Lowercases, trims and collapses whitespace.
pub fn normalize(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The canonical English text for a meaning, used in prompts such as
/// "Sixty?" and in reports.
pub fn canonical(meaning: Utterance) -> String {
    match meaning {
        Utterance::Total(t) => total_forms(t).into_iter().next().unwrap_or_default(),
        Utterance::Dart(d) => dart_forms(d).into_iter().next().unwrap_or_default(),
        Utterance::Command(c) => command_forms(c).0[0].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_forms_of_totals() {
        let book = PhraseBook::full();
        for (text, total) in [
            ("no score", 0),
            ("zero", 0),
            ("three", 3),
            ("twenty six", 26),
            ("sixty", 60),
            ("ton", 100),
            ("one hundred", 100),
            ("one hundred and forty", 140),
            ("one hundred forty", 140),
            ("hundred forty", 140),
            ("hundred and thirty", 130),
            ("a hundred and forty", 140),
            ("one forty", 140),
            ("ton forty", 140),
            ("one oh five", 105),
            ("one hundred and five", 105),
            ("one twenty one", 121),
            ("ton eighty", 180),
            ("one eighty", 180),
            ("one seventy one", 171),
        ] {
            assert_eq!(book.parse(text), Some(Utterance::Total(total)), "{text}");
        }
    }

    #[test]
    fn every_total_has_a_phrase() {
        let book = PhraseBook::full();
        for t in 0..=180 {
            assert!(!book.phrases_for(Utterance::Total(t)).is_empty(), "{t}");
        }
        assert_eq!(book.parse("one seventy nine"), Some(Utterance::Total(179)));
    }

    #[test]
    fn darts_and_commands() {
        let book = PhraseBook::full();
        let cases = [
            ("treble twenty", Utterance::Dart(Dart::Treble(20))),
            ("triple twenty", Utterance::Dart(Dart::Treble(20))),
            ("double sixteen", Utterance::Dart(Dart::Double(16))),
            ("single five", Utterance::Dart(Dart::Single(5))),
            ("bull", Utterance::Dart(Dart::Bull)),
            ("outer bull", Utterance::Dart(Dart::OuterBull)),
            ("miss", Utterance::Dart(Dart::Miss)),
            ("undo", Utterance::Command(Command::Undo)),
            ("bust", Utterance::Command(Command::Bust)),
            ("yes", Utterance::Command(Command::Yes)),
            ("no", Utterance::Command(Command::No)),
            ("remaining", Utterance::Command(Command::Remaining)),
            ("pause", Utterance::Command(Command::Pause)),
            ("resume", Utterance::Command(Command::Resume)),
        ];
        for (text, meaning) in cases {
            assert_eq!(book.parse(text), Some(meaning), "{text}");
        }
        assert_eq!(Dart::Bull.points(), 50);
        assert_eq!(Dart::OuterBull.points(), 25);
    }

    #[test]
    fn only_complete_utterances_match() {
        let book = PhraseBook::full();
        for text in [
            "i got sixty there",
            "sixty please",
            "[unk] sixty",
            "",
            "sixty [unk]",
        ] {
            assert_eq!(book.parse(text), None, "{text:?}");
        }
        assert_eq!(book.parse("  One   Forty "), Some(Utterance::Total(140)));
    }

    #[test]
    fn missing_words_fall_back_and_are_reported() {
        let (book, report) = PhraseBook::build(|w| w != "undo" && w != "triple");
        assert!(report.missing_words.contains("undo"));
        assert!(report.missing_words.contains("triple"));
        assert_eq!(book.parse("undo"), None);
        assert_eq!(
            book.parse("take back"),
            Some(Utterance::Command(Command::Undo))
        );
        assert!(
            report
                .using_fallback
                .iter()
                .any(|(m, _)| *m == Utterance::Command(Command::Undo))
        );
        // "treble" still covers trebles, so no fallback and nothing unavailable.
        assert_eq!(
            book.parse("treble ten"),
            Some(Utterance::Dart(Dart::Treble(10)))
        );
        assert!(report.unavailable.is_empty());
    }

    #[test]
    fn count_words_are_checked_too() {
        let book = PhraseBook::full();
        assert_eq!(book.count_word("Second"), Some(2));
        assert_eq!(book.count_words_for(0).collect::<Vec<_>>(), ["none"]);
        let (book, report) = PhraseBook::build(|w| w != "third");
        assert!(report.missing_words.contains("third"));
        assert_eq!(book.count_word("third"), None);
        assert_eq!(book.count_word("first"), Some(1));
    }

    #[test]
    fn unavailable_meanings_are_reported() {
        let (_, report) = PhraseBook::build(|w| w != "bust" && w != "busted");
        assert_eq!(report.unavailable, vec![Utterance::Command(Command::Bust)]);
    }

    #[test]
    fn canonical_text() {
        assert_eq!(canonical(Utterance::Total(60)), "sixty");
        assert_eq!(canonical(Utterance::Total(140)), "one hundred and forty");
        assert_eq!(canonical(Utterance::Total(0)), "no score");
    }
}
