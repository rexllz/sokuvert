//! Subtitles: a bar at the bottom of the screen with the translation of what the computer plays.
//!
//! The bar is there only while somebody speaks. It never takes the pointer or the keyboard.

use super::*;
use crate::listen::Listener;
use sokuvert_speech::Said;
use std::collections::VecDeque;

/// The text is a little larger than in the panel, at most this wide and this many lines high.
const LARGER: f32 = 1.35;
const WIDEST: f32 = 900.0;
const LINES: usize = 4;
/// Distance to the bottom of the screen.
const BOTTOM: f32 = 48.0;
/// How long a text stays when nothing new is said.
const STAY: Duration = Duration::from_secs(5);
/// The sentence that is still spoken is translated again at most this often.
const AGAIN: Duration = Duration::from_millis(600);
/// The same for the large model, which needs all of the processor for a third of a second.
const AGAIN_LARGE: Duration = Duration::from_millis(1500);
/// More sentences than this cannot be read any more once they are late.
const LATE: usize = 3;

struct Bar {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    port: WpViewport,
    scaling: Option<WpFractionalScaleV1>,
    size: Option<(f32, f32)>,
    scale: f32,
    waiting: bool,
}

/// A question to the translator.
struct Asked {
    id: u64,
    said: Said,
    ended: bool,
}

pub struct Captions {
    listener: Listener,
    /// Sentences that are over and not translated yet.
    ended: VecDeque<Said>,
    /// The sentence that is still spoken.
    open: Said,
    asked: Option<Asked>,
    asked_at: Option<Instant>,
    /// Somebody speaks another language, so the small model is not needed.
    other: bool,
    /// Translation of the last sentence, and of the current one together with its text.
    past: String,
    live: String,
    live_of: Said,
    note: Option<String>,
    failed: bool,
    greeting: Option<String>,
    changed: Instant,
    dirty: bool,
    bar: Option<Bar>,
}

/// One word is not worth a translation that changes with the next one.
fn is_worth_it(open: &str) -> bool {
    open.contains(' ') || open.chars().filter(|c| !c.is_ascii()).count() >= 3
}

impl Captions {
    fn new(listener: Listener, greeting: String) -> Self {
        Self {
            listener,
            ended: VecDeque::new(),
            open: Said::default(),
            asked: None,
            asked_at: None,
            other: false,
            past: String::new(),
            live: String::new(),
            live_of: Said::default(),
            note: None,
            failed: false,
            greeting: Some(greeting),
            changed: Instant::now(),
            dirty: false,
            bar: None,
        }
    }

    pub fn bell(&self) -> rustix::fd::BorrowedFd<'_> {
        self.listener.bell()
    }

    fn change(&mut self) {
        self.changed = Instant::now();
        self.dirty = true;
    }

    fn fail(&mut self, error: String) {
        self.note = Some(error);
        self.failed = true;
        self.change();
    }

    fn heard(&mut self) {
        let news = self.listener.news();
        if let Some(error) = news.error {
            return self.fail(error);
        }
        if news.ready
            && let Some(greeting) = self.greeting.take()
        {
            self.note = Some(greeting);
            self.change();
        }
        self.ended.extend(news.ended);
        while self.ended.len() > LATE {
            self.ended.pop_front();
        }
        self.open = news.open;
    }

    /// The sentence is over, so its translation moves up and makes room for the next one.
    fn settle(&mut self, translation: String) {
        self.past = translation;
        self.live.clear();
        self.live_of = Said::default();
        self.note = None;
        self.change();
    }

    /// Something else needed the translator, so the question has to be asked again.
    pub fn interrupt(&mut self) {
        if let Some(asked) = self.asked.take().filter(|a| a.ended) {
            self.ended.push_front(asked.said);
        }
    }

    /// Takes an answer of the translator. False if it was for the panel.
    pub fn answered(&mut self, answer: &Answer) -> bool {
        if self.asked.as_ref().is_none_or(|a| a.id != answer.id) {
            return false;
        }
        if answer.done
            && let Some(asked) = self.asked.take()
        {
            match &answer.error {
                Some(error) => self.fail(error.clone()),
                None if asked.ended => self.settle(answer.text.clone()),
                None => {
                    self.live.clone_from(&answer.text);
                    self.live_of = asked.said;
                    self.note = None;
                    self.change();
                }
            }
        }
        true
    }

    /// Asks for the next translation. Returns when to try again.
    fn ask(&mut self, worker: &Worker, config: &Config) -> Option<Instant> {
        let other = self.open.language.is_some();
        if other && !self.other {
            worker.keep_small(false);
        }
        if !self.open.text.is_empty() {
            self.other = other;
        }
        let ask = |said: &Said| {
            let route = config.route_speech(&said.text, said.language.as_deref());
            worker.ask(said.text.clone(), route)
        };
        while self.asked.is_none()
            && let Some(said) = self.ended.pop_front()
        {
            if said == self.live_of {
                let same = std::mem::take(&mut self.live);
                self.settle(same);
                continue;
            }
            let id = ask(&said);
            self.asked = Some(Asked { id, said, ended: true });
        }
        if self.asked.is_some() || self.open == self.live_of || !is_worth_it(&self.open.text) {
            return None;
        }
        let again = if other { AGAIN_LARGE } else { AGAIN };
        let next = self.asked_at.map(|t| t + again).filter(|&t| t > Instant::now());
        if next.is_none() {
            let said = self.open.clone();
            self.asked_at = Some(Instant::now());
            self.asked = Some(Asked {
                id: ask(&said),
                said,
                ended: false,
            });
        }
        next
    }

    fn hide(&mut self) {
        self.past.clear();
        self.live.clear();
        self.note = None;
        self.dirty = false;
        if let Some(bar) = self.bar.take() {
            bar.port.destroy();
            if let Some(s) = bar.scaling {
                s.destroy();
            }
            bar.layer.destroy();
            bar.surface.destroy();
        }
    }

    pub fn configured(&mut self, layer: &ZwlrLayerSurfaceV1, size: (u32, u32)) {
        if let Some(bar) = self.bar.as_mut().filter(|b| b.layer == *layer) {
            bar.size = Some((size.0 as f32, size.1 as f32));
            self.dirty = true;
        }
    }

    pub fn closed(&mut self, layer: &ZwlrLayerSurfaceV1) {
        if self.bar.as_ref().is_some_and(|b| b.layer == *layer) {
            self.hide();
        }
    }

    pub fn scaled(&mut self, scaling: &WpFractionalScaleV1, scale: f32) {
        if let Some(bar) = self.bar.as_mut().filter(|b| b.scaling.as_ref() == Some(scaling)) {
            bar.scale = scale;
            self.dirty = true;
        }
    }

    pub fn scaled_whole(&mut self, surface: &WlSurface, scale: f32) {
        if let Some(bar) = self
            .bar
            .as_mut()
            .filter(|b| b.scaling.is_none() && b.surface == *surface)
        {
            bar.scale = scale;
            self.dirty = true;
        }
    }

    pub fn drawn(&mut self, surface: &ObjectId) {
        if let Some(bar) = self.bar.as_mut().filter(|b| b.surface.id() == *surface) {
            bar.waiting = false;
        }
    }
}

impl App {
    /// Starts the subtitles, or ends them.
    pub fn toggle_captions(&mut self) {
        if let Some(mut captions) = self.captions.take() {
            captions.hide();
            if captions.asked.is_some() {
                self.worker.cancel();
            }
            if captions.other {
                self.worker.keep_small(true);
            }
            self.used = Instant::now();
            return;
        }
        self.resting = false;
        let mistake = self.reload().err();
        ask_theme(&self.dark);
        let config = &self.config;
        let codes = config.spoken();
        let ready = !codes.is_empty() && config.other_speech.exists() && config.large_model.exists();
        let mut greeting = String::from("Subtitles are on. The same shortcut ends them.");
        if !ready && !codes.is_empty() {
            greeting += &format!(
                "\nFor more than Chinese and English, run: sokuvert setup {}",
                codes.join(" ")
            );
        }
        let other = ready.then(|| (config.other_speech.clone(), codes));
        match Listener::start(config.speech.clone(), other, config.listen_to.clone()) {
            Ok(listener) => {
                let captions = self.captions.insert(Captions::new(listener, greeting));
                if let Some(mistake) = mistake {
                    captions.fail(mistake.to_string());
                }
            }
            Err(e) => eprintln!("sokuvert: {e}"),
        }
    }

    pub fn heard(&mut self) {
        if let Some(c) = self.captions.as_mut().filter(|c| !c.failed) {
            c.heard();
        }
    }

    /// Does what is due for the subtitles, and returns when to look again.
    pub fn tick_captions(&mut self) -> Res<Option<Instant>> {
        // The panel goes first. It was asked for by hand.
        let busy = self.view.as_ref().is_some_and(|v| v.asked != 0 && !v.answer.done);
        let Some(c) = &mut self.captions else { return Ok(None) };
        let mut next = None;
        if !busy && !c.failed {
            next = c.ask(&self.worker, &self.config);
        }
        if c.note.is_none() && c.past.is_empty() && c.live.is_empty() {
            return Ok(next);
        }
        let end = c.changed + STAY;
        if Instant::now() >= end {
            if c.failed {
                self.toggle_captions();
            } else {
                c.hide();
            }
            return Ok(next);
        }
        if c.dirty {
            let height = self.config.font_size * LARGER * 1.5 * LINES as f32 + 2.0 * PADDING + SHADOW + BOTTOM;
            match c.bar.as_ref().map(|b| b.size.is_some() && !b.waiting) {
                None => {
                    let bar = self.open_bar(height.ceil() as u32);
                    if let Some(c) = &mut self.captions {
                        c.bar = Some(bar);
                    }
                }
                Some(true) => self.draw_bar()?,
                Some(false) => {}
            }
        }
        Ok(next.into_iter().chain([end]).min())
    }

    fn open_bar(&self, height: u32) -> Bar {
        let qh = &self.handle;
        let surface = self.compositor.create_surface(qh, ());
        let layer = self
            .layers
            .get_layer_surface(&surface, None, Layer::Overlay, "sokuvert-captions".into(), qh, ());
        layer.set_anchor(Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_size(0, height);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let nothing = self.compositor.create_region(qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        surface.commit();
        Bar {
            port: self.viewporter.get_viewport(&surface, qh, ()),
            scaling: self.scales.as_ref().map(|s| s.get_fractional_scale(&surface, qh, ())),
            surface,
            layer,
            size: None,
            scale: 1.0,
            waiting: false,
        }
    }

    fn draw_bar(&mut self) -> Res<()> {
        let colors = self.config.colors(self.dark.load(SeqCst));
        let Some(c) = &mut self.captions else { return Ok(()) };
        let Some(bar) = &mut c.bar else { return Ok(()) };
        let Some((screen, height)) = bar.size else {
            return Ok(());
        };
        let scale = bar.scale;
        let (text, color) = match &c.note {
            Some(note) => (note.clone(), colors.muted),
            None if c.past.is_empty() || c.live.is_empty() => ([c.past.as_str(), &c.live].concat(), colors.text),
            None => (format!("{}\n{}", c.past, c.live), colors.text),
        };
        let most = WIDEST.min(screen * 0.8);
        // The marks look right for the language that is shown, which is the other one than what is spoken.
        let language = match Language::of(&text, &[]) {
            Source::Known(l) => l,
            Source::Other => Language::English,
        };
        let size = (self.config.font_size * LARGER).round();
        let layout = self.fonts.arrange(&text, size * scale, most * scale, language);
        let lines = layout.lines.len().saturating_sub(LINES)..layout.lines.len();
        let widest = layout.lines[lines.clone()].iter().map(|l| l.width).fold(0.0, f32::max) / scale;
        let (w, h) = (
            widest.ceil() + 2.0 * PADDING,
            lines.len() as f32 * layout.line_height / scale + PADDING,
        );
        let (x, y) = (((screen - w) / 2.0).round(), (height - BOTTOM - h).round());

        let pixels = ((screen * scale).round() as usize, (height * scale).round() as usize);
        let frame = free_frame(&mut self.frames, &self.shm, &self.handle, pixels)?;
        let mut canvas = Canvas {
            pixels: frame.pixels(),
            width: pixels.0,
            rows: 0..pixels.1 as i32,
        };
        canvas.pixels.fill(0);
        paint_panel(&mut canvas, &colors, scale, [x, y, w, h]);
        for (n, line) in lines.enumerate() {
            let left = (x + w / 2.0) * scale - layout.lines[line].width / 2.0;
            let top = (y + PADDING / 2.0) * scale + n as f32 * layout.line_height;
            self.fonts
                .draw(&mut canvas, &layout, line..line + 1, left.round(), top, color);
        }
        frame.busy.store(true, SeqCst);
        bar.surface.attach(Some(&frame.buffer), 0, 0);
        bar.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        bar.port.set_destination(screen as i32, height as i32);
        bar.surface.frame(&self.handle, bar.surface.id());
        bar.surface.commit();
        bar.waiting = true;
        c.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_beginnings_wait() {
        assert!(!is_worth_it("So") && !is_worth_it("我") && !is_worth_it(""));
        assert!(is_worth_it("So what") && is_worth_it("我知道"));
    }
}
