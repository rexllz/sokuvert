//! Reads the header of a GGUF file: its settings and where each tensor lies. Everything borrows from the mapped file.

use crate::Res;
use std::collections::HashMap;

pub enum Value<'a> {
    Int(u64),
    Float(f64),
    Text(&'a [u8]),
    Texts(Vec<&'a [u8]>),
    Ints(Vec<u64>),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    F32,
    Q4K,
    Q6K,
    Q8,
    /// Three of every four weights are plus or minus one, the fourth is zero. 1.3 bits per weight.
    Ternary,
    /// Every weight is -3, -1, 1 or 3, and 512 of them share a scale. 2 bits per weight.
    Two,
    Unknown(u32),
}

/// Weights share scales in blocks of this many columns.
pub const BLOCK: usize = 256;

impl Format {
    /// Size of one row in bytes, if the format is one we read.
    pub fn row_bytes(self, columns: usize) -> Option<usize> {
        match self {
            Self::F32 => columns.checked_mul(4),
            Self::Q4K if columns.is_multiple_of(BLOCK) => Some(columns / BLOCK * 144),
            Self::Q6K if columns.is_multiple_of(BLOCK) => Some(columns / BLOCK * 210),
            Self::Ternary if columns.is_multiple_of(BLOCK) => Some(columns / BLOCK * 42),
            Self::Two if columns.is_multiple_of(2 * BLOCK) => Some(columns / 512 * 130),
            Self::Q8 if columns.is_multiple_of(BLOCK) => Some(columns / 32 * 34),
            _ => None,
        }
    }
}

pub struct Tensor<'a> {
    pub format: Format,
    pub columns: usize,
    pub rows: usize,
    pub data: &'a [u8],
}

pub struct Gguf<'a> {
    pub settings: HashMap<&'a str, Value<'a>>,
    pub tensors: HashMap<&'a str, Tensor<'a>>,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or("the model file is cut off")?;
        let part = &self.data[self.at..end];
        self.at = end;
        Ok(part)
    }

    fn uint(&mut self, bytes: usize) -> Res<u64> {
        let mut all = [0; 8];
        all[..bytes].copy_from_slice(self.take(bytes)?);
        Ok(u64::from_le_bytes(all))
    }

    fn size(&mut self) -> Res<usize> {
        Ok(usize::try_from(self.uint(8)?)?)
    }

    fn text(&mut self) -> Res<&'a [u8]> {
        let n = self.size()?;
        self.take(n)
    }

    fn name(&mut self) -> Res<&'a str> {
        Ok(std::str::from_utf8(self.text()?)?)
    }

    fn value(&mut self, kind: u32) -> Res<Value<'a>> {
        Ok(match kind {
            0 | 1 | 7 => Value::Int(self.uint(1)?),
            2 | 3 => Value::Int(self.uint(2)?),
            4 | 5 => Value::Int(self.uint(4)?),
            10 | 11 => Value::Int(self.uint(8)?),
            6 => Value::Float(f32::from_bits(self.uint(4)? as u32).into()),
            12 => Value::Float(f64::from_bits(self.uint(8)?)),
            8 => Value::Text(self.text()?),
            9 => {
                let item = self.uint(4)? as u32;
                let count = self.size()?;
                // Every item takes at least one byte, so a wrong count cannot reserve more than the file's own size.
                if count > self.data.len() - self.at {
                    return Err("a list in the model file is longer than the file".into());
                }
                match item {
                    8 => Value::Texts((0..count).map(|_| self.text()).collect::<Res<_>>()?),
                    4 | 5 => Value::Ints((0..count).map(|_| self.uint(4)).collect::<Res<_>>()?),
                    9 => return Err("nested lists in the model file are not supported".into()),
                    _ => {
                        for _ in 0..count {
                            self.value(item)?;
                        }
                        Value::Other
                    }
                }
            }
            _ => return Err(format!("unknown kind of setting in the model file: {kind}").into()),
        })
    }
}

impl<'a> Gguf<'a> {
    pub fn parse(data: &'a [u8]) -> Res<Self> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != b"GGUF" || r.uint(4)? != 3 {
            return Err("not a GGUF version 3 model file".into());
        }
        let (tensor_count, setting_count) = (r.size()?, r.size()?);
        let mut settings = HashMap::new();
        for _ in 0..setting_count {
            let name = r.name()?;
            let kind = r.uint(4)? as u32;
            settings.insert(name, r.value(kind)?);
        }
        let mut found = Vec::new();
        for _ in 0..tensor_count {
            let name = r.name()?;
            let sizes = (0..r.uint(4)?).map(|_| r.size()).collect::<Res<Vec<_>>>()?;
            let format = match r.uint(4)? as u32 {
                0 => Format::F32,
                12 => Format::Q4K,
                14 => Format::Q6K,
                8 => Format::Q8,
                44 => Format::Ternary,
                45 => Format::Two,
                other => Format::Unknown(other),
            };
            found.push((name, sizes, format, r.size()?));
        }
        let align = match settings.get("general.alignment") {
            Some(&Value::Int(n)) if n.is_power_of_two() && n <= 1 << 20 => n as usize,
            None => 32,
            _ => return Err("the model file has an invalid alignment".into()),
        };
        let start = r.at.next_multiple_of(align);
        let mut tensors = HashMap::new();
        for (name, sizes, format, offset) in found {
            let columns = *sizes.first().ok_or_else(|| format!("{name} has no size"))?;
            let rows = sizes[1..]
                .iter()
                .try_fold(1usize, |all, &n| all.checked_mul(n))
                .ok_or("a tensor is too large")?;
            let bytes = format
                .row_bytes(columns)
                .and_then(|n| n.checked_mul(rows))
                .ok_or_else(|| format!("{name} has an unsupported format: {format:?} with {columns} columns"))?;
            let mut place = Reader {
                data,
                at: start.checked_add(offset).ok_or("a tensor lies outside the file")?,
            };
            tensors.insert(
                name,
                Tensor {
                    format,
                    columns,
                    rows,
                    data: place.take(bytes)?,
                },
            );
        }
        Ok(Self { settings, tensors })
    }

    pub fn int(&self, name: &str) -> Res<usize> {
        match self.settings.get(name) {
            Some(&Value::Int(n)) => Ok(usize::try_from(n)?),
            _ => Err(format!("the model file has no number {name}").into()),
        }
    }

    pub fn float(&self, name: &str) -> Res<f32> {
        match self.settings.get(name) {
            Some(&Value::Float(n)) => Ok(n as f32),
            _ => Err(format!("the model file has no number {name}").into()),
        }
    }

    pub fn text(&self, name: &str) -> Res<&'a [u8]> {
        match self.settings.get(name) {
            Some(&Value::Text(t)) => Ok(t),
            _ => Err(format!("the model file has no text {name}").into()),
        }
    }

    pub fn texts(&self, name: &str) -> Res<&[&'a [u8]]> {
        match self.settings.get(name) {
            Some(Value::Texts(t)) => Ok(t),
            _ => Err(format!("the model file has no list {name}").into()),
        }
    }

    pub fn tensor(&self, name: &str, columns: usize, rows: usize) -> Res<&Tensor<'a>> {
        let t = self
            .tensors
            .get(name)
            .ok_or_else(|| format!("the model file has no tensor {name}"))?;
        if (t.columns, t.rows) != (columns, rows) {
            return Err(format!("{name} is {}x{} instead of {columns}x{rows}", t.columns, t.rows).into());
        }
        Ok(t)
    }

    pub fn floats(&self, name: &str, count: usize) -> Res<Vec<f32>> {
        let t = self.tensor(name, count, 1)?;
        if t.format != Format::F32 {
            return Err(format!("{name} should hold plain numbers").into());
        }
        Ok(t.data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(tensors: u64, settings: u64) -> Vec<u8> {
        let mut f = b"GGUF\x03\0\0\0".to_vec();
        f.extend(tensors.to_le_bytes());
        f.extend(settings.to_le_bytes());
        f
    }

    fn name(f: &mut Vec<u8>, text: &str) {
        f.extend((text.len() as u64).to_le_bytes());
        f.extend(text.as_bytes());
    }

    #[test]
    fn reads_settings_and_tensors() {
        let mut f = header(1, 1);
        name(&mut f, "size");
        f.extend(4u32.to_le_bytes());
        f.extend(7u32.to_le_bytes());
        name(&mut f, "norm");
        f.extend(1u32.to_le_bytes());
        f.extend(2u64.to_le_bytes());
        f.extend(0u32.to_le_bytes());
        f.extend(0u64.to_le_bytes());
        f.resize(f.len().next_multiple_of(32), 0);
        f.extend(1.5f32.to_le_bytes());
        f.extend((-2f32).to_le_bytes());
        let g = Gguf::parse(&f).unwrap();
        assert_eq!(g.int("size").unwrap(), 7);
        assert_eq!(g.floats("norm", 2).unwrap(), [1.5, -2.0]);
        assert!(g.floats("norm", 3).is_err() && g.int("missing").is_err());
        assert!(Gguf::parse(&f[..f.len() - 1]).is_err(), "a cut tensor must be noticed");
    }

    #[test]
    fn a_damaged_file_is_an_error_and_never_a_huge_allocation() {
        let mut f = header(0, 1);
        name(&mut f, "list");
        f.extend(9u32.to_le_bytes());
        f.extend(8u32.to_le_bytes());
        f.extend(u64::MAX.to_le_bytes());
        assert!(Gguf::parse(&f).is_err());
        for n in 0..f.len() {
            assert!(Gguf::parse(&f[..n]).is_err());
        }
    }
}
