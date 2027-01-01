//! The second speech model, SenseVoice: it knows Japanese, Korean and Cantonese as well, and says which language it hears.
//! It looks at the whole sound at once and names the likeliest token for every 60 ms.

use crate::features::{BANDS, Features, RATE, Recipe};
use crate::model::{Part, Token, best, sure};
use crate::{OTHER_FILES, Res};
use rten::ThreadPool;
use rten_tensor::{NdTensor, prelude::*};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

/// The model sees seven rows of features at once, and moves on by six.
const SEEN: usize = 7;
const MOVE: usize = 6;
/// Samples per step of the model.
const STEP: usize = MOVE * RATE / 100;
/// It expects samples as 16-bit numbers.
const LOUD: f32 = 32768.0;
/// Let the model find the language, and write numbers and marks.
const ANY_LANGUAGE: i32 = 0;
const WITH_MARKS: i32 = 14;
/// The first answers are not words: language, mood, kind of sound, and whether marks follow.
const ABOUT: usize = 4;
const NOTHING: usize = 0;

pub struct SenseVoice {
    model: Part,
    tokens: Vec<String>,
    /// What is added to each number of the input, and what it is multiplied with.
    shift: Vec<f32>,
    scale: Vec<f32>,
    features: Features,
    pool: Arc<ThreadPool>,
}

/// Reads one number of the format that ONNX files use. None at the end of the file.
fn number(file: &mut impl Read) -> Res<Option<u64>> {
    let (mut value, mut byte) = (0u64, [0u8]);
    for shift in (0..64).step_by(7) {
        if file.read(&mut byte)? == 0 {
            return if shift == 0 {
                Ok(None)
            } else {
                Err("the speech model is cut off".into())
            };
        }
        value |= u64::from(byte[0] & 127) << shift;
        if byte[0] < 128 {
            return Ok(Some(value));
        }
    }
    Err("the speech model is damaged".into())
}

/// Finds the notes in an ONNX file, where SenseVoice keeps what its input has to be evened out with.
fn notes(mut file: impl Read + Seek) -> Res<Vec<(String, String)>> {
    const NOTE: u64 = 14;
    const MOST: u64 = 1 << 20;
    let mut notes = Vec::new();
    while let Some(key) = number(&mut file)? {
        let size = number(&mut file)?.ok_or("the speech model is cut off")?;
        match (key >> 3, key & 7) {
            (_, 0) => {} // A plain number, which was just read.
            (NOTE, 2) if size <= MOST => {
                let mut note = vec![0; size as usize];
                file.read_exact(&mut note)?;
                let (mut rest, mut parts) = (note.as_slice(), [String::new(), String::new()]);
                while let Some(key) = number(&mut rest)? {
                    let size = number(&mut rest)?.unwrap_or(0) as usize;
                    let (part, after) = rest.split_at_checked(size).ok_or("the speech model is damaged")?;
                    if let Some(p) = parts.get_mut((key >> 3) as usize - 1) {
                        *p = String::from_utf8_lossy(part).into();
                    }
                    rest = after;
                }
                let [name, value] = parts;
                notes.push((name, value));
            }
            (_, 2) => _ = file.seek(SeekFrom::Current(i64::try_from(size)?))?,
            _ => return Err("the speech model is damaged".into()),
        }
    }
    Ok(notes)
}

impl SenseVoice {
    /// Loads the files named in [`OTHER_FILES`] from `folder`.
    pub fn load(folder: &Path, pool: Arc<ThreadPool>) -> Res<Self> {
        let [model, tokens] = OTHER_FILES.map(|f| folder.join(f));
        let notes = notes(File::open(&model)?)?;
        let numbers = |name: &str| -> Res<Vec<f32>> {
            let (_, list) = notes
                .iter()
                .find(|(n, _)| n == name)
                .ok_or_else(|| format!("the speech model has no note {name}"))?;
            let list = list
                .split(',')
                .map(|n| n.trim().parse())
                .collect::<Result<Vec<f32>, _>>()?;
            if list.len() == SEEN * BANDS {
                Ok(list)
            } else {
                Err(format!("the note {name} of the speech model has a wrong length").into())
            }
        };
        let tokens = std::fs::read_to_string(tokens)?;
        Ok(Self {
            shift: numbers("neg_mean")?,
            scale: numbers("inv_stddev")?,
            tokens: tokens
                .lines()
                .filter_map(|l| Some(l.rsplit_once(' ')?.0.into()))
                .collect(),
            model: Part::load(&model, &["x", "x_length", "language", "text_norm"], "logits", true)?,
            features: Features::new(Recipe::SenseVoice),
            pool,
        })
    }

    /// Writes down `sound` like [`Recognizer::hear`](crate::Recognizer::hear), and gives the code of its language: zh,
    /// en, ja, ko, yue or nospeech.
    pub fn hear(&self, sound: &[f32]) -> Res<(String, Vec<Token>)> {
        let sound: Vec<f32> = sound.iter().map(|v| v * LOUD).collect();
        let rows = self.features.rows(&sound);
        let count = rows.len() / BANDS;
        if count == 0 {
            return Ok(("nospeech".into(), Vec::new()));
        }
        let steps = count.div_ceil(MOVE);
        let mut input = Vec::with_capacity(steps * SEEN * BANDS);
        for step in 0..steps {
            for seen in 0..SEEN {
                // The seven rows lie around the step. Beyond both ends, the last row counts again.
                let row = (step * MOVE + seen).saturating_sub(SEEN / 2).min(count - 1);
                input.extend_from_slice(&rows[row * BANDS..][..BANDS]);
            }
        }
        for row in input.chunks_exact_mut(SEEN * BANDS) {
            for ((v, shift), scale) in row.iter_mut().zip(&self.shift).zip(&self.scale) {
                *v = (*v + shift) * scale;
            }
        }
        let one = |n: i32| NdTensor::from_data([1], vec![n]).into();
        let inputs = [
            NdTensor::from_data([1, steps, SEEN * BANDS], input).into(),
            one(steps as i32),
            one(ANY_LANGUAGE),
            one(WITH_MARKS),
        ];
        let scores = self.model.run(inputs, &self.pool)?;
        if scores.ndim() != 3 || scores.size(1) < ABOUT || scores.size(2) != self.tokens.len() {
            return Err("the speech model and its list of tokens do not match".into());
        }
        let scores = scores.into_data();
        let (mut language, mut found, mut last) = (String::new(), Vec::new(), NOTHING);
        for (n, scores) in scores.chunks_exact(self.tokens.len()).enumerate() {
            let token = best(scores);
            let text = &self.tokens[token];
            let control = text.starts_with('<') && text.ends_with('>');
            if n == 0 {
                language = text.trim_matches(['<', '|', '>']).into();
            } else if n >= ABOUT && token != last && token != NOTHING && !control {
                found.push(Token {
                    text: text.trim_start_matches('▁').into(),
                    starts: text.starts_with('▁'),
                    at: ((n - ABOUT + 1) * STEP).min(sound.len()),
                    sure: sure(scores, token),
                });
            }
            last = token;
        }
        Ok((language, found))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn finds_notes_behind_the_network() {
        let note = |name: &str, value: &str| {
            let mut n = vec![10, name.len() as u8];
            n.extend(name.bytes());
            n.extend([18, value.len() as u8]);
            n.extend(value.bytes());
            [vec![14 << 3 | 2, n.len() as u8], n].concat()
        };
        let mut file = vec![8, 7, 7 << 3 | 2, 0xac, 2]; // A version, and a network of 300 bytes.
        file.extend([0xff; 300]);
        file.extend(note("neg_mean", "-1.5,2"));
        file.extend(note("empty", ""));
        let found = notes(Cursor::new(&file)).unwrap();
        assert_eq!(found[0], ("neg_mean".into(), "-1.5,2".into()));
        assert_eq!(found[1], ("empty".into(), String::new()));
        assert!(notes(Cursor::new(&file[..file.len() - 1])).is_err());
    }
}
