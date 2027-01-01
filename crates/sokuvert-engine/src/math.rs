//! The parts of the model that work with plain numbers: norms, positions, attention and the activation.

use crate::cpu::{Level, at_level};
use crate::matrix::half;

/// Adds up in sixteen lanes, in the same order on every processor.
#[inline(always)]
fn sum(values: impl Iterator<Item = [f32; 16]>) -> f32 {
    let mut lanes = [0f32; 16];
    for v in values {
        for (lane, v) in lanes.iter_mut().zip(v) {
            *lane += v;
        }
    }
    lanes.iter().sum()
}

#[inline(always)]
fn lanes(x: &[f32]) -> impl Iterator<Item = [f32; 16]> {
    x.chunks(16).map(|c| {
        let mut v = [0.0; 16];
        v[..c.len()].copy_from_slice(c);
        v
    })
}

/// Scales `x` to a mean square of one, then by the learned weights.
pub fn norm(level: Level, x: &[f32], weights: &[f32], epsilon: f32, out: &mut [f32]) {
    at_level!(level, {
        let scale = 1.0 / (sum(lanes(x).map(|v| v.map(|x| x * x))) / x.len() as f32 + epsilon).sqrt();
        for ((out, x), w) in out.iter_mut().zip(x).zip(weights) {
            *out = x * scale * w;
        }
    });
}

pub fn add(level: Level, x: &mut [f32], y: &[f32]) {
    at_level!(level, x.iter_mut().zip(y).for_each(|(x, y)| *x += y));
}

/// e^x with a relative error below 3e-7. Written so that loops over it use wide registers.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let n = (x * std::f32::consts::LOG2_E).round_ties_even();
    let r = x - n * 0.693_359_4 - n * -2.121_944_4e-4;
    let p = 1.0 + r * (1.0 + r * (0.5 + r * (0.166_666_6 + r * (0.041_665_8 + r * (0.008_333_6 + r * 0.001_393_9)))));
    p * f32::from_bits(((n as i32 + 127) << 23) as u32)
}

/// `gate * sigmoid(gate) * up`, into `gate`.
pub fn swiglu(level: Level, gate: &mut [f32], up: &[f32]) {
    at_level!(
        level,
        gate.iter_mut()
            .zip(up)
            .for_each(|(g, up)| *g = *g / (1.0 + exp(-*g)) * up)
    );
}

/// The sum of all products. Sixteen sums side by side, so that it is the same on every processor.
pub fn product(level: Level, x: &[f32], y: &[f32]) -> f32 {
    at_level!(level, {
        let mut sums = [0f32; 16];
        for (x, y) in x.chunks_exact(16).zip(y.chunks_exact(16)) {
            for ((sum, x), y) in sums.iter_mut().zip(x).zip(y) {
                *sum += x * y;
            }
        }
        sums.iter().sum()
    })
}

pub fn softmax(level: Level, x: &mut [f32]) {
    at_level!(level, {
        let top = x.iter().fold(f32::MIN, |top, &x| if x > top { x } else { top });
        x.iter_mut().for_each(|x| *x = exp(*x - top));
        let all = 1.0 / sum(lanes(x));
        x.iter_mut().for_each(|x| *x *= all);
    });
}

/// The angles by which a position turns each pair of numbers: all cosines, then all sines.
pub fn turns(position: usize, pairs: usize, base: f32, out: &mut Vec<f32>) {
    let angle = |i: usize| position as f64 * f64::from(base).powf(-(i as f64) / pairs as f64);
    out.extend((0..pairs).map(|i| angle(i).cos() as f32));
    out.extend((0..pairs).map(|i| angle(i).sin() as f32));
}

/// Turns `x` by its position. Number `i` is paired with number `i + len / 2`.
pub fn rotate(level: Level, x: &mut [f32], turns: &[f32]) {
    let (a, b) = x.split_at_mut(x.len() / 2);
    let (cos, sin) = turns.split_at(turns.len() / 2);
    at_level!(level, {
        for (((a, b), cos), sin) in a.iter_mut().zip(b).zip(cos).zip(sin) {
            (*a, *b) = (*a * cos - *b * sin, *a * sin + *b * cos);
        }
    });
}

/// Rounds to half precision, ties to even.
fn to_half(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = (bits >> 16 & 0x8000) as u16;
    let size = bits & 0x7fff_ffff;
    if size > 0x7f80_0000 {
        return sign | 0x7e00;
    }
    if size >= 0x4780_0000 {
        return sign | 0x7c00;
    }
    if size < 0x3880_0000 {
        return sign | (f32::from_bits(size) * 16_777_216.0).round_ties_even() as u16;
    }
    let (kept, rest) = ((size - 0x3800_0000) >> 13, size & 0x1fff);
    sign | (kept + u32::from(rest > 0x1000 || rest == 0x1000 && kept & 1 == 1)) as u16
}

pub fn store_half(level: Level, x: &[f32], out: &mut [u16]) {
    assert_eq!(x.len(), out.len());
    match level {
        // SAFETY: the level implies the features, and both sides have the same length.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 | Level::AvxVnni | Level::Avx2 if x.len().is_multiple_of(8) => unsafe { x86::store_half(x, out) },
        _ => x.iter().zip(out).for_each(|(&x, out)| *out = to_half(x)),
    }
}

/// How well `query` fits each stored key, times `scale`.
pub fn scores(level: Level, query: &[f32], keys: &[u16], scale: f32, out: &mut [f32]) {
    assert!(query.len().is_multiple_of(16) && keys.len() == query.len() * out.len());
    match level {
        // SAFETY: the level implies the features and the lengths were checked.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => unsafe { x86::scores_wide(query, keys, scale, out) },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::AvxVnni | Level::Avx2 => unsafe { x86::scores_medium(query, keys, scale, out) },
        Level::Portable => {
            for (key, out) in keys.chunks_exact(query.len()).zip(out) {
                *out = query.iter().zip(key).map(|(q, &k)| q * half(k)).sum::<f32>() * scale;
            }
        }
    }
}

/// Adds the stored values to `out`, each times its weight.
pub fn mix(level: Level, weights: &[f32], values: &[u16], out: &mut [f32]) {
    assert!(out.len().is_multiple_of(16) && values.len() == out.len() * weights.len());
    match level {
        // SAFETY: the level implies the features and the lengths were checked.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => unsafe { x86::mix_wide(weights, values, out) },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::AvxVnni | Level::Avx2 => unsafe { x86::mix_medium(weights, values, out) },
        Level::Portable => {
            for (value, weight) in values.chunks_exact(out.len()).zip(weights) {
                out.iter_mut().zip(value).for_each(|(out, &v)| *out += half(v) * weight);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    /// # Safety
    /// Needs these processor features and two slices of the same length, a multiple of eight.
    #[target_feature(enable = "avx2,f16c")]
    pub unsafe fn store_half(x: &[f32], out: &mut [u16]) {
        for (x, out) in x.chunks_exact(8).zip(out.chunks_exact_mut(8)) {
            // SAFETY: both chunks hold eight numbers.
            unsafe {
                let halves = _mm256_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(_mm256_loadu_ps(x.as_ptr()));
                _mm_storeu_si128(out.as_mut_ptr().cast(), halves);
            }
        }
    }

    /// # Safety
    /// Needs these processor features, a query length that is a multiple of 16, and one key for each place in `out`.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq")]
    pub unsafe fn scores_wide(query: &[f32], keys: &[u16], scale: f32, out: &mut [f32]) {
        for (key, out) in keys.chunks_exact(query.len()).zip(out) {
            let mut sums = [_mm512_setzero_ps(); 4];
            for (i, (q, k)) in query.chunks_exact(16).zip(key.chunks_exact(16)).enumerate() {
                // SAFETY: both chunks hold sixteen numbers.
                let (q, k) = unsafe {
                    (
                        _mm512_loadu_ps(q.as_ptr()),
                        _mm512_cvtph_ps(_mm256_loadu_si256(k.as_ptr().cast())),
                    )
                };
                sums[i % 4] = _mm512_fmadd_ps(q, k, sums[i % 4]);
            }
            let [a, b, c, d] = sums;
            *out = _mm512_reduce_add_ps(_mm512_add_ps(_mm512_add_ps(a, b), _mm512_add_ps(c, d))) * scale;
        }
    }

    /// # Safety
    /// As for `scores_wide`.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn scores_medium(query: &[f32], keys: &[u16], scale: f32, out: &mut [f32]) {
        for (key, out) in keys.chunks_exact(query.len()).zip(out) {
            let mut sums = [_mm256_setzero_ps(); 4];
            for (i, (q, k)) in query.chunks_exact(8).zip(key.chunks_exact(8)).enumerate() {
                // SAFETY: both chunks hold eight numbers.
                let (q, k) = unsafe {
                    (
                        _mm256_loadu_ps(q.as_ptr()),
                        _mm256_cvtph_ps(_mm_loadu_si128(k.as_ptr().cast())),
                    )
                };
                sums[i % 4] = _mm256_fmadd_ps(q, k, sums[i % 4]);
            }
            let [a, b, c, d] = sums;
            let all = _mm256_add_ps(_mm256_add_ps(a, b), _mm256_add_ps(c, d));
            let mut lanes = [0f32; 8];
            // SAFETY: `lanes` holds eight numbers.
            unsafe { _mm256_storeu_ps(lanes.as_mut_ptr(), all) };
            *out = lanes.iter().sum::<f32>() * scale;
        }
    }

    /// # Safety
    /// Needs these processor features, a length of `out` that is a multiple of 16, and one value for each weight.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq")]
    pub unsafe fn mix_wide(weights: &[f32], values: &[u16], out: &mut [f32]) {
        let size = out.len();
        // Eight registers of the result stay loaded while all values pass by.
        for (part, out) in out.chunks_mut(128).enumerate() {
            let used = out.len() / 16;
            let mut sums = [_mm512_setzero_ps(); 8];
            // SAFETY: each register covers sixteen numbers of this chunk of `out`, or of the same place in a value.
            unsafe {
                for (i, sum) in sums.iter_mut().enumerate().take(used) {
                    *sum = _mm512_loadu_ps(out.as_ptr().add(i * 16));
                }
                for (value, &weight) in values.chunks_exact(size).zip(weights) {
                    let (value, weight) = (value.as_ptr().add(part * 128), _mm512_set1_ps(weight));
                    for (i, sum) in sums.iter_mut().enumerate().take(used) {
                        let v = _mm512_cvtph_ps(_mm256_loadu_si256(value.add(i * 16).cast()));
                        *sum = _mm512_fmadd_ps(v, weight, *sum);
                    }
                }
                for (i, sum) in sums.into_iter().enumerate().take(used) {
                    _mm512_storeu_ps(out.as_mut_ptr().add(i * 16), sum);
                }
            }
        }
    }

    /// # Safety
    /// As for `mix_wide`.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn mix_medium(weights: &[f32], values: &[u16], out: &mut [f32]) {
        for (value, &weight) in values.chunks_exact(out.len()).zip(weights) {
            let weight = _mm256_set1_ps(weight);
            for (v, out) in value.chunks_exact(8).zip(out.chunks_exact_mut(8)) {
                // SAFETY: both chunks hold eight numbers.
                unsafe {
                    let v = _mm256_cvtph_ps(_mm_loadu_si128(v.as_ptr().cast()));
                    let sum = _mm256_fmadd_ps(v, weight, _mm256_loadu_ps(out.as_ptr()));
                    _mm256_storeu_ps(out.as_mut_ptr(), sum);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::tests::Noise;

    #[test]
    fn halves_round_like_the_processor_does() {
        let mut noise = Noise(3);
        let mut x: Vec<f32> = (0..4000).map(|i| noise.float() * 10f32.powi(i % 14 - 9)).collect();
        x.extend([
            0.0,
            -0.0,
            65504.0,
            65520.0,
            1e9,
            5.9e-8,
            2.9e-8,
            6.1e-5,
            1.0 + 1.0 / 2048.0,
            1.0 + 3.0 / 2048.0,
        ]);
        x.resize(x.len().next_multiple_of(8), 1.0);
        let all: Vec<_> = Level::available()
            .into_iter()
            .map(|level| {
                let mut out = vec![0; x.len()];
                store_half(level, &x, &mut out);
                out
            })
            .collect();
        assert!(all.iter().all(|a| a == &all[0]));
        assert!(
            x.iter()
                .zip(&all[0])
                .all(|(x, &h)| x.abs() > 65000.0 || (half(h) - x).abs() <= x.abs() / 2048.0 + 3e-8)
        );
    }

    #[test]
    fn attention_is_right_on_every_processor() {
        let mut noise = Noise(9);
        let (size, count) = (128, 9);
        let query: Vec<f32> = (0..size).map(|_| noise.float()).collect();
        let stored: Vec<f32> = (0..size * count).map(|_| noise.float()).collect();
        for level in Level::available() {
            let mut halves = vec![0; stored.len()];
            store_half(level, &stored, &mut halves);
            let (mut w, mut out) = (vec![0.0; count], vec![0.0; size]);
            scores(level, &query, &halves, 0.5, &mut w);
            for (w, key) in w.iter().zip(stored.chunks_exact(size)) {
                let exact: f32 = query.iter().zip(key).map(|(q, k)| q * k).sum::<f32>() * 0.5;
                assert!((w - exact).abs() < 2e-2, "{level:?}: {w} instead of {exact}");
            }
            softmax(level, &mut w);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
            mix(level, &w, &halves, &mut out);
            for (i, out) in out.iter().enumerate() {
                let exact: f32 = w.iter().enumerate().map(|(n, w)| w * stored[n * size + i]).sum();
                assert!((out - exact).abs() < 1e-3, "{level:?}");
            }
        }
    }

    #[test]
    fn exponentials_are_accurate() {
        for i in -800..800 {
            let x = i as f32 / 10.0;
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-6, "{x}");
        }
    }
}
