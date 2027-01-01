//! A pointer and a keyboard, through whichever way the desktop allows programs to have them.

use std::error::Error;
use std::io::Write;
use std::os::fd::AsFd;
use std::thread::sleep;
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::ButtonState, wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use xkbcommon::xkb;

const LEFT_BUTTON: u32 = 0x110;
/// From `linux/input-event-codes.h`, like all keys here.
pub const ALT: u32 = 56;
pub const SHIFT: u32 = 42;
/// Long enough for a desktop to handle one step before the next.
const STEP: Duration = Duration::from_millis(40);

struct Nothing;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Nothing {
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
delegate_noop!(Nothing: ignore WlSeat);
delegate_noop!(Nothing: ZwlrVirtualPointerManagerV1);
delegate_noop!(Nothing: ZwlrVirtualPointerV1);
delegate_noop!(Nothing: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Nothing: ZwpVirtualKeyboardV1);
delegate_noop!(Nothing: ignore OrgKdeKwinFakeInput);

enum Way {
    /// sway and others built on wlroots.
    Wlr(ZwlrVirtualPointerV1, ZwpVirtualKeyboardV1),
    Kde(OrgKdeKwinFakeInput),
    Gnome(zbus::blocking::Proxy<'static>),
}

pub struct Hands {
    way: Way,
    queue: EventQueue<Nothing>,
    size: (u32, u32),
    start: Instant,
    /// The modifiers that are down.
    held: u32,
}

impl Hands {
    pub fn new(size: (u32, u32)) -> Result<Self, Box<dyn Error>> {
        let (globals, queue) = registry_queue_init::<Nothing>(&Connection::connect_to_env()?)?;
        let qh = queue.handle();
        let way = if let Ok(all) = globals.bind::<ZwlrVirtualPointerManagerV1, _, _>(&qh, 1..=1, ()) {
            let seat: WlSeat = globals.bind(&qh, 1..=5, ())?;
            let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ())?;
            let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let layout = xkb::Keymap::new_from_names(&context, "", "", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
                .ok_or("no keyboard layouts are installed")?
                .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
                + "\0";
            let mut file = std::fs::File::from(rustix::fs::memfd_create("keys", rustix::fs::MemfdFlags::CLOEXEC)?);
            file.write_all(layout.as_bytes())?;
            keyboard.keymap(1, file.as_fd(), layout.len() as u32);
            Way::Wlr(all.create_virtual_pointer(Some(&seat), &qh, ()), keyboard)
        } else if let Ok(input) = globals.bind::<OrgKdeKwinFakeInput, _, _>(&qh, 4..=4, ()) {
            input.authenticate("desktop-test".into(), "checks the panel".into());
            Way::Kde(input)
        } else {
            const NAME: &str = "org.gnome.Mutter.RemoteDesktop";
            let bus = zbus::blocking::Connection::session()?;
            let all = zbus::blocking::Proxy::new(&bus, NAME, "/org/gnome/Mutter/RemoteDesktop", NAME)?;
            let path: zbus::zvariant::OwnedObjectPath = all.call("CreateSession", &())?;
            let session = zbus::blocking::Proxy::new_owned(bus, NAME, path, "org.gnome.Mutter.RemoteDesktop.Session")?;
            session.call::<_, _, ()>("Start", &())?;
            Way::Gnome(session)
        };
        let start = Instant::now();
        let mut hands = Self {
            way,
            queue,
            size,
            start,
            held: 0,
        };
        // Some desktops have no keyboard before its first key, and then no window can have it.
        hands.press(&[SHIFT])?;
        Ok(hands)
    }

    fn done(&mut self) -> Result<(), Box<dyn Error>> {
        self.queue.roundtrip(&mut Nothing)?;
        sleep(STEP);
        Ok(())
    }

    fn now(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    pub fn point(&mut self, (x, y): (u32, u32)) -> Result<(), Box<dyn Error>> {
        match &self.way {
            Way::Wlr(pointer, _) => {
                pointer.motion_absolute(self.now(), x, y, self.size.0, self.size.1);
                pointer.frame();
            }
            Way::Kde(input) => input.pointer_motion_absolute(x.into(), y.into()),
            Way::Gnome(session) => {
                // Only distances are possible, so it starts from a corner. The one at the top left opens the overview.
                let back = [
                    f64::from(x) - f64::from(self.size.0),
                    f64::from(y) - f64::from(self.size.1),
                ];
                session.call::<_, _, ()>("NotifyPointerMotionRelative", &(9999.0, 9999.0))?;
                sleep(STEP);
                session.call::<_, _, ()>("NotifyPointerMotionRelative", &(back[0] + 1.0, back[1] + 1.0))?;
            }
        }
        self.done()
    }

    pub fn click(&mut self) -> Result<(), Box<dyn Error>> {
        for down in [true, false] {
            match &self.way {
                Way::Wlr(pointer, _) => {
                    let state = if down {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    };
                    pointer.button(self.now(), LEFT_BUTTON, state);
                    pointer.frame();
                }
                Way::Kde(input) => input.button(LEFT_BUTTON, down.into()),
                Way::Gnome(session) => session.call("NotifyPointerButton", &(LEFT_BUTTON as i32, down))?,
            }
            self.done()?;
        }
        Ok(())
    }

    /// Presses keys together, by their numbers in `linux/input-event-codes.h`.
    pub fn press(&mut self, keys: &[u32]) -> Result<(), Box<dyn Error>> {
        let down = keys.iter().map(|k| (*k, true));
        for (key, down) in down.chain(keys.iter().rev().map(|k| (*k, false))) {
            match &self.way {
                Way::Wlr(_, keyboard) => {
                    keyboard.key(self.now(), key, down.into());
                    // This protocol does not find out by itself which modifiers are held.
                    let bit = match key {
                        SHIFT => 1,
                        ALT => 8,
                        _ => 0,
                    };
                    self.held = if down { self.held | bit } else { self.held & !bit };
                    keyboard.modifiers(self.held, 0, 0, 0);
                }
                Way::Kde(input) => input.keyboard_key(key, down.into()),
                Way::Gnome(session) => session.call("NotifyKeyboardKeycode", &(key, down))?,
            }
            self.done()?;
        }
        Ok(())
    }
}
