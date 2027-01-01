//! The speech model: a transducer in three parts. The encoder listens to the sound. The decoder looks at the last two
//! tokens. The joiner takes both and says which token comes next, or that nothing new was said in these 40 ms.

use crate::features::{BANDS, Features, RATE, Recipe};
use crate::{FILES, Res};
use rten::{Model, ModelOptions, NodeId, RunOptions, ThreadPool, Value};
use rten_tensor::{NdTensor, Tensor, prelude::*};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Samples per step of the model.
const STEP: usize = RATE / 25;
const NOTHING: usize = 0;
/// Silence after the sound, without which the model holds back the last word.
const SILENCE: usize = RATE / 5;
/// The encoder needs at least this many rows.
const FEWEST: usize = 9;
/// Steps that are asked at once. Most of them say nothing new, so this saves many small runs.
const AHEAD: usize = 12;
/// Results of the decoder that are kept.
const KEPT: usize = 4096;

/// Something that was heard: a Chinese character, a part of an English word or a mark.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    /// Whether a word begins here.
    pub starts: bool,
    /// The sample at which it was recognized, which is a little after it was said.
    pub at: usize,
    /// How likely the model finds it, from 0 to 1. It can be sure and wrong.
    pub sure: f32,
}

pub(crate) struct Part {
    model: Model,
    inputs: Vec<NodeId>,
    output: NodeId,
}

impl Part {
    pub fn load(file: &Path, inputs: &[&str], output: &str, prepare: bool) -> Res<Self> {
        let wrong = |e: &dyn std::fmt::Display| format!("cannot use {}: {e}", file.display());
        let mut options = ModelOptions::with_all_ops();
        options.prepack_weights(prepare);
        // SAFETY: the file is only ever put in place as a whole, and not changed afterwards.
        let model = unsafe { options.load_mmap(file) }.map_err(|e| wrong(&e))?;
        let find = |name: &&str| model.node_id(name).map_err(|e| wrong(&e));
        Ok(Self {
            inputs: inputs.iter().map(find).collect::<Result<_, _>>()?,
            output: find(&output)?,
            model,
        })
    }

    pub fn run<const N: usize>(&self, values: [Value; N], pool: &Arc<ThreadPool>) -> Res<Tensor<f32>> {
        let inputs = self.inputs.iter().copied().zip(values.into_iter().map(Into::into));
        let options = RunOptions::default().with_thread_pool(Some(pool.clone()));
        let mut results = self.model.run(inputs.collect(), &[self.output], Some(options))?;
        let result = results.pop().ok_or("the speech model returned nothing")?;
        Ok(result
            .try_into()
            .map_err(|_| "the speech model returned an unexpected type")?)
    }
}

pub struct Recognizer {
    encoder: Part,
    decoder: Part,
    joiner: Part,
    /// Text of each token and whether a word begins with it. None for those that say nothing.
    tokens: Vec<Option<(String, bool)>>,
    features: Features,
    pool: Arc<ThreadPool>,
    decoded: HashMap<[i32; 2], Vec<f32>>,
}

fn read_tokens(list: &str) -> Res<Vec<Option<(String, bool)>>> {
    let mut tokens = Vec::new();
    for line in list.lines().filter(|l| !l.trim().is_empty()) {
        let (token, number) = line
            .trim_end()
            .rsplit_once([' ', '\t'])
            .ok_or("the list of tokens is damaged")?;
        if number.parse() != Ok(tokens.len()) {
            return Err("the list of tokens is damaged".into());
        }
        let control = token.starts_with('<') && token.ends_with('>');
        let text = token.trim_start_matches('▁').to_owned();
        tokens.push((!control).then(|| (text, token.starts_with('▁'))));
    }
    if tokens.first().is_none_or(|t| t.is_some()) {
        return Err("the list of tokens is damaged".into());
    }
    Ok(tokens)
}

impl Recognizer {
    /// Loads the files named in [`FILES`] from `folder`.
    pub fn load(folder: &Path, pool: Arc<ThreadPool>) -> Res<Self> {
        let [encoder, decoder, joiner, tokens] = FILES.map(|f| folder.join(f));
        Ok(Self {
            encoder: Part::load(&encoder, &["x", "x_lens"], "encoder_out", false)?,
            decoder: Part::load(&decoder, &["y"], "decoder_out", false)?,
            joiner: Part::load(&joiner, &["encoder_out", "decoder_out"], "logit", true)?,
            tokens: read_tokens(&std::fs::read_to_string(tokens)?)?,
            features: Features::new(Recipe::XAsr),
            pool,
            decoded: HashMap::new(),
        })
    }

    /// Writes down `sound`, 16,000 samples per second between -1 and 1. At most 30 seconds at once.
    pub fn hear(&mut self, sound: &[f32]) -> Res<Vec<Token>> {
        let padded = [sound, &[0.0; SILENCE]].concat();
        let rows = self.features.rows(&padded);
        let count = rows.len() / BANDS;
        if count < FEWEST {
            return Ok(Vec::new());
        }
        let length = NdTensor::from_data([1], vec![count as i32]);
        let rows = NdTensor::from_data([1, count, BANDS], rows);
        let heard = self.encoder.run([rows.into(), length.into()], &self.pool)?;
        if heard.ndim() != 3 || heard.size(0) != 1 {
            return Err("the speech model has an unexpected shape".into());
        }
        let (steps, width) = (heard.size(1), heard.size(2));
        let heard = heard.into_data();

        let mut found = Vec::new();
        // Before the first token there is nothing, which the model knows as -1 and then a token without text.
        let mut last = [-1, NOTHING as i32];
        let mut step = 0;
        while step < steps {
            let many = AHEAD.min(steps - step);
            self.decode(last, width)?;
            let said = self.decoded[&last].repeat(many);
            let heard = heard[step * width..(step + many) * width].to_vec();
            let inputs = [heard, said].map(|data| NdTensor::from_data([many, width], data).into());
            let scores = self.joiner.run(inputs, &self.pool)?;
            if scores.len() != many * self.tokens.len() {
                return Err("the speech model and its list of tokens do not match".into());
            }
            let scores = scores.into_data();
            let best = scores.chunks_exact(self.tokens.len()).map(best);
            // All steps were asked with the same last tokens, so the first new one makes the rest outdated.
            match best.enumerate().find(|&(_, b)| self.tokens[b].is_some()) {
                None => step += many,
                Some((n, token)) => {
                    step += n + 1;
                    last = [last[1], token as i32];
                    if let Some((text, starts)) = &self.tokens[token] {
                        found.push(Token {
                            text: text.clone(),
                            starts: *starts,
                            at: (step * STEP).min(sound.len()),
                            sure: sure(&scores[n * self.tokens.len()..][..self.tokens.len()], token),
                        });
                    }
                }
            }
        }
        Ok(found)
    }

    fn decode(&mut self, last: [i32; 2], width: usize) -> Res<()> {
        if !self.decoded.contains_key(&last) {
            if self.decoded.len() >= KEPT {
                self.decoded.clear();
            }
            let input = NdTensor::from_data([1, 2], last.to_vec());
            let said = self.decoder.run([input.into()], &self.pool)?.into_data();
            if said.len() != width {
                return Err("the parts of the speech model do not match".into());
            }
            self.decoded.insert(last, said);
        }
        Ok(())
    }
}

/// How likely the model finds its choice, from 0 to 1.
pub(crate) fn sure(scores: &[f32], chosen: usize) -> f32 {
    1.0 / scores.iter().map(|s| (s - scores[chosen]).exp()).sum::<f32>()
}

pub(crate) fn best(scores: &[f32]) -> usize {
    let mut best = 0;
    for (i, s) in scores.iter().enumerate() {
        if *s > scores[best] {
            best = i;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_tokens() {
        let tokens = read_tokens("<blk> 0\n<unk> 1\n▁THE 2\n中 3\n▁ 4\n").unwrap();
        assert_eq!(tokens[2], Some(("THE".into(), true)));
        assert_eq!(tokens[3], Some(("中".into(), false)));
        assert_eq!(tokens[4], Some((String::new(), true)));
        assert!(tokens[0].is_none() && tokens[1].is_none());
        for damaged in ["", "a 0", "<blk> 0\na 2", "<blk>"] {
            assert!(read_tokens(damaged).is_err(), "{damaged:?}");
        }
    }
}
