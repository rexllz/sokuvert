//! The background program: waits for orders, shows the panel and handles the pointer, the keyboard and the clipboard.
//!
//! The panel floats over an invisible surface that covers the screen. That surface tells where the pointer is, which
//! Wayland otherwise keeps to itself, and it catches a click elsewhere. The program below never sees half of a click.
//! On desktops without such floating surfaces, such as GNOME, an invisible maximized window does the same.

mod captions;
mod clipboard;
mod events;
mod icon;

use crate::Res;
use crate::config::{Colors, Config, Origin};
use crate::field::{Field, Move};
use crate::text::{Canvas, Color, Fonts, Layout};
use crate::worker::{Answer, Worker};
use captions::Captions;
use clipboard::{Clipboards, Offer, WAYS};
use events::Keys;
use icon::Watch;
use memmap2::MmapMut;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::AsFd;
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::pipe::{PipeFlags, pipe_with};
use sokuvert_engine::{Language, MANY, Source};
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalList, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_keyboard::WlKeyboard, wl_pointer::WlPointer,
    wl_region::WlRegion, wl_seat::WlSeat, wl_shm, wl_shm::WlShm, wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::WpFractionalScaleV1,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3, zwp_text_input_v3::ZwpTextInputV3,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols::xdg::shell::client::{
    xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel, xdg_wm_base::XdgWmBase,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// What another start of the program can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Order {
    Selection = b's',
    Type = b't',
    Captions = b'c',
    Settings = b'r',
    Stop = b'q',
}

/// Sizes in logical pixels. The text is at most this wide, and the panel at most this part of the screen high.
const TEXT_WIDTH: f32 = 520.0;
const FIELD_WIDTH: f32 = 600.0;
const TALLEST: f32 = 0.6;
const PADDING: f32 = 14.0;
const RADIUS: f32 = 12.0;
/// Room around the panel for its shadow, and the least distance to the edge of the screen.
const SHADOW: f32 = 20.0;
const EDGE: f32 = 8.0;
/// Distance between the pointer and the panel.
const AWAY: f32 = 18.0;
/// New words wait this long for each other. Each picture holds up the model for about a millisecond, and nobody reads 120
/// words per second one by one. The first words and the finished text never wait.
const PACE: Duration = Duration::from_millis(33);
/// How long the panel waits for the first word, or for the position of the pointer, before it appears without.
const PATIENCE: Duration = Duration::from_millis(250);
/// Counted from the moment when the cover is there, because a busy desktop may need long for that.
const NO_POINTER: Duration = Duration::from_millis(150);
/// How long the note stays that something was copied. The panel no longer takes input then.
const FAREWELL: Duration = Duration::from_millis(600);
/// Longest wait for another program to hand over its selected text.
const HANDOVER: Duration = Duration::from_millis(1500);
/// A new window gets the keyboard and the selected text at about the same time, in no certain order.
const SETTLE: Duration = Duration::from_millis(10);
const TEXT_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];

/// A picture shared with the compositor.
struct Frame {
    /// Has room for a larger picture, so that a growing panel does not need new memory for every line. What is never
    /// used takes none.
    map: MmapMut,
    pool: WlShmPool,
    buffer: WlBuffer,
    size: (usize, usize),
    /// The compositor still reads it.
    busy: Arc<AtomicBool>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

/// What makes the cover visible.
enum Role {
    Layer(ZwlrLayerSurfaceV1),
    Window(XdgSurface, XdgToplevel),
}

impl Role {
    fn destroy(&self) {
        match self {
            Self::Layer(layer) => layer.destroy(),
            Self::Window(surface, window) => {
                window.destroy();
                surface.destroy();
            }
        }
    }
}

struct View {
    typing: bool,
    cover: WlSurface,
    role: Role,
    /// The size that a window will have with the next configuration.
    planned: (f32, f32),
    /// Since when it has the keyboard, and whether the selected text is still to be read.
    focused: Option<Instant>,
    wanting: bool,
    cover_port: WpViewport,
    scaling: Option<WpFractionalScaleV1>,
    panel: WlSurface,
    place: WlSubsurface,
    panel_port: WpViewport,
    opened: Instant,
    /// Since when the cover can receive the pointer.
    covered: Option<Instant>,
    /// Logical size of the screen, once known.
    screen: Option<(f32, f32)>,
    scale: f32,
    pointer: Option<(f32, f32)>,
    /// Where the panel was drawn: left, top, width, height.
    area: Option<[f32; 4]>,
    /// Parts of the panel that react to the pointer.
    field_area: [f32; 4],
    answer_area: [f32; 4],
    /// Top or bottom edge that stays in place while the text grows. Chosen with the first drawing.
    anchor: Option<(f32, bool)>,
    source: String,
    field: Field,
    field_layout: Layout,
    asked: u64,
    answer: Answer,
    /// The last translation, until the one for the changed text is as far.
    shown: String,
    note: Option<String>,
    scroll: f32,
    overflow: f32,
    pressed: bool,
    hover: bool,
    copy_when_done: bool,
    /// The panel is only a farewell until this moment.
    until: Option<Instant>,
    dirty: bool,
    /// When the last picture was drawn, and when the words since then are due.
    drawn: Option<Instant>,
    due: Option<Instant>,
    waiting: bool,
}

struct Held {
    source: clipboard::Source,
    text: Arc<str>,
}

pub struct App {
    handle: QueueHandle<App>,
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    shm: WlShm,
    layers: Option<ZwlrLayerShellV1>,
    windows: Option<XdgWmBase>,
    activation: Option<XdgActivationV1>,
    /// What the desktop gave the shortcut, so that its window may take the keyboard.
    token: String,
    viewporter: WpViewporter,
    scales: Option<WpFractionalScaleManagerV1>,
    shapes: Option<WpCursorShapeManagerV1>,
    clipboards: Clipboards,
    /// Of the last click or key.
    serial: u32,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    keyboard: Option<WlKeyboard>,
    input: Option<ZwpTextInputV3>,
    keys: Keys,
    blank: Frame,
    frames: Vec<Frame>,
    offers: HashMap<ObjectId, Vec<String>>,
    primary: Option<Offer>,
    clipboard: Option<Offer>,
    held: Option<Held>,
    config: Config,
    dark: Arc<AtomicBool>,
    fonts: Fonts,
    worker: Worker,
    view: Option<View>,
    captions: Option<Captions>,
    watch: Watch,
    used: Instant,
    /// The model was not used for a while and is not in memory.
    resting: bool,
    stop: bool,
}

fn inside([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

fn missing(what: &str) -> String {
    format!("this desktop does not support {what}, which sokuvert needs (see the README for desktops that do)")
}

/// Asks the desktop whether it prefers dark windows, through the portal that all desktops share.
fn ask_theme(dark: &Arc<AtomicBool>) {
    let dark = dark.clone();
    std::thread::spawn(move || {
        let call = "call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.Settings \
                    ReadOne ss org.freedesktop.appearance color-scheme";
        let mut busctl = Command::new("busctl");
        busctl
            .args(["--user", "--timeout=2"])
            .args(call.split_whitespace())
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(out) = busctl.output()
            && out.status.success()
        {
            // 1 stands for dark, 2 for light and 0 for no preference.
            dark.store(!String::from_utf8_lossy(&out.stdout).trim_end().ends_with('2'), SeqCst);
        }
    });
}

/// Whether the language needs few but wide characters.
fn is_dense(language: Source) -> bool {
    matches!(
        language,
        Source::Known(Language::Chinese | Language::Japanese | Language::Korean)
    )
}

impl App {
    fn new(config: Config, idle: bool, globals: &GlobalList, queue: &EventQueue<App>) -> Res<Self> {
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 5..=8, ()).map_err(|_| missing("seats"))?;
        let clipboards = Clipboards::find(globals, &seat, &qh).ok_or_else(|| missing("access to the clipboard"))?;
        let layers = globals.bind(&qh, 1..=4, ()).ok();
        let windows = globals.bind(&qh, 1..=5, ()).ok();
        if layers.is_none() && windows.is_none() {
            return Err(missing("windows").into());
        }
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(|_| missing("shared memory"))?;
        let inputs: Option<ZwpTextInputManagerV3> = globals.bind(&qh, 1..=1, ()).ok();
        let dark = Arc::new(AtomicBool::new(true));
        ask_theme(&dark);
        let worker = Worker::start(&config, !idle)?;
        Ok(Self {
            compositor: globals.bind(&qh, 4..=6, ()).map_err(|_| missing("wl_compositor"))?,
            subcompositor: globals.bind(&qh, 1..=1, ()).map_err(|_| missing("wl_subcompositor"))?,
            layers,
            windows,
            activation: globals.bind(&qh, 1..=1, ()).ok(),
            token: String::new(),
            viewporter: globals.bind(&qh, 1..=1, ()).map_err(|_| missing("viewporter"))?,
            scales: globals.bind(&qh, 1..=1, ()).ok(),
            shapes: globals.bind(&qh, 1..=1, ()).ok(),
            clipboards,
            serial: 0,
            pointer: None,
            keyboard: None,
            input: inputs.map(|m| m.get_text_input(&seat, &qh, ())),
            keys: Keys::default(),
            blank: Frame::new(&shm, &qh, (1, 1), 4)?,
            frames: Vec::new(),
            offers: HashMap::new(),
            primary: None,
            clipboard: None,
            held: None,
            fonts: Fonts::load()?,
            worker,
            view: None,
            captions: None,
            watch: Watch::default(),
            used: Instant::now(),
            resting: idle,
            stop: false,
            dark,
            config,
            shm,
            handle: qh,
        })
    }

    fn order(&mut self, order: u8, token: String) {
        if order == b'r' {
            if let Err(e) = self.reload() {
                eprintln!("sokuvert: {e}");
            }
            if !self.watches() {
                self.hide_icon();
            }
            return;
        }
        self.used = Instant::now();
        self.token = token;
        let open = self.view.as_ref().is_some_and(|v| v.until.is_none());
        match order {
            b'q' => self.stop = true,
            // The same key that opens the panel also closes it.
            b's' | b't' if open => self.close(),
            b's' => self.open(false),
            b't' => self.open(true),
            b'c' if self.layers.is_some() => self.toggle_captions(),
            b'c' => {
                self.open(false);
                if let Some(v) = &mut self.view {
                    v.wanting = false;
                    v.note = Some("This desktop cannot show subtitles above other windows.".into());
                }
            }
            _ => {}
        }
    }

    fn open(&mut self, typing: bool) {
        self.close();
        self.hide_icon();
        let rested = std::mem::take(&mut self.resting);
        let mistake = self.reload().err();
        if rested {
            self.worker.wake(); // So that it is there by the first typed word.
        }
        self.interrupt_captions();
        let at_once = self.clipboards.see_all();
        let selected = (!typing && at_once).then(|| self.read(self.primary.clone(), HANDOVER));
        ask_theme(&self.dark);
        let qh = &self.handle;
        let cover = self.compositor.create_surface(qh, ());
        let role = match (&self.layers, &self.windows) {
            (Some(layers), _) => {
                let layer = layers.get_layer_surface(&cover, None, Layer::Overlay, "sokuvert".into(), qh, ());
                layer.set_anchor(Anchor::all());
                layer.set_exclusive_zone(-1);
                layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                Role::Layer(layer)
            }
            (None, Some(windows)) => {
                let surface = windows.get_xdg_surface(&cover, qh, ());
                let window = surface.get_toplevel(qh, ());
                window.set_title("sokuvert".into());
                window.set_app_id("sokuvert".into());
                window.set_maximized();
                Role::Window(surface, window)
            }
            (None, None) => return,
        };
        let panel = self.compositor.create_surface(qh, ());
        let place = self.subcompositor.get_subsurface(&panel, &cover, qh, ());
        // The pointer passes through the panel, so that all its positions are reported for the cover.
        let nothing: WlRegion = self.compositor.create_region(qh, ());
        panel.set_input_region(Some(&nothing));
        nothing.destroy();
        cover.commit();
        let mut view = View {
            typing,
            cover_port: self.viewporter.get_viewport(&cover, qh, ()),
            scaling: self.scales.as_ref().map(|s| s.get_fractional_scale(&cover, qh, ())),
            panel_port: self.viewporter.get_viewport(&panel, qh, ()),
            cover,
            role,
            planned: (0.0, 0.0),
            focused: None,
            wanting: !typing && !at_once,
            panel,
            place,
            opened: Instant::now(),
            covered: None,
            screen: None,
            scale: 1.0,
            pointer: None,
            area: None,
            field_area: [0.0; 4],
            answer_area: [0.0; 4],
            anchor: None,
            source: String::new(),
            field: Field::default(),
            field_layout: Layout::default(),
            asked: 0,
            answer: Answer::default(),
            shown: String::new(),
            note: None,
            scroll: 0.0,
            overflow: 0.0,
            pressed: false,
            hover: false,
            copy_when_done: false,
            until: None,
            dirty: true,
            drawn: None,
            due: None,
            waiting: false,
        };
        if mistake.is_some() {
            view.wanting = false;
            view.note = mistake.map(|e| e.to_string());
        }
        let clear = view.note.is_none();
        self.view = Some(view);
        if let Some(selected) = selected.filter(|_| clear) {
            self.translate(selected);
        }
    }

    /// Starts with the text that was selected.
    fn translate(&mut self, selected: Res<String>) {
        let Some(v) = &mut self.view else { return };
        v.dirty = true;
        match selected {
            Ok(text) if !text.trim().is_empty() => {
                v.source = text.trim().replace("\r\n", "\n");
                v.asked = self
                    .worker
                    .ask(v.source.clone(), self.config.target(&v.source, Origin::Selection));
            }
            Ok(_) => v.note = Some("Select some text first.".into()),
            Err(e) => v.note = Some(format!("The selected text could not be read: {e}")),
        }
    }

    /// The desktop says how large the cover is.
    fn sized(&mut self, (width, height): (f32, f32)) {
        let Some(v) = self.view.as_mut().filter(|_| width > 0.0 && height > 0.0) else {
            return;
        };
        let first = v.screen.replace((width, height)).is_none();
        v.covered.get_or_insert_with(Instant::now);
        v.cover.attach(Some(&self.blank.buffer), 0, 0);
        v.cover_port.set_destination(width as i32, height as i32);
        v.cover.commit();
        v.dirty = true;
        if first
            && let (Role::Window(..), Some(all)) = (&v.role, &self.activation)
            && !self.token.is_empty()
        {
            all.activate(std::mem::take(&mut self.token), &v.cover);
        }
    }

    /// Reads the settings again, so that a change counts from the next panel on.
    fn reload(&mut self) -> Res<()> {
        let new = Config::load()?;
        if (&new.model, new.threads, new.into) != (&self.config.model, self.config.threads, self.config.into) {
            self.interrupt_captions();
            self.worker.cancel();
            self.worker = Worker::start(&new, !self.resting)?;
        }
        self.config = new;
        Ok(())
    }

    /// The panel is about to ask something, which makes the translator drop everything else.
    fn interrupt_captions(&mut self) {
        if let Some(c) = &mut self.captions {
            c.interrupt();
        }
    }

    fn close(&mut self) {
        let Some(v) = self.view.take() else { return };
        if v.asked != 0 && !v.answer.done {
            self.worker.cancel();
        }
        self.keys.release();
        v.panel_port.destroy();
        v.place.destroy();
        v.panel.destroy();
        v.cover_port.destroy();
        if let Some(s) = v.scaling {
            s.destroy();
        }
        v.role.destroy();
        v.cover.destroy();
        self.used = Instant::now();
    }

    /// Gets the text behind a selection from the program that owns it.
    fn read(&self, offer: Option<Offer>, patience: Duration) -> Res<String> {
        let Some(offer) = offer else { return Ok(String::new()) };
        let Some(types) = self.offers.get(&offer.id()) else {
            return Ok(String::new());
        };
        let Some(kind) = TEXT_TYPES.iter().find(|t| types.iter().any(|o| o == *t)) else {
            return Ok(String::new());
        };
        let (ours, theirs) = pipe_with(PipeFlags::CLOEXEC)?;
        offer.receive(kind, theirs.as_fd());
        drop(theirs);
        self.shm
            .backend()
            .upgrade()
            .ok_or("the connection is closed")?
            .flush()?;
        let (mut file, mut text, end) = (std::fs::File::from(ours), Vec::new(), Instant::now() + patience);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if poll(
                &mut [PollFd::new(&file, PollFlags::IN)],
                Some(&Timespec::try_from(left)?),
            )? == 0
            {
                return Err("the program does not answer".into());
            }
            let mut part = [0; 4096];
            match file.read(&mut part)? {
                0 => break,
                n => text.extend_from_slice(&part[..n]),
            }
            if text.len() > 1 << 20 {
                return Err("it is too long".into());
            }
        }
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    fn paste(&mut self) {
        // Asking ourselves for the text would wait forever.
        let text = match &self.held {
            Some(held) => held.text.to_string(),
            None => self.read(self.clipboard.clone(), HANDOVER).unwrap_or_default(),
        };
        if let Some(v) = &mut self.view {
            v.field.insert(&text.replace("\r\n", "\n"));
        }
        self.typed();
    }

    /// The text in the field changed.
    fn typed(&mut self) {
        let Some(v) = self.view.as_mut().filter(|v| v.typing) else {
            return;
        };
        v.dirty = true;
        v.copy_when_done = false;
        let text = v.field.text.trim();
        if text != v.source {
            v.source = text.into();
            if let Some(c) = &mut self.captions {
                c.interrupt();
            }
            if text.is_empty() {
                self.worker.cancel();
                v.asked = 0;
                v.answer = Answer::default();
                v.shown.clear();
                v.note = None;
            } else {
                v.asked = self.worker.ask(text.into(), self.config.target(text, Origin::Field));
            }
        }
    }

    fn answered(&mut self) {
        let answer = self.worker.answer();
        if self.captions.as_mut().is_some_and(|c| c.answered(&answer)) {
            return;
        }
        let Some(v) = self.view.as_mut().filter(|v| v.asked == answer.id && v.until.is_none()) else {
            return;
        };
        // While typing, a new translation replaces the old one only once it is as long, so the text does not flicker.
        if answer.done || answer.text.len() >= v.shown.len() {
            v.shown.clone_from(&answer.text);
        }
        v.note.clone_from(&answer.error);
        let copy = answer.done && v.copy_when_done;
        match v
            .drawn
            .map(|t| t + PACE)
            .filter(|t| !answer.done && *t > Instant::now())
        {
            Some(soon) => v.due = Some(soon),
            None => v.dirty = true,
        }
        v.answer = answer;
        if copy {
            self.copy();
        }
    }

    /// Copies the translation and says goodbye.
    fn copy(&mut self) {
        let Some(v) = self.view.as_mut().filter(|v| v.until.is_none()) else {
            return;
        };
        if v.source.is_empty() || v.note.is_some() {
            return self.close();
        }
        if !v.answer.done {
            (v.copy_when_done, v.dirty) = (true, true);
            return;
        }
        let text: Arc<str> = v.answer.text.as_str().into();
        let source = self.clipboards.copy(self.serial, &self.handle);
        if let Some(old) = self.held.replace(Held { source, text }) {
            old.source.destroy();
        }
        // From now on the panel is only a picture: clicks and keys go to the programs below.
        v.until = Some(Instant::now() + FAREWELL);
        if let Role::Layer(layer) = &v.role {
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        }
        let nothing = self.compositor.create_region(&self.handle, ());
        v.cover.set_input_region(Some(&nothing));
        nothing.destroy();
        v.dirty = true;
        self.keys.release();
    }

    fn pointed(&mut self, at: (f32, f32)) {
        let Some(v) = &mut self.view else { return };
        v.pointer = Some(at);
        let hover = inside(v.answer_area, at) && v.note.is_none() && !v.shown.is_empty();
        v.dirty |= hover != v.hover || v.area.is_none();
        v.hover = hover;
    }

    /// The left button. Everything happens when it is let go, so that no program below gets that part of the click.
    fn pressed(&mut self, down: bool) {
        let Some(v) = self.view.as_mut().filter(|v| v.until.is_none()) else {
            return;
        };
        if down {
            v.pressed = true;
            return;
        }
        let (Some(at), true) = (v.pointer, std::mem::take(&mut v.pressed)) else {
            return;
        };
        if inside(v.answer_area, at) && !v.shown.is_empty() {
            self.copy();
        } else if v.typing && inside(v.field_area, at) {
            let [x, y, ..] = v.field_area;
            v.field.caret = v
                .field_layout
                .hit((at.0 - x) * v.scale, (at.1 - y) * v.scale)
                .min(v.field.text.len());
            v.dirty = true;
        } else if v.area.is_none_or(|a| !inside(a, at)) {
            self.close();
        }
    }

    fn scrolled(&mut self, by: f32) {
        let Some(v) = &mut self.view else { return };
        let to = (v.scroll + by).clamp(0.0, v.overflow);
        v.dirty |= to != v.scroll;
        v.scroll = to;
    }

    /// Draws if there is something new, and returns when to look again.
    fn tick(&mut self) -> Res<Option<Instant>> {
        let now = Instant::now();
        let mut next = self.keys.next().into_iter().chain(self.tick_captions()?).min();
        if let Some(until) = self.view.as_ref().and_then(|v| v.until) {
            if now >= until {
                self.close();
            } else {
                next = next.into_iter().chain([until]).min();
            }
        }
        next = next.into_iter().chain(self.tick_icon(now)?).min();
        if let Some(v) = self.view.as_mut().filter(|v| v.wanting) {
            let end = v.focused.map_or(v.opened + HANDOVER, |t| t + SETTLE);
            if now < end {
                next = next.into_iter().chain([end]).min();
            } else {
                v.wanting = false;
                let selected = match v.focused {
                    Some(_) => self.read(self.primary.clone(), HANDOVER),
                    None => Err("the desktop did not give the keyboard to the panel".into()),
                };
                self.translate(selected);
            }
        }
        if let Some(v) = &mut self.view {
            v.dirty |= v.due.take_if(|t| *t <= now).is_some();
            next = next.into_iter().chain(v.due).min();
            let age = now - v.opened;
            let ready = v.typing || v.note.is_some() || !v.shown.is_empty() || age >= PATIENCE;
            let covered = v.covered.map_or(Duration::ZERO, |t| now - t);
            let placed = v.typing || v.pointer.is_some() || self.pointer.is_none() || covered >= NO_POINTER;
            if v.screen.is_some() && v.dirty && !v.waiting && ready && placed {
                self.draw()?;
            }
            if let Some(v) = self.view.as_ref().filter(|v| v.area.is_none()) {
                let wakes = [Some(v.opened + PATIENCE), v.covered.map(|t| t + NO_POINTER)];
                let wakes = wakes.into_iter().flatten().filter(|t| *t > now);
                next = next.into_iter().chain(wakes).min();
            }
        } else if self.captions.is_none() && !self.resting {
            let end = self.used + self.config.keep;
            if now >= end {
                // What was copied would be lost, so the program stays for that, but without the model.
                self.resting = true;
                self.worker.rest();
            } else {
                next = next.into_iter().chain([end]).min();
            }
        }
        self.stop |=
            self.resting && self.held.is_none() && self.view.is_none() && self.captions.is_none() && !self.watches();
        Ok(next)
    }

    fn draw(&mut self) -> Res<()> {
        let colors = self.config.colors(self.dark.load(SeqCst));
        let size = self.config.font_size;
        let Some(v) = &mut self.view else { return Ok(()) };
        let Some((screen_width, screen_height)) = v.screen else {
            return Ok(());
        };
        let scale = v.scale;
        let most = if v.typing { FIELD_WIDTH } else { TEXT_WIDTH }.min(screen_width - 2.0 * (EDGE + PADDING));
        let from = if v.typing { Origin::Field } else { Origin::Selection };
        let source = Language::of(&v.source, &self.config.languages, MANY); // For the shape of the letters only.
        let to = match v.note {
            None => self.config.target(&v.source, from),
            Some(_) => Language::English,
        };
        let (text, color) = match (&v.note, v.shown.is_empty()) {
            (Some(note), _) => (note.as_str(), colors.muted),
            (None, true) if v.typing => ("", colors.text),
            (None, true) => ("…", colors.muted),
            (None, false) => (v.shown.as_str(), colors.text),
        };
        let layout = self.fonts.arrange(text, size * scale, most * scale, to);
        let hint = match (v.until, v.typing) {
            (Some(_), _) => "Copied",
            (None, _) if v.copy_when_done => "Copies when it is done",
            (None, true) => "Enter copies · Esc closes",
            (None, false) if v.note.is_some() => "",
            (None, false) => "Click to copy",
        };
        let hints = self
            .fonts
            .arrange(hint, (size * 0.76).round() * scale, most * scale, Language::English);
        let hints_height = if hint.is_empty() {
            0.0
        } else {
            hints.height() / scale + 4.0
        };

        // The field on top, then the answer, then the hint.
        let (shown_field, caret) = v.field.shown();
        let mut field_height = 0.0;
        if v.typing {
            v.field_layout = self.fonts.arrange(
                &shown_field,
                size * scale,
                most * scale,
                match source {
                    Source::Known(l) => l,
                    Source::Other => Language::English,
                },
            );
            field_height = v.field_layout.height() / scale;
        }
        let gap = if v.typing && !text.is_empty() { PADDING } else { 0.0 };
        let answer_height = if text.is_empty() { 0.0 } else { layout.height() / scale };
        let fixed = PADDING * 2.0 + field_height + gap * 2.0 + hints_height;
        let visible = answer_height.min((screen_height * TALLEST - fixed).max(layout.line_height / scale));
        v.overflow = (answer_height - visible).max(0.0);
        v.scroll = v.scroll.min(v.overflow);
        let inner = if v.typing {
            most
        } else {
            // Growing text only ever widens the panel.
            let before = v.area.map_or(0.0, |a| a[2] - 2.0 * PADDING);
            (layout.width.max(hints.width) / scale).ceil().max(before).min(most)
        };
        let (width, height) = (inner + 2.0 * PADDING, fixed + visible);

        let (left, top) = if v.typing {
            ((screen_width - width) / 2.0, screen_height * 0.2)
        } else {
            let (x, y) = v.pointer.unwrap_or((screen_width / 2.0, screen_height / 3.0));
            let (edge, below) = *v.anchor.get_or_insert_with(|| {
                // A Chinese translation is about half as wide as the English text, and the other way around.
                let ratio = match (is_dense(source), is_dense(Source::Known(to))) {
                    (false, true) => 0.6,
                    (true, false) => 1.8,
                    _ => 1.0,
                };
                let length = self
                    .fonts
                    .arrange(&v.source, size, f32::MAX, Language::English)
                    .lines
                    .iter()
                    .map(|l| l.width)
                    .sum::<f32>();
                let lines = (length * ratio / most).ceil();
                let expected = (lines * layout.line_height / scale + fixed).min(screen_height * TALLEST);
                let below = y + AWAY + expected + EDGE <= screen_height || y < screen_height / 2.0;
                (if below { y + AWAY } else { y - AWAY }, below)
            });
            let left = v.area.map_or(x - 2.0 * PADDING, |a| a[0]);
            (left, if below { edge } else { edge - height })
        };
        let left = left.min(screen_width - width - EDGE).max(EDGE).round();
        let top = top.min(screen_height - height - EDGE).max(EDGE).round();
        v.area = Some([left, top, width, height]);
        v.field_area = [left + PADDING, top + PADDING, inner, field_height];
        let answer_top = PADDING + field_height + gap * 2.0;
        // The space around the text belongs to it, so a click close to it counts.
        let above = if v.typing { answer_top - gap } else { 0.0 };
        v.answer_area = [left, top + above, width, height - above];

        let pixels = |n: f32| ((n + 2.0 * SHADOW) * scale).ceil() as usize;
        let size = (pixels(width), pixels(height));
        let frame = free_frame(&mut self.frames, &self.shm, &self.handle, size)?;
        let rows = 0..size.1 as i32;
        let mut canvas = Canvas {
            pixels: frame.pixels(),
            width: size.0,
            rows: rows.clone(),
        };
        canvas.pixels.fill(0);
        paint_panel(&mut canvas, &colors, scale, [SHADOW, SHADOW, width, height]);
        let (x, mut y) = ((SHADOW + PADDING) * scale, (SHADOW + PADDING) * scale);
        if v.typing {
            let lines = 0..v.field_layout.lines.len();
            if shown_field.is_empty() {
                let empty = self.fonts.arrange(
                    "Type in any language",
                    v.field_layout.size,
                    most * scale,
                    Language::English,
                );
                self.fonts
                    .draw(&mut canvas, &empty, 0..1, x, y, colors.muted.with_opacity(0.7));
            }
            self.fonts.draw(&mut canvas, &v.field_layout, lines, x, y, colors.text);
            let (line, column) = v.field_layout.place(caret);
            let line_height = v.field_layout.line_height;
            let (cx, cy) = (x + column, y + line as f32 * line_height);
            if !v.field.composing.is_empty() {
                // A line under what the input method is still composing.
                let (from, start) = v.field_layout.place(v.field.caret);
                let start = if from == line { x + start } else { x };
                let under = [start, cy + line_height - 3.0 * scale, cx - start, scale];
                canvas.round(under, 0.0, 1.0, colors.muted);
            }
            canvas.round(
                [cx, cy + line_height * 0.15, 1.5 * scale, line_height * 0.7],
                0.0,
                1.0,
                colors.accent,
            );
            if let Some(input) = &self.input {
                let at = |n: f32| (n / scale - SHADOW) as i32;
                let (left, top) = (left as i32 + at(cx), top as i32 + at(cy));
                input.set_cursor_rectangle(left, top, 1, (line_height / scale) as i32);
                input.commit();
            }
            y += field_height * scale;
            if !text.is_empty() {
                let line = [x, y + gap * scale, inner * scale, scale.round()];
                canvas.round(line, 0.0, 1.0, colors.muted.with_opacity(0.25));
                y += 2.0 * gap * scale;
            }
        }
        if !text.is_empty() {
            let (from, to) = (y.round() as i32, (y + visible * scale).round() as i32);
            if v.hover && v.until.is_none() {
                let [_, area_top, w, h] = v.answer_area;
                let area = [0.0, area_top - top, w, h].map(|n| n * scale);
                let area = [
                    SHADOW * scale + 4.0 * scale,
                    SHADOW * scale + area[1] + 4.0 * scale,
                    area[2] - 8.0 * scale,
                    area[3] - 8.0 * scale,
                ];
                canvas.round(area, (RADIUS - 4.0) * scale, 1.0, colors.text.with_opacity(0.05));
            }
            canvas.rows = from..to;
            let offset = v.scroll * scale;
            let first = (offset / layout.line_height) as usize;
            let last = (((offset + visible * scale) / layout.line_height).ceil() as usize).min(layout.lines.len());
            let start = y - offset + first as f32 * layout.line_height;
            self.fonts.draw(&mut canvas, &layout, first..last, x, start, color);
            canvas.rows = rows;
            y += visible * scale;
        }
        if !hint.is_empty() {
            let color = if v.until.is_some() { colors.accent } else { colors.muted };
            self.fonts.draw(&mut canvas, &hints, 0..1, x, y + 4.0 * scale, color);
        }

        frame.busy.store(true, SeqCst);
        v.panel.attach(Some(&frame.buffer), 0, 0);
        v.panel.damage_buffer(0, 0, i32::MAX, i32::MAX);
        v.panel_port.set_source(0.0, 0.0, size.0 as f64, size.1 as f64);
        v.panel_port.set_destination(
            (width + 2.0 * SHADOW).round() as i32,
            (height + 2.0 * SHADOW).round() as i32,
        );
        v.panel.commit();
        v.place.set_position((left - SHADOW) as i32, (top - SHADOW) as i32);
        v.cover.frame(&self.handle, v.cover.id());
        v.cover.commit();
        v.dirty = false;
        v.waiting = true;
        (v.drawn, v.due) = (Some(Instant::now()), None);
        Ok(())
    }
}

/// A picture of the right size that the compositor does not use at the moment.
fn free_frame<'a>(
    frames: &'a mut Vec<Frame>,
    shm: &WlShm,
    qh: &QueueHandle<App>,
    size: (usize, usize),
) -> Res<&'a mut Frame> {
    let bytes = size.0 * size.1 * 4;
    let free = frames.iter().position(|f| f.map.len() >= bytes && !f.busy.load(SeqCst));
    let index = match free {
        Some(index) => {
            frames[index].resize(qh, size);
            index
        }
        None => {
            frames.retain(|f| f.busy.load(SeqCst));
            frames.push(Frame::new(shm, qh, size, bytes * 2)?);
            frames.len() - 1
        }
    };
    Ok(&mut frames[index])
}

fn paint_panel(canvas: &mut Canvas, colors: &Colors, scale: f32, area: [f32; 4]) {
    let [x, y, w, h] = area.map(|n| n * scale);
    canvas.round(
        [x, y + 4.0 * scale, w, h],
        RADIUS * scale,
        SHADOW * 0.8 * scale,
        Color([0, 0, 0, 150]),
    );
    canvas.round(
        [x - scale, y - scale, w + 2.0 * scale, h + 2.0 * scale],
        (RADIUS + 1.0) * scale,
        1.0,
        colors.muted.with_opacity(0.4),
    );
    canvas.round([x, y, w, h], RADIUS * scale, 1.0, colors.background);
}

fn picture(pool: &WlShmPool, qh: &QueueHandle<App>, size: (usize, usize), busy: &Arc<AtomicBool>) -> WlBuffer {
    let (w, h) = (size.0 as i32, size.1 as i32);
    pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, busy.clone())
}

impl Frame {
    fn new(shm: &WlShm, qh: &QueueHandle<App>, size: (usize, usize), bytes: usize) -> Res<Self> {
        let file = memfd_create("sokuvert", MemfdFlags::CLOEXEC)?;
        ftruncate(&file, bytes as u64)?;
        // SAFETY: a new file of our own. The compositor only reads it, and is not reading while `busy` is false.
        let map = unsafe { MmapMut::map_mut(&file)? };
        let pool = shm.create_pool(file.as_fd(), i32::try_from(bytes)?, qh, ());
        let busy = Arc::new(AtomicBool::new(false));
        Ok(Self {
            map,
            buffer: picture(&pool, qh, size, &busy),
            pool,
            size,
            busy,
        })
    }

    /// Gives the same memory another shape. The compositor must not be reading it.
    fn resize(&mut self, qh: &QueueHandle<App>, size: (usize, usize)) {
        if self.size != size {
            self.buffer.destroy();
            self.buffer = picture(&self.pool, qh, size, &self.busy);
            self.size = size;
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: any four bytes are a valid number, and a mapping starts at a page.
        let (before, pixels, after) = unsafe { self.map.align_to_mut::<u32>() };
        assert!(before.is_empty() && after.is_empty());
        &mut pixels[..self.size.0 * self.size.1]
    }
}

pub struct Desktop {
    /// What it lacks that the panel needs, by the names of the Wayland protocols.
    pub lacks: Vec<&'static str>,
    /// Whether something can float above all windows, as subtitles have to.
    pub floats: bool,
    /// Whether a program learns of selected text while another window has the keyboard.
    pub sees: bool,
}

pub fn desktop() -> Res<Desktop> {
    let connection = Connection::connect_to_env().map_err(|e| format!("cannot connect to a Wayland desktop: {e}"))?;
    let (globals, _queue) = registry_queue_init::<App>(&connection)?;
    let all = globals.contents().clone_list();
    let has = |&(name, version): &(&str, u32)| all.iter().any(|g| g.interface == name && g.version >= version);
    let needed = [
        ("wl_compositor", 4),
        ("wl_subcompositor", 1),
        ("wl_shm", 1),
        ("wl_seat", 5),
        ("wp_viewporter", 1),
    ];
    let floats = has(&("zwlr_layer_shell_v1", 1));
    let mut lacks: Vec<_> = needed.iter().filter(|n| !has(n)).map(|n| n.0).collect();
    if !floats && !has(&("xdg_wm_base", 1)) {
        lacks.push("zwlr_layer_shell_v1");
    }
    if !WAYS.iter().any(|way| way.iter().all(has)) {
        lacks.push("ext_data_control_manager_v1");
    }
    let sees = WAYS[..2].iter().any(|way| way.iter().all(has));
    Ok(Desktop { lacks, floats, sees })
}

/// Runs the background program until it is told to stop or was not used for a while. With `idle` it waits for the first
/// use before it loads the model.
pub fn serve(config: Config, socket: &Path, idle: bool) -> Res<()> {
    let connection = Connection::connect_to_env().map_err(|e| format!("cannot connect to a Wayland desktop: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    // Two starts at the same moment: the lock decides, and the other order finds the socket of the winner.
    let lock = std::fs::File::create(socket.with_extension("lock"))?;
    if lock.try_lock().is_err() {
        return Err("another background program is already running".into());
    }
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    listener.set_nonblocking(true)?;
    let mut app = App::new(config, idle, &globals, &queue)?;
    queue.roundtrip(&mut app)?; // Brings the current selection.
    app.hide_icon(); // It was selected long ago.
    while !app.stop {
        queue.dispatch_pending(&mut app)?;
        app.repeat();
        let next = app.tick()?;
        if app.stop {
            break;
        }
        queue.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };
        let left = next.map(|t| t.saturating_duration_since(Instant::now()) + Duration::from_micros(500));
        let left = left.map(Timespec::try_from).transpose()?;
        let (wayland, orders, answers, heard) = {
            let bell = app.worker.bell();
            // Without subtitles, the last place only repeats the one before.
            let speech = app.captions.as_ref().map_or(bell, |c| c.bell());
            let mut all = [
                PollFd::new(&connection, PollFlags::IN),
                PollFd::new(&listener, PollFlags::IN),
                PollFd::new(&bell, PollFlags::IN),
                PollFd::new(&speech, PollFlags::IN),
            ];
            match poll(&mut all, left.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
            all.map(|p| !p.revents().is_empty()).into()
        };
        if wayland {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        } else {
            drop(guard);
        }
        if answers {
            app.answered();
        }
        if heard {
            app.heard();
        }
        if orders && let Ok((mut stream, _)) = listener.accept() {
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_millis(200)))?;
            let (mut order, mut token) = ([0], String::new());
            if stream.read_exact(&mut order).is_ok() {
                let _ = stream.take(4096).read_to_string(&mut token);
                // The selection may have changed a moment ago.
                queue.roundtrip(&mut app)?;
                app.order(order[0], token);
            }
        }
    }
    app.close();
    if app.captions.is_some() {
        app.toggle_captions();
    }
    let _ = queue.flush();
    let _ = std::fs::remove_file(socket);
    Ok(())
}
