//! What a recognition means for the game, decided on the UI thread.
//!
//! [`VoiceCtl`] knows the phrase book, the thresholds, an open "Sixty?"
//! question and whether voice is paused. Given the game's [`Context`] it
//! builds the grammar and turns each recognition into an [`Action`] for
//! the app to carry out with the same functions the keyboard uses. It has
//! no UI and no clock, so the whole flow is tested without a microphone.

use darts_core::totals;
use darts_voice::decision::{self, Decision, Rejection, Thresholds};
use darts_voice::grammar::{self, Expect};
use darts_voice::phrases::PhraseBook;
use darts_voice::recognizer::Recognition;
use darts_voice::risk::confusable_partner;
use darts_voice::{Command, Utterance};

/// What the game is waiting for, as far as voice is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Nothing to listen for (home, players…): the microphone is closed.
    Off,
    /// Settings › Voice: show what is heard, act on nothing.
    Test,
    /// A visit total for a player with `remaining` left. `turn` counts the
    /// match's events, so every new visit is a new context even when the
    /// score is the same.
    Scoring { remaining: u16, turn: u64 },
    /// A question after a visit: a number from `min` to `max`.
    Question { min: u8, max: u8 },
    /// The match is won or over: only "undo".
    MatchOver,
}

impl Context {
    pub fn listens(self) -> bool {
        self != Context::Off
    }
}

/// An open "Sixty?" question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    /// The guess.
    pub meaning: Utterance,
    /// For a -teen/-ty total whose partner also fits: both totals, lower
    /// first ("14 or 40?").
    pub either: Option<(u16, u16)>,
}

/// A keyboard or click answer to the open question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// One of the two totals of a "14 or 40?" question.
    Total(u16),
}

/// Why nothing was recorded after a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dropped {
    /// "No", or a key that said no.
    Declined,
    /// No answer in time.
    NoAnswer,
}

/// What the app should do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Nothing, and nothing shown (background talk, an old result).
    Ignore,
    /// Record this visit total. `heard` is the recognized text.
    Record {
        total: u16,
        heard: String,
    },
    Bust {
        heard: String,
    },
    Undo,
    /// Answer the post-visit question.
    Answer(u8),
    /// "Undo" during a question: forget the visit, like Esc.
    CancelQuestion,
    /// Show and say the remaining score.
    Remaining,
    /// Show "Sixty?" (or "14 or 40?") and wait.
    Ask(Pending),
    /// The question closed without recording.
    Dropped(Dropped),
    /// A total that is not possible now, with the reason.
    Refused {
        total: u16,
        remaining: Option<u16>,
    },
    Paused,
    Resumed,
    /// Settings test: what was heard and what it would do.
    Test {
        heard: String,
        confidence: f32,
        decision: Decision,
    },
}

#[derive(Debug, Clone, Default)]
pub struct VoiceCtl {
    pub book: Option<PhraseBook>,
    pub thresholds: Thresholds,
    pub pending: Option<Pending>,
    pub paused: bool,
    generation: u64,
    grammar: Vec<String>,
    ctx: Option<Context>,
}

impl VoiceCtl {
    pub fn new(book: PhraseBook, thresholds: Thresholds) -> Self {
        Self {
            book: Some(book),
            thresholds,
            ..Self::default()
        }
    }

    /// The generation of the grammar last handed out.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// What the recognizer should expect in `ctx`, or `None` when only a
    /// fixed phrase list applies (paused, match over, off).
    pub fn expect(&self, ctx: Context) -> Option<Expect> {
        if let Some(p) = self.pending {
            return Some(match (p.either, p.meaning) {
                (Some(_), Utterance::Total(guess)) => Expect::Either {
                    first: guess,
                    second: confusable_partner(guess).unwrap_or(guess),
                },
                _ => Expect::Confirm,
            });
        }
        if self.paused {
            return None;
        }
        match ctx {
            Context::Scoring { remaining, .. } => Some(Expect::Total {
                remaining: Some(remaining),
            }),
            Context::Question { min, max } => Some(Expect::Count { min, max }),
            Context::Test => Some(Expect::Total { remaining: None }),
            Context::Off | Context::MatchOver => None,
        }
    }

    /// The phrase list for `ctx`.
    pub fn grammar_for(&self, ctx: Context) -> Vec<String> {
        let Some(book) = &self.book else {
            return Vec::new();
        };
        if let Some(e) = self.expect(ctx) {
            return grammar::grammar(book, e);
        }
        let only = |c| book.phrases_for(Utterance::Command(c)).to_vec();
        match ctx {
            Context::Off => Vec::new(),
            _ if self.paused => only(Command::Resume),
            _ => only(Command::Undo),
        }
    }

    /// The grammar for `ctx` with a new generation, if the context or the
    /// grammar changed since the last call. Results heard under an older
    /// generation are dropped.
    pub fn sync(&mut self, ctx: Context) -> Option<(u64, Vec<String>)> {
        let g = self.grammar_for(ctx);
        if g == self.grammar && self.ctx == Some(ctx) {
            return None;
        }
        self.generation += 1;
        self.grammar = g.clone();
        self.ctx = Some(ctx);
        Some((self.generation, g))
    }

    /// Forgets an open question (the keyboard moved on).
    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    /// Decides what a recognition heard under grammar `generation` means
    /// in `ctx`.
    pub fn heard(&mut self, generation: u64, rec: &Recognition, ctx: Context) -> Action {
        if generation != self.generation {
            // Heard under an older game state.
            return Action::Ignore;
        }
        let Some(book) = &self.book else {
            return Action::Ignore;
        };
        let t = self.thresholds;
        match ctx {
            Context::Off => return Action::Ignore,
            Context::Test => {
                let d = decision::decide(book, rec, Expect::Total { remaining: None }, &t);
                return Action::Test {
                    heard: rec.text.clone(),
                    confidence: decision::confidence(rec),
                    decision: d,
                };
            }
            _ => {}
        }
        if self.pending.is_some() {
            let expect = self.expect(ctx).unwrap_or(Expect::Confirm);
            return match decision::decide(book, rec, expect, &t) {
                Decision::Accept(Utterance::Command(Command::Yes)) => {
                    self.resolve(Answer::Yes, ctx, &rec.text)
                }
                Decision::Accept(Utterance::Command(Command::No | Command::Undo)) => {
                    self.resolve(Answer::No, ctx, &rec.text)
                }
                Decision::Accept(Utterance::Total(n)) => {
                    self.resolve(Answer::Total(n), ctx, &rec.text)
                }
                // Not a clear answer: the question stays open.
                _ => Action::Ignore,
            };
        }
        if self.paused {
            // Only "resume" is in the grammar; still check it fully.
            let d = decision::decide(book, rec, Expect::Total { remaining: None }, &t);
            return if d == Decision::Accept(Utterance::Command(Command::Resume)) {
                self.paused = false;
                Action::Resumed
            } else {
                Action::Ignore
            };
        }
        let expect = match self.expect(ctx) {
            Some(e) => e,
            // Match over: "undo" or nothing.
            None => Expect::Confirm,
        };
        match decision::decide(book, rec, expect, &t) {
            Decision::Accept(m) => self.apply(m, ctx, &rec.text),
            Decision::Confirm(m) => {
                if ctx == Context::MatchOver && m != Utterance::Command(Command::Undo) {
                    return Action::Ignore;
                }
                let p = Pending {
                    meaning: m,
                    either: either_for(m, expect),
                };
                self.pending = Some(p);
                Action::Ask(p)
            }
            Decision::Reject(Rejection::NotValidNow(Utterance::Total(total))) => match ctx {
                Context::Scoring { remaining, .. } => Action::Refused {
                    total,
                    remaining: Some(remaining),
                },
                _ => Action::Ignore,
            },
            Decision::Reject(_) => Action::Ignore,
        }
    }

    /// Answers the open question by voice, key or click.
    pub fn resolve(&mut self, answer: Answer, ctx: Context, heard: &str) -> Action {
        let Some(p) = self.pending.take() else {
            return Action::Ignore;
        };
        let meaning = match answer {
            Answer::Yes => p.meaning,
            Answer::No => return Action::Dropped(Dropped::Declined),
            Answer::Total(n) => match p.either {
                Some((a, b)) if n == a || n == b => Utterance::Total(n),
                _ => {
                    // Not one of the offered totals: keep asking.
                    self.pending = Some(p);
                    return Action::Ignore;
                }
            },
        };
        // The answer stands for what was asked about, not the word "yes".
        let heard = match answer {
            Answer::Yes => darts_voice::phrases::canonical(p.meaning),
            _ => heard.to_string(),
        };
        self.apply(meaning, ctx, &heard)
    }

    /// The question timed out.
    pub fn expire(&mut self) -> Action {
        match self.pending.take() {
            Some(_) => Action::Dropped(Dropped::NoAnswer),
            None => Action::Ignore,
        }
    }

    fn apply(&mut self, m: Utterance, ctx: Context, heard: &str) -> Action {
        let heard = heard.to_string();
        match (m, ctx) {
            (Utterance::Total(total), Context::Scoring { .. }) => Action::Record { total, heard },
            (Utterance::Total(n), Context::Question { min, max }) => {
                match u8::try_from(n).ok().filter(|n| (min..=max).contains(n)) {
                    Some(n) => Action::Answer(n),
                    None => Action::Ignore,
                }
            }
            (Utterance::Command(Command::Undo), Context::Question { .. }) => Action::CancelQuestion,
            (Utterance::Command(Command::Undo), _) => Action::Undo,
            (Utterance::Command(Command::Bust), Context::Scoring { .. }) => Action::Bust { heard },
            (Utterance::Command(Command::Remaining), Context::Scoring { .. }) => Action::Remaining,
            (Utterance::Command(Command::Pause), Context::Scoring { .. }) => {
                self.paused = true;
                Action::Paused
            }
            _ => Action::Ignore,
        }
    }
}

/// "14 or 40?" when the guess is a -teen/-ty total whose partner would
/// also be valid now.
fn either_for(m: Utterance, expect: Expect) -> Option<(u16, u16)> {
    let Utterance::Total(t) = m else { return None };
    let p = confusable_partner(t)?;
    if !totals::is_possible_total(p) || !grammar::is_valid(Utterance::Total(p), expect) {
        return None;
    }
    Some((t.min(p), t.max(p)))
}
