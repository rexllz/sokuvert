//! Cuts a long text into pieces that the model translates well, and that can be translated side by side.

use std::ops::Range;

/// The most for a piece in quarter words. A letter of an alphabet counts one, a Chinese character three. Smaller pieces
/// are done sooner, because more of them share the way to the memory, but the model needs some context. In 130 passages in
/// five directions, 500 gave translations as good as 1000, and 250 slightly worse ones.
const SIZE: usize = 500;

fn weight(c: char) -> usize {
    if c < '\u{2e80}' { 1 } else { 3 }
}

/// How good it is to cut between `before` and `after`, where `gap` is the white space in between.
fn fitness(before: char, gap: &str, after: Option<char>) -> u32 {
    let ends = matches!(
        before,
        '.' | '!' | '?' | ':' | ';' | '"' | ')' | '。' | '！' | '？' | '；' | '”' | '…' | '：'
    );
    let strong = matches!(before, '。' | '！' | '？' | '；');
    match gap.matches('\n').count() {
        2.. => 5,
        1 if ends => 4,
        // Something like "v. 2" or "e.g. this" is not the end of a sentence.
        0 if strong || ends && !gap.is_empty() && after.is_some_and(|c| !c.is_lowercase() && !c.is_numeric()) => 3,
        1 => 2,
        0 if !gap.is_empty() => 1,
        _ => 0,
    }
}

/// The places of the pieces in `text`. Only white space lies between them.
pub fn cut(text: &str) -> Vec<Range<usize>> {
    let (mut pieces, mut start) = (Vec::new(), 0);
    let mut left: usize = text.chars().map(weight).sum();
    while start < text.len() {
        let rest = &text[start..];
        // All pieces should be done at about the same time, so they get about the same size.
        let aim = left / left.div_ceil(SIZE).max(1);
        let (mut size, mut best) = (0, None);
        let mut characters = rest.char_indices().peekable();
        while let Some((i, c)) = characters.next() {
            size += weight(c);
            if size > SIZE && best.is_some() {
                break;
            }
            let end = i + c.len_utf8();
            let gap = &rest[end..][..rest[end..].len() - rest[end..].trim_start().len()];
            let after = rest[end + gap.len()..].chars().next();
            let fit = fitness(c, gap, after);
            let far = size.abs_diff(aim);
            if size >= aim / 2 && best.is_none_or(|(_, _, f, d)| fit > f || fit == f && far <= d) {
                best = Some((end, end + gap.len(), fit, far));
            }
            while characters.next_if(|(_, c)| c.is_whitespace()).is_some() {
                size += 1;
            }
        }
        let (end, next) = match best {
            Some((end, next, ..)) if size > SIZE => (end, next),
            _ => (rest.trim_end().len(), rest.len()),
        };
        pieces.push(start..start + end);
        left -= rest[..next].chars().map(weight).sum::<usize>().min(left);
        start += next;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str) -> Vec<&str> {
        let places = cut(text);
        let mut last = 0;
        for p in &places {
            assert!(text[last..p.start].chars().all(char::is_whitespace));
            assert!(!p.is_empty() && text[p.clone()].trim() == &text[p.clone()]);
            assert!(text[p.clone()].chars().map(weight).sum::<usize>() <= SIZE + 3);
            last = p.end;
        }
        assert!(text[last..].trim().is_empty());
        places.into_iter().map(|p| &text[p]).collect()
    }

    #[test]
    fn short_texts_stay_whole() {
        for text in ["Hello", "One.\n\nTwo.\n\nThree.", "一句话。另一句。"] {
            assert_eq!(check(text), [text]);
        }
        assert!(cut("").is_empty());
    }

    #[test]
    fn cuts_between_paragraphs_before_sentences_before_words() {
        let paragraph = "This is a sentence of e.g. 42 letters, v. 2. ".repeat(9);
        let text = format!("{}\n\n  {}", paragraph.trim(), paragraph.trim());
        assert_eq!(check(&text), [paragraph.trim(), paragraph.trim()]);
        for piece in check(&"The gate is locked at night. Ask for the key! ".repeat(60)) {
            assert!(piece.ends_with(['.', '!']) && piece.len() > SIZE / 3, "{piece}");
        }
        for piece in check(&"大门晚上上锁。请向守卫要钥匙！".repeat(60)) {
            assert!(piece.ends_with(['。', '！']), "{piece}");
        }
        assert!(check(&"word ".repeat(900)).iter().all(|p| p.ends_with("word")));
    }

    #[test]
    fn cuts_even_without_any_gap() {
        assert_eq!(check(&"x".repeat(5000)).concat().len(), 5000);
        assert_eq!(check(&"字".repeat(5000)).concat().chars().count(), 5000);
    }
}
