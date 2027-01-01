//! A small icon next to the pointer after text in another language was selected. A click on it translates the text.
//!
//! Wayland tells a program where the pointer is only while it is above a surface of that program. So an invisible one
//! covers the screen for a moment, and becomes as small as the icon once the pointer is known.

use super::*;

/// Side of the icon, the room around it for its shadow, and its distance to the pointer, in logical pixels. It is
/// never below the pointer, where the next click of a triple click would hit it.
const SIDE: f32 = 32.0;
const ROOM: f32 = 8.0;
const BESIDE: f32 = 12.0;
const WHOLE: f32 = SIDE + 2.0 * ROOM;
/// A selection that changed less than this long ago may still grow.
const CALM: Duration = Duration::from_millis(250);
/// The longest wait for a program to hand over its text. Without it there is just no icon.
const BRIEF: Duration = Duration::from_millis(200);
/// While a button is held, the pointer belongs to the program below. So the cover goes away soon, because it would be
/// in the way of menus, and comes back a little later.
const COVERED: Duration = Duration::from_millis(120);
const PAUSE: Duration = Duration::from_millis(300);
const TRIES: u32 = 10;
/// Password managers mark what they hand out with this type.
const SECRET: &str = "x-kde-passwordManagerHint";
/// The character 文 and the letter A, in a square of 24.
const SIGN: &str = "M3 6.2H14 M8.5 3.2V6.2 M11.9 6.2C11 10.2 8 13.4 3.6 15.4 M5.4 9C6.5 11.3 8.4 13.2 10.8 14.5 \
                    M11.6 21L16.2 10.4L20.8 21 M13.1 17.5H19.3";

struct Icon {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    port: WpViewport,
    scaling: Option<WpFractionalScaleV1>,
    scale: f32,
    screen: Option<(f32, f32)>,
    /// Whether the pointer was found, and whether the surface has the size of the icon since then.
    placed: bool,
    small: bool,
    dirty: bool,
    /// Where the pointer is on the icon.
    pointer: Option<(f32, f32)>,
    pressed: bool,
    until: Instant,
}

/// Waits for text to be selected.
#[derive(Default)]
pub struct Watch {
    /// When to look at the selection, and how often the pointer was not found.
    due: Option<Instant>,
    tries: u32,
    icon: Option<Icon>,
}

/// Whether the reader may need a translation of this.
fn is_foreign(text: &str, config: &Config) -> bool {
    let text = text.trim();
    let letters = text.chars().filter(|c| c.is_alphabetic());
    if letters.clone().count() < 2 && letters.clone().all(|c| c.is_ascii()) {
        return false;
    }
    // One word with other signs inside is an address, a path, a number or a name from a program.
    let inside = text.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let plain = |c: char| c.is_ascii_alphabetic() || matches!(c, '-' | '\'');
    if text.is_ascii() && !text.contains(char::is_whitespace) && !inside.chars().all(plain) {
        return false;
    }
    // As strict as for typed text, because an icon next to the own language disturbs more than a missing one.
    config.target(text, Origin::Field) == config.into[0]
}

/// Left and top edge of the icon next to the pointer. It is above on the right, because menus open below, unless there
/// is no room.
fn beside((x, y): (f32, f32), width: f32) -> (f32, f32) {
    let (before, after) = (|at: f32| at - BESIDE - SIDE, |at: f32| at + BESIDE);
    let left = if after(x) + SIDE <= width { after(x) } else { before(x) };
    let top = if before(y) >= 0.0 { before(y) } else { after(y) };
    (left.round(), top.round())
}

impl Icon {
    fn is_hit(&self) -> bool {
        self.pointer.is_some_and(|at| inside([ROOM, ROOM, SIDE, SIDE], at))
    }
}

impl App {
    /// Whether the icon is wanted, and this desktop can show it.
    pub fn watches(&self) -> bool {
        self.config.icon && self.layers.is_some() && self.clipboards.see_all()
    }

    /// Other text was selected, or none any more.
    pub fn selected(&mut self) {
        self.hide_icon();
        if self.watches() && self.primary.is_some() {
            self.watch.due = Some(Instant::now() + CALM);
        }
    }

    pub fn hide_icon(&mut self) {
        (self.watch.due, self.watch.tries) = (None, 0);
        self.uncover();
    }

    fn uncover(&mut self) {
        let Some(icon) = self.watch.icon.take() else { return };
        icon.port.destroy();
        if let Some(s) = icon.scaling {
            s.destroy();
        }
        icon.layer.destroy();
        icon.surface.destroy();
    }

    fn is_wanted(&self) -> bool {
        let types = self.primary.as_ref().and_then(|p| self.offers.get(&p.id()));
        types.is_some_and(|t| t.iter().all(|t| t != SECRET))
            && self
                .read(self.primary.clone(), BRIEF)
                .is_ok_and(|text| is_foreign(&text, &self.config))
    }

    /// Returns when to look again.
    pub fn tick_icon(&mut self, now: Instant) -> Res<Option<Instant>> {
        if let Some(v) = &self.view {
            if v.until.is_none() {
                self.hide_icon();
            }
            return Ok(None); // After a farewell, this is asked again.
        }
        if self.watch.due.is_some_and(|due| now >= due) {
            self.watch.due = None;
            if self.watch.tries > 0 || self.is_wanted() {
                self.cover();
            }
        }
        if let Some(icon) = &self.watch.icon {
            if icon.small && icon.dirty {
                self.draw_icon()?;
            } else if now >= icon.until && icon.pointer.is_none() {
                let again = !icon.placed && self.watch.tries + 1 < TRIES;
                self.uncover();
                self.watch.tries += 1;
                self.watch.due = again.then_some(now + PAUSE);
            }
        }
        let gone = self.watch.icon.as_ref().filter(|i| i.pointer.is_none());
        Ok(gone.map(|i| i.until).into_iter().chain(self.watch.due).min())
    }

    /// Covers the screen to find the pointer.
    fn cover(&mut self) {
        let qh = &self.handle;
        let Some(layers) = &self.layers else { return };
        let surface = self.compositor.create_surface(qh, ());
        let layer = layers.get_layer_surface(&surface, None, Layer::Overlay, "sokuvert-icon".into(), qh, ());
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        surface.commit();
        self.watch.icon = Some(Icon {
            port: self.viewporter.get_viewport(&surface, qh, ()),
            scaling: self.scales.as_ref().map(|s| s.get_fractional_scale(&surface, qh, ())),
            surface,
            layer,
            scale: 1.0,
            screen: None,
            placed: false,
            small: false,
            dirty: false,
            pointer: None,
            pressed: false,
            until: Instant::now() + PATIENCE,
        });
    }

    /// The desktop says how large the surface is. False if it is not that of the icon.
    pub fn icon_sized(&mut self, layer: &ZwlrLayerSurfaceV1, serial: u32, size: (u32, u32)) -> bool {
        let Some(icon) = self.watch.icon.as_mut().filter(|i| i.layer == *layer) else {
            return false;
        };
        layer.ack_configure(serial);
        let (width, height) = (size.0 as f32, size.1 as f32);
        if !icon.placed {
            icon.screen = Some((width, height));
            icon.until = Instant::now() + COVERED;
            icon.surface.attach(Some(&self.blank.buffer), 0, 0);
            icon.port.set_destination(size.0 as i32, size.1 as i32);
            icon.surface.commit();
        } else if (width, height) == (WHOLE, WHOLE) {
            (icon.small, icon.dirty) = (true, true);
        }
        true
    }

    pub fn icon_closed(&mut self, layer: &ZwlrLayerSurfaceV1) {
        if self.watch.icon.as_ref().is_some_and(|i| i.layer == *layer) {
            self.hide_icon();
        }
    }

    /// Another scale for the surface of the icon. False if it is not that.
    pub fn icon_scaled(&mut self, of: impl Fn(&WlSurface, Option<&WpFractionalScaleV1>) -> bool, scale: f32) -> bool {
        let icon = self.watch.icon.as_mut();
        let Some(icon) = icon.filter(|i| of(&i.surface, i.scaling.as_ref())) else {
            return false;
        };
        (icon.scale, icon.dirty) = (scale, true);
        true
    }

    /// The pointer came to a surface. False if it is not that of the icon.
    pub fn icon_entered(&mut self, surface: &WlSurface, at: (f32, f32), serial: u32) -> bool {
        let Some(icon) = self.watch.icon.as_mut().filter(|i| i.surface == *surface) else {
            return false;
        };
        if icon.small {
            (icon.pointer, icon.dirty) = (Some(at), true);
            if let Some((_, Some(shape))) = &self.pointer {
                shape.set_shape(serial, Shape::Pointer);
            }
            // By the time of the click, the model is there.
            self.used = Instant::now();
            if std::mem::take(&mut self.resting) {
                self.worker.wake();
            }
        } else if let (false, Some(screen)) = (icon.placed, icon.screen) {
            let (left, top) = beside(at, screen.0);
            icon.layer.set_anchor(Anchor::Top | Anchor::Left);
            icon.layer.set_size(WHOLE as u32, WHOLE as u32);
            icon.layer.set_margin((top - ROOM) as i32, 0, 0, (left - ROOM) as i32);
            let nothing = self.compositor.create_region(&self.handle, ());
            icon.surface.set_input_region(Some(&nothing));
            nothing.destroy();
            icon.surface.commit();
            (icon.placed, icon.until) = (true, Instant::now() + self.config.icon_hide);
        }
        true
    }

    pub fn icon_left(&mut self, surface: &WlSurface) {
        if let Some(icon) = self.watch.icon.as_mut().filter(|i| i.surface == *surface && i.small) {
            (icon.pointer, icon.pressed, icon.dirty) = (None, false, true);
            icon.until = Instant::now() + self.config.icon_hide;
        }
    }

    /// The pointer moved. False if it is not on the icon.
    pub fn icon_pointed(&mut self, at: (f32, f32)) -> bool {
        let icon = self.watch.icon.as_mut().and_then(|i| i.pointer.as_mut());
        icon.map(|p| *p = at).is_some()
    }

    /// A button, which is the left one or another. False if the pointer is not on the icon.
    pub fn icon_pressed(&mut self, left: bool, down: bool) -> bool {
        let Some(icon) = self.watch.icon.as_mut().filter(|i| i.pointer.is_some()) else {
            return false;
        };
        if down {
            icon.pressed = true;
        } else if std::mem::take(&mut icon.pressed) && icon.is_hit() {
            self.hide_icon();
            if left {
                self.open(false);
            }
        }
        true
    }

    fn draw_icon(&mut self) -> Res<()> {
        let colors = self.config.colors(self.dark.load(SeqCst));
        let Some(icon) = &mut self.watch.icon else {
            return Ok(());
        };
        let scale = icon.scale;
        let side = (WHOLE * scale).ceil() as usize;
        let frame = free_frame(&mut self.frames, &self.shm, &self.handle, (side, side))?;
        let mut canvas = Canvas {
            pixels: frame.pixels(),
            width: side,
            rows: 0..side as i32,
        };
        canvas.pixels.fill(0);
        let area = |by: f32| [ROOM - by, ROOM - by, SIDE + 2.0 * by, SIDE + 2.0 * by].map(|n| n * scale);
        let radius = 9.0;
        let shade = [ROOM, ROOM + 2.0, SIDE, SIDE].map(|n| n * scale);
        canvas.round(shade, radius * scale, 6.0 * scale, Color([0, 0, 0, 130]));
        canvas.round(area(1.0), (radius + 1.0) * scale, 1.0, colors.muted.with_opacity(0.4));
        canvas.round(area(0.0), radius * scale, 1.0, colors.background);
        if icon.pointer.is_some() {
            canvas.round(area(0.0), radius * scale, 1.0, colors.accent.with_opacity(0.18));
        }
        let start = (ROOM + (SIDE - 24.0) / 2.0) * scale;
        canvas.stroke(SIGN, (start, start), scale, 1.7, colors.accent);

        let nothing = self.compositor.create_region(&self.handle, ());
        nothing.add(ROOM as i32, ROOM as i32, SIDE as i32, SIDE as i32);
        icon.surface.set_input_region(Some(&nothing));
        nothing.destroy();
        frame.busy.store(true, SeqCst);
        icon.surface.attach(Some(&frame.buffer), 0, 0);
        icon.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        icon.port.set_destination(WHOLE as i32, WHOLE as i32);
        icon.surface.commit();
        icon.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appears_for_other_languages_only() {
        let mut c = Config::standard().unwrap();
        c.into = [Language::Chinese, Language::English];
        for text in [
            "Where is this shop?",
            "shop",
            " don't ",
            "well-known.",
            "この店はどこですか",
            "猫だ",
            "ร้านนี้อยู่ที่ไหน",
            "See https://example.org for more",
        ] {
            assert!(is_foreign(text, &c), "{text}");
        }
        for text in [
            "",
            " \n",
            "这家店在哪里？",
            "我喜欢用 Rust 写程序",
            "42",
            "3.14 + 2",
            "a",
            "https://example.org/a",
            "~/repos/notes",
            "someone@example.org",
            "set_input_region",
            "c0ffee12",
        ] {
            assert!(!is_foreign(text, &c), "{text}");
        }
        c.into = [Language::English, Language::Chinese];
        assert!(is_foreign("猫", &c) && is_foreign("Wo ist der nächste Bahnhof?", &c));
        assert!(!is_foreign("Where is this shop?", &c) && !is_foreign("shop", &c));
    }

    #[test]
    fn stays_on_the_screen_and_away_from_the_pointer() {
        let screen = (1000.0, 600.0);
        for at in [(0.0, 0.0), (500.0, 300.0), (999.0, 599.0), (999.0, 0.0), (960.0, 560.0)] {
            let (left, top) = beside(at, screen.0);
            assert!(
                left >= 0.0 && top >= 0.0 && left + SIDE <= screen.0 && top + SIDE <= screen.1,
                "{at:?}"
            );
            assert!(!inside([left - 8.0, top - 8.0, SIDE + 16.0, SIDE + 16.0], at), "{at:?}");
        }
    }
}
