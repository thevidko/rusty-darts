//! Turning a typed total into a visit (AGENTS.md "In total mode, ask after
//! the visit only for what cannot be inferred").
//!
//! 1. Refuse a total that cannot be scored or contradicts the game state.
//! 2. On a checkout, ask which dart finished it, if more than one is possible.
//! 3. Ask how many darts were thrown at a double, if more than one count is
//!    possible and double prompts are on. A single possible count is recorded
//!    without asking; with prompts off an open count is recorded as unknown.

use std::ops::RangeInclusive;

use darts_core::event::{InputSource, Visit};
use darts_core::totals::MAX_VISIT_TOTAL;
use darts_core::x01::{darts_at_double_range, is_bust, min_darts_to_finish, questions, reachable};

/// What the player entered for the visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Total(u16),
    /// "Bust" without a total.
    Bust,
}

/// Why a total is not recorded. Nothing changes; the player enters it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// More than 180.
    TooHigh(u16),
    /// Cannot be scored with three darts (163, 166, …, 179).
    Impossible(u16),
    /// Equals the remaining score, but that score has no checkout
    /// (a bogey number such as 169).
    NoCheckout(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// "Which dart finished it?"
    CheckoutDart(RangeInclusive<u8>),
    /// "How many darts were at a double?"
    DartsAtDouble(RangeInclusive<u8>),
}

impl Question {
    pub fn choices(&self) -> RangeInclusive<u8> {
        match self {
            Question::CheckoutDart(r) | Question::DartsAtDouble(r) => r.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Refuse(Refusal),
    Ask(Question),
    Record(Visit),
}

/// A visit being completed: the total is known, questions may follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisitFlow {
    player: usize,
    remaining: u16,
    points: Option<u16>,
    bust: bool,
    darts_thrown: u8,
    source: InputSource,
    double_prompts: bool,
    asking: Option<Question>,
}

impl VisitFlow {
    /// Starts a visit for `player` with `remaining` points left. Returns the
    /// flow (when a question follows) and the first step.
    pub fn begin(
        player: usize,
        remaining: u16,
        entry: Entry,
        source: InputSource,
        double_prompts: bool,
    ) -> (Option<VisitFlow>, Step) {
        let (points, bust) = match entry {
            Entry::Bust => (None, true),
            Entry::Total(p) => {
                if p > MAX_VISIT_TOTAL {
                    return (None, Step::Refuse(Refusal::TooHigh(p)));
                }
                if !reachable(p, 3) {
                    return (None, Step::Refuse(Refusal::Impossible(p)));
                }
                let bust = is_bust(remaining, p);
                if !bust && p == remaining && min_darts_to_finish(remaining).is_none() {
                    return (None, Step::Refuse(Refusal::NoCheckout(p)));
                }
                (Some(p), bust)
            }
        };
        let mut flow = VisitFlow {
            player,
            remaining,
            points,
            bust,
            darts_thrown: 3,
            source,
            double_prompts,
            asking: None,
        };
        if let Some(range) = questions(remaining, points, bust).checkout_dart {
            let q = Question::CheckoutDart(range);
            flow.asking = Some(q.clone());
            return (Some(flow), Step::Ask(q));
        }
        let step = flow.after_darts_known();
        let keep = matches!(step, Step::Ask(_));
        (keep.then_some(flow), step)
    }

    /// The question being asked.
    #[cfg(test)]
    pub fn question(&self) -> Option<&Question> {
        self.asking.as_ref()
    }

    /// Answers the current question. A choice outside the offered range is
    /// ignored and the question is asked again.
    pub fn answer(&mut self, choice: u8) -> Step {
        let Some(q) = self.asking.clone() else {
            return self.after_darts_known();
        };
        if !q.choices().contains(&choice) {
            return Step::Ask(q);
        }
        match q {
            Question::CheckoutDart(_) => {
                self.darts_thrown = choice;
                self.after_darts_known()
            }
            Question::DartsAtDouble(_) => {
                self.asking = None;
                Step::Record(self.visit(Some(choice)))
            }
        }
    }

    fn after_darts_known(&mut self) -> Step {
        let range =
            darts_at_double_range(self.remaining, self.points, self.darts_thrown, self.bust);
        let (lo, hi) = (*range.start(), *range.end());
        if lo == hi {
            self.asking = None;
            return Step::Record(self.visit(Some(lo)));
        }
        if !self.double_prompts {
            self.asking = None;
            return Step::Record(self.visit(None));
        }
        let q = Question::DartsAtDouble(range);
        self.asking = Some(q.clone());
        Step::Ask(q)
    }

    fn visit(&self, darts_at_double: Option<u8>) -> Visit {
        Visit {
            player: self.player,
            points: self.points,
            darts_thrown: self.darts_thrown,
            bust: self.bust,
            darts: None,
            darts_at_double,
            source: Some(self.source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_core::x01::judge_visit;

    fn begin(remaining: u16, entry: Entry, prompts: bool) -> (Option<VisitFlow>, Step) {
        VisitFlow::begin(0, remaining, entry, InputSource::Keyboard, prompts)
    }

    fn recorded(step: Step) -> Visit {
        match step {
            Step::Record(v) => v,
            other => panic!("expected a visit, got {other:?}"),
        }
    }

    #[test]
    fn refuses_impossible_and_contradicting_totals() {
        assert_eq!(
            begin(501, Entry::Total(179), true).1,
            Step::Refuse(Refusal::Impossible(179))
        );
        assert_eq!(
            begin(501, Entry::Total(181), true).1,
            Step::Refuse(Refusal::TooHigh(181))
        );
        assert_eq!(
            begin(501, Entry::Total(999), true).1,
            Step::Refuse(Refusal::TooHigh(999))
        );
        // 159 can be scored, but 159 left has no checkout.
        assert_eq!(
            begin(159, Entry::Total(159), true).1,
            Step::Refuse(Refusal::NoCheckout(159))
        );
        assert!(begin(501, Entry::Total(180), true).0.is_none());
    }

    #[test]
    fn ordinary_visit_far_from_a_double_records_zero_at_double() {
        let (flow, step) = begin(501, Entry::Total(60), true);
        assert!(flow.is_none());
        let v = recorded(step);
        assert_eq!(v.points, Some(60));
        assert_eq!(v.darts_thrown, 3);
        assert!(!v.bust);
        assert_eq!(
            v.darts_at_double,
            Some(0),
            "a single possible count is recorded"
        );
        assert_eq!(v.source, Some(InputSource::Keyboard));
    }

    #[test]
    fn total_that_busts_is_recorded_as_bust_with_points() {
        let v = recorded(begin(40, Entry::Total(45), false).1);
        assert!(v.bust);
        assert_eq!(v.points, Some(45));
        assert_eq!(v.darts_thrown, 3);
        // Leaves 1: bust.
        let (_, step) = begin(40, Entry::Total(39), false);
        assert!(recorded(step).bust);
    }

    #[test]
    fn bust_key_records_unknown_points() {
        let v = recorded(begin(301, Entry::Bust, true).1);
        assert!(v.bust);
        assert_eq!(v.points, None);
        assert_eq!(v.darts_at_double, Some(0));
    }

    #[test]
    fn checkout_asks_which_dart_then_darts_at_double() {
        // 40 can be finished with one dart.
        let (flow, step) = begin(40, Entry::Total(40), true);
        let mut flow = flow.unwrap();
        assert_eq!(step, Step::Ask(Question::CheckoutDart(1..=3)));
        let step = flow.answer(3);
        let Step::Ask(Question::DartsAtDouble(r)) = step else {
            panic!("expected darts at double, got {step:?}")
        };
        assert_eq!(*r.start(), 1);
        assert_eq!(*r.end(), 3);
        let v = recorded(flow.answer(2));
        assert_eq!(v.darts_thrown, 3);
        assert_eq!(v.darts_at_double, Some(2));
        assert!(judge_visit(40, &v).unwrap().checkout);
    }

    #[test]
    fn first_dart_checkout_needs_no_double_question() {
        let (flow, _) = begin(40, Entry::Total(40), true);
        let mut flow = flow.unwrap();
        let v = recorded(flow.answer(1));
        assert_eq!(v.darts_thrown, 1);
        assert_eq!(v.darts_at_double, Some(1));
    }

    #[test]
    fn three_dart_only_checkout_asks_nothing_about_the_dart() {
        // 170 needs all three darts; exactly one is at a double (the bull).
        let (flow, step) = begin(170, Entry::Total(170), true);
        assert!(flow.is_none());
        let v = recorded(step);
        assert_eq!(v.darts_thrown, 3);
        assert_eq!(v.darts_at_double, Some(1));
    }

    #[test]
    fn prompts_off_records_unknown_when_ambiguous() {
        let (flow, step) = begin(40, Entry::Total(40), false);
        let mut flow = flow.unwrap();
        assert!(
            matches!(step, Step::Ask(Question::CheckoutDart(_))),
            "which dart is always asked"
        );
        let v = recorded(flow.answer(3));
        assert_eq!(v.darts_at_double, None, "unknown, never zero");
        // A single possible value is still recorded.
        let v = recorded(begin(170, Entry::Total(170), false).1);
        assert_eq!(v.darts_at_double, Some(1));
    }

    #[test]
    fn out_of_range_answer_repeats_the_question() {
        let (flow, _) = begin(100, Entry::Total(100), true);
        let mut flow = flow.unwrap();
        let q = flow.question().cloned().unwrap();
        assert_eq!(q, Question::CheckoutDart(2..=3));
        assert_eq!(flow.answer(1), Step::Ask(q));
    }

    #[test]
    fn every_recorded_visit_passes_the_rules() {
        // A sample of remaining scores: low finishes, the 2-dart range, the
        // 3-dart range, bogey numbers and scores without a checkout.
        let sample = [2u16, 7, 32, 40, 45, 50, 60, 70, 99, 130, 159, 170, 230, 501];
        let totals = [
            0u16, 1, 7, 26, 32, 40, 45, 50, 60, 70, 99, 100, 130, 140, 159, 170, 179, 180,
        ];
        for remaining in sample {
            for points in totals {
                let (flow, step) = begin(remaining, Entry::Total(points), true);
                let visit = match step {
                    Step::Refuse(_) => continue,
                    Step::Record(v) => v,
                    Step::Ask(_) => {
                        let mut flow = flow.unwrap();
                        let mut step = step;
                        loop {
                            match step {
                                Step::Ask(q) => step = flow.answer(*q.choices().end()),
                                Step::Record(v) => break v,
                                Step::Refuse(r) => panic!("{r:?}"),
                            }
                        }
                    }
                };
                judge_visit(remaining, &visit)
                    .unwrap_or_else(|e| panic!("{remaining} - {points}: {e:?} {visit:?}"));
            }
        }
    }
}
