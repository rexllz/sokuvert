//! Weight matrices and their product with vectors.
//!
//! A GGUF file stores weights row by row. Here sixteen rows are woven together, so that one wide register holds the
//! same columns of all sixteen and no sums across a register are needed. The weights themselves stay exactly as they
//! are in the file: 4, 6 or 8 bits, with the same scales.
//!
//! With 2 bits and with ternary weights it is 32 rows. Ternary weights come in groups of four, which have only 32 forms. So the weights of a group are looked up with a
//! number of 5 bits, and then multiplied like all others.

use crate::cpu::{Level, at_level};
use crate::gguf::{BLOCK, Format, Tensor};
use std::cell::UnsafeCell;
use std::ops::Range;

/// Rows in one panel, and in one of a ternary matrix.
pub const ROWS: usize = 16;
const MANY: usize = 32;
/// Bytes of 16 rows x 256 columns. 4 bits: weights, 8 scales and 8 offsets per row, and what those are multiplied with.
const FOUR: usize = 32 * 64 + 8 * ROWS + 8 * ROWS + 4 * ROWS + 4 * ROWS;
/// 6 bits: weights, 16 scales per row, and what those are multiplied with.
const SIX: usize = 16 * 192 + 16 * ROWS + 4 * ROWS;
/// 8 bits: weights, moved up by 128 so that none is negative, and 8 scales per row.
const EIGHT: usize = 64 * 64 + 8 * 4 * ROWS;

/// Ternary: 64 groups of four weights with 5 bits each, three in every 16 bits, and one scale per row.
const TERNARY: usize = (TRIPLES + 1) * 2 * MANY;
const GROUPS: usize = BLOCK / 4;
const TRIPLES: usize = GROUPS / 3;
/// The last group does not fit. Its 5 bits are in the 16th bits of the first triples.
const REST: usize = 5;
/// Forms of a group.
const FORMS: usize = 32;
/// 2 bits: weights, moved to 0..=3, and one scale per row. A register holds sixteen columns of sixteen rows.
const TWO: usize = 2 * 16 * 64 + 2 * MANY;
/// Most vectors that are multiplied with a ternary panel at once. Their sums fill half of the wide registers.
const TOGETHER: usize = 8;

/// How inputs have to be rounded for a matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One scale per 256 columns.
    Coarse,
    /// One scale per 32 columns, for matrices with 8 bits.
    Fine,
    /// As `Coarse`, and prepared for a ternary matrix.
    Groups,
}

/// Memory that several threads fill and read in turns. It begins with a cache line, because a wide register that reaches
/// into the next line takes twice as long to read.
pub struct Buffer<T> {
    all: Box<[UnsafeCell<T>]>,
    start: usize,
    len: usize,
}
const LINE: usize = 64;

// SAFETY: the unsafe methods below leave it to the caller that no part is written while another thread uses it.
unsafe impl<T: Send + Sync> Sync for Buffer<T> {}

impl<T: Copy + Default> Buffer<T> {
    pub fn new(len: usize) -> Self {
        let all: Box<[_]> = (0..len + LINE / size_of::<T>())
            .map(|_| UnsafeCell::new(T::default()))
            .collect();
        let start = all.as_ptr().align_offset(LINE);
        assert!(start + len <= all.len());
        Self { all, start, len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// # Safety
    /// No other thread may write to this part while the result is in use.
    pub unsafe fn view(&self, from: usize, len: usize) -> &[T] {
        let part = &self.all[self.start..][..self.len][from..from + len];
        // SAFETY: `UnsafeCell<T>` has the layout of `T`, the range was checked, and the caller rules out writes.
        unsafe { std::slice::from_raw_parts(part.as_ptr().cast(), len) }
    }

    /// # Safety
    /// No other reference to this part may be in use, in any thread.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn part(&self, from: usize, len: usize) -> &mut [T] {
        let part = &self.all[self.start..][..self.len][from..from + len];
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
    /// The four inputs of each ternary group side by side. Empty if there is no ternary matrix.
    groups: Buffer<i8>,
}

/// The signs of the four weights in each form, as in the file: which one is zero, then two signs, then one for all.
const fn signs() -> [[i32; FORMS]; 4] {
    let mut all = [[0; FORMS]; 4];
    let mut form = 0;
    while form < FORMS {
        let (zero, mut k, mut seen) = (form >> 2 & 3, 0, 0);
        while k < 4 {
            if k != zero {
                let minus = form >> 4 & 1 ^ if seen == 0 { 0 } else { form >> (seen - 1) & 1 };
                all[k][form] = 1 - 2 * minus as i32;
                seen += 1;
            }
            k += 1;
        }
        form += 1;
    }
    all
}
const SIGNS: [[i32; FORMS]; 4] = signs();

impl Inputs {
    pub fn new(count: usize, columns: usize, ternary: bool) -> Self {
        assert!(columns.is_multiple_of(BLOCK));
        let n = count * columns;
        Self {
            columns,
            values: Buffer::new(n),
            scales: Buffer::new(n / 32),
            sums16: Buffer::new(n / 16),
            sums32: Buffer::new(n / 32),
            groups: Buffer::new(if ternary { n } else { 0 }),
        }
    }

    /// Rounds `x` for matrices of this kind.
    ///
    /// # Safety
    /// Nobody else may use vector `i` at the same time.
    pub unsafe fn set(&self, level: Level, i: usize, x: &[f32], kind: Kind) {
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
            let size = if kind == Kind::Fine { 32 } else { BLOCK };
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
        if kind != Kind::Groups {
            return;
        }
        // SAFETY: as above.
        let groups = unsafe { self.groups.part(i * self.columns, self.columns) };
        at_level!(level, {
            for (values, groups) in values.chunks_exact(64).zip(groups.chunks_exact_mut(64)) {
                for (g, four) in groups.chunks_exact_mut(4).enumerate() {
                    for (k, q) in four.iter_mut().enumerate() {
                        *q = values[g + k * 16];
                    }
                }
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Four,
    Six,
    Eight,
    Ternary,
    Two,
}

/// Where a matrix lies in the common store.
pub struct Matrix {
    width: Width,
    rows: usize,
    blocks: usize,
    at: usize,
}

impl Matrix {
    /// What its inputs have to be.
    pub fn kind(&self) -> Kind {
        match self.width {
            Width::Four | Width::Six | Width::Two => Kind::Coarse,
            Width::Eight => Kind::Fine,
            Width::Ternary => Kind::Groups,
        }
    }

    /// Whether its weights are small, so that a panel has more rows.
    pub fn has_many(&self) -> bool {
        matches!(self.width, Width::Ternary | Width::Two)
    }

    fn panel_rows(&self) -> usize {
        if self.has_many() { MANY } else { ROWS }
    }

    /// The last panel can have rows that the file does not. They give zero.
    pub fn panels(&self) -> usize {
        self.rows.div_ceil(self.panel_rows())
    }

    fn panel_bytes(&self) -> usize {
        self.blocks
            * match self.width {
                Width::Four => FOUR,
                Width::Six => SIX,
                Width::Eight => EIGHT,
                Width::Ternary => TERNARY,
                Width::Two => TWO,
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
            Format::Ternary => Width::Ternary,
            Format::Two => Width::Two,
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

    /// Room for rough copies of the rows of `t`.
    pub fn add_rough(&mut self, t: &Tensor) -> Matrix {
        let m = Matrix {
            width: Width::Ternary,
            rows: t.rows,
            blocks: t.columns / BLOCK,
            at: self.bytes,
        };
        self.bytes += m.panels() * m.panel_bytes();
        m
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
        let rows = m.panel_rows();
        for r in 0..rows.min(t.rows - panel * rows) {
            let row = &t.data[(panel * rows + r) * row_bytes..][..row_bytes];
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
                Width::Ternary => {
                    for (from, to) in row.chunks_exact(42).zip(out.chunks_exact_mut(TERNARY)) {
                        weave_ternary(from, to, r);
                    }
                }
                Width::Two => {
                    for (from, to) in row.chunks_exact(130).zip(out.chunks_exact_mut(2 * TWO)) {
                        weave_two(from, to, r);
                    }
                }
            }
        }
    }

    /// Multiplies some panels with the vectors `0..count` of `x`. `done` gets the panel, the vector and the results of the
    /// rows of this panel.
    ///
    /// # Safety
    /// Nobody may write to `x` or the panels at the same time.
    pub unsafe fn multiply(
        &self,
        level: Level,
        m: &Matrix,
        panels: Range<usize>,
        x: &Inputs,
        count: usize,
        mut done: impl FnMut(usize, usize, &[f32]),
    ) {
        assert!(panels.end <= m.panels() && x.columns == m.blocks * BLOCK);
        let bytes = m.panel_bytes();
        let weights = |panel: usize| &self.map[m.at + panel * bytes..][..bytes];
        let groups = |most: usize| (0..count).step_by(most).map(move |i| (i, (count - i).min(most)));
        if m.has_many() {
            for (i, n) in groups(TOGETHER) {
                // SAFETY: nobody writes to `x` now.
                let x = unsafe { Part::of(x, i, n) };
                for panel in panels.clone() {
                    let mut sums = [[0f32; MANY]; TOGETHER];
                    // SAFETY: the level belongs to this processor, and both hold `blocks` blocks.
                    unsafe {
                        match m.width {
                            Width::Two => two(level, weights(panel), &x, n, &mut sums),
                            _ => ternary(level, weights(panel), &x, n, &mut sums),
                        }
                    };
                    sums.iter()
                        .enumerate()
                        .take(n)
                        .for_each(|(k, sums)| done(panel, i + k, sums));
                }
            }
            return;
        }
        for panel in panels {
            for (i, n) in groups(4) {
                // SAFETY: nobody writes to `x` now.
                let x = unsafe { Part::of(x, i, n) };
                let mut sums = [[0f32; ROWS]; 4];
                // SAFETY: as above.
                unsafe { binary(level, m.width, weights(panel), &x, n, &mut sums) };
                sums.iter()
                    .enumerate()
                    .take(n)
                    .for_each(|(k, sums)| done(panel, i + k, sums));
            }
        }
    }

    /// Weaves one panel of rough copies of the 6-bit rows of `t`. They only tell which rows are worth a closer look.
    ///
    /// # Safety
    /// Nobody else may use this panel at the same time.
    pub unsafe fn weave_rough(&self, level: Level, m: &Matrix, panel: usize, t: &Tensor) {
        let bytes = m.panel_bytes();
        let at = m.at + panel * bytes;
        assert!(m.width == Width::Ternary && t.format == Format::Q6K && t.columns == m.blocks * BLOCK);
        assert!(panel < m.panels() && at + bytes <= self.map.len());
        // SAFETY: the range was just checked and the caller gives this thread the panel for itself.
        let out = unsafe { std::slice::from_raw_parts_mut(self.map.as_ptr().cast_mut().add(at), bytes) };
        let row_bytes = t.data.len() / t.rows;
        let mut numbers = [0f32; BLOCK];
        for r in 0..MANY.min(t.rows - panel * MANY) {
            let row = &t.data[(panel * MANY + r) * row_bytes..][..row_bytes];
            for (from, to) in row.chunks_exact(210).zip(out.chunks_exact_mut(TERNARY)) {
                let rough = at_level!(level, {
                    read_six(from, &mut numbers);
                    roughen(&numbers)
                });
                weave_ternary(&rough, to, r);
            }
        }
    }
}

/// # Safety
/// The level must belong to this processor, and `weights` and the `n` vectors of `x` must hold as many blocks.
unsafe fn ternary(level: Level, weights: &[u8], x: &Part, n: usize, sums: &mut [[f32; MANY]; TOGETHER]) {
    match level {
        // SAFETY: the level implies the processor features, and both hold `blocks` blocks.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => unsafe {
            match n {
                8 => x86::ternary_wide::<8>(weights, x, sums),
                7 => x86::ternary_wide::<7>(weights, x, sums),
                6 => x86::ternary_wide::<6>(weights, x, sums),
                5 => x86::ternary_wide::<5>(weights, x, sums),
                4 => x86::ternary_wide::<4>(weights, x, sums),
                3 => x86::ternary_wide::<3>(weights, x, sums),
                2 => x86::ternary_wide::<2>(weights, x, sums),
                _ => x86::ternary_wide::<1>(weights, x, sums),
            }
        },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::AvxVnni | Level::Avx2 => unsafe {
            x86::ternary_medium(weights, x, n, sums);
        },
        Level::Portable => {
            ternary_plain(weights, x, n, sums);
        }
    }
}

/// # Safety
/// As for `ternary`.
unsafe fn two(level: Level, weights: &[u8], x: &Part, n: usize, sums: &mut [[f32; MANY]; TOGETHER]) {
    #[cfg(target_arch = "x86_64")]
    macro_rules! for_count {
        ($kernel:ident) => {
            match n {
                8 => x86::$kernel::<8>(weights, x, sums),
                7 => x86::$kernel::<7>(weights, x, sums),
                6 => x86::$kernel::<6>(weights, x, sums),
                5 => x86::$kernel::<5>(weights, x, sums),
                4 => x86::$kernel::<4>(weights, x, sums),
                3 => x86::$kernel::<3>(weights, x, sums),
                2 => x86::$kernel::<2>(weights, x, sums),
                _ => x86::$kernel::<1>(weights, x, sums),
            }
        };
    }
    match level {
        // SAFETY: the level implies the processor features, and both hold `blocks` blocks.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => unsafe { for_count!(two_wide) },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::AvxVnni => unsafe { for_count!(two_vnni) },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::Avx2 => unsafe { for_count!(two_medium) },
        Level::Portable => two_plain(weights, x, n, sums),
    }
}

/// # Safety
/// As for `ternary`.
unsafe fn binary(level: Level, width: Width, weights: &[u8], x: &Part, n: usize, sums: &mut [[f32; ROWS]; 4]) {
    match level {
        // SAFETY: the level implies the processor features. `weights` holds `blocks` blocks and `x` as many.
        #[cfg(target_arch = "x86_64")]
        Level::Avx512 => unsafe {
            match (width, n) {
                (Width::Four, 4) => x86::four_wide::<4>(weights, x, sums),
                (Width::Four, 3) => x86::four_wide::<3>(weights, x, sums),
                (Width::Four, 2) => x86::four_wide::<2>(weights, x, sums),
                (Width::Four, _) => x86::four_wide::<1>(weights, x, sums),
                (Width::Six, 4) => x86::six_wide::<4>(weights, x, sums),
                (Width::Six, 3) => x86::six_wide::<3>(weights, x, sums),
                (Width::Six, 2) => x86::six_wide::<2>(weights, x, sums),
                (Width::Six, _) => x86::six_wide::<1>(weights, x, sums),
                (Width::Eight, 4) => x86::eight_wide::<4>(weights, x, sums),
                (Width::Eight, 3) => x86::eight_wide::<3>(weights, x, sums),
                (Width::Eight, 2) => x86::eight_wide::<2>(weights, x, sums),
                (Width::Eight, _) => x86::eight_wide::<1>(weights, x, sums),
                (Width::Ternary | Width::Two, _) => unreachable!(),
            }
        },
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        Level::AvxVnni | Level::Avx2 => unsafe {
            for (i, sums) in sums.iter_mut().enumerate().take(n) {
                match width {
                    Width::Four => x86::four_medium(weights, x, i, sums),
                    Width::Six => x86::six_medium(weights, x, i, sums),
                    Width::Eight => x86::eight_medium(weights, x, i, sums),
                    Width::Ternary | Width::Two => unreachable!(),
                }
            }
        },
        Level::Portable => {
            for (i, sums) in sums.iter_mut().enumerate().take(n) {
                match width {
                    Width::Four => four_plain(weights, x, i, sums),
                    Width::Six => six_plain(weights, x, i, sums),
                    Width::Eight => eight_plain(weights, x, i, sums),
                    Width::Ternary | Width::Two => unreachable!(),
                }
            }
        }
    }
}

/// The closest ternary numbers in the format of the file: in each group the smallest weight becomes zero. Without any
/// branches, so that sixteen groups are done at once.
#[inline(always)]
fn roughen(numbers: &[f32; BLOCK]) -> [u8; 42] {
    let mut out = [0; 42];
    let mut total = 0.0;
    for (chunk, numbers) in numbers.chunks_exact(64).enumerate() {
        let (mut forms, mut sizes) = ([0i32; 16], [0f32; 16]);
        for g in 0..16 {
            let four = [0, 16, 32, 48].map(|k| numbers[g + k]);
            let size = four.map(f32::abs);
            let least = size[0].min(size[1]).min(size[2].min(size[3]));
            let (a, b, c) = (size[0] == least, size[1] == least, size[2] == least);
            let minus = four.map(|w| i32::from(w < 0.0));
            // The first sign counts for all, the other two say where it does not hold.
            let first = if a { minus[1] } else { minus[0] };
            let second = if a | b { minus[2] } else { minus[1] };
            let third = if a | b | c { minus[3] } else { minus[2] };
            let zero = if a {
                0
            } else if b {
                1
            } else if c {
                2
            } else {
                3
            };
            forms[g] = first << 4 | zero << 2 | (third ^ first) << 1 | (second ^ first);
            sizes[g] = size[0] + size[1] + size[2] + size[3] - least;
        }
        total += sizes.iter().sum::<f32>();
        for (g, form) in forms.into_iter().enumerate() {
            let g = chunk * 16 + g;
            out[g / 2] |= (form as u8 & 15) << (g % 2 * 4);
            out[32 + g / 8] |= (form as u8 >> 4) << (g % 8);
        }
    }
    out[40..].copy_from_slice(&to_half(total / (3 * GROUPS) as f32).to_le_bytes());
    out
}

/// The closest number in the smallest float format, for ordinary sizes. Tiny ones become zero and huge ones the largest.
fn to_half(x: f32) -> u16 {
    let bits = x.abs().to_bits() + (1 << 12);
    let sign = (x.to_bits() >> 16 & 0x8000) as u16;
    match bits >> 23 {
        0..113 => sign,
        143.. => sign | 0x7bff,
        _ => sign | ((bits >> 13) - (112 << 10)) as u16,
    }
}

/// A few vectors of `Inputs`.
struct Part<'a> {
    columns: usize,
    values: &'a [i8],
    scales: &'a [f32],
    sums16: &'a [i32],
    sums32: &'a [i32],
    groups: &'a [i8],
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
                groups: if x.groups.len() > 0 {
                    x.groups.view(from, len)
                } else {
                    &[]
                },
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

/// The form of group `g` of row `r` goes to bits `5 * (g % 3)` of that row's number in triple `g / 3`.
fn weave_ternary(from: &[u8], to: &mut [u8], r: usize) {
    let mut words = [0u16; TRIPLES];
    for g in 0..GROUPS {
        let form = u16::from(from[g / 2] >> (g % 2 * 4) & 15 | (from[32 + g / 8] >> (g % 8) & 1) << 4);
        if g < 3 * TRIPLES {
            words[g / 3] |= form << (g % 3 * 5);
        } else {
            (0..REST).for_each(|bit| words[bit] |= (form >> bit & 1) << 15);
        }
    }
    for (triple, word) in words.into_iter().enumerate() {
        to[(triple * MANY + r) * 2..][..2].copy_from_slice(&word.to_le_bytes());
    }
    to[(TRIPLES * MANY + r) * 2..][..2].copy_from_slice(&from[40..42]);
}

/// A byte of the file holds four columns. They become the lowest bits of four bytes, and the next columns the bits above.
fn weave_two(from: &[u8], to: &mut [u8], r: usize) {
    for (half, to) in from[2..].chunks_exact(BLOCK / 4).zip(to.chunks_exact_mut(TWO)) {
        for (j, four) in half.chunks_exact(4).enumerate() {
            let at = (j * MANY + r) * 4;
            for (k, out) in to[at..at + 4].iter_mut().enumerate() {
                *out = (0..4).fold(0, |all, part| all | (four[part] >> (2 * k) & 3) << (2 * part));
            }
        }
        to[TWO - 2 * MANY + 2 * r..][..2].copy_from_slice(&from[..2]);
    }
}

fn two_plain(weights: &[u8], x: &Part, n: usize, out: &mut [[f32; MANY]; TOGETHER]) {
    for (b, w) in weights.chunks_exact(TWO).enumerate() {
        for (i, out) in out.iter_mut().enumerate().take(n) {
            let at = i * x.columns + b * BLOCK;
            let all: i32 = x.sums32[at / 32..][..BLOCK / 32].iter().sum();
            for (r, out) in out.iter_mut().enumerate() {
                let mut sum = 0i32;
                for (c, &q) in x.values[at..at + BLOCK].iter().enumerate() {
                    let byte = w[(c / 16 * MANY + r) * 4 + c % 4];
                    sum += i32::from(byte >> (c / 4 % 4 * 2) & 3) * i32::from(q);
                }
                let scale = &w[TWO - 2 * MANY + 2 * r..];
                let value = (2 * sum - 3 * all) as f32;
                *out += value * half(u16::from_le_bytes([scale[0], scale[1]])) * x.scales[at / 32];
            }
        }
    }
}

/// The four weights of each form as bytes, one more than they are, because one side of a product has to be positive.
const WEIGHTS: [i32; FORMS] = {
    let mut all = [0; FORMS];
    let mut form = 0;
    while form < FORMS {
        let mut k = 0;
        while k < 4 {
            all[form] |= (SIGNS[k][form] + 1) << (8 * k);
            k += 1;
        }
        form += 1;
    }
    all
};

/// The weights of one ternary block: four of each row, then the next group.
#[repr(align(64))]
struct Open([[[u8; 4]; MANY]; GROUPS]);

fn open_plain(w: &[u8], open: &mut Open) {
    let word =
        |triple: usize, r: usize| u16::from_le_bytes([w[(triple * MANY + r) * 2], w[(triple * MANY + r) * 2 + 1]]);
    for (g, rows) in open.0.iter_mut().enumerate() {
        for (r, four) in rows.iter_mut().enumerate() {
            let form = if g < 3 * TRIPLES {
                word(g / 3, r) >> (g % 3 * 5) & 31
            } else {
                (0..REST).fold(0, |form, bit| form | word(bit, r) >> 15 << bit)
            };
            *four = WEIGHTS[usize::from(form)].to_le_bytes();
        }
    }
}

fn ternary_plain(weights: &[u8], x: &Part, n: usize, out: &mut [[f32; MANY]; TOGETHER]) {
    let mut open = Open([[[0; 4]; MANY]; GROUPS]);
    for (b, w) in weights.chunks_exact(TERNARY).enumerate() {
        open_plain(w, &mut open);
        for (i, out) in out.iter_mut().enumerate().take(n) {
            let at = i * x.columns + b * BLOCK;
            let mut sums = [0i32; MANY];
            for (rows, q) in open.0.iter().zip(x.groups[at..at + BLOCK].chunks_exact(4)) {
                for (sum, w) in sums.iter_mut().zip(rows) {
                    *sum += w.iter().zip(q).map(|(&w, &q)| i32::from(w) * i32::from(q)).sum::<i32>();
                }
            }
            // The weights are one too large, so the sum of all inputs is one too many.
            let all: i32 = x.sums32[at / 32..][..BLOCK / 32].iter().sum();
            for (r, (out, sum)) in out.iter_mut().zip(sums).enumerate() {
                let scale = &w[(TRIPLES * MANY + r) * 2..];
                *out += (sum - all) as f32 * half(u16::from_le_bytes([scale[0], scale[1]])) * x.scales[at / 32];
            }
        }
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
    use super::{
        BLOCK, EIGHT, FOUR, GROUPS, MANY, Open, Part, REST, ROWS, SIX, TERNARY, TOGETHER, TRIPLES, TWO, WEIGHTS,
    };
    use std::arch::x86_64::*;

    /// # Safety
    /// Needs these processor features, whole blocks in `weights`, and as many columns in each of the `N` vectors.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni")]
    pub unsafe fn two_wide<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; MANY]; TOGETHER]) {
        assert!(x.values.len() >= N * x.columns && N * x.columns >= weights.len() / TWO * BLOCK);
        let low = _mm512_set1_epi8(3);
        // Each addition has to wait for the one before it, so a few vectors need more than one sum each.
        let chains = if N <= 3 { 4 } else { 1 };
        let mut total = [[_mm512_setzero_ps(); 2]; N];
        for (b, w) in weights.chunks_exact(TWO).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                let inputs: [*const i32; N] =
                    std::array::from_fn(|i| x.values.as_ptr().add(i * x.columns + b * BLOCK).cast());
                let scales = w.add(TWO - 2 * MANY).cast::<__m256i>();
                let all: [__m512i; N] = std::array::from_fn(|i| {
                    let at = (i * x.columns + b * BLOCK) / 32;
                    _mm512_set1_epi32(-3 * x.sums32[at..at + BLOCK / 32].iter().sum::<i32>())
                });
                let mut sum = [[[_mm512_setzero_si512(); 4]; 2]; N];
                for j in 0..16 {
                    for half in 0..2 {
                        let pack = _mm512_loadu_si512(w.add((j * 2 + half) * 64).cast());
                        let parts = [
                            _mm512_and_si512(pack, low),
                            _mm512_and_si512(_mm512_srli_epi16::<2>(pack), low),
                            _mm512_and_si512(_mm512_srli_epi16::<4>(pack), low),
                            _mm512_and_si512(_mm512_srli_epi16::<6>(pack), low),
                        ];
                        for i in 0..N {
                            for (k, part) in parts.into_iter().enumerate() {
                                let q = _mm512_set1_epi32(inputs[i].add(j * 4 + k).read_unaligned());
                                let sum = &mut sum[i][half][k % chains];
                                *sum = _mm512_dpbusd_epi32(*sum, part, q);
                            }
                        }
                    }
                }
                for i in 0..N {
                    let input = _mm512_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32));
                    for half in 0..2 {
                        let s = sum[i][half];
                        let s = _mm512_add_epi32(_mm512_add_epi32(s[0], s[1]), _mm512_add_epi32(s[2], s[3]));
                        let value = _mm512_cvtepi32_ps(_mm512_add_epi32(_mm512_slli_epi32::<1>(s), all[i]));
                        let scale = _mm512_cvtph_ps(_mm256_loadu_si256(scales.add(half)));
                        let value = _mm512_mul_ps(_mm512_mul_ps(value, scale), input);
                        total[i][half] = _mm512_add_ps(total[i][half], value);
                    }
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            for (out, total) in out.chunks_exact_mut(16).zip(total) {
                // SAFETY: `out` is a chunk of sixteen numbers.
                unsafe { _mm512_storeu_ps(out.as_mut_ptr(), total) };
            }
        }
    }

    /// The same for registers of half the size. `$add` adds the products of four columns to a sum, and `$widen` makes
    /// sums of 32 bits of what it gives after `$most` registers.
    macro_rules! two_half {
        ($name:ident, $features:literal, $most:literal, $add:expr, $widen:expr) => {
            /// # Safety
            /// Needs these processor features, whole blocks in `weights`, and as many columns in each of the `N` vectors.
            #[target_feature(enable = $features)]
            pub unsafe fn $name<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; MANY]; TOGETHER]) {
                assert!(x.values.len() >= N * x.columns && N * x.columns >= weights.len() / TWO * BLOCK);
                let low = _mm256_set1_epi8(3);
                let chains = if N <= 2 { 4 } else { 1 };
                let mut total = [[_mm256_setzero_ps(); 4]; N];
                for (b, w) in weights.chunks_exact(TWO).enumerate() {
                    let w = w.as_ptr();
                    // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
                    unsafe {
                        let inputs: [*const i32; N] =
                            std::array::from_fn(|i| x.values.as_ptr().add(i * x.columns + b * BLOCK).cast());
                        let scales = w.add(TWO - 2 * MANY).cast::<__m128i>();
                        let all: [__m256i; N] = std::array::from_fn(|i| {
                            let at = (i * x.columns + b * BLOCK) / 32;
                            _mm256_set1_epi32(-3 * x.sums32[at..at + BLOCK / 32].iter().sum::<i32>())
                        });
                        for eight in 0..4 {
                            let mut sum = [_mm256_setzero_si256(); N];
                            for first in (0..16).step_by($most) {
                                let mut some = [[_mm256_setzero_si256(); 4]; N];
                                for j in first..first + $most {
                                    let pack = _mm256_loadu_si256(w.add(j * 128 + eight * 32).cast());
                                    let parts = [
                                        _mm256_and_si256(pack, low),
                                        _mm256_and_si256(_mm256_srli_epi16::<2>(pack), low),
                                        _mm256_and_si256(_mm256_srli_epi16::<4>(pack), low),
                                        _mm256_and_si256(_mm256_srli_epi16::<6>(pack), low),
                                    ];
                                    for i in 0..N {
                                        for (k, part) in parts.into_iter().enumerate() {
                                            let q = _mm256_set1_epi32(inputs[i].add(j * 4 + k).read_unaligned());
                                            let some = &mut some[i][k % chains];
                                            *some = $add(*some, part, q);
                                        }
                                    }
                                }
                                for (sum, some) in sum.iter_mut().zip(some) {
                                    for some in some.into_iter().take(chains) {
                                        *sum = _mm256_add_epi32(*sum, $widen(some));
                                    }
                                }
                            }
                            let scale = _mm256_cvtph_ps(_mm_loadu_si128(scales.add(eight)));
                            for i in 0..N {
                                let input = _mm256_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32));
                                let value = _mm256_add_epi32(_mm256_slli_epi32::<1>(sum[i]), all[i]);
                                let value = _mm256_mul_ps(_mm256_mul_ps(_mm256_cvtepi32_ps(value), scale), input);
                                total[i][eight] = _mm256_add_ps(total[i][eight], value);
                            }
                        }
                    }
                }
                for (out, total) in out.iter_mut().zip(total) {
                    for (out, total) in out.chunks_exact_mut(8).zip(total) {
                        // SAFETY: `out` is a chunk of eight numbers.
                        unsafe { _mm256_storeu_ps(out.as_mut_ptr(), total) };
                    }
                }
            }
        };
    }
    two_half!(
        two_vnni,
        "avx2,fma,f16c,avxvnni",
        16,
        |sum, part, q| _mm256_dpbusd_avx_epi32(sum, part, q),
        |sum| sum
    );
    // 8 registers with four parts of two products of at most 3 * 127 stay below 32,768.
    two_half!(
        two_medium,
        "avx2,fma,f16c",
        8,
        |sum, part, q| _mm256_add_epi16(sum, _mm256_maddubs_epi16(part, q)),
        |sum| _mm256_madd_epi16(sum, _mm256_set1_epi16(1))
    );

    /// # Safety
    /// Needs these processor features, whole blocks in `weights`, and as many columns in each of the `N` vectors.
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx512vnni")]
    pub unsafe fn ternary_wide<const N: usize>(weights: &[u8], x: &Part, out: &mut [[f32; MANY]; TOGETHER]) {
        assert!(x.groups.len() >= N * x.columns && N * x.columns >= weights.len() / TERNARY * BLOCK);
        let mut total = [[_mm512_setzero_ps(); 2]; N];
        // SAFETY: the table has room for two registers.
        let table = unsafe { [0, 16].map(|k| _mm512_loadu_si512(WEIGHTS.as_ptr().add(k).cast())) };
        let wide = |words: __m512i| {
            let halves = [_mm512_castsi512_si256(words), _mm512_extracti64x4_epi64::<1>(words)];
            halves.map(|h| _mm512_cvtepu16_epi32(h))
        };
        for (b, w) in weights.chunks_exact(TERNARY).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                let inputs: [*const i32; N] =
                    std::array::from_fn(|i| x.groups.as_ptr().add(i * x.columns + b * BLOCK).cast());
                // The weights are one too large, so the sum of all inputs is one too many.
                let mut sum: [[__m512i; 2]; N] = std::array::from_fn(|i| {
                    let at = (i * x.columns + b * BLOCK) / 32;
                    let all: i32 = x.sums32[at..at + BLOCK / 32].iter().sum();
                    [_mm512_set1_epi32(-all); 2]
                });
                // Only the low 5 bits of each number in `which` count.
                let mut add = |g: usize, which: [__m512i; 2]| {
                    let four = which.map(|which| _mm512_permutex2var_epi32(table[0], which, table[1]));
                    for (sum, inputs) in sum.iter_mut().zip(inputs) {
                        let q = _mm512_set1_epi32(inputs.add(g).read_unaligned());
                        sum[0] = _mm512_dpbusd_epi32(sum[0], four[0], q);
                        sum[1] = _mm512_dpbusd_epi32(sum[1], four[1], q);
                    }
                };
                let mut rest = _mm512_setzero_si512();
                for triple in 0..TRIPLES {
                    let words = _mm512_loadu_si512(w.add(triple * 2 * MANY).cast());
                    if triple < REST {
                        // Bit by bit from the top, so that the first triple ends up as the lowest bit.
                        let bit = _mm512_slli_epi16::<4>(_mm512_srli_epi16::<15>(words));
                        rest = _mm512_or_si512(_mm512_srli_epi16::<1>(rest), bit);
                    }
                    let words = wide(words);
                    add(triple * 3, words);
                    add(triple * 3 + 1, words.map(|w| _mm512_srli_epi32::<5>(w)));
                    add(triple * 3 + 2, words.map(|w| _mm512_srli_epi32::<10>(w)));
                }
                add(GROUPS - 1, wide(rest));
                let scale = w.add(TRIPLES * 2 * MANY).cast::<__m256i>();
                let scale = [0, 1].map(|k| _mm512_cvtph_ps(_mm256_loadu_si256(scale.add(k))));
                for i in 0..N {
                    let input = _mm512_set1_ps(*x.scales.get_unchecked((i * x.columns + b * BLOCK) / 32));
                    for k in 0..2 {
                        let value = _mm512_mul_ps(_mm512_cvtepi32_ps(sum[i][k]), scale[k]);
                        total[i][k] = _mm512_add_ps(total[i][k], _mm512_mul_ps(value, input));
                    }
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            for (out, total) in out.chunks_exact_mut(16).zip(total) {
                // SAFETY: `out` is a chunk of sixteen numbers.
                unsafe { _mm512_storeu_ps(out.as_mut_ptr(), total) };
            }
        }
    }

    /// As `open_plain`.
    ///
    /// # Safety
    /// `w` must hold a ternary block.
    #[target_feature(enable = "avx2")]
    unsafe fn open_medium(w: *const u8, open: &mut Open) {
        // SAFETY: both halves are inside the table.
        let table = unsafe { [0, 8].map(|k| _mm256_loadu_si256(WEIGHTS.as_ptr().add(k).cast())) };
        let two = _mm256_set1_epi8(2);
        for side in 0..MANY / 8 {
            let mut rest = _mm256_setzero_si256();
            let mut put = |g: usize, form: __m256i| {
                // Each half of the table is chosen by 3 bits, bit 3 says which half, and bit 4 turns all signs around.
                let [a, b] = table.map(|t| _mm256_castsi256_ps(_mm256_permutevar8x32_epi32(t, form)));
                let which = _mm256_castsi256_ps(_mm256_slli_epi32::<28>(form));
                let four = _mm256_castps_si256(_mm256_blendv_ps(a, b, which));
                let turn = _mm256_srai_epi32::<31>(_mm256_slli_epi32::<27>(form));
                // 2 - four, if it has to be turned around: a number minus one is the same as all its bits flipped and negated.
                let turned = _mm256_sub_epi8(_mm256_xor_si256(four, turn), turn);
                let four = _mm256_add_epi8(turned, _mm256_and_si256(turn, two));
                // SAFETY: `open` has this place.
                unsafe { _mm256_store_si256(open.0[g].as_mut_ptr().add(side * 8).cast(), four) };
            };
            for triple in 0..TRIPLES {
                // SAFETY: the block has 32 numbers for each triple.
                let words = unsafe { _mm_loadu_si128(w.add((triple * MANY + side * 8) * 2).cast()) };
                let words = _mm256_cvtepu16_epi32(words);
                if triple < REST {
                    let bit = _mm256_slli_epi32::<4>(_mm256_srli_epi32::<15>(words));
                    rest = _mm256_or_si256(_mm256_srli_epi32::<1>(rest), bit);
                }
                put(triple * 3, words);
                put(triple * 3 + 1, _mm256_srli_epi32::<5>(words));
                put(triple * 3 + 2, _mm256_srli_epi32::<10>(words));
            }
            put(GROUPS - 1, rest);
        }
    }

    /// # Safety
    /// Needs these processor features, whole blocks in `weights`, and as many columns in each of the `n` vectors.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn ternary_medium(weights: &[u8], x: &Part, n: usize, out: &mut [[f32; MANY]; TOGETHER]) {
        assert!(x.groups.len() >= n * x.columns && n * x.columns >= weights.len() / TERNARY * BLOCK);
        let mut total = [[_mm256_setzero_ps(); 4]; TOGETHER];
        let mut open = Open([[[0; 4]; MANY]; GROUPS]);
        for (b, w) in weights.chunks_exact(TERNARY).enumerate() {
            let w = w.as_ptr();
            // SAFETY: every read stays inside the block `w` or inside block `b` of one of the vectors.
            unsafe {
                open_medium(w, &mut open);
                let scale = w.add(TRIPLES * 2 * MANY).cast::<__m128i>();
                let scale = [0, 1, 2, 3].map(|k| _mm256_cvtph_ps(_mm_loadu_si128(scale.add(k))));
                for (i, total) in total.iter_mut().enumerate().take(n) {
                    let at = i * x.columns + b * BLOCK;
                    let inputs = x.groups.as_ptr().add(at).cast::<i32>();
                    // All sums of a block fit into 16 bits: 64 * 2 * 2 * 127 is less than 32,768.
                    let mut sum = [_mm256_setzero_si256(); 4];
                    for (g, rows) in open.0.iter().enumerate() {
                        let q = _mm256_set1_epi32(inputs.add(g).read_unaligned());
                        for (k, sum) in sum.iter_mut().enumerate() {
                            let four = _mm256_load_si256(rows.as_ptr().add(k * 8).cast());
                            *sum = _mm256_add_epi16(*sum, _mm256_maddubs_epi16(four, q));
                        }
                    }
                    let all: i32 = x.sums32[at / 32..][..BLOCK / 32].iter().sum();
                    let input = _mm256_set1_ps(x.scales[at / 32]);
                    for k in 0..4 {
                        let sum = _mm256_madd_epi16(sum[k], _mm256_set1_epi16(1));
                        let value = _mm256_cvtepi32_ps(_mm256_sub_epi32(sum, _mm256_set1_epi32(all)));
                        total[k] = _mm256_add_ps(total[k], _mm256_mul_ps(_mm256_mul_ps(value, scale[k]), input));
                    }
                }
            }
        }
        for (out, total) in out.iter_mut().zip(total) {
            for (out, total) in out.chunks_exact_mut(8).zip(total) {
                // SAFETY: `out` is a chunk of eight numbers.
                unsafe { _mm256_storeu_ps(out.as_mut_ptr(), total) };
            }
        }
    }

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

/// As `read_six`, with the wide registers of this processor.
pub fn read_six_at(level: Level, row: &[u8], out: &mut [f32]) {
    at_level!(level, read_six(row, out));
}

/// Reads one row of a 6-bit matrix in the file as plain numbers.
#[inline(always)]
pub fn read_six(row: &[u8], out: &mut [f32]) {
    for (block, out) in row.chunks_exact(210).zip(out.chunks_exact_mut(BLOCK)) {
        let scale = half(u16::from_le_bytes([block[208], block[209]]));
        // Sixteen columns share a scale and lie side by side in the file, so that they can be read together.
        for (j, out) in out.chunks_exact_mut(16).enumerate() {
            let (side, quarter, l) = (j / 8, j / 2 % 4, j % 2 * 16);
            let low = &block[side * 64 + quarter % 2 * 32 + l..][..16];
            let high = &block[128 + side * 32 + l..][..16];
            let scale = scale * f32::from(block[192 + j] as i8);
            for ((out, low), high) in out.iter_mut().zip(low).zip(high) {
                let weight = low >> (quarter / 2 * 4) & 15 | (high >> (quarter * 2) & 3) << 4;
                *out = scale * (i32::from(weight) - 32) as f32;
            }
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
            Format::Ternary => (42, 40..42),
            Format::Two => (130, 0..2),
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

    fn read_ternary(row: &[u8]) -> Vec<f32> {
        let mut out = Vec::new();
        for b in row.chunks_exact(42) {
            let mut all = [0.0; BLOCK];
            for g in 0..64 {
                let (slot, sign) = (b[g / 2] >> (g % 2 * 4) & 15, b[32 + g / 8] >> (g % 8) & 1);
                // The same table as in the description of the format: two bits per weight, one more than its value.
                let forms: [u8; 16] = [
                    0xa9, 0x89, 0x29, 0x09, 0xa6, 0x86, 0x26, 0x06, 0x9a, 0x92, 0x1a, 0x12, 0x6a, 0x62, 0x4a, 0x42,
                ];
                for k in 0..4 {
                    let w = f32::from(forms[usize::from(slot)] >> (2 * k) & 3) - 1.0;
                    let scale = half(u16::from_le_bytes([b[40], b[41]]));
                    all[g / 16 * 64 + g % 16 + k * 16] = if sign == 1 { -w } else { w } * scale;
                }
            }
            out.extend(all);
        }
        out
    }

    fn read_two(row: &[u8]) -> Vec<f32> {
        row.chunks_exact(130)
            .flat_map(|b| {
                let scale = half(u16::from_le_bytes([b[0], b[1]]));
                (0..512).map(move |c| scale * (f32::from(b[2 + c / 4] >> (c % 4 * 2) & 3) * 2.0 - 3.0))
            })
            .collect()
    }

    /// What `Matrix::kind` says about this format.
    fn kind(format: Format) -> Kind {
        match format {
            Format::Q8 => Kind::Fine,
            Format::Ternary => Kind::Groups,
            _ => Kind::Coarse,
        }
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
        let (rows, columns, count) = (64, 1024, 15);
        for format in [Format::Q4K, Format::Q6K, Format::Q8, Format::Ternary, Format::Two] {
            let mut data = random(format, rows, columns, &mut noise);
            if format == Format::Q8 {
                data[2..34].fill(0x80); // The largest products.
            }
            if format == Format::Two {
                data[2..130].fill(0xff);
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
            let mut x: Vec<f32> = (0..count * columns).map(|_| noise.float() * 3.0).collect();
            x[..columns].fill(3.0); // The largest sums.
            let mut results = Vec::new();
            for level in Level::available() {
                let inputs = Inputs::new(count, columns, true);
                for (i, x) in x.chunks_exact(columns).enumerate() {
                    unsafe { inputs.set(level, i, x, kind(format)) };
                }
                let all = |x: &Inputs, count: usize| {
                    let mut out = vec![0.0; count * rows];
                    let done = |p, i, r: &[f32]| out[i * rows + p * r.len()..][..r.len()].copy_from_slice(r);
                    unsafe { store.multiply(level, &m, 0..m.panels(), x, count, done) };
                    out
                };
                results.push(all(&inputs, count));
                // One vector alone has to give the same as in a group, or a repeated translation could differ.
                let alone = Inputs::new(1, columns, true);
                unsafe { alone.set(level, 0, &x[5 * columns..6 * columns], kind(format)) };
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
                    Format::Ternary => w = read_ternary(row),
                    Format::Two => w = read_two(row),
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
        for format in [Format::Q4K, Format::Q6K, Format::Q8, Format::Ternary, Format::Two] {
            let many = matches!(format, Format::Ternary | Format::Two);
            let rows = if many { MANY } else { ROWS } + 2;
            let columns = 512;
            let data = random(format, rows, columns, &mut noise);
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
                let x = Inputs::new(1, columns, true);
                unsafe { x.set(level, 0, &[1.5; 512], kind(format)) };
                let done = |_, _, r: &[f32]| assert!(r[2..].iter().all(|&r| r == 0.0) && r[0] != 0.0);
                unsafe { store.multiply(level, &m, 1..2, &x, 1, done) };
            }
        }
    }

    #[test]
    fn rough_rows_keep_their_order() {
        let mut noise = Noise(5);
        let (rows, columns) = (64, 1024);
        let data = random(Format::Q6K, rows, columns, &mut noise);
        let format = Format::Q6K;
        let t = Tensor {
            format,
            columns,
            rows,
            data: &data,
        };
        let mut plan = Plan::default();
        let m = plan.add_rough(&t);
        let store = plan.store().unwrap();
        (0..m.panels()).for_each(|p| unsafe { store.weave_rough(Level::best(), &m, p, &t) });
        for wanted in [0, 31, 32, 63] {
            let mut row = vec![0.0; columns];
            read_six(&data[wanted * data.len() / rows..][..data.len() / rows], &mut row);
            let x = Inputs::new(1, columns, true);
            unsafe { x.set(Level::best(), 0, &row, Kind::Groups) };
            let mut best = (f32::MIN, 0);
            let mut done = |p: usize, _, r: &[f32]| {
                for (k, &score) in r.iter().enumerate() {
                    best = if score > best.0 { (score, p * MANY + k) } else { best };
                }
            };
            unsafe { store.multiply(Level::best(), &m, 0..2, &x, 1, &mut done) };
            let size: f32 = row.iter().map(|w| w * w).sum();
            assert_eq!(best.1, wanted);
            assert!((0.6..1.1).contains(&(best.0 / size)), "{} of {size}", best.0);
        }
    }

    #[test]
    fn numbers_become_half_floats() {
        for x in [1.0, -2.0, 0.333, 1e-4, 65504.0, 0.0] {
            assert!((half(to_half(x)) - x).abs() <= x.abs() / 2000.0, "{x}");
        }
        assert_eq!(half(to_half(1e-9)), 0.0);
        assert_eq!(half(to_half(1e9)), 65504.0);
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
