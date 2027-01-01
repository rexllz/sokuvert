//! Cuts speech without an end into sentences.

use crate::{RATE, Res, Token};
use std::borrow::Cow;

/// A sentence is over if this much sound or this many tokens follow its mark. Before that, the mark can still change.
const SURE: usize = RATE * 7 / 10;
const SURE_TOKENS: usize = 3;
/// Without any mark, what was said is over after this long without a new word.
const PAUSE: usize = RATE * 12 / 10;
/// From this length on, a comma is enough, and from the second one on, the longest gap between two words.
const LONG: usize = 8 * RATE;
const LONGEST: usize = 13 * RATE;
/// How much sound without words is kept, because the next word may already have begun in it.
const LEAD: usize = RATE;
const EMPTY: usize = 3 * RATE;
/// Sound of the sentence before that is heard again, because the model misses the first word without it.
const CONTEXT: usize = RATE * 3 / 2;
/// The same word is recognized at most this much later when it is heard again.
const SHIFT: usize = RATE / 5;
/// Length of the pieces whose loudness is compared.
const FRAME: usize = RATE / 100;
/// Sound whose loudest sample is below the second number is made louder, because the model was trained with clear sound.
/// The output may be turned down to a tenth, which makes the sound a thousand times smaller.
const CLEAR: f32 = 0.1;
const MOST_GAIN: f32 = 2000.0;
/// Loudness below this is silence, even after that.
const SILENT: f32 = 1e-13;

/// What is new since the last time.
#[derive(Debug, Default, PartialEq)]
pub struct Heard {
    /// Sentences that are over.
    pub ended: Vec<String>,
    /// The current sentence so far. It can still change.
    pub open: String,
}

/// Speech that goes on.
#[derive(Default)]
pub struct Speech {
    sound: Vec<f32>,
    /// Words that are recognized up to this sample were part of an earlier sentence.
    done: usize,
    /// The last word of that sentence.
    last: String,
}

impl Speech {
    /// Takes the next part of the sound. `hear` is usually [`Recognizer::hear`](crate::Recognizer::hear).
    pub fn go_on(&mut self, more: &[f32], mut hear: impl FnMut(&[f32]) -> Res<Vec<Token>>) -> Res<Heard> {
        self.sound.extend_from_slice(more);
        let mut result = Heard::default();
        if is_silent(&self.sound[self.done..]) {
            self.forget(self.sound.len().saturating_sub(LEAD).max(self.done));
            return Ok(result);
        }
        let tokens = hear(&clear(&self.sound))?;
        let mut tokens = tokens.as_slice();
        loop {
            tokens = &tokens[self.old(tokens)..];
            if tokens.is_empty() {
                break;
            }
            let Some(count) = end(tokens, self.done, self.sound.len()) else {
                result.open = text(tokens);
                break;
            };
            let sentence = text(&tokens[..count]);
            if !sentence.is_empty() {
                result.ended.push(sentence.clone());
            }
            // A mark is recognized together with the next word, so the last word counts.
            let last = tokens[..count]
                .iter()
                .rfind(|t| !is_mark(&t.text))
                .unwrap_or(&tokens[0])
                .at;
            self.done = match tokens.get(count) {
                Some(next) => last.midpoint(next.at),
                None => (last + SHIFT).max(tokens[count - 1].at).min(self.sound.len()),
            };
            self.last = sentence
                .rsplit(|c: char| !c.is_alphanumeric())
                .find(|w| !w.is_empty())
                .unwrap_or_default()
                .to_lowercase();
            tokens = &tokens[count..];
        }
        if tokens.is_empty() && self.sound.len() - self.done > EMPTY {
            self.done = self.sound.len() - LEAD;
        }
        self.forget(self.done);
        Ok(result)
    }

    /// How many of the first tokens were part of the sentence before. A word is not always recognized at the same
    /// moment, so its end or all of it can come again a little later.
    fn old(&self, tokens: &[Token]) -> usize {
        let mut old = tokens.iter().take_while(|t| t.at <= self.done).count();
        if self.done == 0 {
            return old;
        }
        old += tokens[old..]
            .iter()
            .take_while(|t| !t.starts && !is_wide(&t.text) && !is_mark(&t.text))
            .count();
        let word = 1 + tokens
            .get(old + 1..)
            .unwrap_or_default()
            .iter()
            .take_while(|t| !t.starts)
            .count();
        if let Some(again) = tokens.get(old..old + word)
            && again[0].at <= self.done + SHIFT
            && again.iter().map(|t| t.text.as_str()).collect::<String>().to_lowercase() == self.last
        {
            old += word;
        }
        old
    }

    /// Drops the sound before `done`, except for the context.
    fn forget(&mut self, done: usize) {
        let gone = done.saturating_sub(CONTEXT);
        self.sound.drain(..gone);
        self.done = done - gone;
    }
}

/// The sound, loud enough for the model.
pub(crate) fn clear(sound: &[f32]) -> Cow<'_, [f32]> {
    let peak = sound.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let gain = (CLEAR / peak).clamp(1.0, MOST_GAIN);
    if gain > 1.0 {
        sound.iter().map(|v| v * gain).collect()
    } else {
        sound.into()
    }
}

pub(crate) fn is_silent(sound: &[f32]) -> bool {
    sound.chunks(FRAME).all(|f| loudness(f) < SILENT)
}

fn loudness(sound: &[f32]) -> f32 {
    let mean = sound.iter().sum::<f32>() / sound.len() as f32;
    sound.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / sound.len() as f32
}

fn is_mark(text: &str) -> bool {
    !text.is_empty() && !text.contains(char::is_alphanumeric) && text != "'" && text != "-"
}

/// How many of the tokens belong to what is over, if anything is.
fn end(tokens: &[Token], from: usize, to: usize) -> Option<usize> {
    let silent = |since: usize| to.saturating_sub(since);
    if silent(tokens.last()?.at) >= PAUSE {
        return Some(tokens.len());
    }
    let sure = |n: usize| tokens.len() - n >= SURE_TOKENS || silent(tokens[n - 1].at) >= SURE;
    let after = |marks: &str| {
        (1..=tokens.len())
            .rev()
            .filter(|&n| sure(n) && marks.contains(tokens[n - 1].text.as_str()) && !tokens[n - 1].text.is_empty())
            .find(|&n| !is_short_form(&tokens[..n]) && tokens.get(n).is_none_or(|t| t.starts || is_wide(&t.text)))
    };
    if let Some(n) = after(".?!。？！") {
        return Some(n);
    }
    if to - from > LONG
        && let Some(n) = after(",;:，；：")
    {
        return Some(n);
    }
    if to - from > LONGEST {
        let gap = |n: usize| tokens[n].at - tokens[n - 1].at;
        return (1..tokens.len())
            .filter(|&n| sure(n) && (tokens[n].starts || is_wide(&tokens[n].text)) && !is_mark(&tokens[n].text))
            .max_by_key(|&n| gap(n))
            .or(Some(tokens.len()));
    }
    None
}

/// Whether the last dot only shortens a title, as in "Mr. Smith".
fn is_short_form(tokens: &[Token]) -> bool {
    let Some((dot, before)) = tokens.split_last() else {
        return false;
    };
    let Some(word) = before.iter().rposition(|t| t.starts) else {
        return false;
    };
    let word: String = before[word..].iter().map(|t| t.text.as_str()).collect();
    dot.text == "." && ["mr", "mrs", "ms", "dr", "st", "prof"].contains(&word.to_lowercase().as_str())
}

fn is_wide(text: &str) -> bool {
    text.chars().next().is_some_and(|c| c >= '\u{2e80}')
}

fn is_korean(c: char) -> bool {
    matches!(c, '\u{ac00}'..='\u{d7a3}')
}

/// Puts tokens together, without the sounds of hesitation.
fn text(tokens: &[Token]) -> String {
    let mut text = String::new();
    let mut space = false;
    for (i, t) in tokens.iter().enumerate() {
        let alone = tokens.get(i + 1).is_none_or(|n| n.starts || is_wide(&n.text));
        if t.starts && alone && ["um", "uh", "呃", "嗯"].contains(&t.text.to_lowercase().as_str()) {
            continue;
        }
        if is_mark(&t.text) {
            // A mark whose words were left out goes with them.
            if text.ends_with(|c: char| c.is_alphanumeric()) {
                text += &t.text;
            }
            continue;
        }
        space |= t.starts;
        if t.text.is_empty() {
            continue;
        }
        // Korean has wide letters, but spaces between its words.
        if space
            && (!is_wide(&t.text) || t.text.starts_with(is_korean))
            && text.ends_with(|c: char| c.is_ascii() || is_korean(c))
        {
            text.push(' ');
        }
        space = false;
        text += &t.text;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(list: &[(&str, f32)]) -> Vec<Token> {
        let token = |&(t, at): &(&str, f32)| Token {
            text: t.trim_start_matches('_').into(),
            starts: t.starts_with('_'),
            at: (at * RATE as f32) as usize,
            sure: 1.0,
        };
        list.iter().map(token).collect()
    }

    fn ends(list: &[(&str, f32)], length: f32) -> Option<usize> {
        end(&tokens(list), 0, (length * RATE as f32) as usize)
    }

    #[test]
    fn writes_words_marks_and_characters() {
        let all = [
            ("_So", 0.1),
            ("_,", 0.2),
            ("_um", 0.3),
            ("_,", 0.4),
            ("_um", 0.5),
            ("brella", 0.6),
            ("_don", 0.7),
        ];
        assert_eq!(text(&tokens(&all)), "So, umbrella don");
        let all = [
            ("_I", 0.1),
            ("'", 0.2),
            ("m", 0.3),
            ("_", 0.4),
            ("H", 0.5),
            ("i", 0.6),
            ("_!", 0.7),
        ];
        assert_eq!(text(&tokens(&all)), "I'm Hi!");
        let all = [
            ("_嗯", 0.1),
            ("_，", 0.2),
            ("_用", 0.3),
            ("_Linux", 0.4),
            ("_吧", 0.5),
            ("_。", 0.6),
        ];
        assert_eq!(text(&tokens(&all)), "用Linux吧。");
        let all = [("_이", 0.1), ("제", 0.2), ("_보", 0.3), ("여줍니다", 0.4), (".", 0.5)];
        assert_eq!(text(&tokens(&all)), "이제 보여줍니다.");
    }

    #[test]
    fn a_sentence_is_over_once_enough_follows() {
        let said = [("_Yes", 0.5), ("_.", 0.6)];
        assert_eq!(ends(&said, 0.9), None);
        assert_eq!(ends(&said, 1.4), Some(2));
        let more = [said.as_slice(), &[("_I", 0.7), ("_do", 0.8)]].concat();
        assert_eq!(ends(&more, 0.9), None);
        assert_eq!(ends(&[more.as_slice(), &[("_so", 0.9)]].concat(), 0.9), Some(2));
        // No mark, but nothing more was said.
        assert_eq!(ends(&[("_Yes", 0.5)], 1.0), None);
        assert_eq!(ends(&[("_Yes", 0.5)], 1.8), Some(1));
        let title = [
            ("_M", 0.1),
            ("r", 0.1),
            ("_.", 0.2),
            ("_Smith", 0.5),
            ("_is", 0.6),
            ("_here", 0.7),
        ];
        assert_eq!(ends(&title, 0.8), None);
        let number = [("_3", 0.1), (".", 0.2), ("5", 0.3), ("_of", 0.4), ("_them", 0.5)];
        assert_eq!(ends(&number, 0.6), None);
    }

    #[test]
    fn a_long_sentence_is_divided() {
        let mut said: Vec<(&str, f32)> = (1..=20).map(|i| ("_word", i as f32 * 0.5)).collect();
        assert_eq!(ends(&said, 10.2), None);
        said[7].0 = "_,";
        assert_eq!(ends(&said, 7.0), None);
        assert_eq!(ends(&said, 10.2), Some(8));
        let mut said: Vec<(&str, f32)> = (1..=27).map(|i| ("_word", i as f32 * 0.5)).collect();
        said[15].1 -= 0.2;
        assert_eq!(ends(&said, 13.6), Some(16));
    }

    /// Hears one word for each stretch of the same loudness, and a full stop in each long silence.
    fn fake(sound: &[f32]) -> Res<Vec<Token>> {
        let (mut found, mut at) = (Vec::new(), 0);
        while at < sound.len() {
            let level = sound[at].abs();
            let size = sound[at..].iter().take_while(|v| v.abs() == level).count();
            at += size;
            let token = |text: String, at| Token {
                text,
                starts: true,
                at,
                sure: 1.0,
            };
            if level > 0.05 {
                found.push(token(format!("w{}", (level * 100.0).round()), at));
            } else if size >= RATE / 2 && !found.is_empty() {
                found.push(token(".".into(), at - size + RATE / 2));
            }
        }
        Ok(found)
    }

    #[test]
    fn nothing_is_lost_or_said_twice() {
        let mut sound = Vec::new();
        for sentence in [3, 1, 30, 2] {
            for word in 0..sentence {
                sound.extend((0..RATE / 2).map(|i| (0.1 + word as f32 / 100.0) * if i % 2 == 0 { 1.0 } else { -1.0 }));
            }
            sound.resize(sound.len() + 3 * RATE / 2, 0.0);
        }
        let (mut speech, mut all) = (Speech::default(), Vec::new());
        for part in sound.chunks(RATE / 2) {
            let heard = speech.go_on(part, fake).unwrap();
            assert!(speech.sound.len() <= LONGEST + RATE + CONTEXT);
            all.extend(heard.ended);
        }
        let words: Vec<_> = all
            .iter()
            .flat_map(|s| s.split([' ', '.']))
            .filter(|w| !w.is_empty())
            .collect();
        let expected = [3, 1, 30, 2].map(|n| (0..n).map(|i| format!("w{}", 10 + i)).collect::<Vec<_>>());
        assert_eq!(words, expected.concat(), "{all:?}");
        for _ in 0..20 {
            assert_eq!(speech.go_on(&[0.0; RATE], fake).unwrap(), Heard::default());
            assert!(speech.sound.len() <= LEAD + CONTEXT);
        }
    }

    #[test]
    fn the_end_of_a_word_does_not_come_again() {
        let speech = Speech {
            done: RATE,
            last: "hotel".into(),
            ..Speech::default()
        };
        let old = |list: &[(&str, f32)]| speech.old(&tokens(list));
        assert_eq!(old(&[("_the", 0.5), ("_hot", 0.9), ("el", 1.1), ("_.", 1.2)]), 3);
        assert_eq!(old(&[("_hot", 1.1), ("el", 1.2), ("_You", 1.5)]), 2);
        assert_eq!(old(&[("_Hot", 1.5), ("el", 1.6)]), 0);
        assert_eq!(old(&[("_You", 1.1), ("_see", 1.2)]), 0);
        assert_eq!(old(&[("_the", 0.5)]), 1);
        assert_eq!(old(&[]), 0);
    }

    #[test]
    fn quiet_speech_is_made_louder() {
        let mut peak = 0.0;
        let quiet = [0.01, -0.01].repeat(RATE / 2);
        let heard = Speech::default().go_on(&quiet, |s| {
            peak = s[0];
            Ok(Vec::new())
        });
        assert_eq!(heard.unwrap(), Heard::default());
        assert!((peak - CLEAR).abs() < 1e-3);
    }
}
