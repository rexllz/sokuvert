//! The text that is being typed.

#[derive(Default)]
pub struct Field {
    pub text: String,
    /// Byte position of the caret. Always between two characters.
    pub caret: usize,
    /// What an input method is still composing. It is shown at the caret but does not belong to the text yet.
    pub composing: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
}

/// The most text a field takes. It is far more than fits on the screen and keeps a wrong paste from taking minutes.
const LIMIT: usize = 20_000;

impl Field {
    pub fn insert(&mut self, text: &str) {
        let clean: String = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
        if self.text.len() + clean.len() <= LIMIT {
            self.text.insert_str(self.caret, &clean);
            self.caret += clean.len();
        }
    }

    /// Where the caret would be after a movement.
    fn target(&self, to: Move) -> usize {
        let (before, after) = self.text.split_at(self.caret);
        let word = |c: &char| c.is_alphanumeric();
        // Skips what lies between words, then one word.
        let jump = |chars: &mut dyn Iterator<Item = char>| {
            let (mut len, mut inside) = (0, false);
            for c in chars {
                if inside && !word(&c) {
                    break;
                }
                inside |= word(&c);
                len += c.len_utf8();
            }
            len
        };
        match to {
            Move::Left => self.caret - before.chars().next_back().map_or(0, char::len_utf8),
            Move::Right => self.caret + after.chars().next().map_or(0, char::len_utf8),
            Move::WordLeft => self.caret - jump(&mut before.chars().rev()),
            Move::WordRight => self.caret + jump(&mut after.chars()),
            Move::LineStart => before.rfind('\n').map_or(0, |n| n + 1),
            Move::LineEnd => self.caret + after.find('\n').unwrap_or(after.len()),
        }
    }

    pub fn go(&mut self, to: Move) {
        self.caret = self.target(to);
    }

    /// Deletes everything between the caret and where `to` leads.
    pub fn erase(&mut self, to: Move) {
        let target = self.target(to);
        let (from, to) = (target.min(self.caret), target.max(self.caret));
        self.text.replace_range(from..to, "");
        self.caret = from;
    }

    /// The input method asks to remove text around the caret, in bytes.
    pub fn erase_around(&mut self, before: usize, after: usize) {
        let (from, to) = (
            self.caret.saturating_sub(before),
            (self.caret + after).min(self.text.len()),
        );
        if self.text.is_char_boundary(from) && self.text.is_char_boundary(to) {
            self.text.replace_range(from..to, "");
            self.caret = from;
        }
    }

    /// The text as it is shown, and the place of the caret in it.
    pub fn shown(&self) -> (String, usize) {
        let mut text = self.text.clone();
        text.insert_str(self.caret, &self.composing);
        (text, self.caret + self.composing.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_keeps_whole_characters() {
        let mut f = Field::default();
        f.insert("买 two\u{7} 剑s");
        assert_eq!((f.text.as_str(), f.caret), ("买 two 剑s", 12));
        f.go(Move::WordLeft);
        assert_eq!(f.caret, 8);
        f.erase(Move::WordLeft);
        assert_eq!((f.text.as_str(), f.caret), ("买 剑s", 4));
        f.erase(Move::Right);
        f.erase(Move::Left);
        assert_eq!((f.text.as_str(), f.caret), ("买s", 3));
        f.erase_around(1, 0);
        assert_eq!(f.text, "买s", "half a character cannot be removed");
        f.erase_around(3, 9);
        assert_eq!((f.text.as_str(), f.caret), ("", 0));
        for to in [
            Move::Left,
            Move::Right,
            Move::WordLeft,
            Move::WordRight,
            Move::LineStart,
            Move::LineEnd,
        ] {
            f.go(to);
            f.erase(to);
            assert_eq!(f.caret, 0);
        }
    }

    #[test]
    fn lines_and_composing_text() {
        let mut f = Field::default();
        f.insert("one\ntwo");
        f.go(Move::LineStart);
        assert_eq!(f.caret, 4);
        f.composing = "ni".into();
        assert_eq!(f.shown(), ("one\nnitwo".into(), 6));
        f.go(Move::LineEnd);
        assert_eq!(f.caret, 7);
        f.insert(&"x".repeat(LIMIT));
        assert_eq!(f.text.len(), 7);
    }
}
