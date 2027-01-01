//! The clipboard and the selected text, through whichever protocol the desktop has.
//!
//! Most desktops let a background program see both at any time, with `ext-data-control` or with the older
//! `wlr-data-control`. The others, such as GNOME, tell only the window that has the keyboard.

use super::*;
use std::io::Write;
use wayland_client::protocol::{
    wl_data_device as core_device, wl_data_device::WlDataDevice, wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer as core_offer, wl_data_offer::WlDataOffer, wl_data_source as core_source,
    wl_data_source::WlDataSource,
};
use wayland_client::{Dispatch, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ext_device, ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_manager_v1::ExtDataControlManagerV1, ext_data_control_offer_v1 as ext_offer,
    ext_data_control_offer_v1::ExtDataControlOfferV1, ext_data_control_source_v1 as ext_source,
    ext_data_control_source_v1::ExtDataControlSourceV1,
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1 as first_device, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_offer_v1 as first_offer, zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, zwlr_data_control_offer_v1 as wlr_offer,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, zwlr_data_control_source_v1 as wlr_source,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
};

pub enum Clipboards {
    Ext(ExtDataControlManagerV1, ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlManagerV1, ZwlrDataControlDeviceV1),
    /// Only for the window with the keyboard. Nothing is kept for the selected text, which reports by itself.
    Focused(WlDataDeviceManager, WlDataDevice),
}

#[derive(Clone, PartialEq)]
pub enum Offer {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
    Core(WlDataOffer),
    First(ZwpPrimarySelectionOfferV1),
}

#[derive(PartialEq)]
pub enum Source {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
    Core(WlDataSource),
}

/// The protocols in the order in which they are tried, and the versions that have all that is needed.
pub const WAYS: [&[(&str, u32)]; 3] = [
    &[("ext_data_control_manager_v1", 1)],
    &[("zwlr_data_control_manager_v1", 2)],
    &[
        ("wl_data_device_manager", 1),
        ("zwp_primary_selection_device_manager_v1", 1),
    ],
];

impl Clipboards {
    pub fn find(globals: &GlobalList, seat: &WlSeat, qh: &QueueHandle<App>) -> Option<Self> {
        if let Ok(all) = globals.bind::<ExtDataControlManagerV1, _, _>(qh, 1..=1, ()) {
            let device = all.get_data_device(seat, qh, ());
            return Some(Self::Ext(all, device));
        }
        if let Ok(all) = globals.bind::<ZwlrDataControlManagerV1, _, _>(qh, 2..=2, ()) {
            let device = all.get_data_device(seat, qh, ());
            return Some(Self::Wlr(all, device));
        }
        let all: WlDataDeviceManager = globals.bind(qh, 1..=3, ()).ok()?;
        let first: ZwpPrimarySelectionDeviceManagerV1 = globals.bind(qh, 1..=1, ()).ok()?;
        first.get_device(seat, qh, ());
        let device = all.get_data_device(seat, qh, ());
        Some(Self::Focused(all, device))
    }

    /// Whether the selected text is known without a window that has the keyboard.
    pub fn see_all(&self) -> bool {
        !matches!(self, Self::Focused(..))
    }

    /// Offers a text to all programs. `serial` is that of the last click or key.
    pub fn copy(&self, serial: u32, qh: &QueueHandle<App>) -> Source {
        match self {
            Self::Ext(all, device) => {
                let source = all.create_data_source(qh, ());
                TEXT_TYPES.iter().for_each(|t| source.offer((*t).into()));
                device.set_selection(Some(&source));
                Source::Ext(source)
            }
            Self::Wlr(all, device) => {
                let source = all.create_data_source(qh, ());
                TEXT_TYPES.iter().for_each(|t| source.offer((*t).into()));
                device.set_selection(Some(&source));
                Source::Wlr(source)
            }
            Self::Focused(all, device) => {
                let source = all.create_data_source(qh, ());
                TEXT_TYPES.iter().for_each(|t| source.offer((*t).into()));
                device.set_selection(Some(&source), serial);
                Source::Core(source)
            }
        }
    }
}

impl Offer {
    pub fn id(&self) -> ObjectId {
        match self {
            Self::Ext(o) => o.id(),
            Self::Wlr(o) => o.id(),
            Self::Core(o) => o.id(),
            Self::First(o) => o.id(),
        }
    }

    pub fn receive(&self, kind: &str, to: rustix::fd::BorrowedFd) {
        match self {
            Self::Ext(o) => o.receive(kind.into(), to),
            Self::Wlr(o) => o.receive(kind.into(), to),
            Self::Core(o) => o.receive(kind.into(), to),
            Self::First(o) => o.receive(kind.into(), to),
        }
    }

    fn destroy(&self) {
        match self {
            Self::Ext(o) => o.destroy(),
            Self::Wlr(o) => o.destroy(),
            Self::Core(o) => o.destroy(),
            Self::First(o) => o.destroy(),
        }
    }
}

impl Source {
    pub fn destroy(&self) {
        match self {
            Self::Ext(s) => s.destroy(),
            Self::Wlr(s) => s.destroy(),
            Self::Core(s) => s.destroy(),
        }
    }
}

impl App {
    fn offered(&mut self, primary: bool, new: Option<Offer>) {
        let slot = if primary {
            &mut self.primary
        } else {
            &mut self.clipboard
        };
        if let Some(old) = std::mem::replace(slot, new) {
            self.offers.remove(&old.id());
            old.destroy();
        }
        if primary {
            self.selected();
        }
    }

    fn wanted(&mut self, source: &Source, to: rustix::fd::OwnedFd) {
        if let Some(held) = self.held.as_ref().filter(|h| h.source == *source) {
            let text = held.text.clone();
            // The reader may be slow, or never read at all. That must not stop the panel.
            std::thread::spawn(move || std::fs::File::from(to).write_all(text.as_bytes()));
        }
    }

    fn replaced(&mut self, source: &Source) {
        if self.held.as_ref().is_some_and(|h| h.source == *source) {
            source.destroy();
            self.held = None;
        }
    }
}

/// The two protocols for background programs differ only in their names.
macro_rules! control {
    ($way:ident, $Device:ident, $device:ident, $Offer:ident, $offer:ident, $Source:ident, $source:ident) => {
        impl Dispatch<$Device, ()> for App {
            fn event(
                app: &mut Self,
                _: &$Device,
                event: $device::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $device::Event::Selection { id } => app.offered(false, id.map(Offer::$way)),
                    $device::Event::PrimarySelection { id } => app.offered(true, id.map(Offer::$way)),
                    _ => {}
                }
            }

            event_created_child!(App, $Device, [$device::EVT_DATA_OFFER_OPCODE => ($Offer, ())]);
        }

        impl Dispatch<$Source, ()> for App {
            fn event(
                app: &mut Self,
                source: &$Source,
                event: $source::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let source = Source::$way(source.clone());
                match event {
                    $source::Event::Send { fd, .. } => app.wanted(&source, fd),
                    $source::Event::Cancelled => app.replaced(&source),
                    _ => {}
                }
            }
        }
    };
}
control!(
    Ext,
    ExtDataControlDeviceV1,
    ext_device,
    ExtDataControlOfferV1,
    ext_offer,
    ExtDataControlSourceV1,
    ext_source
);
control!(
    Wlr,
    ZwlrDataControlDeviceV1,
    wlr_device,
    ZwlrDataControlOfferV1,
    wlr_offer,
    ZwlrDataControlSourceV1,
    wlr_source
);

macro_rules! offers {
    ($($Offer:ident, $offer:ident;)*) => {$(
        impl Dispatch<$Offer, ()> for App {
            fn event(
                app: &mut Self,
                offer: &$Offer,
                event: $offer::Event,
                (): &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                #[allow(irrefutable_let_patterns)] // Some of them have no other event.
                if let $offer::Event::Offer { mime_type } = event {
                    app.offers.entry(offer.id()).or_default().push(mime_type);
                }
            }
        }
    )*};
}
offers! {
    ExtDataControlOfferV1, ext_offer;
    ZwlrDataControlOfferV1, wlr_offer;
    WlDataOffer, core_offer;
    ZwpPrimarySelectionOfferV1, first_offer;
}

impl Dispatch<WlDataDevice, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlDataDevice,
        event: core_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            core_device::Event::Selection { id } => app.offered(false, id.map(Offer::Core)),
            // Something is dragged over the window, which has no use for it.
            core_device::Event::Enter { id: Some(offer), .. } => {
                app.offers.remove(&offer.id());
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(App, WlDataDevice, [core_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: first_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let first_device::Event::Selection { id } = event {
            app.offered(true, id.map(Offer::First));
        }
    }

    event_created_child!(App, ZwpPrimarySelectionDeviceV1, [
        first_device::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<WlDataSource, ()> for App {
    fn event(
        app: &mut Self,
        source: &WlDataSource,
        event: core_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let source = Source::Core(source.clone());
        match event {
            core_source::Event::Send { fd, .. } => app.wanted(&source, fd),
            core_source::Event::Cancelled => app.replaced(&source),
            _ => {}
        }
    }
}

delegate_noop!(App: ExtDataControlManagerV1);
delegate_noop!(App: ZwlrDataControlManagerV1);
delegate_noop!(App: WlDataDeviceManager);
delegate_noop!(App: ZwpPrimarySelectionDeviceManagerV1);
