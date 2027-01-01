//! What the desktop reports, translated into calls on `App`.

use super::*;
use rustix::fd::OwnedFd;
use std::io::Write;
use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_callback::WlCallback, wl_keyboard, wl_pointer, wl_registry, wl_seat,
    wl_shm_pool::WlShmPool, wl_surface,
};
use wayland_client::{Dispatch, WEnum, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as device, ext_data_control_offer_v1 as offer, ext_data_control_source_v1 as source,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1 as fractional;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3 as input;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1 as layer;
use xkbcommon::xkb;
use xkbcommon::xkb::Keysym;

const LEFT_BUTTON: u32 = 0x110;
/// Logical pixels for one step of a mouse wheel that reports no distance itself.
const WHEEL: f32 = 3.0;

/// The keyboard: its layout, what is held down, and the key that repeats.
#[derive(Default)]
pub struct Keys {
    state: Option<(xkb::Keymap, xkb::State)>,
    /// Repeats per second and milliseconds before the first.
    pace: (i32, i32),
    repeating: Option<(u32, Instant)>,
}

impl Keys {
    pub fn next(&self) -> Option<Instant> {
        self.repeating.map(|r| r.1)
    }

    pub fn release(&mut self) {
        self.repeating = None;
    }

    fn load(&mut self, fd: OwnedFd, size: usize) -> Option<()> {
        // SAFETY: a private copy of the layout, as the protocol asks for. The compositor does not change it.
        let map = unsafe {
            memmap2::MmapOptions::new()
                .len(size)
                .map_copy_read_only(&std::fs::File::from(fd))
                .ok()?
        };
        let text = String::from_utf8(map.split(|&b| b == 0).next()?.to_vec()).ok()?;
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let (format, flags) = (xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(&context, text, format, flags)?;
        let state = xkb::State::new(&keymap);
        self.state = Some((keymap, state));
        Some(())
    }
}

/// The text input protocol sends changes in parts, which count together once it says `done`.
#[derive(Default)]
struct Pending {
    composing: String,
    commit: String,
    erase: (usize, usize),
}

thread_local! {
    static PENDING: std::cell::RefCell<Pending> = std::cell::RefCell::default();
}

impl App {
    /// Presses the held key again if it is time.
    pub fn repeat(&mut self) {
        let Some((key, at)) = self.keys.repeating else { return };
        let now = Instant::now();
        if now >= at {
            let pause = Duration::from_millis(1000 / self.keys.pace.0.max(1) as u64);
            self.keys.repeating = Some((key, now + pause));
            self.key(key);
        }
    }

    fn key(&mut self, key: u32) {
        let Some((_, state)) = &self.keys.state else { return };
        let code = xkb::Keycode::new(key + 8);
        let (symbol, text) = (state.key_get_one_sym(code), state.key_get_utf8(code));
        let held = |name: &str| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let (control, shift, alt) = (
            held(xkb::MOD_NAME_CTRL),
            held(xkb::MOD_NAME_SHIFT),
            held(xkb::MOD_NAME_ALT),
        );
        let Some(v) = self.view.as_mut().filter(|v| v.until.is_none()) else {
            return;
        };
        let enter = matches!(symbol, Keysym::Return | Keysym::KP_Enter);
        if symbol.is_modifier_key() {
            return;
        }
        if symbol == Keysym::Escape {
            return self.close();
        }
        if control && matches!(symbol, Keysym::c | Keysym::C) || enter && !shift {
            return self.copy();
        }
        let page = v.screen.map_or(0.0, |s| s.1 * TALLEST * 0.8);
        match symbol {
            Keysym::Page_Down => return self.scrolled(page),
            Keysym::Page_Up => return self.scrolled(-page),
            _ => {}
        }
        if !v.typing {
            // Nothing else has a meaning here. Whoever types has moved on.
            return match symbol {
                Keysym::Down => self.scrolled(40.0),
                Keysym::Up => self.scrolled(-40.0),
                _ => self.close(),
            };
        }
        let by = |one, word| if control { word } else { one };
        match symbol {
            Keysym::Left => v.field.go(by(Move::Left, Move::WordLeft)),
            Keysym::Right => v.field.go(by(Move::Right, Move::WordRight)),
            Keysym::Home => v.field.go(Move::LineStart),
            Keysym::End => v.field.go(Move::LineEnd),
            Keysym::BackSpace => v.field.erase(by(Move::Left, Move::WordLeft)),
            Keysym::Delete => v.field.erase(by(Move::Right, Move::WordRight)),
            Keysym::u | Keysym::U if control => v.field = Field::default(),
            Keysym::v | Keysym::V if control => return self.paste(),
            _ if enter => v.field.insert("\n"),
            _ if !control && !alt && !text.is_empty() => v.field.insert(&text),
            _ => return,
        }
        self.typed();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for App {
    fn event(app: &mut Self, seat: &WlSeat, event: wl_seat::Event, (): &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        if has.contains(wl_seat::Capability::Pointer) && app.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            let shape = app.shapes.as_ref().map(|s| s.get_pointer(&pointer, qh, ()));
            app.pointer = Some((pointer, shape));
        } else if !has.contains(wl_seat::Capability::Pointer)
            && let Some((pointer, shape)) = app.pointer.take()
        {
            if let Some(shape) = shape {
                shape.destroy();
            }
            pointer.release();
        }
        if has.contains(wl_seat::Capability::Keyboard) && app.keyboard.is_none() {
            app.keyboard = Some(seat.get_keyboard(qh, ()));
        } else if !has.contains(wl_seat::Capability::Keyboard)
            && let Some(keyboard) = app.keyboard.take()
        {
            keyboard.release();
            app.keys.release();
        }
    }
}

impl Dispatch<WlPointer, ()> for App {
    fn event(app: &mut Self, _: &WlPointer, event: wl_pointer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_pointer::{Axis, ButtonState, Event};
        match event {
            Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                app.pointed((surface_x as f32, surface_y as f32));
                if let Some((_, Some(shape))) = &app.pointer {
                    shape.set_shape(serial, Shape::Default);
                }
            }
            Event::Motion {
                surface_x, surface_y, ..
            } => app.pointed((surface_x as f32, surface_y as f32)),
            Event::Button {
                button,
                state: WEnum::Value(state),
                ..
            } => {
                let down = state == ButtonState::Pressed;
                if button == LEFT_BUTTON {
                    app.pressed(down);
                } else if !down {
                    app.close();
                }
            }
            Event::Axis {
                axis: WEnum::Value(Axis::VerticalScroll),
                value,
                ..
            } => app.scrolled(value as f32 * WHEEL),
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_keyboard::{Event, KeyState, KeymapFormat};
        match event {
            Event::Keymap {
                format: WEnum::Value(KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                app.keys.load(fd, size as usize);
            }
            Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some((_, state)) = &mut app.keys.state {
                    state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            Event::RepeatInfo { rate, delay } => app.keys.pace = (rate, delay),
            Event::Key {
                key,
                state: WEnum::Value(KeyState::Pressed),
                ..
            } => {
                let repeats = app
                    .keys
                    .state
                    .as_ref()
                    .is_some_and(|(k, _)| k.key_repeats(xkb::Keycode::new(key + 8)));
                if repeats && app.keys.pace.0 > 0 {
                    let wait = Duration::from_millis(app.keys.pace.1.max(0) as u64);
                    app.keys.repeating = Some((key, Instant::now() + wait));
                }
                app.key(key);
            }
            Event::Key { key, .. } if app.keys.repeating.is_some_and(|r| r.0 == key) => app.keys.release(),
            Event::Leave { .. } => app.keys.release(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(app: &mut Self, ti: &ZwpTextInputV3, event: input::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        use input::Event;
        match event {
            Event::Enter { .. } if app.view.as_ref().is_some_and(|v| v.typing) => {
                ti.enable();
                ti.set_content_type(input::ContentHint::None, input::ContentPurpose::Normal);
                ti.commit();
            }
            Event::Leave { .. } => {
                ti.disable();
                ti.commit();
                PENDING.take();
            }
            Event::PreeditString { text, .. } => PENDING.with_borrow_mut(|p| p.composing = text.unwrap_or_default()),
            Event::CommitString { text } => PENDING.with_borrow_mut(|p| p.commit = text.unwrap_or_default()),
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                PENDING.with_borrow_mut(|p| p.erase = (before_length as usize, after_length as usize));
            }
            Event::Done { .. } => {
                let p = PENDING.take();
                if let Some(v) = app.view.as_mut().filter(|v| v.typing && v.until.is_none()) {
                    if p.erase != (0, 0) {
                        v.field.erase_around(p.erase.0, p.erase.1);
                    }
                    v.field.insert(&p.commit);
                    v.dirty |= v.field.composing != p.composing;
                    v.field.composing = p.composing;
                    app.typed();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for App {
    fn event(
        app: &mut Self,
        surface: &ZwlrLayerSurfaceV1,
        event: layer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(v) = app.view.as_mut().filter(|v| v.layer == *surface) else {
            if let Some(c) = &mut app.captions {
                match event {
                    layer::Event::Configure { serial, width, height } => {
                        surface.ack_configure(serial);
                        c.configured(surface, (width, height));
                    }
                    layer::Event::Closed => c.closed(surface),
                    _ => {}
                }
            }
            return;
        };
        match event {
            layer::Event::Configure { serial, width, height } => {
                surface.ack_configure(serial);
                if width > 0 && height > 0 {
                    v.screen = Some((width as f32, height as f32));
                    v.cover.attach(Some(&app.blank.buffer), 0, 0);
                    v.cover_port.set_destination(width as i32, height as i32);
                    v.cover.commit();
                    v.dirty = true;
                }
            }
            layer::Event::Closed => app.close(),
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        app: &mut Self,
        scaling: &WpFractionalScaleV1,
        event: fractional::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let fractional::Event::PreferredScale { scale } = event else {
            return;
        };
        let scale = scale as f32 / 120.0;
        if let Some(v) = app.view.as_mut().filter(|v| v.scaling.as_ref() == Some(scaling)) {
            v.scale = scale;
            v.dirty = true;
        } else if let Some(c) = &mut app.captions {
            c.scaled(scaling, scale);
        }
    }
}

impl Dispatch<WlSurface, ()> for App {
    fn event(
        app: &mut Self,
        surface: &WlSurface,
        event: wl_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Only for desktops that do not report fractional scales.
        let wl_surface::Event::PreferredBufferScale { factor } = event else {
            return;
        };
        let scale = factor.max(1) as f32;
        if let Some(v) = app.view.as_mut().filter(|v| v.scaling.is_none() && v.cover == *surface) {
            v.scale = scale;
            v.dirty = true;
        } else if let Some(c) = &mut app.captions {
            c.scaled_whole(surface, scale);
        }
    }
}

impl Dispatch<WlCallback, ObjectId> for App {
    fn event(
        app: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        surface: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wl_callback::Event::Done { .. } = event else { return };
        if let Some(v) = app.view.as_mut().filter(|v| v.cover.id() == *surface) {
            v.waiting = false;
        } else if let Some(c) = &mut app.captions {
            c.drawn(surface);
        }
    }
}

impl Dispatch<WlBuffer, Arc<AtomicBool>> for App {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        busy: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, SeqCst);
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let (slot, id) = match event {
            device::Event::Selection { id } => (&mut app.clipboard, id),
            device::Event::PrimarySelection { id } => (&mut app.primary, id),
            _ => return,
        };
        if let Some(old) = std::mem::replace(slot, id) {
            app.offers.remove(&old.id());
            old.destroy();
        }
    }

    event_created_child!(App, ExtDataControlDeviceV1, [device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ())]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for App {
    fn event(
        app: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            app.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for App {
    fn event(
        app: &mut Self,
        source: &ExtDataControlSourceV1,
        event: source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(held) = app.held.as_ref().filter(|h| h.source == *source) else {
            return;
        };
        match event {
            source::Event::Send { fd, .. } => {
                let text = held.text.clone();
                // The reader may be slow, or never read at all. That must not stop the panel.
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()));
            }
            source::Event::Cancelled => {
                source.destroy();
                app.held = None;
            }
            _ => {}
        }
    }
}

delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlSubcompositor);
delegate_noop!(App: WlSubsurface);
delegate_noop!(App: WlRegion);
delegate_noop!(App: ignore WlShm);
delegate_noop!(App: WlShmPool);
delegate_noop!(App: ZwlrLayerShellV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: WpCursorShapeManagerV1);
delegate_noop!(App: WpCursorShapeDeviceV1);
delegate_noop!(App: ExtDataControlManagerV1);
delegate_noop!(App: ZwpTextInputManagerV3);
