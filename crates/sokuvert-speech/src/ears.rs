//! Listens with the right model: the quick one for Chinese and English, until somebody speaks another language.
//!
//! The quick model writes down any language as if it was one of its own, sometimes without a doubt. So the second model is
//! asked what it hears when somebody begins to speak, when the quick one is unsure or finds no words, and from time to
//! time. What is said in the meantime is kept, and heard again after a change.

use crate::speech::{clear, is_silent};
use crate::{RATE, Recognizer, Res, SenseVoice, Speech, Token};
use rten::ThreadPool;
use std::path::Path;
use std::sync::Arc;

/// How much of the last sound is kept to find out its language, and how much is needed for it.
const KEPT: usize = 5 * RATE;
const ENOUGH: usize = 5 * RATE / 2;
/// After this long without any sound, somebody else may speak.
const NEW: usize = 3 * RATE;
/// The language is checked this often, even without a reason.
const ALWAYS: usize = 30 * RATE;
/// If a check found nothing and the doubt stays, the next check waits, each time twice as long.
const FIRST_WAIT: usize = 2 * RATE;
const LONGEST_WAIT: usize = 10 * RATE;
/// The quick model is unsure if it gives its words a lower chance than this on average. With Chinese and English that
/// happens in one of twenty pieces of 4 seconds, with Japanese and Korean always.
const UNSURE: f32 = 0.75;
/// Fewer words than this say nothing about that, and after this much sound with so few, something is wrong.
const FEW: usize = 3;
const WORDLESS: usize = 3 * RATE;
/// Music can sound like a word, but not like more letters than this.
const LETTERS: usize = 2;
/// So many sentences in Chinese or English bring the quick model back.
const BACK: usize = 2;

/// Something that was said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub text: String,
    /// The code of its language, if it is neither Chinese nor English.
    pub language: Option<String>,
}

/// What is new since the last time, like [`Heard`](crate::Heard).
#[derive(Debug, Default, PartialEq)]
pub struct News {
    pub ended: Vec<Said>,
    pub open: Said,
}

/// The second model, and the languages it is there for.
struct Other {
    model: SenseVoice,
    languages: Vec<String>,
}

pub struct Ears {
    quick: Recognizer,
    other: Option<Other>,
    speech: Speech,
    watch: Watch,
    /// Sentences of the other model in Chinese or English, one after another. None while the quick model listens.
    back: Option<usize>,
}

/// Decides when to check the language.
#[derive(Default)]
struct Watch {
    recent: Vec<f32>,
    /// Samples since the last silence, and of silence.
    sound: usize,
    silence: usize,
    /// Samples since the last check, if there was one since the silence.
    checked: Option<usize>,
    wait: usize,
    /// Another language was found once. Nothing is shown until that is clear.
    suspect: bool,
    held: Vec<String>,
}

impl Watch {
    fn take(&mut self, more: &[f32]) {
        self.recent.extend_from_slice(more);
        self.recent.drain(..self.recent.len().saturating_sub(KEPT));
        self.checked = self.checked.map(|c| c + more.len());
        if is_silent(more) {
            self.silence += more.len();
            if self.silence >= NEW {
                (self.sound, self.checked, self.wait) = (0, None, 0);
            }
        } else {
            self.sound += more.len();
            self.silence = 0;
        }
    }

    fn is_due(&mut self, doubt: bool) -> bool {
        if !doubt {
            self.wait = 0;
        }
        self.sound >= ENOUGH
            && self.silence == 0
            && self
                .checked
                .is_none_or(|c| c >= ALWAYS || doubt && c >= self.wait.max(FIRST_WAIT) || self.suspect && c >= RATE)
    }

    /// Takes the result of a check. True if the other model has to go on.
    fn decide(&mut self, other: bool, doubt: bool) -> bool {
        self.checked = Some(0);
        if other && (doubt || self.suspect) {
            return true;
        }
        self.suspect = other;
        self.wait = if other {
            0
        } else {
            (self.wait * 2).clamp(FIRST_WAIT, LONGEST_WAIT)
        };
        false
    }
}

fn is_doubtful(tokens: &[Token], sound: usize) -> bool {
    if tokens.len() < FEW {
        return sound >= WORDLESS;
    }
    tokens.iter().map(|t| t.sure).sum::<f32>() / (tokens.len() as f32) < UNSURE
}

fn letters(tokens: &[Token]) -> usize {
    tokens
        .iter()
        .flat_map(|t| t.text.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
}

impl Ears {
    /// Loads the quick model from the folder `quick`, and the one for `languages` from `other`, if that is given.
    pub fn load(quick: &Path, other: Option<(&Path, Vec<String>)>, threads: usize) -> Res<Self> {
        let pool = Arc::new(ThreadPool::with_num_threads(threads));
        let other = other.map(|(folder, languages)| -> Res<_> {
            let model = SenseVoice::load(folder, pool.clone())?;
            Ok(Other { model, languages })
        });
        Ok(Self {
            other: other.transpose()?,
            quick: Recognizer::load(quick, pool)?,
            speech: Speech::default(),
            watch: Watch::default(),
            back: None,
        })
    }

    /// Takes the next part of the sound.
    pub fn go_on(&mut self, more: &[f32]) -> Res<News> {
        if self.back.is_some() {
            return self.go_on_with_other(more);
        }
        let mut doubt = false;
        self.watch.take(more);
        let sound = self.watch.sound;
        let heard = self.speech.go_on(more, |s| {
            let tokens = self.quick.hear(s)?;
            doubt = is_doubtful(&tokens, sound);
            Ok(tokens)
        })?;
        let Some(other) = &self.other else {
            return Ok(News::quick(heard.ended, heard.open));
        };
        self.watch.held.extend(heard.ended);
        if self.watch.is_due(doubt) {
            let (language, tokens) = other.model.hear(&clear(&self.watch.recent))?;
            let found = other.languages.contains(&language) && letters(&tokens) > LETTERS;
            if self.watch.decide(found, doubt) {
                let recent = std::mem::take(&mut self.watch).recent;
                (self.speech, self.back) = (Speech::default(), Some(0));
                return self.go_on_with_other(&recent);
            }
        }
        if self.watch.suspect {
            return Ok(News::default());
        }
        Ok(News::quick(std::mem::take(&mut self.watch.held), heard.open))
    }

    fn go_on_with_other(&mut self, more: &[f32]) -> Res<News> {
        let (Some(other), Some(back)) = (&self.other, &mut self.back) else {
            return Ok(News::default());
        };
        let mut language = None;
        let heard = self.speech.go_on(more, |s| {
            let (code, tokens) = other.model.hear(s)?;
            language = Some(code).filter(|c| other.languages.contains(c));
            Ok(tokens)
        })?;
        let is_speech = |text: &String| text.chars().filter(|c| c.is_alphanumeric()).count() >= LETTERS;
        let said = |text: String| Said {
            text,
            language: language.clone(),
        };
        let ended: Vec<Said> = heard.ended.into_iter().filter(is_speech).map(said).collect();
        *back = if language.is_some() { 0 } else { *back + ended.len() };
        if *back >= BACK {
            self.back = None;
        }
        let open = said(Some(heard.open).filter(is_speech).unwrap_or_default());
        Ok(News { ended, open })
    }
}

impl News {
    fn quick(ended: Vec<String>, open: String) -> Self {
        let said = |text| Said { text, language: None };
        Self {
            ended: ended.into_iter().map(said).collect(),
            open: said(open),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hear(watch: &mut Watch, halves: usize) {
        (0..halves).for_each(|_| watch.take(&[0.1, -0.1].repeat(RATE / 4)));
    }

    #[test]
    fn checks_when_somebody_begins_and_then_rarely() {
        let mut w = Watch::default();
        hear(&mut w, 4);
        assert!(!w.is_due(true), "two seconds are not enough");
        hear(&mut w, 1);
        assert!(w.is_due(false));
        assert!(!w.decide(false, false));
        hear(&mut w, 3);
        assert!(!w.is_due(true));
        hear(&mut w, 1);
        assert!(w.is_due(true) && !w.is_due(false), "a doubt is enough after a while");
        w.decide(false, true);
        hear(&mut w, 4);
        assert!(w.is_due(true), "the doubt was gone in between");
        w.decide(false, true);
        hear(&mut w, 4);
        assert!(!w.is_due(true), "the same doubt waits longer");
        hear(&mut w, 56);
        assert!(w.is_due(false));
        assert!(w.recent.len() == KEPT);
        w.decide(false, false);
        (0..6).for_each(|_| w.take(&[0.0; RATE / 2]));
        hear(&mut w, 5);
        assert!(w.is_due(false), "after a silence somebody else may speak");
    }

    #[test]
    fn one_finding_needs_a_doubt_or_a_second_one() {
        assert!(Watch::default().decide(true, true));
        let mut w = Watch::default();
        hear(&mut w, 5);
        assert!(!w.decide(true, false) && w.suspect);
        hear(&mut w, 2);
        assert!(w.is_due(false));
        assert!(w.decide(true, false));
        let mut w = Watch::default();
        w.decide(true, false);
        assert!(!w.decide(false, false) && !w.suspect);
    }

    #[test]
    fn doubts_are_low_chances_or_missing_words() {
        let tokens = |sure: &[f32]| -> Vec<Token> {
            let token = |&sure: &f32| Token {
                text: "a".into(),
                starts: true,
                at: 0,
                sure,
            };
            sure.iter().map(token).collect()
        };
        assert!(!is_doubtful(&tokens(&[0.9, 0.6, 0.9]), WORDLESS));
        assert!(is_doubtful(&tokens(&[0.9, 0.5, 0.6]), 0));
        assert!(!is_doubtful(&tokens(&[0.1]), WORDLESS - 1));
        assert!(is_doubtful(&[], WORDLESS));
    }
}
