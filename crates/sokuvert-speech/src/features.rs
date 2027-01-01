//! What the model is given instead of the sound itself: how much energy is in 80 bands of pitch, every 10 ms.
//!
//! The recipe is the one of Kaldi, because the models were trained with that. They differ in two settings.

use std::f32::consts::TAU;

pub const RATE: usize = 16_000;
pub const BANDS: usize = 80;
const HOP: usize = RATE / 100;
const WINDOW: usize = RATE / 40;
const FFT: usize = WINDOW.next_power_of_two();
/// Lowest pitch in hertz.
const LOWEST: f32 = 20.0;

/// The settings of a model.
#[derive(Clone, Copy)]
pub enum Recipe {
    /// Kaldi's own fade at both ends of each piece of sound, and pitch up to 7600 hertz.
    XAsr,
    /// The fade by Hamming, and pitch up to 8000 hertz.
    SenseVoice,
}

pub struct Features {
    window: Vec<f32>,
    /// Cosine and sine of each fraction of a turn that the Fourier transform needs.
    turns: Vec<(f32, f32)>,
    /// First frequency of each band, and how much it and the following ones count.
    bands: Vec<(usize, Vec<f32>)>,
}

fn mel(hertz: f32) -> f32 {
    1127.0 * (1.0 + hertz / 700.0).ln()
}

impl Features {
    pub fn new(recipe: Recipe) -> Self {
        let highest = match recipe {
            Recipe::XAsr => 7600.0,
            Recipe::SenseVoice => 8000.0,
        };
        let fade = |i: usize| {
            let wave = (TAU * i as f32 / (WINDOW - 1) as f32).cos();
            match recipe {
                Recipe::XAsr => (0.5 - 0.5 * wave).powf(0.85),
                Recipe::SenseVoice => 0.54 - 0.46 * wave,
            }
        };
        let step = (mel(highest) - mel(LOWEST)) / (BANDS + 1) as f32;
        let bands = (0..BANDS).map(|b| {
            let middle = mel(LOWEST) + step * (b + 1) as f32;
            let weight = |bin: usize| 1.0 - (mel((bin * RATE) as f32 / FFT as f32) - middle).abs() / step;
            let first = (0..FFT / 2).find(|&bin| weight(bin) > 0.0).unwrap_or(0);
            (first, (first..FFT / 2).map(weight).take_while(|&w| w > 0.0).collect())
        });
        Self {
            window: (0..WINDOW).map(fade).collect(),
            turns: (0..FFT / 2)
                .map(|i| (-TAU * i as f32 / FFT as f32).sin_cos())
                .map(|(sin, cos)| (cos, sin))
                .collect(),
            bands: bands.collect(),
        }
    }

    /// One row of [`BANDS`] numbers for every 10 ms.
    pub fn rows(&self, sound: &[f32]) -> Vec<f32> {
        let count = if sound.is_empty() {
            0
        } else {
            (sound.len() + HOP / 2) / HOP
        };
        let mut rows = Vec::with_capacity(count * BANDS);
        let (mut re, mut im) = ([0.0f32; FFT], [0.0f32; FFT]);
        for row in 0..count {
            re.fill(0.0);
            im.fill(0.0);
            // Each window is centered on its row. Beyond both ends, the sound is mirrored.
            let start = (row * HOP + HOP / 2) as isize - (WINDOW / 2) as isize;
            let last = sound.len() as isize - 1;
            for (i, v) in re[..WINDOW].iter_mut().enumerate() {
                let mut at = start + i as isize;
                while at < 0 || at > last {
                    at = if at < 0 { -1 - at } else { 2 * last + 1 - at };
                }
                *v = sound[at as usize];
            }
            let mean = re[..WINDOW].iter().sum::<f32>() / WINDOW as f32;
            let mut before = re[0] - mean;
            for (v, w) in re[..WINDOW].iter_mut().zip(&self.window) {
                let now = *v - mean;
                *v = (now - 0.97 * before) * w;
                before = now;
            }
            self.transform(&mut re, &mut im);
            rows.extend(self.bands.iter().map(|(first, weights)| {
                let energy = weights
                    .iter()
                    .zip(re[*first..].iter().zip(&im[*first..]))
                    .map(|(w, (r, i))| w * (r * r + i * i));
                energy.sum::<f32>().max(f32::EPSILON).ln()
            }));
        }
        rows
    }

    /// The Fourier transform, in place.
    fn transform(&self, re: &mut [f32; FFT], im: &mut [f32; FFT]) {
        for i in 0..FFT {
            let j = i.reverse_bits() >> (usize::BITS - FFT.trailing_zeros());
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        while half < FFT {
            let stride = FFT / 2 / half;
            for block in (0..FFT).step_by(2 * half) {
                for k in 0..half {
                    let (cos, sin) = self.turns[k * stride];
                    let (a, b) = (block + k, block + k + half);
                    let (r, i) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                    (re[b], im[b]) = (re[a] - r, im[a] - i);
                    (re[a], im[a]) = (re[a] + r, im[a] + i);
                }
            }
            half *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_agrees_with_the_definition() {
        let (mut re, mut im) = ([0.0; FFT], [0.0; FFT]);
        for (i, v) in re.iter_mut().enumerate() {
            *v = ((i * i) % 97) as f32 / 97.0 - 0.5;
        }
        let input = re;
        Features::new(Recipe::XAsr).transform(&mut re, &mut im);
        for k in [0, 1, 7, 100, 255] {
            let (mut r, mut i) = (0.0f64, 0.0f64);
            for (n, v) in input.iter().enumerate() {
                let angle = -std::f64::consts::TAU * ((n * k) % FFT) as f64 / FFT as f64;
                r += *v as f64 * angle.cos();
                i += *v as f64 * angle.sin();
            }
            assert!(
                (r as f32 - re[k]).abs() < 1e-3 && (i as f32 - im[k]).abs() < 1e-3,
                "{k}"
            );
        }
    }

    #[test]
    fn a_tone_is_loudest_in_its_band() {
        let tone: Vec<f32> = (0..RATE / 2)
            .map(|i| (TAU * 1000.0 * i as f32 / RATE as f32).sin())
            .collect();
        let rows = Features::new(Recipe::XAsr).rows(&tone);
        assert_eq!(rows.len(), 50 * BANDS);
        let row = &rows[20 * BANDS..21 * BANDS];
        let top = (0..BANDS).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap();
        let expected = (mel(1000.0) - mel(LOWEST)) / (mel(7600.0) - mel(LOWEST)) * (BANDS + 1) as f32 - 1.0;
        assert!((top as f32 - expected).abs() <= 1.0, "{top} instead of {expected}");
        assert!(Features::new(Recipe::XAsr).rows(&[]).is_empty());
        assert!(
            Features::new(Recipe::XAsr)
                .rows(&[0.0; 100])
                .iter()
                .all(|v| v.is_finite())
        );
    }
}
