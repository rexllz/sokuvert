//! Translates on the processor with a small language model from a GGUF file: Rikai between Chinese and English, or Hy-MT3
//! between many languages.
//!
//! It does one thing: one text at a time, with the shortest possible wait. What the model has read stays in memory, so a
//! text that only grew or changed at its end is read again from there. Long texts are cut into pieces that are translated
//! side by side, because fetching the weights from memory takes most of the time, and the pieces can share that.

mod cpu;
mod gguf;
mod language;
mod math;
mod matrix;
mod model;
mod pieces;
mod team;
mod words;

use memmap2::{Mmap, UncheckedAdvice};
use model::{BATCH, Memory, Model, Part};
use std::{fs::File, ops::ControlFlow, path::Path, sync::Arc, time::Duration, time::Instant};
use words::{Rule, Words};

pub use language::{Language, Source};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = Result<T, Error>;

/// How many words are guessed from the last translation and checked together. Reading four words at once takes barely
/// longer than reading one, because the time goes into fetching the weights from memory.
const GUESS: usize = 3;

/// How many pieces of a long text are translated side by side.
const LANES: usize = 8;

/// How a translation went.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    /// Words of the request, and how many of them were still known from the last one.
    pub read: usize,
    pub known: usize,
    pub written: usize,
    /// Steps of the model. Fewer than words if guesses were right or pieces were translated side by side.
    pub steps: usize,
    pub first_word: Duration,
    pub total: Duration,
    /// The translation ended by itself. Otherwise it was stopped or ran into the length limit.
    pub complete: bool,
}

/// A piece of text on its way through the model.
struct Lane {
    piece: usize,
    request: Vec<u32>,
    /// The last translation in this lane, to guess from.
    hints: Vec<u32>,
    answer: Vec<u32>,
    /// What to read next once the request is read: the last written word, and guesses for the following ones.
    step: Vec<u32>,
    /// The start of a character that is spread over several words.
    pending: Vec<u8>,
}

/// What was last read and written in one lane, in one direction.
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
    /// The piece that ends an answer.
    end: u32,
    /// By the language of the translation.
    sessions: Vec<[Session; LANES]>,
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
        // Most of the file was copied and is not needed again. What is, the system brings back by itself.
        // SAFETY: nothing was changed in this read-only view of a file, so nothing can be lost.
        unsafe { file.unchecked_advise(UncheckedAdvice::DontNeed)? };
        let end = words.special(match words.rule {
            Rule::Qwen => "<|im_end|>",
            Rule::Hunyuan => "<｜hy_place▁holder▁no▁2｜>",
        })?;
        let translator = Self {
            model,
            words,
            end,
            sessions: Language::ALL.map(|_| Default::default()).into(),
        };
        translator.request("", Language::Chinese)?; // Fails if the model lacks a piece that requests need.
        Ok(translator)
    }

    pub fn threads(&self) -> usize {
        self.model.threads()
    }

    /// The request in the exact form that the model was trained on.
    fn request(&self, text: &str, to: Language) -> Res<Vec<u32>> {
        let order = if to.is_basic() && self.words.rule == Rule::Qwen || to == Language::Chinese {
            let name = to.chinese_name();
            format!("将以下文本翻译为{name}，注意只需要输出翻译后的结果，不要额外解释：\n\n{text}")
        } else {
            let name = to.name();
            format!(
                "Translate the following text into {name}. Note that you should only output the translated result without \
                 any additional explanation:\n\n{text}"
            )
        };
        let mut words = Vec::new();
        match self.words.rule {
            Rule::Qwen if !to.is_basic() => return Err("this model knows only Chinese and English".into()),
            Rule::Qwen => {
                let begin = self.words.special("<|im_start|>")?;
                words.push(begin);
                self.words.cut(&format!("user\n{order}"), &mut words);
                words.push(self.end);
                self.words.cut("\n", &mut words);
                words.push(begin);
                self.words.cut("assistant\n", &mut words);
            }
            Rule::Hunyuan => {
                words.push(self.words.special("<｜hy_begin▁of▁sentence｜>")?);
                words.push(self.words.special("<｜hy_User｜>")?);
                self.words.cut(&order, &mut words);
                words.push(self.words.special("<｜hy_Assistant｜>")?);
            }
        }
        Ok(words)
    }

    /// Reads the part of every request that is always the same, so that the first translation is as fast as the next.
    pub fn warm_up(&mut self, to: &[Language]) -> Res<()> {
        for &to in to {
            let (words, other) = (self.request("", to)?, self.request("a", to)?);
            let same = words.iter().zip(&other).take_while(|(a, b)| a == b).count();
            let session = &mut self.sessions[to as usize][0];
            session.keep(&words[..same]);
            let new = &words[session.words.len()..same];
            let (memory, want) = (&mut session.memory, 0);
            self.model.read(&mut [Part {
                memory,
                words: new,
                want,
            }]);
            session.words.extend(new);
        }
        Ok(())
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
        let pieces = pieces::cut(text);
        let mut report = Report {
            complete: true,
            ..Report::default()
        };
        // What is written of each piece but not shown yet, because an earlier piece is not finished.
        let mut waiting = vec![String::new(); pieces.len()];
        let mut finished = vec![false; pieces.len()];
        let (mut shown, mut next) = (0, 0);
        let mut lanes: [Option<Lane>; LANES] = Default::default();
        while shown < pieces.len() {
            for (n, lane) in lanes.iter_mut().enumerate() {
                if lane.is_none() && next < pieces.len() {
                    let request = self.request(&text[pieces[next].clone()], to)?;
                    if request.len() + most(&request) + GUESS > self.model.limit() {
                        return Err("the model cannot read that much at once".into());
                    }
                    let session = &mut self.sessions[to as usize][n];
                    session.keep(&request[..request.len() - 1]);
                    report.read += request.len();
                    report.known += session.words.len();
                    let hints = std::mem::take(&mut session.answer);
                    let (answer, step, pending) = Default::default();
                    *lane = Some(Lane {
                        piece: next,
                        request,
                        hints,
                        answer,
                        step,
                        pending,
                    });
                    next += 1;
                }
            }
            let finds = self.step(&mut lanes, to);
            report.steps += 1;
            let mut stop = false;
            for ((lane, session), found) in lanes.iter_mut().zip(&mut self.sessions[to as usize]).zip(finds) {
                let Some(l) = lane.as_mut().filter(|_| !found.is_empty()) else {
                    continue;
                };
                let mut ends = false;
                for word in found {
                    ends = word == self.end;
                    if ends {
                        break;
                    }
                    l.answer.push(word);
                    report.written += 1;
                    l.pending.extend_from_slice(self.words.bytes(word));
                    // Show a character once it is whole.
                    let whole = match std::str::from_utf8(&l.pending) {
                        Ok(_) => l.pending.len(),
                        Err(e) => e.valid_up_to(),
                    };
                    let part: Vec<u8> = l.pending.drain(..whole).collect();
                    waiting[l.piece] += &String::from_utf8_lossy(&part);
                    if l.answer.len() >= most(&l.request) {
                        (ends, report.complete) = (true, false);
                        break;
                    }
                }
                if ends {
                    finished[l.piece] = true;
                    session.answer = std::mem::take(&mut l.answer);
                    *lane = None;
                } else {
                    l.step = l.answer[l.answer.len() - 1..].to_vec();
                    l.step.extend(guess(&l.hints, &l.answer));
                }
            }
            while !stop && shown < pieces.len() {
                // White space waits for the text behind it, because the model sometimes ends with an empty line.
                let end = waiting[shown].trim_end().len();
                let space = waiting[shown].split_off(end);
                let part = std::mem::replace(&mut waiting[shown], space);
                if !part.is_empty() {
                    if report.first_word.is_zero() {
                        report.first_word = start.elapsed();
                    }
                    stop = write(&part).is_break();
                }
                if !finished[shown] {
                    break;
                }
                shown += 1;
                if let Some(piece) = pieces.get(shown) {
                    let gap = &text[pieces[shown - 1].end..piece.start];
                    // Chinese and Japanese have no space between sentences.
                    let space = if matches!(to, Language::Chinese | Language::Japanese) {
                        ""
                    } else {
                        " "
                    };
                    stop |= write(if gap.contains('\n') { gap } else { space }).is_break();
                }
            }
            if stop {
                report.complete = false;
                for (lane, session) in lanes.iter_mut().zip(&mut self.sessions[to as usize]) {
                    if let Some(lane) = lane.take() {
                        session.answer = lane.answer;
                    }
                }
                break;
            }
        }
        // Only the first lane is worth its memory for a text that changes a little.
        for session in &mut self.sessions[to as usize][1..] {
            (session.memory, session.words) = Default::default();
        }
        report.total = start.elapsed();
        Ok(report)
    }

    /// Lets every lane read on. Returns the new words of each lane, or none if it is still reading its request.
    fn step(&mut self, lanes: &mut [Option<Lane>; LANES], to: Language) -> [Vec<u32>; LANES] {
        // Writing goes first. The rest of the room is for reading, and the earliest piece gets it first.
        let mut room = BATCH - lanes.iter().flatten().map(|l| l.step.len()).sum::<usize>();
        let mut order: Vec<usize> = (0..LANES)
            .filter(|&n| lanes[n].as_ref().is_some_and(|l| l.step.is_empty()))
            .collect();
        order.sort_by_key(|&n| lanes[n].as_ref().map(|l| l.piece));
        let sessions = &mut self.sessions[to as usize];
        let mut takes = [0; LANES];
        for n in order {
            let Some(lane) = &lanes[n] else { continue };
            takes[n] = room.min(lane.request.len() - sessions[n].words.len());
            room -= takes[n];
        }
        let (mut parts, mut who) = (Vec::new(), Vec::new());
        for (n, (lane, session)) in lanes.iter().zip(sessions.iter_mut()).enumerate() {
            let Some(lane) = lane else { continue };
            let (words, want) = if lane.step.is_empty() {
                let words = &lane.request[session.words.len()..][..takes[n]];
                (
                    words,
                    usize::from(session.words.len() + words.len() == lane.request.len()),
                )
            } else {
                (lane.step.as_slice(), lane.step.len())
            };
            if !words.is_empty() {
                session.words.extend(words);
                parts.push(Part {
                    memory: &mut session.memory,
                    words,
                    want,
                });
                who.push(n);
            }
        }
        let mut finds: [Vec<u32>; LANES] = Default::default();
        for (n, mut found) in who.into_iter().zip(self.model.read(&mut parts)) {
            if let Some(Lane { step, .. }) = lanes[n].as_ref().filter(|l| !l.step.is_empty()) {
                // A guess counts only if the model would have written the same word. So the result never changes.
                let right = step[1..]
                    .iter()
                    .zip(&found)
                    .take_while(|(guess, found)| guess == found)
                    .count();
                found.truncate(right + 1);
                let session = &mut sessions[n];
                session.cut(session.words.len() - (step.len() - 1 - right));
            }
            finds[n] = found;
        }
        finds
    }
}

/// No language needs twice as many words as another. This only ends a translation that repeats itself.
fn most(request: &[u32]) -> usize {
    request.len() * 2 + 64
}

impl Session {
    /// Forgets everything from the first word that differs from `words`.
    fn keep(&mut self, words: &[u32]) {
        self.cut(self.words.iter().zip(words).take_while(|(a, b)| a == b).count());
    }

    fn cut(&mut self, len: usize) {
        self.words.truncate(len);
        self.memory.shorten(len);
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
        let to = Language::target(Language::of(text, &[]), Language::Chinese);
        let report = t.translate(text, to, |part| {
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
            let request = t.request(text, Language::Chinese).unwrap();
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
            assert!(report.complete && !out.is_empty() && out.trim() == out);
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
    }

    #[test]
    #[ignore = "needs the model"]
    fn pieces_side_by_side_give_the_same_as_one_after_another() {
        let sentences = [
            "The caravan left the harbor before sunrise, heading for the old fortress.",
            "Nobody in the village remembered who had built the bridge.",
            "Her notebook listed every price she had paid since spring.",
            "The captain changed the route twice because a second storm was expected.",
        ];
        let text: String = (0..60)
            .map(|n| {
                format!(
                    "{}{}",
                    sentences[(n * 7 + n / 4) % 4],
                    if n % 5 == 4 { "\n\n" } else { " " }
                )
            })
            .collect();
        let pieces = pieces::cut(text.trim());
        assert!(pieces.len() > 2);
        let mut t = model();
        let (together, report) = all(&mut t, &text);
        assert!(report.complete);
        let mut alone = String::new();
        for (n, piece) in pieces.iter().enumerate() {
            let gap = if n == 0 {
                ""
            } else {
                &text[pieces[n - 1].end..piece.start]
            };
            alone += if gap.contains('\n') { gap } else { "" };
            alone += &all(&mut model(), &text[piece.clone()]).0;
        }
        assert_eq!(together, alone);
        assert_eq!(together, all(&mut t, &text).0, "what is remembered must not matter");
    }

    /// Needs the model for many languages: `SOKUVERT_LARGE_MODEL=FILE`
    fn large_model() -> Translator {
        let file = std::env::var("SOKUVERT_LARGE_MODEL").expect("SOKUVERT_LARGE_MODEL names the model file");
        Translator::load(Path::new(&file), None).unwrap()
    }

    #[test]
    #[ignore = "needs the model for many languages"]
    fn the_large_model_cuts_text_like_llama_cpp() {
        let t = large_model();
        let expected: [(&str, &[u32]); 3] = [
            (
                "a\u{200b}\u{200d} b 👍🏽\u{200d}🚀 #hash (x) $99.99 1,234,567²",
                &[
                    64, 31345, 273, 104596, 221, 14341, 223, 121, 14548, 14341, 234, 208, 1611, 24140, 341, 87, 8, 475,
                    3227, 13, 3227, 206, 16, 11, 18305, 11, 29226, 9259,
                ],
            ),
            (
                "ア・イー゛゠漢々字〆 ｶﾀｶﾅ\u{3000}全角\u{3000}１２３",
                &[
                    14887, 13270, 12506, 6105, 1271, 235, 1271, 240, 118176, 57732, 1708, 264, 214, 206, 5061, 114,
                    169, 122, 208, 5061, 114, 169, 122, 213, 3055, 762, 1557, 3055, 31855, 39007, 52919,
                ],
            ),
            (
                "don't WE'LL --flag _x_ <b>bold</b> C++ C# é́ नमस्ते",
                &[
                    25328, 1638, 57657, 6, 10236, 3811, 31426, 2697, 87, 62, 707, 65, 29, 40782, 1291, 65, 29, 368,
                    2283, 368, 2, 5784, 29699, 50774, 35547, 31503, 66855, 14220,
                ],
            ),
        ];
        for (text, words) in expected {
            let mut found = Vec::new();
            t.words.cut(text, &mut found);
            assert_eq!(found, words, "{text}");
        }
    }

    #[test]
    #[ignore = "needs the model for many languages"]
    fn the_large_model_translates_between_many_languages() {
        use Language::*;
        let mut t = large_model();
        t.warm_up(&[Chinese]).unwrap();
        for (text, to, answer) in [
            (
                "저는 내일 친구와 함께 영화를 보러 갈 거예요.",
                Chinese,
                "我明天会和朋友一起去看电影。",
            ),
            (
                "¿Dónde está la estación de tren más cercana?",
                Chinese,
                "最近的火车站在哪里？",
            ),
            (
                "この門は夜明けまで開かない。",
                English,
                "This gate does not open until dawn.",
            ),
        ] {
            let mut out = String::new();
            let show = |part: &str| {
                out += part;
                ControlFlow::Continue(())
            };
            assert!(t.translate(text, to, show).unwrap().complete);
            assert_eq!(out, answer);
        }
    }

    #[test]
    #[ignore = "needs the model"]
    fn the_small_model_refuses_other_languages() {
        let result = model().translate("Hello", Language::Japanese, |_| ControlFlow::Continue(()));
        assert!(result.is_err());
    }
}
