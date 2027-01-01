//! Fonts, line breaking and drawing of text. Only the two or three fonts that are needed are opened, so the first
//! panel does not wait for the hundreds of others on the system.

use crate::Res;
use memmap2::Mmap;
use sokuvert_engine::Language;
use std::{collections::HashMap, fs::File, ops::Range, process::Command};
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Content};
use swash::shape::ShapeContext;
use swash::text::{Language as Tag, Script};
use swash::zeno::{Cap, Format, Join, Mask, Stroke, Transform, Vector};
use swash::{CacheKey, FontRef};

struct Face {
    data: Mmap,
    offset: u32,
    key: CacheKey,
}

impl Face {
    /// Asks fontconfig, which every Linux desktop has, for the font that the user prefers for `pattern`.
    fn find(pattern: &str) -> Res<Self> {
        let out = Command::new("fc-match")
            .args(["--format", "%{index}\n%{file}", pattern])
            .output()
            .map_err(|e| format!("cannot run fc-match, which is part of fontconfig: {e}"))?;
        let out = String::from_utf8(out.stdout)?;
        let (index, file) = out.split_once('\n').ok_or("fontconfig found no font")?;
        // SAFETY: installed fonts are replaced as whole files and not changed in place.
        let data = unsafe { Mmap::map(&File::open(file)?)? };
        // The upper half of the number selects a named style of a variable font. The plain one is right here.
        let index = index.parse::<u32>()? & 0xffff;
        let font = FontRef::from_index(&data, index as usize).ok_or_else(|| format!("cannot read the font {file}"))?;
        let (offset, key) = (font.offset, font.key);
        Ok(Self { data, offset, key })
    }

    fn font(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }

    fn has(&self, c: char) -> bool {
        self.font().charmap().map(c) != 0
    }
}

struct Picture {
    left: i32,
    top: i32,
    width: usize,
    color: bool,
    data: Vec<u8>,
}

/// A glyph can start at four places within a pixel, which keeps the gaps between letters even.
const STEPS: f32 = 4.0;

pub struct Fonts {
    /// The font of the desktop, the one for Chinese, and then any that were needed for other characters.
    faces: Vec<Face>,
    /// Characters that no font has.
    unknown: Vec<char>,
    shape: ShapeContext,
    scale: ScaleContext,
    pictures: HashMap<(usize, u16, u8, u32), Option<Picture>>,
}

#[derive(Clone, Copy)]
struct Glyph {
    face: usize,
    id: u16,
    x: f32,
    y: f32,
}

#[derive(Default)]
pub struct Line {
    glyphs: Vec<Glyph>,
    pub width: f32,
    /// Where each character of this line starts: byte in the text, and distance from the left. The end comes last.
    stops: Vec<(usize, f32)>,
}

#[derive(Default)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub width: f32,
    pub line_height: f32,
    pub size: f32,
    baseline: f32,
}

impl Layout {
    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }

    /// Line number and distance from the left of the character at `byte`.
    pub fn place(&self, byte: usize) -> (usize, f32) {
        // A byte at a line break belongs to the start of the next line.
        let line = self.lines.iter().rposition(|l| l.stops[0].0 <= byte).unwrap_or(0);
        let stop = self.lines[line].stops.iter().take_while(|s| s.0 <= byte).last();
        (line, stop.map_or(0.0, |s| s.1))
    }

    /// The character boundary closest to a point.
    pub fn hit(&self, x: f32, y: f32) -> usize {
        let line = ((y / self.line_height).max(0.0) as usize).min(self.lines.len() - 1);
        let near = self.lines[line]
            .stops
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()));
        near.map_or(0, |s| s.0)
    }
}

/// One character, or several that are drawn as one.
struct Cluster {
    start: usize,
    first: char,
    last: char,
    glyphs: Range<usize>,
    advance: f32,
}

fn is_wide(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

/// Quotes, dashes and dots that Latin and Chinese fonts both have, but draw differently.
fn is_shared(c: char) -> bool {
    matches!(c, '\u{2010}'..='\u{2027}' | '\u{b7}')
}

/// Whether a line may end between two neighbors.
fn can_break(before: char, after: char) -> bool {
    const NEVER_FIRST: &str = "，。、；：？！）》」』】〕〉”’…—·,.;:?!)]}%％～ーっゃゅょッャュョ々";
    const NEVER_LAST: &str = "（《「『【〔〈“‘([{$￥#";
    if after == ' ' || NEVER_FIRST.contains(after) || NEVER_LAST.contains(before) {
        return false;
    }
    before == ' ' || before == '-' || is_wide(before) || is_wide(after) || "，。、；：？！”’…—".contains(before)
}

impl Fonts {
    pub fn load() -> Res<Self> {
        Ok(Self {
            faces: vec![Face::find("sans-serif")?, Face::find("sans-serif:lang=zh-cn")?],
            unknown: Vec::new(),
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
            pictures: HashMap::new(),
        })
    }

    fn face_for(&mut self, c: char, language: Language) -> usize {
        let eastern = matches!(language, Language::Chinese | Language::Japanese | Language::Korean);
        let order = if eastern && is_shared(c) || is_wide(c) {
            [1, 0]
        } else {
            [0, 1]
        };
        if let Some(face) = order
            .into_iter()
            .chain(2..self.faces.len())
            .find(|&i| self.faces[i].has(c))
        {
            return face;
        }
        if !c.is_control() && !self.unknown.contains(&c) {
            match Face::find(&format!("sans-serif:charset={:x}", c as u32)) {
                Ok(face) if face.has(c) => {
                    self.faces.push(face);
                    return self.faces.len() - 1;
                }
                _ => self.unknown.push(c),
            }
        }
        0
    }

    /// Arranges `text` in lines of at most `width` pixels. `language` chooses the look of punctuation and of
    /// characters that several countries share.
    pub fn arrange(&mut self, text: &str, size: f32, width: f32, language: Language) -> Layout {
        let metrics = self.faces[0].font().metrics(&[]).scale(size);
        let line_height = (size * 1.5).round();
        let baseline = ((line_height - metrics.ascent - metrics.descent) / 2.0 + metrics.ascent).round();
        let mut layout = Layout {
            line_height,
            size,
            baseline,
            ..Layout::default()
        };
        let mut start = 0;
        for paragraph in text.split('\n') {
            let (clusters, glyphs) = self.shape(paragraph, start, size, language);
            let end = start + paragraph.len();
            let mut from = 0;
            while from < clusters.len() {
                let to = fit(&clusters[from..], width) + from;
                let stop = clusters.get(to).map_or(end, |c| c.start);
                layout.lines.push(line(&clusters[from..to], &glyphs, stop));
                from = to;
            }
            if clusters.is_empty() {
                layout.lines.push(Line {
                    stops: vec![(start, 0.0)],
                    ..Line::default()
                });
            }
            start = end + 1;
        }
        layout.width = layout.lines.iter().map(|l| l.width).fold(0.0, f32::max);
        layout
    }

    fn shape(&mut self, text: &str, offset: usize, size: f32, language: Language) -> (Vec<Cluster>, Vec<Glyph>) {
        let (mut clusters, mut glyphs) = (Vec::new(), Vec::new());
        let mut runs: Vec<(usize, Range<usize>)> = Vec::new();
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            // A space looks the same everywhere. Keeping it in the run avoids many short runs.
            let face = match runs.last() {
                Some(&(face, _)) if c == ' ' && self.faces[face].has(c) => face,
                _ => self.face_for(c, language),
            };
            match runs.last_mut() {
                Some((last, range)) if *last == face => range.end = end,
                _ => runs.push((face, at..end)),
            }
        }
        for (face, range) in runs {
            let part = &text[range.clone()];
            let (script, tag) = if face == 1 {
                // One font file covers all of East Asia. The language selects the shapes of the characters.
                let tag = match language {
                    Language::Japanese => "ja",
                    Language::Korean => "ko",
                    _ => "zh-Hans",
                };
                (Script::Han, Tag::parse(tag))
            } else {
                (Script::Latin, Tag::parse("en"))
            };
            let font = self.faces[face].font();
            let mut shaper = self.shape.builder(font).script(script).language(tag).size(size).build();
            shaper.add_str(part);
            shaper.shape_with(|cluster| {
                let source = &part[cluster.source.to_range()];
                let first = glyphs.len();
                let mut x = 0.0;
                for g in cluster.glyphs {
                    glyphs.push(Glyph {
                        face,
                        id: g.id,
                        x: x + g.x,
                        y: -g.y,
                    });
                    x += g.advance;
                }
                clusters.push(Cluster {
                    start: offset + range.start + cluster.source.start as usize,
                    first: source.chars().next().unwrap_or(' '),
                    last: source.chars().next_back().unwrap_or(' '),
                    glyphs: first..glyphs.len(),
                    advance: x,
                });
            });
        }
        (clusters, glyphs)
    }

    /// Draws lines `range` of a layout with their top left corner at `(x, y)`.
    pub fn draw(&mut self, canvas: &mut Canvas, layout: &Layout, range: Range<usize>, x: f32, y: f32, color: Color) {
        for (n, line) in layout.lines[range].iter().enumerate() {
            let base = y + n as f32 * layout.line_height + layout.baseline;
            for g in &line.glyphs {
                let at = ((x + g.x) * STEPS).round() / STEPS;
                let step = at - at.floor();
                let key = (g.face, g.id, (step * STEPS) as u8, layout.size.to_bits());
                let (faces, scale) = (&self.faces, &mut self.scale);
                let picture = self.pictures.entry(key).or_insert_with(|| {
                    let mut scaler = scale
                        .builder(faces[g.face].font())
                        .size(layout.size)
                        .hint(false)
                        .build();
                    let image = Render::new(&[
                        Source::ColorOutline(0),
                        Source::ColorBitmap(StrikeWith::BestFit),
                        Source::Outline,
                    ])
                    .format(Format::Alpha)
                    .offset(Vector::new(step, 0.0))
                    .render(&mut scaler, g.id)?;
                    Some(Picture {
                        left: image.placement.left,
                        top: image.placement.top,
                        width: image.placement.width as usize,
                        color: image.content == Content::Color,
                        data: image.data,
                    })
                });
                if let Some(p) = picture {
                    canvas.picture(
                        p,
                        at.floor() as i32 + p.left,
                        (base + g.y).round() as i32 - p.top,
                        color,
                    );
                }
            }
        }
    }
}

/// How many clusters fit into one line. At least one, so that there is always progress.
fn fit(clusters: &[Cluster], width: f32) -> usize {
    let (mut x, mut good) = (0.0, 0);
    for (i, c) in clusters.iter().enumerate() {
        if i > 0 && can_break(clusters[i - 1].last, c.first) {
            good = i;
        }
        x += c.advance;
        // Spaces may hang over the end of a line.
        if x > width && c.first != ' ' {
            return if good > 0 { good } else { i.max(1) };
        }
    }
    clusters.len()
}

fn line(clusters: &[Cluster], glyphs: &[Glyph], end: usize) -> Line {
    let mut line = Line::default();
    let mut x = 0.0;
    for c in clusters {
        line.stops.push((c.start, x));
        line.glyphs
            .extend(glyphs[c.glyphs.clone()].iter().map(|g| Glyph { x: g.x + x, ..*g }));
        x += c.advance;
        if c.first != ' ' {
            line.width = x;
        }
    }
    line.stops.push((end, x));
    line
}

/// Red, green, blue and opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn with_opacity(self, opacity: f32) -> Self {
        let [r, g, b, a] = self.0;
        Self([r, g, b, (f32::from(a) * opacity).round() as u8])
    }
}

/// Pixels as Wayland wants them: blue, green, red, opacity, with the colors already multiplied by the opacity.
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    /// Drawing stays within these rows, so that text can scroll under an edge.
    pub rows: Range<i32>,
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, [r, g, b, a]: [u32; 4]) {
        if a == 0 || x < 0 || x as usize >= self.width || !self.rows.contains(&y) {
            return;
        }
        let Some(pixel) = self.pixels.get_mut(y as usize * self.width + x as usize) else {
            return;
        };
        let keep = 255 - a;
        let mix = |new: u32, shift: u32| (new * a + (*pixel >> shift & 255) * keep + 127) / 255;
        *pixel = mix(255, 24) << 24 | mix(r, 16) << 16 | mix(g, 8) << 8 | mix(b, 0);
    }

    /// Blends one color over a part of a row that is known to be inside.
    fn fill(&mut self, columns: Range<i32>, row: i32, [r, g, b, a]: [u32; 4]) {
        let start = row as usize * self.width;
        let Some(part) = self
            .pixels
            .get_mut(start + columns.start as usize..start + columns.end as usize)
        else {
            return;
        };
        if a == 255 {
            part.fill(255 << 24 | r << 16 | g << 8 | b);
        } else if a > 0 {
            let keep = 255 - a;
            for pixel in part {
                let mix = |new: u32, shift: u32| (new * a + (*pixel >> shift & 255) * keep + 127) / 255;
                *pixel = mix(255, 24) << 24 | mix(r, 16) << 16 | mix(g, 8) << 8 | mix(b, 0);
            }
        }
    }

    fn picture(&mut self, p: &Picture, left: i32, top: i32, Color([r, g, b, a]): Color) {
        if p.width == 0 {
            return;
        }
        let ink = [r, g, b].map(u32::from);
        for (row, line) in p.data.chunks(p.width * if p.color { 4 } else { 1 }).enumerate() {
            let y = top + row as i32;
            if p.color {
                for (x, c) in line.chunks_exact(4).enumerate() {
                    self.blend(left + x as i32, y, [c[0], c[1], c[2], c[3]].map(u32::from));
                }
            } else {
                for (x, &cover) in line.iter().enumerate() {
                    let opacity = (u32::from(cover) * u32::from(a) + 127) / 255;
                    self.blend(left + x as i32, y, [ink[0], ink[1], ink[2], opacity]);
                }
            }
        }
    }

    /// Draws the lines of an SVG path. `width` is that of the lines, in the units of the path.
    pub fn stroke(&mut self, path: &str, (x, y): (f32, f32), scale: f32, width: f32, color: Color) {
        let mut pen = Stroke::new(width);
        pen.cap(Cap::Round).join(Join::Round);
        let (data, place) = Mask::new(path)
            .style(pen)
            .transform(Some(Transform::scale(scale, scale).then_translate(x, y)))
            .render();
        let lines = Picture {
            left: place.left,
            top: place.top,
            width: place.width as usize,
            color: false,
            data,
        };
        self.picture(&lines, lines.left, lines.top, color);
    }

    /// A rectangle with round corners. `soft` is how far its edge fades out: 1 for a clean edge, more for a shadow.
    pub fn round(&mut self, [x, y, w, h]: [f32; 4], radius: f32, soft: f32, Color([r, g, b, a]): Color) {
        let ink = [r, g, b].map(u32::from);
        let (rows, columns) = (
            (y - soft).floor() as i32..(y + h + soft).ceil() as i32,
            self.width as i32,
        );
        for row in rows.start.max(self.rows.start)..rows.end.min(self.rows.end) {
            let dy = (y + radius - row as f32 - 0.5).max(row as f32 + 0.5 - (y + h - radius));
            let opacity = |dx: f32| {
                let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let cover = (0.5 - distance / soft).clamp(0.0, 1.0);
                let cover = if soft > 1.0 { cover * cover } else { cover };
                (f32::from(a) * cover).round() as u32
            };
            // Only the ends of a row change from pixel to pixel. Everything from `same` on inwards looks alike, and
            // that is nearly all of a panel, so it is worth filling at once.
            let full = radius - soft / 2.0;
            let same = dy.max(full).min(0.0);
            let whole = ((x - soft).floor() as i32).max(0)..((x + w + soft).ceil() as i32).min(columns);
            let left = ((x + radius - same - 0.5).ceil() as i32).clamp(whole.start, whole.end.max(whole.start));
            let right = ((x + w - radius + same - 0.5).floor() as i32 + 1).clamp(left, whole.end.max(left));
            for column in (whole.start..left).chain(right..whole.end) {
                let dx = (x + radius - column as f32 - 0.5).max(column as f32 + 0.5 - (x + w - radius));
                self.blend(column, row, [ink[0], ink[1], ink[2], opacity(dx)]);
            }
            self.fill(left..right, row, [ink[0], ink[1], ink[2], opacity(same)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clusters(text: &str) -> Vec<Cluster> {
        let wide = |c| if is_wide(c) { 2.0 } else { 1.0 };
        text.char_indices()
            .map(|(start, c)| Cluster {
                start,
                first: c,
                last: c,
                glyphs: 0..0,
                advance: wide(c),
            })
            .collect()
    }

    fn broken(text: &str, width: f32) -> Vec<String> {
        let all = clusters(text);
        let (mut from, mut out) = (0, Vec::new());
        while from < all.len() {
            let to = from + fit(&all[from..], width);
            out.push(all[from..to].iter().map(|c| c.first).collect());
            from = to;
        }
        out
    }

    #[test]
    fn lines_break_between_words_and_keep_punctuation_in_place() {
        assert_eq!(broken("one two three", 8.0), ["one two ", "three"]);
        assert_eq!(broken("one two", 3.0), ["one ", "two"]);
        assert_eq!(broken("unbreakable", 4.0), ["unbr", "eaka", "ble"]);
        assert_eq!(broken("你好世界。", 8.0), ["你好世", "界。"]);
        assert_eq!(broken("他说（对）", 6.0), ["他说", "（对）"]);
        assert_eq!(broken("用Steam买", 6.0), ["用", "Steam", "买"]);
        assert_eq!(broken("你", 1.0), ["你"], "one character always fits");
    }

    #[test]
    fn places_and_hits_agree() {
        let text = "ab cd";
        let all = clusters(text);
        let lines = vec![line(&all[..3], &[], 3), line(&all[3..], &[], 5)];
        let layout = Layout {
            lines,
            line_height: 10.0,
            ..Layout::default()
        };
        for (byte, place) in [(0, (0, 0.0)), (2, (0, 2.0)), (3, (1, 0.0)), (5, (1, 2.0))] {
            assert_eq!(layout.place(byte), place);
            assert_eq!(layout.hit(place.1, place.0 as f32 * 10.0 + 5.0), byte);
        }
        assert_eq!(layout.hit(99.0, 99.0), 5);
    }

    #[test]
    fn drawing_mixes_colors_and_stays_inside() {
        let mut pixels = vec![0xff00_0000; 100];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            width: 10,
            rows: 0..10,
        };
        canvas.round([-5.0, -5.0, 30.0, 10.0], 0.0, 1.0, Color([255, 0, 0, 255]));
        canvas.blend(3, 7, [0, 0, 255, 128]);
        canvas.blend(-1, 7, [255; 4]);
        assert_eq!(
            (pixels[0], pixels[49], pixels[50]),
            (0xffff_0000, 0xffff_0000, 0xff00_0000)
        );
        assert_eq!(pixels[73], 0xff00_0080);
    }

    /// The same picture, but every pixel is worked out by itself.
    fn slow_round(canvas: &mut Canvas, [x, y, w, h]: [f32; 4], radius: f32, soft: f32, Color([r, g, b, a]): Color) {
        for row in canvas.rows.clone() {
            for column in 0..canvas.width as i32 {
                let (px, py) = (column as f32 + 0.5, row as f32 + 0.5);
                let (dx, dy) = (
                    (x + radius - px).max(px - (x + w - radius)),
                    (y + radius - py).max(py - (y + h - radius)),
                );
                let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let cover = (0.5 - distance / soft).clamp(0.0, 1.0);
                let cover = if soft > 1.0 { cover * cover } else { cover };
                let opacity = (f32::from(a) * cover).round() as u32;
                canvas.blend(column, row, [r.into(), g.into(), b.into(), opacity]);
            }
        }
    }

    #[test]
    fn filling_at_once_gives_the_same_picture() {
        let size = (97, 61);
        for (area, radius, soft, opacity) in [
            ([20.0, 15.0, 55.0, 30.0], 9.0, 1.0, 255),
            ([20.5, 14.3, 55.2, 30.9], 9.5, 1.0, 102),
            ([24.0, 20.0, 48.0, 22.0], 9.0, 26.0, 150),
            ([30.0, 25.0, 30.0, 8.0], 3.0, 20.0, 150),
            ([-12.0, -5.0, 140.0, 80.0], 9.0, 1.0, 230),
            ([40.3, 10.0, 1.5, 33.0], 0.0, 1.0, 255),
            ([10.0, 30.0, 60.0, 1.0], 0.0, 1.0, 120),
        ] {
            let color = Color([200, 90, 40, opacity]);
            let (mut fast, mut slow) = (vec![0x8010_2030; size.0 * size.1], vec![0x8010_2030; size.0 * size.1]);
            Canvas {
                pixels: &mut fast,
                width: size.0,
                rows: 0..size.1 as i32,
            }
            .round(area, radius, soft, color);
            slow_round(
                &mut Canvas {
                    pixels: &mut slow,
                    width: size.0,
                    rows: 0..size.1 as i32,
                },
                area,
                radius,
                soft,
                color,
            );
            assert!(fast == slow, "{area:?} {radius} {soft}");
        }
    }

    #[test]
    #[ignore = "needs installed fonts"]
    fn chinese_text_gets_mainland_shapes() {
        let mut fonts = Fonts::load().unwrap();
        // The font draws these differently for Korea, Japan and the mainland.
        let layout = fonts.arrange("直骨“”a", 20.0, 1000.0, Language::Chinese);
        let glyphs = &layout.lines[0].glyphs;
        assert_eq!(glyphs.iter().map(|g| g.face).collect::<Vec<_>>(), [1, 1, 1, 1, 0]);
        assert!(layout.width > 60.0);
        let korean = fonts.faces[1].font().charmap().map('直');
        // Only a font that is made for several countries has more than one shape to choose from.
        let collection = swash::FontDataRef::new(&fonts.faces[1].data).is_some_and(|f| f.is_collection());
        assert!(!collection || glyphs[0].id != 0 && (glyphs[0].id != korean || fonts.faces[1].offset == 0));
    }
}
