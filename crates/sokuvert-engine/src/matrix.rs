//! Weight matrices and their product with vectors.
//!
//! A GGUF file stores weights row by row. Here sixteen rows are woven together, so that one wide register holds the
//! same columns of all sixteen and no sums across a register are needed. The weights themselves stay exactly as they
//! are in the file: 4, 6 or 8 bits, with the same scales.

use crate::cpu::{Level, at_level};
use crate::gguf::{BLOCK, Format, Tensor};
use std::cell::UnsafeCell;

/// Rows in one panel.
pub const ROWS: usize = 16;
/// Bytes of 16 rows x 256 columns. 4 bits: weights, 8 scales and 8 offsets per row, and what those are multiplied with.
const FOUR: usize = 32 * 64 + 8 * ROWS + 8 * ROWS + 4 * ROWS + 4 * ROWS;
/// 6 bits: weights, 16 scales per row, and what those are multiplied with.
const SIX: usize = 16 * 192 + 16 * ROWS + 4 * ROWS;
/// 8 bits: weights, moved up by 128 so that none is negative, and 8 scales per row.
const EIGHT: usize = 64 * 64 + 8 * 4 * ROWS;

/// Memory that several threads fill and read in turns.
pub struct Buffer<T>(Box<[UnsafeCell<T>]>);

// SAFETY: the unsafe methods below leave it to the caller that no part is written while another thread uses it.
unsafe impl<T: Send + Sync> Sync for Buffer<T> {}

impl<T: Copy + Default> Buffer<T> {
    pub fn new(len: usize) -> Self {
        Self((0..len).map(|_| UnsafeCell::new(T::default())).collect())
    }

    /// # Safety
    /// No other thread may write to this part while the result is in use.
    pub unsafe fn view(&self, from: usize, len: usize) -> &[T] {
        let part = &self.0[from..from + len];
        // SAFETY: `UnsafeCell<T>` has the layout of `T`, the range was checked, and the caller rules out writes.
        unsafe { std::slice::from_raw_parts(part.as_ptr().cast(), len) }
    }

    /// # Safety
    /// No other reference to this part may be in use, in any thread.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn part(&self, from: usize, len: usize) -> &mut [T] {
        let part = &self.0[from..from + len];
        // SAFETY: as above, and the caller rules out every other use.
        unsafe { std::slice::from_raw_parts_mut(UnsafeCell::raw_get(part.as_ptr()), len) }
    }
}

/// Vectors rounded to 8 bits, with one scale per 256 or 32 numbers, and the sums that the offsets of weights need.
pub struct Inputs {
    columns: usize,
    values: Buffer<i8>,
    scales: Buffer<f32>,
    sums16: Buffer<i32>,
    sums32: Buffer<i32>,
}

impl Inputs {
    pub fn new(count: usize, columns: usize) -> Self {
        assert!(columns.is_multiple_of(BLOCK));
        let n = count * columns;
        Self {
            columns,
            values: Buffer::new(n),
            scales: Buffer::new(n / 32),
            sums16: Buffer::new(n / 16),
            sums32: Buffer::new(n / 32),
        }
    }

    /// `fine` is for matrices with 8 bits, which have a scale per 32 columns. All others need `false`.
    ///
    /// # Safety
    /// Nobody else may use vector `i` at the same time.
    pub unsafe fn set(&self, level: Level, i: usize, x: &[f32], fine: bool) {
        assert_eq!(x.len(), self.columns);
        // SAFETY: passed on to the caller. Each call touches only the parts of vector `i`.
        let (values, scales, sums16, sums32) = unsafe {
            let n = i * self.columns;
            (
                self.values.part(n, self.columns),
                self.scales.part(n / 32, self.columns / 32),
                self.sums16.part(n / 16, self.columns / 16),
                self.sums32.part(n / 32, self.columns / 32),
            )
        };
        at_level!(level, {
            let size = if fine { 32 } else { BLOCK };
            let places = x.chunks_exact(size).zip(values.chunks_exact_mut(size));
            for ((x, q), scales) in places.zip(scales.chunks_exact_mut(size / 32)) {
                let mut largest = [0f32; 16];
                for x in x.chunks_exact(16) {
                    for (m, x) in largest.iter_mut().zip(x) {
                        let size = x.abs();
                        *m = if size > *m { size } else { *m };
                    }
                }
                let largest = largest.into_iter().fold(0.0, f32::max);
                scales.fill(largest / 127.0);
                let inverse = if largest > 0.0 { 127.0 / largest } else { 0.0 };
                for (q, x) in q.iter_mut().zip(x) {
                    *q = (x * inverse).round_ties_even() as i32 as i8;
                }
            }
            for (sum, q) in sums16.iter_mut().zip(values.chunks_exact(16)) {
                *sum = q.iter().map(|&q| i32::from(q)).sum();
            }
            for (sum, half) in sums32.iter_mut().zip(sums16.chunks_exact(2)) {
                *sum = half[0] + half[1];
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Four,
    Six,
    Eight,
}

/// Where a matrix lies in the common store.
pub struct Matrix {
    width: Width,
    rows: usize,
    blocks: usize,
    at: usize,
}

impl Matrix {
    /// Whether its inputs have to be `fine`.
    pub fn is_fine(&self) -> bool {
        self.width == Width::Eight
    }

    /// The last panel can have rows that the file does not. They give zero.
    pub fn panels(&self) -> usize {
        self.rows.div_ceil(ROWS)
    }

    fn panel_bytes(&self) -> usize {
        self.blocks
            * match self.width {
                Width::Four => FOUR,
                Width::Six => SIX,
                Width::Eight => EIGHT,
            }
    }
}

/// All woven weights in one piece of memory, in large pages where the system has them.
pub struct Store {
    map: memmap2::MmapMut,
}

/// Lays out matrices one after another before their store exists.
#[derive(Default)]
pub struct Plan {
    bytes: usize,
}

impl Plan {
    pub fn add(&mut self, t: &Tensor) -> crate::Res<Matrix> {
        let width = match t.format {
            Format::Q4K => Width::Four,
            Format::Q6K => Width::Six,
            Format::Q8 => Width::Eight,
            _ => return Err("a weight matrix has an unsupported format".into()),
        };
        let m = Matrix {
            width,
            rows: t.rows,
            blocks: t.columns / BLOCK,
            at: self.bytes,
        };
        self.bytes += m.panels() * m.panel_bytes();
        Ok(m)
    }

    pub fn store(self) -> crate::Res<Store> {
        let map = memmap2::MmapMut::map_anon(self.bytes.max(1))?;
        #[cfg(target_os = "linux")]
        let _ = map.advise(memmap2::Advice::HugePage); // Only a hint. Small pages work as well.
        Ok(Store { map })
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

impl Store {
    /// Weaves one panel of a matrix from the rows of the file.
    ///
    /// # Safety
    /// Nobody else may use this panel at the same time.
    pub unsafe fn weave(&self, m: &Matrix, panel: usize, t: &Tensor) {
        let bytes = m.panel_bytes();
        let at = m.at + panel * bytes;
        assert!(panel < m.panels() && at + bytes <= self.map.len());
        // SAFETY: the range was just checked and the caller gives this thread the panel for itself.
        let out = unsafe { std::slice::from_raw_parts_mut(self.map.as_ptr().cast_mut().add(at), bytes) };
        let row_bytes = t.data.len() / t.rows;
        for r in 0..ROWS.min(t.rows - panel * ROWS) {
            let row = &t.data[(panel * ROWS + r) * row_bytes..][..row_bytes];
            match m.width {
                Width::Four => {
                    for (from, to) in row.chunks_exact(144).zip(out.chunks_exact_mut(FOUR)) {
                        weave_four(from, to, r);
                    }
                }
                Width::Six => {
                    for (from, to) in row.chunks_exact(210).zip(out.chunks_exact_mut(SIX)) {
                        weave_six(from, to, r);
                    }
                }
                Width::Eight => {
                    for (from, to) in row.chunks_exact(272).zip(out.chunks_exact_mut(EIGHT)) {
                        weave_eight(from, to, r);
                    }
                }
            }
        }
    }

    /// Multiplies one panel with the vectors `0..count` of `x`. `done` gets the sixteen results for each vector.
    ///
    /// # Safety
    /// Nobody may write to `x` or the panel at the same time.
    pub unsafe fn multiply(
        &self,
        level: Level,
        m: &Matrix,
        panel: usize,
        x: &Inputs,
        count: usize,
        mut done: impl FnMut(usize, &[f32; ROWS]),
    ) {
        let bytes = m.panel_bytes();
        let weights = &self.map[m.at + panel * bytes..][..bytes];
        assert!(panel < m.panels() && x.columns == m.blocks * BLOCK);
        let mut i = 0;
        while i < count {
            let n = (count - i).min(4);
            let mut sums = [[0f32; ROWS]; 4];
            // SAFETY: nobody writes to `x` now.
            let x = unsafe { Part::of(x, i, n) };
            match level {
                // SAFETY: the level implies the processor features. `weights` holds `blocks` blocks and `x` as many.
                #[cfg(target_arch = "x86_64")]
                Level::Avx512 => unsafe {
                    match (m.width, n) {
                        (Width::Four, 4) => x86::four_wide::<4>(weights, &x, &mut sums),
                        (Width::Four, 3) => x86::four_wide::<3>(weights, &x, &mut sums),
                        (Width::Four, 2) => x86::four_wide::<2>(weights, &x, &mut sums),
                        (Width::Four, _) => x86::four_wide::<1>(weights, &x, &mut sums),
                        (Width::Six, 4) => x86::six_wide::<4>(weights, &x, &mut sums),
                        (Width::Six, 3) => x86::six_wide::<3>(weights, &x, &mut sums),
                        (Width::Six, 2) => x86::six_wide::<2>(weights, &x, &mut sums),
                        (Width::Six, _) => x86::six_wide::<1>(weights, &x, &mut sums),
                        (Width::Eight, 4) => x86::eight_wide::<4>(weights, &x, &mut sums),
                        (Width::Eight, 3) => x86::eight_wide::<3>(weights, &x, &mut sums),
                        (Width::Eight, 2) => x86::eight_wide::<2>(weights, &x, &mut sums),
                        (Width::Eight, _) => x86::eight_wide::<1>(weights, &x, &mut sums),
                    }
                },
                // SAFETY: as above.
                #[cfg(target_arch = "x86_64")]
                Level::Avx2 => unsafe {
                    for (i, sums) in sums.iter_mut().enumerate().take(n) {
                        match m.width {
                            Width::Four => x86::four_medium(weights, &x, i, sums),
                            Width::Six => x86::six_medium(weights, &x, i, sums),
                            Width::Eight => x86::eight_medium(weights, &x, i, sums),
                        }
                    }
                },
                Level::Portable => {
                    for (i, sums) in sums.iter_mut().enumerate().take(n) {
                        match m.width {
                            Width::Four => four_plain(weights, &x, i, sums),
                            Width::Six => six_plain(weights, &x, i, sums),
                            Width::Eight => eight_plain(weights, &x, i, sums),
                        }
                    }
                }
            }
            sums.iter().enumerate().take(n).for_each(|(k, sums)| done(i + k, sums));
            i += n;
        }
    }
}

/// Up to four vectors of `Inputs`.
struct Part<'a> {
    columns: usize,
    values: &'a [i8],
    scales: &'a [f32],
    sums16: &'a [i32],
    sums32: &'a [i32],
}

impl<'a> Part<'a> {
    /// # Safety
    /// Nobody may write to these vectors while the result is in use.
    unsafe fn of(x: &'a Inputs, first: usize, count: usize) -> Self {
        let (from, len) = (first * x.columns, count * x.columns);
        // SAFETY: passed on to the caller.
        unsafe {
            Self {
                columns: x.columns,
                values: x.values.view(from, len),
                scales: x.scales.view(from / 32, len / 32),
                sums16: x.sums16.view(from / 16, len / 16),
                sums32: x.sums32.view(from / 32, len / 32),
            }
        }
    }
}

/// The smallest float format of the file, as a normal float. Exact.
pub fn half(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let (exponent, fraction) = (u32::from(h >> 10 & 31), u32::from(h & 1023));
    match exponent {
        0 => f32::from_bits(sign | (fraction as f32 * (1.0 / 16_777_216.0)).to_bits()),
        31 => f32::from_bits(sign | 0x7f80_0000 | fraction << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | fraction << 13),
    }
}

/// Columns `c..c + 4` of a row sit in byte `r * 4..` of a register's low half-bytes, the next four in the high ones.
fn weave_four(from: &[u8], to: &mut [u8], r: usize) {
    const LOW: u32 = 0x0f0f_0f0f;
    let (scales, weights) = (&from[4..16], &from[16..144]);
    for k in 0..32 {
        let sub = k / 4;
        let (at, shift) = (sub / 2 * 32 + k % 4 * 8, sub % 2 * 4);
        let pack = word(weights, at) >> shift & LOW | (word(weights, at + 4) >> shift & LOW) << 4;
        to[k * 64 + r * 4..][..4].copy_from_slice(&pack.to_le_bytes());
    }
    for j in 0..8 {
        let (scale, offset) = if j < 4 {
            (scales[j] & 63, scales[j + 4] & 63)
        } else {
            (
                scales[j + 4] & 15 | scales[j - 4] >> 6 << 4,
                scales[j + 4] >> 4 | scales[j] >> 6 << 4,
            )
        };
        to[2048 + j * ROWS + r] = scale;
        to[2176 + j * ROWS + r] = offset;
    }
    to[2304 + r * 4..][..4].copy_from_slice(&half(u16::from_le_bytes([from[0], from[1]])).to_le_bytes());
    to[2368 + r * 4..][..4].copy_from_slice(&half(u16::from_le_bytes([from[2], from[3]])).to_le_bytes());
}

/// Sixteen columns take three registers: the low 6 bits of each hold four columns, the high 2 bits together the rest.
fn weave_six(from: &[u8], to: &mut [u8], r: usize) {
    let (low, high, scales) = (&from[..128], &from[128..192], &from[192..208]);
    let four = |column: usize| {
        let (side, quarter, l) = (column / 128, column / 32 % 4, column % 32);
        let low = word(low, side * 64 + quarter % 2 * 32 + l) >> (quarter / 2 * 4) & 0x0f0f_0f0f;
        low | (word(high, side * 32 + l) >> (quarter * 2) & 0x0303_0303) << 4
    };
    for j in 0..16 {
        let rest = four(j * 16 + 12);
        for k in 0..3 {
            let pack = four(j * 16 + k * 4) | (rest >> (k * 2) & 0x0303_0303) << 6;
            to[j * 192 + k * 64 + r * 4..][..4].copy_from_slice(&pack.to_le_bytes());
        }
        to[3072 + j * ROWS + r] = scales[j];
    }
    to[3328 + r * 4..][..4].copy_from_slice(&half(u16::from_le_bytes([from[208], from[209]])).to_le_bytes());
}

/// Every register holds four columns of each row.
fn weave_eight(from: &[u8], to: &mut [u8], r: usize) {
    for (j, part) in from.chunks_exact(34).enumerate() {
        for k in 0..8 {
            let pack = word(part, 2 + k * 4) ^ 0x8080_8080;
            to[(j * 8 + k) * 64 + r * 4..][..4].copy_from_slice(&pack.to_le_bytes());
        }
        let scale = half(u16::from_le_bytes([part[0], part[1]]));
        to[4096 + (j * ROWS + r) * 4..][..4].copy_from_slice(&scale.to_le_bytes());
    }
}

fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_bits(word(bytes, at))
}

fn four_plain(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
    for (b, w) in weights.chunks_exact(FOUR).enumerate() {
        let at = i * x.columns + b * BLOCK;
        let scale = x.scales[at / 32];
        for (r, out) in out.iter_mut().enumerate() {
            let (mut sum, mut offset) = (0i32, 0i32);
            for j in 0..8 {
                let mut part = 0i32;
                for k in 0..4 {
                    for t in 0..4 {
                        let pair = w[(j * 4 + k) * 64 + r * 4 + t];
                        let q = &x.values[at + j * 32 + k * 8 + t..];
                        part += i32::from(pair & 15) * i32::from(q[0]) + i32::from(pair >> 4) * i32::from(q[4]);
                    }
                }
                sum += part * i32::from(w[2048 + j * ROWS + r]);
                offset += x.sums32[at / 32 + j] * i32::from(w[2176 + j * ROWS + r]);
            }
            *out += (sum as f32 * float(w, 2304 + r * 4) - offset as f32 * float(w, 2368 + r * 4)) * scale;
        }
    }
}

fn six_plain(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
    for (b, w) in weights.chunks_exact(SIX).enumerate() {
        let at = i * x.columns + b * BLOCK;
        let scale = x.scales[at / 32];
        for (r, out) in out.iter_mut().enumerate() {
            let mut sum = 0i32;
            for j in 0..16 {
                let pack = [0, 1, 2].map(|k| word(w, j * 192 + k * 64 + r * 4));
                let rest = (0..3).fold(0, |rest, k| rest | (pack[k] >> 6 & 0x0303_0303) << (k * 2));
                let mut part = -32 * x.sums16[at / 16 + j];
                for (k, four) in [pack[0], pack[1], pack[2], rest].into_iter().enumerate() {
                    for (t, w) in (four & 0x3f3f_3f3f).to_le_bytes().into_iter().enumerate() {
                        part += i32::from(w) * i32::from(x.values[at + j * 16 + k * 4 + t]);
                    }
                }
                sum += part * i32::from(w[3072 + j * ROWS + r] as i8);
            }
            *out += sum as f32 * float(w, 3328 + r * 4) * scale;
        }
    }
}

fn eight_plain(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
    for (b, w) in weights.chunks_exact(EIGHT).enumerate() {
        let at = i * x.columns + b * BLOCK;
        for (r, out) in out.iter_mut().enumerate() {
            let mut value = 0.0;
            for j in 0..8 {
                let mut part = 0i32;
                for k in 0..8 {
                    for t in 0..4 {
                        let weight = i32::from(w[(j * 8 + k) * 64 + r * 4 + t]) - 128;
                        part += weight * i32::from(x.values[at + j * 32 + k * 4 + t]);
                    }
                }
                value += part as f32 * float(w, 4096 + (j * ROWS + r) * 4) * x.scales[at / 32 + j];
            }
            *out += value;
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{BLOCK, EIGHT, FOUR, Part, ROWS, SIX};
    use std::arch::x86_64::*;

    /// # Safety
    /// Needs these processor features, whole blocks in `weights`, and as many columns in each of the `N` vectors.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni")]
    pub unsafe fn four_wide<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; ROWS]; 4]) {
        let low = _mm512_set1_epi8(15);
        let zero = _mm512_setzero_si512();
        let mut total = [_mm512_setzero_ps(); N];
        for (b, w) in weights.chunks_exact(FOUR).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                let mut sum = [zero; N];
                let mut offset = [zero; N];
                for j in 0..8 {
                    // Two sums per vector, because each addition has to wait for the one before it.
                    let mut first = [zero; N];
                    let mut second = [zero; N];
                    for k in 0..4 {
                        let pair = _mm512_loadu_si512(w.add((j * 4 + k) * 64).cast());
                        let a = _mm512_and_si512(pair, low);
                        let b4 = _mm512_and_si512(_mm512_srli_epi16::<4>(pair), low);
                        for i in 0..N {
                            let q = x
                                .values
                                .as_ptr()
                                .add(i * x.columns + b * BLOCK + j * 32 + k * 8)
                                .cast::<i32>();
                            first[i] = _mm512_dpbusd_epi32(first[i], a, _mm512_set1_epi32(q.read_unaligned()));
                            let next = _mm512_set1_epi32(q.add(1).read_unaligned());
                            second[i] = _mm512_dpbusd_epi32(second[i], b4, next);
                        }
                    }
                    let scale = _mm512_cvtepu8_epi32(_mm_loadu_si128(w.add(2048 + j * ROWS).cast()));
                    let shift = _mm512_cvtepu8_epi32(_mm_loadu_si128(w.add(2176 + j * ROWS).cast()));
                    for i in 0..N {
                        let part = _mm512_add_epi32(first[i], second[i]);
                        sum[i] = _mm512_add_epi32(sum[i], _mm512_mullo_epi32(part, scale));
                        let all = *x.sums32.get_unchecked((i * x.columns + b * BLOCK) / 32 + j);
                        offset[i] = _mm512_add_epi32(offset[i], _mm512_mullo_epi32(_mm512_set1_epi32(all), shift));
                    }
                }
                let scale = _mm512_loadu_ps(w.add(2304).cast());
                let shift = _mm512_loadu_ps(w.add(2368).cast());
                for i in 0..N {
                    let value = _mm512_sub_ps(
                        _mm512_mul_ps(_mm512_cvtepi32_ps(sum[i]), scale),
                        _mm512_mul_ps(_mm512_cvtepi32_ps(offset[i]), shift),
                    );
                    let input = _mm512_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32));
                    total[i] = _mm512_add_ps(total[i], _mm512_mul_ps(value, input));
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            // SAFETY: `out` holds sixteen numbers.
            unsafe { _mm512_storeu_ps(out.as_mut_ptr(), total) };
        }
    }

    /// # Safety
    /// As for `four_wide`.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni")]
    pub unsafe fn six_wide<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; ROWS]; 4]) {
        let low = _mm512_set1_epi8(63);
        let top = [_mm512_set1_epi8(3), _mm512_set1_epi8(12), _mm512_set1_epi8(48)];
        let zero = _mm512_setzero_si512();
        let mut total = [_mm512_setzero_ps(); N];
        for (b, w) in weights.chunks_exact(SIX).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                let mut sum = [zero; N];
                for j in 0..16 {
                    let pack = [0, 1, 2].map(|k| _mm512_loadu_si512(w.add(j * 192 + k * 64).cast()));
                    let rest = _mm512_or_si512(
                        _mm512_or_si512(
                            _mm512_and_si512(_mm512_srli_epi16::<6>(pack[0]), top[0]),
                            _mm512_and_si512(_mm512_srli_epi16::<4>(pack[1]), top[1]),
                        ),
                        _mm512_and_si512(_mm512_srli_epi16::<2>(pack[2]), top[2]),
                    );
                    let four = [
                        _mm512_and_si512(pack[0], low),
                        _mm512_and_si512(pack[1], low),
                        _mm512_and_si512(pack[2], low),
                        rest,
                    ];
                    let scale = _mm512_cvtepi8_epi32(_mm_loadu_si128(w.add(3072 + j * ROWS).cast()));
                    for (i, sum) in sum.iter_mut().enumerate() {
                        let at = i * x.columns + b * BLOCK + j * 16;
                        let q = x.values.as_ptr().add(at).cast::<i32>();
                        let all = *x.sums16.get_unchecked(at / 16);
                        let mut part = _mm512_set1_epi32(-32 * all);
                        for (k, &four) in four.iter().enumerate() {
                            let q = _mm512_set1_epi32(q.add(k).read_unaligned());
                            part = _mm512_dpbusd_epi32(part, four, q);
                        }
                        *sum = _mm512_add_epi32(*sum, _mm512_mullo_epi32(part, scale));
                    }
                }
                let scale = _mm512_loadu_ps(w.add(3328).cast());
                for i in 0..N {
                    let input = _mm512_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32));
                    let value = _mm512_mul_ps(_mm512_cvtepi32_ps(sum[i]), scale);
                    total[i] = _mm512_add_ps(total[i], _mm512_mul_ps(value, input));
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            // SAFETY: `out` holds sixteen numbers.
            unsafe { _mm512_storeu_ps(out.as_mut_ptr(), total) };
        }
    }

    /// # Safety
    /// As for `four_wide`.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni")]
    pub unsafe fn eight_wide<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; ROWS]; 4]) {
        let mut total = [_mm512_setzero_ps(); N];
        for (b, w) in weights.chunks_exact(EIGHT).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                let mut value = [_mm512_setzero_ps(); N];
                for j in 0..8 {
                    // Two sums per vector, because each addition has to wait for the one before it.
                    let mut first = [_mm512_setzero_si512(); N];
                    let mut second = [_mm512_setzero_si512(); N];
                    for (i, first) in first.iter_mut().enumerate() {
                        let all = *x.sums32.get_unchecked((i * x.columns + b * BLOCK) / 32 + j);
                        *first = _mm512_set1_epi32(-128 * all);
                    }
                    for k in 0..4 {
                        let a = _mm512_loadu_si512(w.add((j * 8 + k * 2) * 64).cast());
                        let b2 = _mm512_loadu_si512(w.add((j * 8 + k * 2 + 1) * 64).cast());
                        for i in 0..N {
                            let at = i * x.columns + b * BLOCK + j * 32 + k * 8;
                            let q = x.values.as_ptr().add(at).cast::<i32>();
                            first[i] = _mm512_dpbusd_epi32(first[i], a, _mm512_set1_epi32(q.read_unaligned()));
                            let next = _mm512_set1_epi32(q.add(1).read_unaligned());
                            second[i] = _mm512_dpbusd_epi32(second[i], b2, next);
                        }
                    }
                    let scale = _mm512_loadu_ps(w.add(4096 + j * ROWS * 4).cast());
                    for i in 0..N {
                        let input = _mm512_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32 + j));
                        let part = _mm512_cvtepi32_ps(_mm512_add_epi32(first[i], second[i]));
                        value[i] = _mm512_add_ps(value[i], _mm512_mul_ps(_mm512_mul_ps(part, scale), input));
                    }
                }
                for i in 0..N {
                    total[i] = _mm512_add_ps(total[i], value[i]);
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            // SAFETY: `out` holds sixteen numbers.
            unsafe { _mm512_storeu_ps(out.as_mut_ptr(), total) };
        }
    }

    /// # Safety
    /// As for `four_wide`, for vector `i` only.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn eight_medium(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
        let middle = _mm256_set1_epi8(-128);
        for (side, out) in out.chunks_exact_mut(8).enumerate() {
            let mut total = _mm256_setzero_ps();
            for (b, w) in weights.chunks_exact(EIGHT).enumerate() {
                let w = w.as_ptr();
                let at = i * x.columns + b * BLOCK;
                // SAFETY: every read stays inside the block `w` or inside block `b` of the vector.
                unsafe {
                    let mut value = _mm256_setzero_ps();
                    for j in 0..8 {
                        let mut part = _mm256_setzero_si256();
                        for k in 0..8 {
                            let w = _mm256_loadu_si256(w.add((j * 8 + k) * 64 + side * 32).cast());
                            let w = _mm256_xor_si256(w, middle);
                            let q = x.values.as_ptr().add(at + j * 32 + k * 4).cast::<i32>();
                            // The sign moves to the input. Otherwise the sum of two products would not fit 16 bits.
                            let q = _mm256_sign_epi8(_mm256_set1_epi32(q.read_unaligned()), w);
                            let pairs = _mm256_maddubs_epi16(_mm256_abs_epi8(w), q);
                            part = _mm256_add_epi32(part, _mm256_madd_epi16(pairs, _mm256_set1_epi16(1)));
                        }
                        let scale = _mm256_loadu_ps(w.add(4096 + (j * ROWS + side * 8) * 4).cast());
                        let input = _mm256_set1_ps(*x.scales.get_unchecked(at / 32 + j));
                        let part = _mm256_mul_ps(_mm256_mul_ps(_mm256_cvtepi32_ps(part), scale), input);
                        value = _mm256_add_ps(value, part);
                    }
                    total = _mm256_add_ps(total, value);
                }
            }
            // SAFETY: `out` is a chunk of eight numbers.
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), total) };
        }
    }

    /// Products of four weights with four inputs in each of eight rows, added up. Weights have at most 6 bits, so the
    /// sums of two fit into the 16 bits between the two instructions.
    #[target_feature(enable = "avx2")]
    fn add_products(sum: __m256i, weights: __m256i, inputs: i32) -> __m256i {
        let pairs = _mm256_maddubs_epi16(weights, _mm256_set1_epi32(inputs));
        _mm256_add_epi32(sum, _mm256_madd_epi16(pairs, _mm256_set1_epi16(1)))
    }

    /// # Safety
    /// As for `four_wide`, for vector `i` only.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn four_medium(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
        let low = _mm256_set1_epi8(15);
        for (side, out) in out.chunks_exact_mut(8).enumerate() {
            let mut total = _mm256_setzero_ps();
            for (b, w) in weights.chunks_exact(FOUR).enumerate() {
                let w = w.as_ptr();
                let at = i * x.columns + b * BLOCK;
                // SAFETY: every read stays inside the block `w` or inside block `b` of the vector.
                unsafe {
                    let mut sum = _mm256_setzero_si256();
                    let mut offset = _mm256_setzero_si256();
                    for j in 0..8 {
                        let mut part = _mm256_setzero_si256();
                        for k in 0..4 {
                            let pair = _mm256_loadu_si256(w.add((j * 4 + k) * 64 + side * 32).cast());
                            let q = x.values.as_ptr().add(at + j * 32 + k * 8).cast::<i32>();
                            part = add_products(part, _mm256_and_si256(pair, low), q.read_unaligned());
                            let high = _mm256_and_si256(_mm256_srli_epi16::<4>(pair), low);
                            part = add_products(part, high, q.add(1).read_unaligned());
                        }
                        let scale = _mm256_cvtepu8_epi32(_mm_loadl_epi64(w.add(2048 + j * ROWS + side * 8).cast()));
                        let shift = _mm256_cvtepu8_epi32(_mm_loadl_epi64(w.add(2176 + j * ROWS + side * 8).cast()));
                        sum = _mm256_add_epi32(sum, _mm256_mullo_epi32(part, scale));
                        let all = _mm256_set1_epi32(*x.sums32.get_unchecked(at / 32 + j));
                        offset = _mm256_add_epi32(offset, _mm256_mullo_epi32(all, shift));
                    }
                    let scale = _mm256_loadu_ps(w.add(2304 + side * 32).cast());
                    let shift = _mm256_loadu_ps(w.add(2368 + side * 32).cast());
                    let value = _mm256_sub_ps(
                        _mm256_mul_ps(_mm256_cvtepi32_ps(sum), scale),
                        _mm256_mul_ps(_mm256_cvtepi32_ps(offset), shift),
                    );
                    let input = _mm256_set1_ps(*x.scales.get_unchecked(at / 32));
                    total = _mm256_add_ps(total, _mm256_mul_ps(value, input));
                }
            }
            // SAFETY: `out` is a chunk of eight numbers.
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), total) };
        }
    }

    /// # Safety
    /// As for `four_wide`, for vector `i` only.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn six_medium(weights: &[u8], x: &Part, i: usize, out: &mut [f32; ROWS]) {
        let low = _mm256_set1_epi8(63);
        for (side, out) in out.chunks_exact_mut(8).enumerate() {
            let mut total = _mm256_setzero_ps();
            for (b, w) in weights.chunks_exact(SIX).enumerate() {
                let w = w.as_ptr();
                let at = i * x.columns + b * BLOCK;
                // SAFETY: every read stays inside the block `w` or inside block `b` of the vector.
                unsafe {
                    let mut sum = _mm256_setzero_si256();
                    for j in 0..16 {
                        let pack = [0, 1, 2].map(|k| _mm256_loadu_si256(w.add(j * 192 + k * 64 + side * 32).cast()));
                        let rest = _mm256_or_si256(
                            _mm256_or_si256(
                                _mm256_and_si256(_mm256_srli_epi16::<6>(pack[0]), _mm256_set1_epi8(3)),
                                _mm256_and_si256(_mm256_srli_epi16::<4>(pack[1]), _mm256_set1_epi8(12)),
                            ),
                            _mm256_and_si256(_mm256_srli_epi16::<2>(pack[2]), _mm256_set1_epi8(48)),
                        );
                        let q = x.values.as_ptr().add(at + j * 16).cast::<i32>();
                        let mut part = _mm256_set1_epi32(-32 * *x.sums16.get_unchecked(at / 16 + j));
                        for (k, pack) in pack.into_iter().enumerate() {
                            part = add_products(part, _mm256_and_si256(pack, low), q.add(k).read_unaligned());
                        }
                        part = add_products(part, rest, q.add(3).read_unaligned());
                        let scale = _mm256_cvtepi8_epi32(_mm_loadl_epi64(w.add(3072 + j * ROWS + side * 8).cast()));
                        sum = _mm256_add_epi32(sum, _mm256_mullo_epi32(part, scale));
                    }
                    let value = _mm256_mul_ps(_mm256_cvtepi32_ps(sum), _mm256_loadu_ps(w.add(3328 + side * 32).cast()));
                    let input = _mm256_set1_ps(*x.scales.get_unchecked(at / 32));
                    total = _mm256_add_ps(total, _mm256_mul_ps(value, input));
                }
            }
            // SAFETY: `out` is a chunk of eight numbers.
            unsafe { _mm256_storeu_ps(out.as_mut_ptr(), total) };
        }
    }
}

/// Reads one row of a 6-bit matrix in the file as plain numbers.
pub fn read_six(row: &[u8], out: &mut [f32]) {
    for (block, out) in row.chunks_exact(210).zip(out.chunks_exact_mut(BLOCK)) {
        let scale = half(u16::from_le_bytes([block[208], block[209]]));
        for (column, out) in out.iter_mut().enumerate() {
            let (side, quarter, l) = (column / 128, column / 32 % 4, column % 32);
            let low = block[side * 64 + quarter % 2 * 32 + l] >> (quarter / 2 * 4) & 15;
            let high = block[128 + side * 32 + l] >> (quarter * 2) & 3;
            let weight = i32::from(low | high << 4) - 32;
            *out = scale * f32::from(block[192 + column / 16] as i8) * weight as f32;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Noise(pub u32);
    impl Noise {
        pub fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
        pub fn float(&mut self) -> f32 {
            self.next() as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    /// Random weights in the file's format. The common scales are set to ordinary numbers.
    pub fn random(format: Format, rows: usize, columns: usize, noise: &mut Noise) -> Vec<u8> {
        let (block, scales) = match format {
            Format::Q4K => (144, 0..4),
            Format::Q6K => (210, 208..210),
            _ => (34, 0..2),
        };
        let mut data: Vec<u8> = (0..rows * format.row_bytes(columns).unwrap())
            .map(|_| noise.next() as u8)
            .collect();
        for b in data.chunks_exact_mut(block) {
            for h in b[scales.clone()].chunks_exact_mut(2) {
                h.copy_from_slice(&(0x1000 + (noise.next() % 0x800) as u16).to_le_bytes());
            }
        }
        data
    }

    fn read_eight(row: &[u8]) -> Vec<f32> {
        row.chunks_exact(34)
            .flat_map(|b| {
                let scale = half(u16::from_le_bytes([b[0], b[1]]));
                b[2..].iter().map(move |&w| scale * f32::from(w as i8))
            })
            .collect()
    }

    fn read_four(row: &[u8]) -> Vec<f32> {
        let mut out = Vec::new();
        for b in row.chunks_exact(144) {
            let (d, m) = (
                half(u16::from_le_bytes([b[0], b[1]])),
                half(u16::from_le_bytes([b[2], b[3]])),
            );
            for column in 0..BLOCK {
                let j = column / 32;
                let (s, o) = if j < 4 {
                    (b[4 + j] & 63, b[8 + j] & 63)
                } else {
                    (b[8 + j] & 15 | b[j] >> 6 << 4, b[8 + j] >> 4 | b[4 + j] >> 6 << 4)
                };
                let w = b[16 + j / 2 * 32 + column % 32] >> (j % 2 * 4) & 15;
                out.push(d * f32::from(s) * f32::from(w) - m * f32::from(o));
            }
        }
        out
    }

    #[test]
    fn products_are_right_and_the_same_for_every_processor_and_batch() {
        let mut noise = Noise(7);
        let (rows, columns, count) = (48, 768, 7);
        for format in [Format::Q4K, Format::Q6K, Format::Q8] {
            let mut data = random(format, rows, columns, &mut noise);
            if format == Format::Q8 {
                data[2..34].fill(0x80); // The largest products.
            }
            let t = Tensor {
                format,
                columns,
                rows,
                data: &data,
            };
            let mut plan = Plan::default();
            plan.add(&t).unwrap(); // So that the tested matrix does not start at zero.
            let m = plan.add(&t).unwrap();
            let store = plan.store().unwrap();
            (0..m.panels()).for_each(|p| unsafe { store.weave(&m, p, &t) });
            let x: Vec<f32> = (0..count * columns).map(|_| noise.float() * 3.0).collect();
            let mut results = Vec::new();
            for level in Level::available() {
                let inputs = Inputs::new(count, columns);
                for (i, x) in x.chunks_exact(columns).enumerate() {
                    unsafe { inputs.set(level, i, x, format == Format::Q8) };
                }
                let all = |x: &Inputs, count: usize| {
                    let mut out = vec![0.0; count * rows];
                    for p in 0..m.panels() {
                        let done = |i, r: &[f32; ROWS]| out[i * rows + p * ROWS..][..ROWS].copy_from_slice(r);
                        unsafe { store.multiply(level, &m, p, x, count, done) };
                    }
                    out
                };
                results.push(all(&inputs, count));
                // One vector alone has to give the same as in a group, or a repeated translation could differ.
                let alone = Inputs::new(1, columns);
                unsafe { alone.set(level, 0, &x[5 * columns..6 * columns], format == Format::Q8) };
                assert_eq!(
                    all(&alone, 1),
                    &results.last().unwrap()[5 * rows..6 * rows],
                    "{level:?}"
                );
            }
            assert!(results.iter().all(|r| r == &results[0]), "{:?}", Level::available());
            for r in 0..rows {
                let row = &data[r * data.len() / rows..][..data.len() / rows];
                let mut w = vec![0.0; columns];
                match format {
                    Format::Q4K => w = read_four(row),
                    Format::Q6K => read_six(row, &mut w),
                    _ => w = read_eight(row),
                }
                let size: f32 = w.iter().map(|w| w * w).sum::<f32>().sqrt() * (columns as f32).sqrt();
                for i in 0..count {
                    let exact: f32 = w.iter().zip(&x[i * columns..]).map(|(w, x)| w * x).sum();
                    let got = results[0][i * rows + r];
                    assert!(
                        (exact - got).abs() < 0.01 * size,
                        "{format:?} row {r}: {got} instead of {exact}"
                    );
                }
            }
        }
    }

    #[test]
    fn missing_rows_of_the_last_panel_give_zero() {
        let mut noise = Noise(3);
        for format in [Format::Q4K, Format::Q6K, Format::Q8] {
            let data = random(format, 18, 256, &mut noise);
            let (columns, rows) = (256, 18);
            let t = Tensor {
                format,
                columns,
                rows,
                data: &data,
            };
            let mut plan = Plan::default();
            let m = plan.add(&t).unwrap();
            assert_eq!(m.panels(), 2);
            let store = plan.store().unwrap();
            (0..2).for_each(|p| unsafe { store.weave(&m, p, &t) });
            for level in Level::available() {
                let x = Inputs::new(1, 256);
                unsafe { x.set(level, 0, &[1.5; 256], format == Format::Q8) };
                let done = |_, r: &[f32; ROWS]| assert!(r[2..].iter().all(|&r| r == 0.0) && r[0] != 0.0);
                unsafe { store.multiply(level, &m, 1, &x, 1, done) };
            }
        }
    }

    #[test]
    fn half_floats_are_exact() {
        for (bits, value) in [
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x0001, 5.960_464_5e-8),
            (0x7bff, 65504.0),
            (0, 0.0),
        ] {
            assert_eq!(half(bits), value);
        }
        assert!(half(0x7c00).is_infinite() && half(0x7e00).is_nan());
    }
}
