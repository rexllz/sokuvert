//! Translates between Chinese and English on the processor, with a small Qwen3 model from a GGUF file.
//!
//! It does one thing: short texts, one at a time, with the shortest possible wait. What the model has read stays in
//! memory, so a text that only grew or changed at its end is read again from there.

mod cpu;
mod gguf;
mod math;
mod matrix;
mod model;
mod team;
mod words;

use memmap2::Mmap;
use model::{BATCH, Memory, Model};
use std::{fs::File, ops::ControlFlow, path::Path, sync::Arc, time::Duration, time::Instant};
use words::Words;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = Result<T, Error>;

/// How many words are guessed from the last translation and checked together. Reading four words at once takes barely
/// longer than reading one, because the time goes into fetching the weights from memory.
const GUESS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Chinese,
    English,
}

impl Language {
    /// The language to translate `text` into: English if it is mostly Chinese, otherwise Chinese. A Chinese character
    /// counts as much as a word in Latin letters, so a Chinese sentence with a few English names is still Chinese.
    pub fn to_read(text: &str) -> Self {
        let chinese = text
            .chars()
            .filter(|&c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{3ffff}'))
            .count();
        let words = text
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
            .count();
        if chinese > 0 && chinese >= words {
            Self::English
        } else {
            Self::Chinese
        }
    }

    /// Whether `text` is mostly in a script of another language, such as Japanese, Korean or Russian. The model knows
    /// only Chinese and English, and would make something up.
    pub fn is_other(text: &str) -> bool {
        let (mut ours, mut other) = (0, 0);
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            match c {
                '\u{0}'..='\u{24f}' | '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{3ffff}' => ours += 1,
                _ => other += 1,
            }
        }
        // Japanese mixes its own letters with Chinese characters, so a third is enough.
        other * 2 > ours
    }
}

/// How a translation went.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    /// Words of the request, and how many of them were still known from the last one.
    pub read: usize,
    pub known: usize,
    pub written: usize,
    /// Steps of the model for the written words. Fewer than words if guesses were right.
    pub steps: usize,
    pub first_word: Duration,
    pub total: Duration,
    /// The translation ended by itself. Otherwise it was stopped or ran into the length limit.
    pub complete: bool,
}

/// The last request in one direction.
#[derive(Default)]
struct Session {
    memory: Memory,
    /// The words that `memory` holds.
    words: Vec<u32>,
    answer: Vec<u32>,
}

pub struct Translator {
    model: Model,
    words: Words,
    begin: u32,
    end: u32,
    sessions: [Session; 2],
}

impl Translator {
    /// Loads a model. `threads` is the number of processor cores to use, or `None` for a good default.
    pub fn load(file: &Path, threads: Option<usize>) -> Res<Self> {
        Self::load_for(file, threads, cpu::Level::best())
    }

    fn load_for(path: &Path, threads: Option<usize>, level: cpu::Level) -> Res<Self> {
        let file = File::open(path).map_err(|e| format!("cannot open the model {}: {e}", path.display()))?;
        // SAFETY: the file is a download that nothing changes in place. Updates replace it.
        let file = Arc::new(unsafe { Mmap::map(&file)? });
        let g = gguf::Gguf::parse(&file)?;
        // The speed of the memory is the limit, and three quarters of the cores reach it. The rest stay free for the desktop.
        let threads = threads.unwrap_or_else(|| {
            let cores = cpu::cores();
            cores - cores / 4
        });
        let (model, words) = std::thread::scope(|scope| {
            let words = scope.spawn(|| Words::load(&g));
            let model = Model::load(file.clone(), &g, threads, level);
            (
                model,
                words
                    .join()
                    .unwrap_or_else(|_| Err("the word list could not be read".into())),
            )
        });
        let (model, words) = (model?, words?);
        let (begin, end) = (words.special("<|im_start|>")?, words.special("<|im_end|>")?);
        Ok(Self {
            model,
            words,
            begin,
            end,
            sessions: Default::default(),
        })
    }

    pub fn threads(&self) -> usize {
        self.model.threads()
    }

    /// The request in the exact form that the model was trained on.
    fn request(&self, text: &str, to: Language) -> Vec<u32> {
        let name = if to == Language::Chinese { "中文" } else { "英语" };
        let mut words = vec![self.begin];
        let order = format!("user\n将以下文本翻译为{name}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}");
        self.words.cut(&order, &mut words);
        words.push(self.end);
        self.words.cut("\n", &mut words);
        words.push(self.begin);
        self.words.cut("assistant\n", &mut words);
        words
    }

    /// Reads the part of every request that is always the same, so that the first translation is as fast as the next.
    pub fn warm_up(&mut self) {
        for to in [Language::Chinese, Language::English] {
            let words = self.request("", to);
            // The end differs as soon as there is text.
            self.recall(to, &words[..words.len() - 5], 0);
        }
    }

    /// Brings the memory to hold exactly `words`, and reads only what is new. Returns the likeliest next word.
    fn recall(&mut self, to: Language, words: &[u32], want: usize) -> (usize, Option<u32>) {
        let session = &mut self.sessions[to as usize];
        let same = session.words.iter().zip(words).take_while(|(a, b)| a == b).count();
        let known = same.min(words.len() - want);
        session.memory.shorten(known);
        session.words.truncate(known);
        let mut next = None;
        while session.memory.len() < words.len() {
            let from = session.memory.len();
            let part = &words[from..words.len().min(from + BATCH)];
            let last = from + part.len() == words.len();
            next = self
                .model
                .read(&mut session.memory, part, if last { want } else { 0 })
                .first()
                .copied();
            session.words.extend(part);
        }
        (known, next)
    }

    /// Translates `text`. `write` gets each new part of the translation as soon as it is known, and can stop it.
    pub fn translate(
        &mut self,
        text: &str,
        to: Language,
        mut write: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Res<Report> {
        let start = Instant::now();
        let text = text.trim();
        let mut report = Report::default();
        if text.is_empty() {
            report.complete = true;
            return Ok(report);
        }
        let words = self.request(text, to);
        // Neither language needs twice as many words as the other. This only ends a translation that repeats itself.
        let most = words.len() * 2 + 64;
        if words.len() + most + GUESS > self.model.limit() {
            return Err("the text is too long to translate at once".into());
        }
        report.read = words.len();
        let (known, next) = self.recall(to, &words, 1);
        report.known = known;
        report.first_word = start.elapsed();
        let hints = std::mem::take(&mut self.sessions[to as usize].answer);
        let mut answer = Vec::new();
        let mut ready = next.into_iter().collect::<Vec<_>>();
        let mut pending = Vec::new();
        'writing: while let Some(&last) = ready.last() {
            for &word in &ready {
                if word == self.end {
                    report.complete = true;
                    break 'writing;
                }
                answer.push(word);
                pending.extend_from_slice(self.words.bytes(word));
                // A character can be spread over several words. Show it once it is whole.
                let whole = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) => e.valid_up_to(),
                };
                if whole > 0 {
                    let part: Vec<u8> = pending.drain(..whole).collect();
                    if write(&String::from_utf8_lossy(&part)).is_break() {
                        break 'writing;
                    }
                }
                if answer.len() >= most {
                    break 'writing;
                }
            }
            let mut step = vec![last];
            step.extend(guess(&hints, &answer));
            let session = &mut self.sessions[to as usize];
            let before = session.memory.len();
            let found = self.model.read(&mut session.memory, &step, step.len());
            report.steps += 1;
            // A guess counts only if the model would have written the same word. So the result never changes.
            let right = step[1..]
                .iter()
                .zip(&found)
                .take_while(|(guess, found)| guess == found)
                .count();
            session.memory.shorten(before + 1 + right);
            session.words.extend(&step[..1 + right]);
            ready = found[..=right].to_vec();
        }
        report.written = answer.len();
        self.sessions[to as usize].answer = answer;
        report.total = start.elapsed();
        Ok(report)
    }
}

/// The words that followed the last two written words in an earlier translation.
fn guess<'a>(hints: &'a [u32], answer: &[u32]) -> &'a [u32] {
    let tail = &answer[answer.len().saturating_sub(2)..];
    // If a pair occurs more than once, the place closest to the current one is the best guess.
    let found = hints
        .windows(tail.len())
        .enumerate()
        .filter(|(_, w)| *w == tail)
        .map(|(i, _)| i + tail.len())
        .min_by_key(|i| i.abs_diff(answer.len()));
    found.map_or(&[], |i| &hints[i..hints.len().min(i + GUESS)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_other_language() {
        for text in ["这把剑怎么升级？", "在 Steam 里买 Stellar Blade 的 DLC", "伊芙"] {
            assert_eq!(Language::to_read(text), Language::English, "{text}");
        }
        for text in ["Nanosuit", "The word 剑 means sword in Chinese", "42", ""] {
            assert_eq!(Language::to_read(text), Language::Chinese, "{text}");
        }
    }

    #[test]
    fn notices_other_languages() {
        for text in [
            "日本語のテキストです",
            "한국어",
            "Привет, мир",
            "この剣はどこで買えますか",
        ] {
            assert!(Language::is_other(text), "{text}");
        }
        for text in ["café naïve", "“の” is a Japanese letter", "这把剑叫 Ω", "42!", "𠮷野家"] {
            assert!(!Language::is_other(text), "{text}");
        }
    }

    #[test]
    fn guesses_come_from_the_nearest_place() {
        let hints = [1, 2, 3, 4, 1, 2, 5, 6, 7, 8];
        assert_eq!(guess(&hints, &[1, 2]), [3, 4, 1]);
        assert_eq!(guess(&hints, &[9, 9, 9, 9, 1, 2]), [5, 6, 7]);
        assert_eq!(guess(&hints, &[7, 8]), []);
        assert_eq!(guess(&[], &[7, 8]), []);
        assert_eq!(guess(&hints, &[1]), [2, 3, 4]);
    }

    /// Needs the model: `SOKUVERT_MODEL=FILE cargo test --release -- --ignored`
    fn model() -> Translator {
        let file = std::env::var("SOKUVERT_MODEL").expect("SOKUVERT_MODEL names the model file");
        Translator::load(Path::new(&file), None).unwrap()
    }

    fn all(t: &mut Translator, text: &str) -> (String, Report) {
        let mut out = String::new();
        let report = t.translate(text, Language::to_read(text), |part| {
            out += part;
            ControlFlow::Continue(())
        });
        (out, report.unwrap())
    }

    #[test]
    #[ignore = "needs the model"]
    fn cuts_text_like_llama_cpp() {
        let t = model();
        let expected: [(&str, &[u32]); 6] = [
            (
                "Hello,   world!  Don't stop -- it's 3:45 PM (UTC+8).",
                &[
                    8020, 11, 256, 1806, 0, 220, 3902, 929, 2734, 1152, 430, 589, 220, 18, 25, 19, 20, 5132, 318,
                    15575, 10, 23, 564,
                ],
            ),
            (
                "Tabs\tand\nnew lines\n\n\nthree of them",
                &[51, 3167, 197, 435, 198, 917, 4557, 1366, 19559, 314, 1087],
            ),
            (
                "伊芙（EVE）的纳米服，售价￥68.00元；限时8折！！！",
                &[
                    47029, 50182, 8163, 36, 4039, 6433, 7777, 57291, 27614, 3499, 53643, 39208, 21, 23, 13, 15, 15,
                    16860, 17859, 63748, 23, 46551, 21475, 5484,
                ],
            ),
            (
                "日本語のテキスト 한국어 Привет мир مرحبا 👍🏽🎮",
                &[
                    47815, 28382, 252, 12175, 2594, 228, 159, 36560, 159, 16836, 2594, 230, 220, 169, 243, 250, 166,
                    113, 255, 168, 244, 112, 1245, 253, 141, 222, 1734, 4824, 1456, 141, 224, 1245, 120, 1734, 141,
                    222, 16900, 148, 109, 148, 255, 148, 101, 5016, 9059, 239, 235, 7710, 237, 121, 7710, 236, 106,
                ],
            ),
            (
                "I'LL SAY 'TWAS THE KNIGHT'S 2nd \"best\" sword... https://store.steampowered.com/app/3596180/?l=schinese",
                &[
                    40, 6, 3713, 326, 2810, 362, 29410, 1836, 2936, 21497, 4162, 10538, 220, 17, 302, 328, 12234, 1,
                    15005, 1093, 3388, 1091, 3897, 1207, 68, 1102, 41351, 891, 8679, 14, 18, 20, 24, 21, 16, 23, 15,
                    13457, 75, 28, 15508, 6275,
                ],
            ),
            (
                "“Emil’s Shop” is a mobile item shop that freely moves around the Wastelands and the Great Desert open areas.",
                &[
                    1982, 2153, 319, 738, 11045, 842, 372, 264, 5527, 1461, 6819, 427, 18225, 8795, 2065, 279, 463,
                    555, 300, 2654, 321, 279, 7148, 27089, 1720, 4992, 13,
                ],
            ),
        ];
        for (text, words) in expected {
            let request = t.request(text, Language::to_read(text));
            assert_eq!(&request[21..request.len() - 5], words, "{text}");
        }
    }

    #[test]
    #[ignore = "needs the model"]
    fn what_is_remembered_never_changes_a_translation() {
        let long = "“Emil’s Shop” is a mobile item shop that freely moves around the Wastelands and the Great Desert.";
        let texts = [
            "Where is this shop?",
            long,
            &long[..40],
            long,
            "这个武器怎么升级？",
            "Where is this sword?",
        ];
        let mut t = model();
        for text in texts {
            let (out, report) = all(&mut t, text);
            assert!(report.complete && !out.is_empty());
            assert_eq!(out, all(&mut model(), text).0, "{text}");
        }
        all(&mut t, long);
        let (out, report) = all(&mut t, long);
        assert!(
            report.steps * 2 < report.written,
            "a repeated text should need few steps: {report:?}"
        );
        assert_eq!(out, all(&mut model(), long).0);
    }

    #[test]
    #[ignore = "needs the model"]
    fn can_be_stopped_and_used_again() {
        let mut t = model();
        let report = t
            .translate("How do I craft this item?", Language::Chinese, |_| {
                ControlFlow::Break(())
            })
            .unwrap();
        assert!(!report.complete && report.written == 1);
        assert_eq!(all(&mut t, "Where is this shop?").0, "这家店在哪里？");
        assert!(
            t.translate(
                &"word ".repeat(40_000),
                Language::Chinese,
                |_| ControlFlow::Continue(())
            )
            .is_err()
        );
    }
}
