//! The network of Qwen3 and Hunyuan: what each word of a text adds to the understanding of the words after it.

use crate::cpu::Level;
use crate::gguf::{Format, Gguf, Tensor};
use crate::matrix::{Buffer, Inputs, Kind, Matrix, Plan, Store, read_six};
use crate::team::Team;
use crate::{Res, math};
use memmap2::Mmap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};

/// Most words that go through the network at once.
pub const BATCH: usize = 128;
/// So many of the best words by their rough scores get exact ones. On real texts the best word was always among the first
/// few.
const CLOSER: usize = 64;
/// Room for remembered words grows by this many.
const CHUNK: usize = 128;

struct Layer {
    attention_norm: Vec<f32>,
    query_norm: Vec<f32>,
    key_norm: Vec<f32>,
    forward_norm: Vec<f32>,
    query: Matrix,
    key: Matrix,
    value: Matrix,
    output: Matrix,
    gate: Matrix,
    up: Matrix,
    down: Matrix,
}

struct Shape {
    /// Numbers per word between the layers, and inside the second half of a layer.
    width: usize,
    inner: usize,
    /// Attention looks at the text in several ways at once. Two or more queries share one key and value.
    heads: usize,
    shared: usize,
    head: usize,
    vocabulary: usize,
    base: f32,
    epsilon: f32,
    limit: usize,
    /// Hunyuan turns queries and keys by their position before it evens them out. Qwen3 does it the other way round.
    turn_first: bool,
}

struct Scratch {
    x: Buffer<f32>,
    query: Buffer<f32>,
    key: Buffer<f32>,
    value: Buffer<f32>,
    gate: Buffer<f32>,
    up: Buffer<f32>,
    small: Inputs,
    heads: Inputs,
    large: Inputs,
}

pub struct Model {
    file: Arc<Mmap>,
    /// Where the meaning of each word lies in the file. The same numbers, woven, also choose the next word.
    words: Range<usize>,
    choose: Matrix,
    /// `choose` holds only rough copies of the words, and their exact numbers stay in the file.
    rough: bool,
    shape: Shape,
    layers: Vec<Layer>,
    last_norm: Vec<f32>,
    store: Store,
    scratch: Scratch,
    turns: Vec<f32>,
    team: Team,
    level: Level,
}

/// Words to read after what `memory` holds, and for how many of the last ones to tell the next word.
pub struct Part<'a> {
    pub memory: &'a mut Memory,
    pub words: &'a [u32],
    pub want: usize,
}

/// What the model remembers of the text so far.
#[derive(Default)]
pub struct Memory {
    chunks: Vec<Buffer<u16>>,
    len: usize,
}

impl Memory {
    /// Forgets everything after the first `len` words.
    pub fn shorten(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl Model {
    pub fn load(file: Arc<Mmap>, g: &Gguf, threads: usize, level: Level) -> Res<Self> {
        // Both networks are the same but for one step.
        let (kind, turn_first) = match g.text("general.architecture")? {
            b"qwen3" => ("qwen3", false),
            b"hunyuan-dense" => ("hunyuan-dense", true),
            _ => return Err("only Qwen3 and Hunyuan models are supported".into()),
        };
        let int = |name: &str| g.int(&format!("{kind}.{name}"));
        let float = |name: &str| g.float(&format!("{kind}.{name}"));
        let width = int("embedding_length")?;
        let shape = Shape {
            width,
            inner: int("feed_forward_length")?,
            heads: int("attention.head_count")?,
            shared: int("attention.head_count_kv")?,
            head: int("attention.key_length")?,
            vocabulary: g.texts("tokenizer.ggml.tokens")?.len(),
            base: float("rope.freq_base")?,
            epsilon: float("attention.layer_norm_rms_epsilon")?,
            limit: int("context_length")?,
            turn_first,
        };
        let s = &shape;
        if s.shared == 0
            || !s.heads.is_multiple_of(s.shared)
            || !s.head.is_multiple_of(16)
            || s.head != int("attention.value_length")?
            || [s.width, s.inner, s.heads * s.head]
                .iter()
                .any(|n| *n == 0 || !n.is_multiple_of(256))
        {
            return Err("the model has an unsupported shape".into());
        }
        let mut plan = Plan::default();
        let mut all: Vec<&Tensor> = Vec::new();
        let mut matrix = |name: String, columns: usize, rows: usize| -> Res<Matrix> {
            let t = g.tensor(&name, columns, rows)?;
            all.push(t);
            plan.add(t)
        };
        let (wide, narrow) = (s.heads * s.head, s.shared * s.head);
        let mut layers = Vec::new();
        for n in 0..int("block_count")? {
            let name = |part: &str| format!("blk.{n}.{part}.weight");
            layers.push(Layer {
                attention_norm: g.floats(&name("attn_norm"), s.width)?,
                query_norm: g.floats(&name("attn_q_norm"), s.head)?,
                key_norm: g.floats(&name("attn_k_norm"), s.head)?,
                forward_norm: g.floats(&name("ffn_norm"), s.width)?,
                query: matrix(name("attn_q"), s.width, wide)?,
                key: matrix(name("attn_k"), s.width, narrow)?,
                value: matrix(name("attn_v"), s.width, narrow)?,
                output: matrix(name("attn_output"), wide, s.width)?,
                gate: matrix(name("ffn_gate"), s.width, s.inner)?,
                up: matrix(name("ffn_up"), s.width, s.inner)?,
                down: matrix(name("ffn_down"), s.inner, s.width)?,
            });
        }
        let words = g.tensor("token_embd.weight", s.width, s.vocabulary)?;
        if g.tensors.contains_key("output.weight") || words.format != Format::Q6K {
            return Err("the model has an unsupported last layer".into());
        }
        // With small weights, reading all words would take half of the time.
        let rough = layers.iter().any(|l| l.query.kind() == Kind::Groups);
        let choose = if rough { plan.add_rough(words) } else { plan.add(words)? };
        let even = |a: &Matrix, b: &Matrix| a.kind() == b.kind();
        if !layers
            .iter()
            .all(|l| even(&l.query, &l.key) && even(&l.query, &l.value) && even(&l.gate, &l.up))
        {
            return Err("matrices that share their inputs have different formats".into());
        }
        let start = words.data.as_ptr().addr() - file.as_ptr().addr();
        let place = start..start + words.data.len();
        let store = plan.store()?;
        let mut team = Team::new(threads)?;
        let matrices = layers
            .iter()
            .flat_map(|l| [&l.query, &l.key, &l.value, &l.output, &l.gate, &l.up, &l.down]);
        let jobs: Vec<_> = matrices
            .zip(all)
            .chain([(&choose, words)])
            .flat_map(|(m, t)| (0..m.panels()).map(move |p| (m, t, p)))
            .collect();
        team.run(&|member| {
            member.share(jobs.len(), 16, |range| {
                for &(m, t, panel) in &jobs[range] {
                    // SAFETY: every job names another panel, and nobody reads the store yet.
                    unsafe {
                        if rough && std::ptr::eq(m, &choose) {
                            store.weave_rough(level, m, panel, t);
                        } else {
                            store.weave(m, panel, t);
                        }
                    }
                }
            });
        });
        let scratch = Scratch {
            x: Buffer::new(BATCH * s.width),
            query: Buffer::new(BATCH * wide),
            key: Buffer::new(BATCH * narrow),
            value: Buffer::new(BATCH * narrow),
            gate: Buffer::new(BATCH * s.inner),
            up: Buffer::new(BATCH * s.inner),
            small: Inputs::new(level, BATCH, s.width, rough),
            heads: Inputs::new(level, BATCH, wide, rough),
            large: Inputs::new(level, BATCH, s.inner, rough),
        };
        let last_norm = g.floats("output_norm.weight", s.width)?;
        Ok(Self {
            file,
            words: place,
            choose,
            rough,
            shape,
            layers,
            last_norm,
            store,
            scratch,
            turns: Vec::new(),
            team,
            level,
        })
    }

    /// The most words that fit into one memory.
    pub fn limit(&self) -> usize {
        self.shape.limit
    }

    pub fn threads(&self) -> usize {
        self.team.size()
    }

    /// Reads each part after what its memory holds. Returns the likeliest next word after each of the last `want` words
    /// of every part. Parts share the slow way from the main memory, so several cost little more than one.
    pub fn read(&mut self, parts: &mut [Part]) -> Vec<Vec<u32>> {
        let s = &self.shape;
        let (wide, narrow) = (s.heads * s.head, s.shared * s.head);
        // The part and the position of every word, and the words that are followed by an answer.
        let (mut places, mut words, mut asked) = (Vec::new(), Vec::<u32>::new(), Vec::new());
        let mut longest = 0;
        for (n, part) in parts.iter_mut().enumerate() {
            let end = part.memory.len + part.words.len();
            assert!(part.want <= part.words.len() && end <= s.limit);
            while part.memory.chunks.len() * CHUNK < end {
                part.memory
                    .chunks
                    .push(Buffer::new(self.layers.len() * 2 * narrow * CHUNK));
            }
            places.extend((part.memory.len..end).map(|position| (n, position)));
            words.extend(part.words);
            asked.extend(words.len() - part.want..words.len());
            longest = longest.max(part.memory.chunks.len() * CHUNK);
        }
        let (count, want) = (words.len(), asked.len());
        assert!(count <= BATCH);
        for position in self.turns.len() / s.head..longest {
            math::turns(position, s.head / 2, s.base, &mut self.turns);
        }
        let memories: Vec<&[Buffer<u16>]> = parts.iter().map(|p| p.memory.chunks.as_slice()).collect();
        // Keys (0) or values (1) of one head in one layer: positions of a chunk one after another.
        let place = |layer: usize, kind: usize, head: usize| ((layer * 2 + kind) * s.shared + head) * CHUNK * s.head;
        let meanings = &self.file[self.words.clone()];
        let row_bytes = meanings.len() / s.vocabulary;
        let (level, store, turns, c) = (self.level, &self.store, &self.turns, &self.scratch);
        let best: Vec<AtomicU64> = (0..want).map(|_| AtomicU64::new(0)).collect();
        // For a closer look: the last state of each word that is asked for, and the candidates.
        let states = Buffer::<f32>::new(if self.rough { want * s.width } else { 0 });
        let candidates: Vec<Mutex<Vec<u64>>> = (0..want).map(|_| Mutex::default()).collect();
        let scale = 1.0 / (s.head as f32).sqrt();

        let place_in_text = |x: &mut [f32], norm: &[f32], turn: &[f32], out: &mut [f32]| {
            if s.turn_first {
                math::rotate(level, x, turn);
            }
            math::norm(level, x, norm, s.epsilon, out);
            if !s.turn_first {
                math::rotate(level, out, turn);
            }
        };

        // SAFETY: between two barriers each part of a buffer is either only read, or used by the one thread that got
        // that word, head or panel. `share`, `spread` and `each` end with a barrier.
        self.team.run(&|m| unsafe {
            let mut line = vec![0f32; s.width.max(s.head)];
            let mut fit = vec![0f32; longest];
            // Multiplies several matrices with the same inputs. `range` counts their panels one after another.
            let multiply = |range: Range<usize>, all: &[(&Matrix, &Buffer<f32>, usize)], x: &Inputs| {
                let mut first = 0;
                for &(w, out, stride) in all {
                    let (from, to) = (range.start.max(first), range.end.min(first + w.panels()));
                    if from < to {
                        store.multiply(level, w, from - first..to - first, x, count, |p, i, r| {
                            out.part(i * stride + p * r.len(), r.len()).copy_from_slice(r);
                        });
                    }
                    first += w.panels();
                }
            };
            // Multiplies the last matrix of a half layer and adds the result to the words.
            let finish = |range: Range<usize>, w: &Matrix, x: &Inputs| {
                store.multiply(level, w, range, x, count, |p, i, r| {
                    math::add(level, c.x.part(i * s.width + p * r.len(), r.len()), r);
                });
            };
            m.each(count, |i| {
                read_six(
                    &meanings[words[i] as usize * row_bytes..][..row_bytes],
                    c.x.part(i * s.width, s.width),
                );
            });
            for (n, layer) in self.layers.iter().enumerate() {
                m.each(count, |i| {
                    let x = c.x.view(i * s.width, s.width);
                    math::norm(level, x, &layer.attention_norm, s.epsilon, &mut line[..s.width]);
                    c.small.set(level, i, &line[..s.width], layer.query.kind());
                });
                let three = [
                    (&layer.query, &c.query, wide),
                    (&layer.key, &c.key, narrow),
                    (&layer.value, &c.value, narrow),
                ];
                let panels = three.iter().map(|(w, ..)| w.panels()).sum();
                m.spread(panels, |range| multiply(range, &three, &c.small));
                m.each(count, |i| {
                    let (part, position) = places[i];
                    let turn = &turns[position * s.head..][..s.head];
                    let chunk = &memories[part][position / CHUNK];
                    let at = position % CHUNK * s.head;
                    for q in c.query.part(i * wide, wide).chunks_exact_mut(s.head) {
                        place_in_text(q, &layer.query_norm, turn, &mut line[..s.head]);
                        q.copy_from_slice(&line[..s.head]);
                    }
                    for (h, k) in c.key.part(i * narrow, narrow).chunks_exact_mut(s.head).enumerate() {
                        place_in_text(k, &layer.key_norm, turn, &mut line[..s.head]);
                        math::store_half(level, &line[..s.head], chunk.part(place(n, 0, h) + at, s.head));
                    }
                    for (h, v) in c.value.view(i * narrow, narrow).chunks_exact(s.head).enumerate() {
                        math::store_half(level, v, chunk.part(place(n, 1, h) + at, s.head));
                    }
                });
                m.each(s.heads, |h| {
                    let pair = h * s.shared / s.heads;
                    for (i, &(part, position)) in places.iter().enumerate() {
                        let query = c.query.part(i * wide + h * s.head, s.head);
                        let (chunks, fit) = (memories[part], &mut fit[..=position]);
                        for (chunk, fit) in chunks.iter().zip(fit.chunks_mut(CHUNK)) {
                            let keys = chunk.view(place(n, 0, pair), fit.len() * s.head);
                            math::scores(level, query, keys, scale, fit);
                        }
                        math::softmax(level, fit);
                        query.fill(0.0); // The result takes the place of the query.
                        for (chunk, fit) in chunks.iter().zip(fit.chunks(CHUNK)) {
                            math::mix(level, fit, chunk.view(place(n, 1, pair), fit.len() * s.head), query);
                        }
                    }
                });
                m.each(count, |i| {
                    c.heads.set(level, i, c.query.view(i * wide, wide), layer.output.kind())
                });
                m.spread(layer.output.panels(), |range| finish(range, &layer.output, &c.heads));
                m.each(count, |i| {
                    let x = c.x.view(i * s.width, s.width);
                    math::norm(level, x, &layer.forward_norm, s.epsilon, &mut line[..s.width]);
                    c.small.set(level, i, &line[..s.width], layer.gate.kind());
                });
                let two = [(&layer.gate, &c.gate, s.inner), (&layer.up, &c.up, s.inner)];
                m.spread(2 * layer.gate.panels(), |range| multiply(range, &two, &c.small));
                m.each(count, |i| {
                    let gate = c.gate.part(i * s.inner, s.inner);
                    math::swiglu(level, gate, c.up.view(i * s.inner, s.inner));
                    c.large.set(level, i, gate, layer.down.kind());
                });
                m.spread(layer.down.panels(), |range| finish(range, &layer.down, &c.large));
            }
            if want == 0 {
                return;
            }
            m.each(want, |i| {
                let x = c.x.view(asked[i] * s.width, s.width);
                math::norm(level, x, &self.last_norm, s.epsilon, &mut line[..s.width]);
                c.small.set(level, i, &line[..s.width], self.choose.kind());
                if self.rough {
                    states.part(i * s.width, s.width).copy_from_slice(&line[..s.width]);
                }
            });
            if !self.rough {
                m.spread(self.choose.panels(), |range| {
                    let mut top = [0u64; BATCH];
                    store.multiply(level, &self.choose, range, &c.small, want, |p, i, r| {
                        let first = p * r.len();
                        for (row, &score) in r.iter().enumerate().take(s.vocabulary - first) {
                            top[i] = top[i].max(rank(score, (first + row) as u32));
                        }
                    });
                    best.iter()
                        .zip(top)
                        .for_each(|(best, top)| _ = best.fetch_max(top, Relaxed));
                });
                return;
            }
            let mut tops: Vec<Top> = (0..want).map(|_| Top::default()).collect();
            m.spread(self.choose.panels(), |range| {
                store.multiply(level, &self.choose, range, &c.small, want, |p, i, r| {
                    let first = p * r.len();
                    tops[i].add(&r[..r.len().min(s.vocabulary - first)], first);
                });
            });
            for (all, top) in candidates.iter().zip(tops) {
                all.lock().unwrap_or_else(PoisonError::into_inner).extend(top.0);
            }
            m.meet();
            // The best of all threads together, so that the result does not depend on who did what.
            m.each(want, |i| {
                cut(&mut candidates[i].lock().unwrap_or_else(PoisonError::into_inner))
            });
            m.share(want * CLOSER, 8, |range| {
                for n in range {
                    let (i, n) = (n / CLOSER, n % CLOSER);
                    let list = candidates[i].lock().unwrap_or_else(PoisonError::into_inner);
                    let Some(&candidate) = list.get(n) else { continue };
                    drop(list);
                    let word = !(candidate as u32);
                    read_six(
                        &meanings[word as usize * row_bytes..][..row_bytes],
                        &mut line[..s.width],
                    );
                    let score = math::product(level, states.view(i * s.width, s.width), &line[..s.width]);
                    best[i].fetch_max(rank(score, word), Relaxed);
                }
            });
        });
        let mut best = best.iter().map(|b| !(b.load(Relaxed) as u32));
        let mut answers = Vec::new();
        for part in parts {
            part.memory.len += part.words.len();
            answers.push(best.by_ref().take(part.want).collect());
        }
        answers
    }
}

/// The best words that one thread has seen, by their rough scores.
#[derive(Default)]
struct Top(Vec<u64>, f32);

impl Top {
    /// Looks at the scores of some words. The first of them is `first`.
    fn add(&mut self, scores: &[f32], first: usize) {
        for (n, &score) in scores.iter().enumerate() {
            if self.0.len() < CLOSER || score >= self.1 {
                self.0.push(rank(score, (first + n) as u32));
                if self.0.len() == 2 * CLOSER {
                    cut(&mut self.0);
                    let last = self.0.iter().min().map_or(0, |r| (r >> 32) as u32);
                    self.1 = f32::from_bits(if last >> 31 == 0 { !last } else { last & !(1 << 31) });
                }
            }
        }
    }
}

/// Keeps only the best.
fn cut(ranks: &mut Vec<u64>) {
    if ranks.len() > CLOSER {
        ranks.select_nth_unstable_by(CLOSER - 1, |a, b| b.cmp(a));
        ranks.truncate(CLOSER);
    }
}

/// A number that is larger for a better score, and for the earlier word if two are equal.
fn rank(score: f32, word: u32) -> u64 {
    let bits = score.to_bits();
    let order = if bits >> 31 == 1 { !bits } else { bits | 1 << 31 };
    u64::from(order) << 32 | u64::from(!word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_words_are_kept_whatever_their_order() {
        let mut noise = crate::matrix::tests::Noise(9);
        let scores: Vec<f32> = (0..5000).map(|_| noise.float() * 9.0 - 5.0).collect();
        let mut all: Vec<u64> = scores.iter().enumerate().map(|(n, &s)| rank(s, n as u32)).collect();
        let mut top = Top::default();
        scores
            .chunks(32)
            .enumerate()
            .for_each(|(n, part)| top.add(part, n * 32));
        cut(&mut top.0);
        top.0.sort_unstable();
        all.sort_unstable();
        assert_eq!(top.0, all[all.len() - CLOSER..]);
    }

    #[test]
    fn ranks_follow_the_scores() {
        let sorted = [f32::NEG_INFINITY, -2.0, -1.0, -0.0, 0.0, 1e-9, 3.0];
        assert!(sorted.windows(2).all(|w| rank(w[0], 1) < rank(w[1], 2)));
        assert!(rank(1.0, 4) > rank(1.0, 5));
        assert_eq!(!(rank(-7.5, 1234) as u32), 1234);
    }
}
