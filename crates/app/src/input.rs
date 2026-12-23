//! Typed totals: digits collected from the keyboard until Enter.

/// The digits typed so far for one visit total, at most three.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypedTotal {
    digits: String,
}

impl TypedTotal {
    pub const MAX_DIGITS: usize = 3;

    /// Adds a digit. Returns false (and ignores it) when three digits are
    /// already typed or `c` is not a digit. A leading zero is replaced, so
    /// "0" then "6" gives "6".
    pub fn push(&mut self, c: char) -> bool {
        if !c.is_ascii_digit() || self.digits.len() >= Self::MAX_DIGITS {
            return false;
        }
        if self.digits == "0" {
            self.digits.clear();
        }
        self.digits.push(c);
        true
    }

    /// Deletes the last digit. Returns false when nothing was typed.
    pub fn backspace(&mut self) -> bool {
        self.digits.pop().is_some()
    }

    pub fn clear(&mut self) {
        self.digits.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.digits.is_empty()
    }

    /// The digits as typed, for display.
    pub fn as_str(&self) -> &str {
        &self.digits
    }

    /// Takes the typed total, leaving the buffer empty. `None` if nothing
    /// was typed.
    pub fn take(&mut self) -> Option<u16> {
        let value = self.digits.parse().ok();
        self.digits.clear();
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_up_to_three_digits() {
        let mut t = TypedTotal::default();
        assert!(t.push('1'));
        assert!(t.push('4'));
        assert!(t.push('0'));
        assert!(!t.push('5'));
        assert_eq!(t.as_str(), "140");
        assert_eq!(t.take(), Some(140));
        assert!(t.is_empty());
        assert_eq!(t.take(), None);
    }

    #[test]
    fn ignores_non_digits_and_leading_zero() {
        let mut t = TypedTotal::default();
        assert!(!t.push('x'));
        assert!(t.push('0'));
        assert_eq!(t.as_str(), "0");
        assert!(t.push('6'));
        assert_eq!(t.as_str(), "6");
        assert!(t.backspace());
        assert!(!t.backspace());
        assert!(t.push('0'));
        assert_eq!(t.take(), Some(0), "0 is a valid total: no score");
    }
}
