//! Listens with the right model: the quick one for Chinese and English, until somebody speaks another language.
//!
//! The quick model writes down any language as if it was one of its own, sometimes without a doubt. So the second model is
//! asked what it hears when somebody begins to speak, when the quick one is unsure or finds no words, and from time to
//! time. What is said in the meantime is kept, and heard again after a change.

use crate::speech::{clear, is_silent};
use crate::{OTHER_LANGUAGES, RATE, Recognizer, Res, SenseVoice, Speech, Token};
use rten::ThreadPool;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How much of the last sound is kept to find out its language, and how much is needed for it, with and without a doubt.
const KEPT: usize = 5 * RATE;
const ENOUGH: usize = 5 * RATE / 2;
const ENOUGH_IN_DOUBT: usize = 3 * RATE / 2;
/// So much is enough once it is followed by silence.
const SHORT: usize = RATE;
/// After this long without any sound, somebody else may speak.
const NEW: usize = 3 * RATE;
/// The language is checked this often, even without a reason.
const ALWAYS: usize = 30 * RATE;
/// If a check found nothing and the same doubt stays, the next check waits, each time twice as long.
const FIRST_WAIT: usize = RATE;
const LONGEST_WAIT: usize = 10 * RATE;
/// The quick model is unsure if it gives its words a lower chance than this on average. With Chinese and English that
/// happens in one of twenty pieces of 4 seconds, with Japanese and Korean always.
const UNSURE: f32 = 0.75;
/// Only words from this last part of the sound count, because the sentence may have begun in another language.
const RECENT: usize = 7 * RATE / 2;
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

/// Why the quick model may be the wrong one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Doubt {
    #[default]
    None,
    /// There is sound, but it finds no words in it.
    Wordless,
    /// It finds words, but gives them a low chance.
    Unsure,
}

pub struct Ears {
    /// The quick model, which makes room while the other one listens, and its folder.
    quick: Option<Recognizer>,
    folder: PathBuf,
    pool: Arc<ThreadPool>,
    other: Option<SenseVoice>,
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
    doubt: Doubt,
    /// A check after this doubt began found nothing, so the words are shown all the same.
    cleared: bool,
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

    fn is_due(&mut self, doubt: Doubt) -> bool {
        if doubt != self.doubt {
            (self.doubt, self.wait, self.cleared) = (doubt, 0, false);
        }
        let doubt = doubt != Doubt::None;
        if self.silence > 0 {
            // Nothing more may come for a long time, so what was said has to be settled now, even if it was short.
            return self.checked.is_none_or(|c| c >= self.silence)
                && (self.hides() || (SHORT..ENOUGH).contains(&self.sound));
        }
        self.sound >= if doubt { ENOUGH_IN_DOUBT } else { ENOUGH }
            && self
                .checked
                .is_none_or(|c| c >= ALWAYS || doubt && c >= self.wait.max(FIRST_WAIT) || self.suspect && c >= RATE)
    }

    /// Takes the result of a check. True if the other model has to go on.
    fn decide(&mut self, other: bool) -> bool {
        self.checked = Some(0);
        if other && (self.doubt != Doubt::None || self.suspect || self.silence > 0) {
            return true;
        }
        (self.suspect, self.cleared) = (other, !other);
        self.wait = if other {
            0
        } else {
            (self.wait * 2).clamp(FIRST_WAIT, LONGEST_WAIT)
        };
        false
    }

    /// Whether the words of the quick model may be nonsense.
    fn hides(&self) -> bool {
        self.suspect || self.doubt == Doubt::Unsure && !self.cleared
    }
}

/// Looks at what the quick model found in `length` samples. `sound` is how long there was sound without a break.
fn doubt(tokens: &[Token], length: usize, sound: usize) -> Doubt {
    let recent = tokens.iter().filter(|t| t.at + RECENT >= length);
    let (count, sum) = recent.fold((0, 0.0), |(count, sum), t| (count + 1, sum + t.sure));
    if count < FEW {
        return if sound >= WORDLESS {
            Doubt::Wordless
        } else {
            Doubt::None
        };
    }
    if sum / (count as f32) < UNSURE {
        Doubt::Unsure
    } else {
        Doubt::None
    }
}

fn letters(tokens: &[Token]) -> usize {
    tokens
        .iter()
        .flat_map(|t| t.text.chars())
        .filter(|c| c.is_alphanumeric())
        .count()
}

impl Ears {
    /// Loads the quick model from the folder `quick`, and the one for Japanese and Korean from `other`, if that is given.
    pub fn load(quick: &Path, other: Option<&Path>, threads: usize) -> Res<Self> {
        let pool = Arc::new(ThreadPool::with_num_threads(threads));
        let other = other.map(|folder| SenseVoice::load(folder, pool.clone()));
        Ok(Self {
            other: other.transpose()?,
            quick: Some(Recognizer::load(quick, pool.clone())?),
            folder: quick.into(),
            pool,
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
        let quick = match &mut self.quick {
            Some(quick) => quick,
            none => none.insert(Recognizer::load(&self.folder, self.pool.clone())?),
        };
        let mut doubts = Doubt::None;
        self.watch.take(more);
        let sound = self.watch.sound;
        let heard = self.speech.go_on(more, |s| {
            let tokens = quick.hear(s)?;
            doubts = doubt(&tokens, s.len(), sound);
            Ok(tokens)
        })?;
        let Some(other) = &self.other else {
            return Ok(News::quick(heard.ended, heard.open));
        };
        self.watch.held.extend(heard.ended);
        if self.watch.is_due(doubts) {
            let (language, tokens) = other.hear(&clear(&self.watch.recent))?;
            let found = OTHER_LANGUAGES.contains(&language.as_str()) && letters(&tokens) > LETTERS;
            if self.watch.decide(found) {
                let recent = std::mem::take(&mut self.watch).recent;
                (self.speech, self.back, self.quick) = (Speech::default(), Some(0), None);
                return self.go_on_with_other(&recent);
            }
        }
        if self.watch.hides() {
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
            let (code, tokens) = other.hear(s)?;
            language = Some(code).filter(|c| OTHER_LANGUAGES.contains(&c.as_str()));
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
        hear(&mut w, 2);
        assert!(!w.is_due(Doubt::Unsure), "one second is not enough");
        hear(&mut w, 1);
        assert!(w.is_due(Doubt::Unsure) && !w.is_due(Doubt::None));
        hear(&mut w, 2);
        assert!(w.is_due(Doubt::None));
        assert!(!w.decide(false));
        hear(&mut w, 1);
        assert!(!w.is_due(Doubt::Unsure));
        hear(&mut w, 1);
        assert!(
            w.is_due(Doubt::Unsure) && !w.is_due(Doubt::None),
            "a doubt is enough after a second"
        );
        hear(&mut w, 57);
        assert!(!w.is_due(Doubt::None));
        hear(&mut w, 1);
        assert!(w.is_due(Doubt::None));
        assert!(w.recent.len() == KEPT);
        w.decide(false);
        (0..6).for_each(|_| w.take(&[0.0; RATE / 2]));
        hear(&mut w, 5);
        assert!(w.is_due(Doubt::None), "after a silence somebody else may speak");
    }

    #[test]
    fn the_same_doubt_waits_longer_each_time() {
        let mut w = Watch::default();
        let mut checks = Vec::new();
        for half in 1..=60 {
            hear(&mut w, 1);
            if w.is_due(Doubt::Wordless) {
                w.decide(false);
                checks.push(half);
            }
        }
        assert_eq!(checks, [3, 5, 9, 17, 33, 53]);
        assert!(
            w.is_due(Doubt::Unsure) || {
                hear(&mut w, 2);
                w.is_due(Doubt::Unsure)
            },
            "music before speech delays nothing"
        );
    }

    #[test]
    fn one_finding_needs_a_doubt_or_a_second_one() {
        let mut w = Watch::default();
        hear(&mut w, 5);
        assert!(w.is_due(Doubt::Unsure) && w.decide(true));
        let mut w = Watch::default();
        hear(&mut w, 5);
        assert!(w.is_due(Doubt::None) && !w.decide(true) && w.hides());
        hear(&mut w, 2);
        assert!(w.is_due(Doubt::None));
        assert!(w.decide(true));
        let mut w = Watch::default();
        w.decide(true);
        assert!(!w.decide(false) && !w.hides());
    }

    #[test]
    fn silence_settles_what_was_said() {
        let pause = |w: &mut Watch| w.take(&[0.0; RATE / 2]);
        // A short sentence in another language, which the quick model finds nothing in.
        let mut w = Watch::default();
        hear(&mut w, 2);
        pause(&mut w);
        assert!(w.is_due(Doubt::None) && w.decide(true));
        // Found once, and then the speaker stops: nothing may stay hidden.
        let mut w = Watch::default();
        hear(&mut w, 5);
        assert!(w.is_due(Doubt::None) && !w.decide(true) && w.hides());
        pause(&mut w);
        assert!(w.is_due(Doubt::None) && !w.decide(false) && !w.hides());
        pause(&mut w);
        assert!(!w.is_due(Doubt::None), "once is enough");
    }

    #[test]
    fn doubtful_words_are_hidden_until_a_check() {
        let mut w = Watch::default();
        hear(&mut w, 5);
        w.is_due(Doubt::Wordless);
        assert!(!w.hides());
        w.is_due(Doubt::Unsure);
        assert!(w.hides());
        w.decide(false);
        w.is_due(Doubt::Unsure);
        assert!(!w.hides(), "the check found nothing else");
    }

    #[test]
    fn doubts_are_low_chances_or_missing_words() {
        let said = |sure: &[f32], at| -> Vec<Token> {
            let token = |&sure: &f32| Token {
                text: "a".into(),
                starts: true,
                at,
                sure,
            };
            sure.iter().map(token).collect()
        };
        assert_eq!(doubt(&said(&[0.9, 0.6, 0.9], 0), 0, WORDLESS), Doubt::None);
        assert_eq!(doubt(&said(&[0.9, 0.5, 0.6], 0), 0, 0), Doubt::Unsure);
        assert_eq!(doubt(&said(&[0.1], 0), 0, WORDLESS - 1), Doubt::None);
        assert_eq!(doubt(&[], 0, WORDLESS), Doubt::Wordless);
        // What was clear some seconds ago says nothing about now.
        let long = 6 * RATE;
        let all = [said(&[0.9; 9], RATE), said(&[0.5; 3], long)].concat();
        assert_eq!(doubt(&all, long, long), Doubt::Unsure);
        assert_eq!(doubt(&all[..9], long, long), Doubt::Wordless);
    }
}
