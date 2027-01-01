//! Cuts text into the pieces the model knows, and back. This is the byte-level pair merging of GPT-2 with the splitting
//! rule of Qwen 2 or Hunyuan.

use crate::{Res, gguf::Gguf};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

/// Much faster than the standard hash for small keys. The keys come from the verified model file, not from strangers.
#[derive(Default)]
struct Quick(u64);
impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut all = [0; 8];
            all[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(all));
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n.into());
    }
}
type Map<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

/// How text is split before pairs are merged.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Qwen,
    Hunyuan,
}

pub struct Words {
    pub rule: Rule,
    /// The bytes of every piece, one after another, and where each ends.
    bytes: Vec<u8>,
    ends: Vec<u32>,
    single: [u32; 256],
    /// Two neighboring pieces that become one: which comes first, and the result.
    merges: Map<u64, (u32, u32)>,
    special: Map<Vec<u8>, u32>,
}

/// GPT-2 writes every byte as a visible character. This is the byte for such a character.
fn byte_of(c: char) -> Option<u8> {
    let plain = |b: u32| matches!(b, 33..=126 | 161..=172 | 174..=255);
    match c as u32 {
        n @ 0..=255 if plain(n) => Some(n as u8),
        n @ 256.. => (0..256).filter(|&b| !plain(b)).nth(n as usize - 256).map(|b| b as u8),
        _ => None,
    }
}

fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

impl Words {
    pub fn load(g: &Gguf) -> Res<Self> {
        let rule = match (g.text("tokenizer.ggml.model")?, g.text("tokenizer.ggml.pre")?) {
            (b"gpt2", b"qwen2") => Rule::Qwen,
            (b"gpt2", b"hunyuan-dense") => Rule::Hunyuan,
            _ => return Err("this kind of tokenizer is not supported".into()),
        };
        let names = g.texts("tokenizer.ggml.tokens")?;
        let Some(crate::gguf::Value::Ints(kinds)) = g.settings.get("tokenizer.ggml.token_type") else {
            return Err("the model file does not say which pieces are special".into());
        };
        if kinds.len() != names.len() {
            return Err("the model file has a damaged word list".into());
        }
        // Visible characters are below 512, so a table beats the search in `byte_of`.
        let table: Vec<Option<u8>> = (0..512).map(|n| char::from_u32(n).and_then(byte_of)).collect();
        let mut words = Self {
            rule,
            bytes: Vec::new(),
            ends: Vec::new(),
            single: [u32::MAX; 256],
            merges: Map::default(),
            special: Map::default(),
        };
        let mut ids: Map<&[u8], u32> = Map::default();
        ids.reserve(names.len());
        for (id, (&name, &kind)) in names.iter().zip(kinds).enumerate() {
            let id = id as u32;
            let start = words.bytes.len();
            if kind == 1 {
                for c in std::str::from_utf8(name)?.chars() {
                    let byte = table.get(c as usize).copied().flatten();
                    words.bytes.push(byte.ok_or("the word list has an unknown character")?);
                }
                ids.insert(name, id);
                if let [byte] = words.bytes[start..] {
                    words.single[usize::from(byte)] = id;
                }
            } else {
                words.special.insert(name.to_vec(), id);
            }
            words.ends.push(words.bytes.len() as u32);
        }
        // Some bytes never occur in text, and Hunyuan leaves out the carriage return. Such a byte is skipped.
        let needed = |b: usize| b != 13 && !matches!(b, 0xc0 | 0xc1 | 0xf5..);
        if (0..256).any(|b| needed(b) && words.single[b] == u32::MAX) {
            return Err("the word list does not cover all text".into());
        }
        let merges = g.texts("tokenizer.ggml.merges")?;
        words.merges.reserve(merges.len());
        let mut joined = Vec::new();
        for (rank, merge) in merges.iter().enumerate() {
            let space = merge
                .iter()
                .position(|&b| b == b' ')
                .ok_or("the model file has a damaged merge list")?;
            let (a, b) = (&merge[..space], &merge[space + 1..]);
            joined.clear();
            joined.extend_from_slice(a);
            joined.extend_from_slice(b);
            // A word list that was cut down can keep merges whose pieces are gone. They can never apply.
            if let (Some(&a), Some(&b), Some(&both)) = (ids.get(a), ids.get(b), ids.get(joined.as_slice())) {
                words.merges.entry(pair(a, b)).or_insert((rank as u32, both));
            }
        }
        Ok(words)
    }

    pub fn special(&self, name: &str) -> Res<u32> {
        Ok(*self
            .special
            .get(name.as_bytes())
            .ok_or_else(|| format!("the model has no piece {name}"))?)
    }

    /// The text of a piece. It can end inside a character. Special pieces have none.
    pub fn bytes(&self, id: u32) -> &[u8] {
        let id = id as usize;
        let start = if id == 0 { 0 } else { self.ends[id - 1] as usize };
        &self.bytes[start..self.ends[id] as usize]
    }

    /// Adds the pieces of `text` to `out`. Names of special pieces inside it are ordinary text.
    pub fn cut(&self, text: &str, out: &mut Vec<u32>) {
        let chars: Vec<char> = match self.rule {
            Rule::Qwen => text.nfc().collect(),
            Rule::Hunyuan => text.chars().collect(),
        };
        let mut at = 0;
        let mut part = String::new();
        while at < chars.len() {
            let end = at
                + match self.rule {
                    Rule::Qwen => split(&chars[at..]),
                    Rule::Hunyuan => split_hunyuan(&chars, at),
                };
            part.clear();
            part.extend(&chars[at..end]);
            self.merge(part.as_bytes(), out);
            at = end;
        }
    }

    /// Joins neighbors, always the pair that comes first in the model's list, until none is left.
    fn merge(&self, text: &[u8], out: &mut Vec<u32>) {
        const GONE: u32 = u32::MAX;
        let mut ids: Vec<u32> = text.iter().map(|&b| self.single[usize::from(b)]).collect();
        let mut next: Vec<usize> = (1..=ids.len()).collect();
        let mut before: Vec<usize> = (0..ids.len()).map(|i| i.wrapping_sub(1)).collect();
        let mut queue = BinaryHeap::new();
        let offer = |ids: &[u32], a: usize, b: usize, queue: &mut BinaryHeap<_>| {
            if let Some(&(rank, both)) = self.merges.get(&pair(ids[a], ids[b])) {
                queue.push(Reverse((rank, a, b, ids[a], ids[b], both)));
            }
        };
        for a in 1..ids.len() {
            offer(&ids, a - 1, a, &mut queue);
        }
        while let Some(Reverse((_, a, b, left, right, both))) = queue.pop() {
            if ids[a] != left || ids[b] != right || next[a] != b {
                continue; // One of the two was joined with another piece in the meantime.
            }
            ids[a] = both;
            ids[b] = GONE;
            next[a] = next[b];
            if next[a] < ids.len() {
                before[next[a]] = a;
                offer(&ids, a, next[a], &mut queue);
            }
            if before[a] < ids.len() {
                offer(&ids, before[a], a, &mut queue);
            }
        }
        out.extend(ids.into_iter().filter(|&id| id != GONE));
    }
}

fn is(c: char, group: GeneralCategoryGroup) -> bool {
    c.general_category_group() == group
}

fn letter(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic()
    } else {
        is(c, GeneralCategoryGroup::Letter)
    }
}

fn line(c: char) -> bool {
    matches!(c, '\r' | '\n')
}

/// Length of the first part of `text` under the rule of Qwen 2, which reads as a regular expression:
/// `(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+`
fn split(text: &[char]) -> usize {
    let run = |from: usize, is: &dyn Fn(char) -> bool| from + text[from..].iter().take_while(|&&c| is(c)).count();
    let symbol = |c: char| !c.is_whitespace() && !letter(c) && !c.is_numeric();
    let first = text[0];
    if first == '\'' {
        let low = |i: usize| text.get(i).map(char::to_ascii_lowercase);
        match (low(1), low(2)) {
            (Some('s' | 't' | 'm' | 'd'), _) => return 2,
            (Some('r'), Some('e')) | (Some('v'), Some('e')) | (Some('l'), Some('l')) => return 3,
            _ => {}
        }
    }
    if letter(first) {
        return run(0, &letter);
    }
    if first.is_numeric() {
        return 1;
    }
    if !line(first) && text.get(1).is_some_and(|&c| letter(c)) {
        return run(1, &letter);
    }
    let start = usize::from(first == ' ');
    if text.get(start).is_some_and(|&c| symbol(c)) {
        return run(run(start, &symbol), &line);
    }
    blank(text)
}

/// Length of the white space that `text` starts with, as `\s*[\r\n]+|\s+(?!\S)|\s+` takes it.
fn blank(text: &[char]) -> usize {
    let space = text.iter().take_while(|c| c.is_whitespace()).count();
    if let Some(last) = text[..space].iter().rposition(|&c| line(c)) {
        return last + 1;
    }
    if space < text.len() && space > 1 {
        space - 1
    } else {
        space
    }
}

/// Chinese characters and the letters of Japanese, as Hunyuan counts them.
fn eastern(c: char) -> bool {
    matches!(c, '一'..='龥' | '\u{3040}'..='\u{30ff}')
}

/// Length of the part of `text` that starts at `at` under the rule of Hunyuan. It first takes digits in groups of three
/// and runs of Chinese and Japanese apart. What is left, and each run, is split by this regular expression:
/// `[!-/:-@\[-`{-~][A-Za-z]+|[^\r\n\p{L}\p{P}\p{S}]?[\p{L}\p{M}]+| ?[\p{P}\p{S}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+`
fn split_hunyuan(text: &[char], at: usize) -> usize {
    let rest = &text[at..];
    if rest[0].is_numeric() {
        return rest.iter().take(3).take_while(|c| c.is_numeric()).count();
    }
    let side = eastern(rest[0]);
    let end = rest.iter().position(|&c| c.is_numeric() || eastern(c) != side);
    let text = &rest[..end.unwrap_or(rest.len())];
    // Characters that the expression does not match, such as invisible ones, stay together.
    (0..text.len())
        .find_map(|skipped| hunyuan_part(&text[skipped..]).map(|n| if skipped > 0 { skipped } else { n }))
        .unwrap_or(text.len())
}

fn hunyuan_part(text: &[char]) -> Option<usize> {
    let run = |from: usize, is: &dyn Fn(char) -> bool| from + text[from..].iter().take_while(|&&c| is(c)).count();
    let word = |c: char| letter(c) || is(c, GeneralCategoryGroup::Mark);
    let symbol = |c: char| is(c, GeneralCategoryGroup::Punctuation) || is(c, GeneralCategoryGroup::Symbol);
    let (first, second) = (text[0], text.get(1));
    if first.is_ascii_punctuation() && second.is_some_and(char::is_ascii_alphabetic) {
        return Some(run(1, &|c| c.is_ascii_alphabetic()));
    }
    if word(first) {
        return Some(run(0, &word));
    }
    if !line(first) && !symbol(first) && second.is_some_and(|&c| word(c)) {
        return Some(run(1, &word));
    }
    let start = usize::from(first == ' ');
    if text.get(start).is_some_and(|&c| symbol(c)) {
        return Some(run(run(start, &symbol), &line));
    }
    first.is_whitespace().then(|| blank(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<String> {
        cut_with(text, |chars, at| split(&chars[at..]))
    }

    fn cut_with(text: &str, length: impl Fn(&[char], usize) -> usize) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let (mut at, mut out) = (0, Vec::new());
        while at < chars.len() {
            let n = length(&chars, at);
            out.push(chars[at..at + n].iter().collect());
            at += n;
        }
        out
    }

    #[test]
    fn splits_like_the_original_rule() {
        assert_eq!(parts("It's 42, OK?"), ["It", "'s", " ", "4", "2", ",", " OK", "?"]);
        assert_eq!(parts("：\n\n四套“纳米服”"), ["：\n\n", "四套", "“纳米服", "”"]);
        assert_eq!(parts("a  b \n\n  c  "), ["a", " ", " b", " \n\n", " ", " c", "  "]);
        assert_eq!(parts("- one\r\n\tx\u{301}y"), ["-", " one", "\r\n", "\tx", "\u{301}y"]);
        assert_eq!(parts("we'LL 'tis '9"), ["we", "'LL", " '", "tis", " '", "9"]);
    }

    #[test]
    fn splits_like_the_rule_of_hunyuan() {
        let parts = |text| cut_with(text, split_hunyuan);
        assert_eq!(
            parts("It's 12345, (OK)?"),
            ["It", "'s", " ", "123", "45", ",", " (", "OK", ")?"]
        );
        assert_eq!(parts("a剑の・力b  中"), ["a", "剑の", "・", "力", "b", "  ", "中"]);
        assert_eq!(
            parts("：\n\nx\u{301}y  z \n "),
            ["：\n\n", "x\u{301}y", " ", " z", " \n", " "]
        );
        assert_eq!(
            parts("👍\u{200d}\u{200d}👍 \u{200b}a"),
            ["👍", "\u{200d}\u{200d}", "👍", " ", "\u{200b}a"]
        );
    }

    #[test]
    fn every_byte_has_a_visible_character() {
        let all: std::collections::HashSet<u8> = (0..512).filter_map(char::from_u32).filter_map(byte_of).collect();
        assert_eq!(all.len(), 256);
        assert_eq!(
            (byte_of('Ġ'), byte_of('Ċ'), byte_of('a')),
            (Some(b' '), Some(b'\n'), Some(b'a'))
        );
    }
}
