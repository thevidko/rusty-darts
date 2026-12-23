//! Every caller text in one place: what is shown when no recording exists,
//! and the wording a voice pack is generated from.
//!
//! To add a language, add a sibling of this module and select it by the
//! pack's `language`.

use crate::phrase::{MAX_SCORE, Phrase};

/// The text shown on screen when a phrase has no recording.
pub fn display(phrase: Phrase) -> String {
    match phrase {
        Phrase::Score(0) => "No score".into(),
        Phrase::Score(n) => n.to_string(),
        Phrase::TonEighty => format!("{MAX_SCORE}!"),
        Phrase::Remaining(n) => format!("You require {n}"),
        Phrase::Ask(0) => "No score?".into(),
        Phrase::Ask(n) => format!("{n}?"),
        Phrase::Bust => "Bust".into(),
        Phrase::LegWon => "Game shot, and the leg".into(),
        Phrase::SetWon => "Game shot, and the set".into(),
        Phrase::MatchWon => "Game shot, and the match".into(),
        Phrase::Undo => "Score removed".into(),
        Phrase::Repeat => "Say again?".into(),
        Phrase::NotPossible => "Not possible".into(),
        Phrase::GameOn => "Game on".into(),
        Phrase::Paused => "Game paused".into(),
    }
}

/// The text a speech synthesiser reads to record `phrase`, worded the way a
/// darts caller says it (British English: "one hundred and forty").
/// Punctuation shapes the intonation.
pub fn spoken(phrase: Phrase) -> String {
    match phrase {
        Phrase::Score(0) => "No score.".into(),
        Phrase::Score(MAX_SCORE) => "One hundred and eighty!".into(),
        Phrase::Score(n) => format!("{}.", capitalise(&number_words(n.into()))),
        Phrase::TonEighty => "One hundred... and eighty!".into(),
        Phrase::Remaining(n) => format!("You require {}.", number_words(n)),
        Phrase::Ask(0) => "No score?".into(),
        Phrase::Ask(n) => format!("{}?", capitalise(&number_words(n.into()))),
        Phrase::Bust => "Bust!".into(),
        Phrase::LegWon => "Game shot, and the leg!".into(),
        Phrase::SetWon => "Game shot, and the set!".into(),
        Phrase::MatchWon => "Game shot, and the match!".into(),
        Phrase::Undo => "Score removed.".into(),
        Phrase::Repeat => "Say again?".into(),
        Phrase::NotPossible => "Not possible.".into(),
        Phrase::GameOn => "Game on!".into(),
        Phrase::Paused => "Game paused.".into(),
    }
}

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

/// A number below 1000 in British English words: 141 is "one hundred and
/// forty one". Larger numbers are written as digits.
pub fn number_words(n: u16) -> String {
    if n >= 1000 {
        return n.to_string();
    }
    let below_hundred = |n: u16| -> String {
        let n = usize::from(n);
        match n {
            0..=19 => ONES[n].to_string(),
            _ if n % 10 == 0 => TENS[n / 10].to_string(),
            _ => format!("{} {}", TENS[n / 10], ONES[n % 10]),
        }
    };
    let hundreds = n / 100;
    let rest = n % 100;
    match (hundreds, rest) {
        (0, _) => below_hundred(rest),
        (h, 0) => format!("{} hundred", ONES[usize::from(h)]),
        (h, r) => format!("{} hundred and {}", ONES[usize::from(h)], below_hundred(r)),
    }
}

fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_british_english() {
        assert_eq!(number_words(0), "zero");
        assert_eq!(number_words(7), "seven");
        assert_eq!(number_words(13), "thirteen");
        assert_eq!(number_words(30), "thirty");
        assert_eq!(number_words(41), "forty one");
        assert_eq!(number_words(100), "one hundred");
        assert_eq!(number_words(101), "one hundred and one");
        assert_eq!(number_words(140), "one hundred and forty");
        assert_eq!(number_words(141), "one hundred and forty one");
        assert_eq!(number_words(170), "one hundred and seventy");
        assert_eq!(number_words(501), "five hundred and one");
        assert_eq!(number_words(1000), "1000");
    }

    #[test]
    fn spoken_wording_sounds_like_a_caller() {
        assert_eq!(spoken(Phrase::Score(0)), "No score.");
        assert_eq!(spoken(Phrase::Score(60)), "Sixty.");
        assert_eq!(spoken(Phrase::Score(140)), "One hundred and forty.");
        assert_eq!(spoken(Phrase::Score(180)), "One hundred and eighty!");
        assert_eq!(
            spoken(Phrase::Remaining(141)),
            "You require one hundred and forty one."
        );
        assert_eq!(spoken(Phrase::Ask(60)), "Sixty?");
        assert_eq!(spoken(Phrase::Ask(0)), "No score?");
        assert_eq!(spoken(Phrase::LegWon), "Game shot, and the leg!");
    }

    #[test]
    fn display_text_uses_digits() {
        assert_eq!(display(Phrase::Score(0)), "No score");
        assert_eq!(display(Phrase::Score(140)), "140");
        assert_eq!(display(Phrase::Remaining(141)), "You require 141");
        assert_eq!(display(Phrase::Remaining(501)), "You require 501");
        assert_eq!(display(Phrase::Ask(60)), "60?");
        assert_eq!(display(Phrase::TonEighty), "180!");
    }

    #[test]
    fn every_phrase_has_text() {
        for p in Phrase::all() {
            assert!(!display(p).is_empty(), "{p:?}");
            assert!(!spoken(p).is_empty(), "{p:?}");
        }
    }
}
