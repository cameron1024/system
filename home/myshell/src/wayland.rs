//! Wayland extensions on GPUI's existing client connection.
use gpui::Pixels;
use gpui::Point;
use gpui::Window;
use raw_window_handle::HasDisplayHandle;
use raw_window_handle::HasWindowHandle;
use raw_window_handle::RawDisplayHandle;
use raw_window_handle::RawWindowHandle;
use wayland_backend::client::Backend;
use wayland_backend::client::ObjectId;
use wayland_client::Connection;
use wayland_client::Dispatch;
use wayland_client::Proxy;
use wayland_client::QueueHandle;
use wayland_client::WEnum;
use wayland_client::delegate_noop;
use wayland_client::globals::GlobalListContents;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_registry;
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1;

/// The returned handles must not outlive the window.
pub fn surface(window: &Window) -> Option<(Connection, WlSurface)> {
    let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
        return None;
    };
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Wayland(surface) = handle.as_raw() else {
        return None;
    };
    // SAFETY: both are GPUI's live display and surface. The display outlives
    // every window, and callers only use the handles within that window.
    let connection = Connection::from_backend(unsafe {
        Backend::from_foreign_display(display.display.as_ptr().cast())
    });
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }
        .ok()?;
    let surface = WlSurface::from_id(&connection, id).ok()?;
    Some((connection, surface))
}

#[derive(Default)]
struct PointerFocus {
    available: bool,
    entered: Option<(WlSurface, u32)>,
}

delegate_noop!(PointerFocus: ignore WpPointerWarpV1);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for PointerFocus {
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

impl Dispatch<wl_seat::WlSeat, ()> for PointerFocus {
    fn event(
        state: &mut Self,
        _: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            state.available = caps.contains(wl_seat::Capability::Pointer);
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for PointerFocus {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial, surface, ..
            } => state.entered = Some((surface, serial)),
            wl_pointer::Event::Leave { .. } => state.entered = None,
            _ => {}
        }
    }
}

/// niri sends the current enter serial to a newly bound pointer. Bind only
/// for this request so we don't duplicate the shell's normal input stream.
/// `Some(false)` means the compositor's focus changed before GPUI saw it.
pub fn warp(window: &Window, point: Point<Pixels>) -> Option<bool> {
    let (connection, target) = surface(window)?;
    let (globals, mut queue) = registry_queue_init::<PointerFocus>(&connection).ok()?;
    let qh = queue.handle();
    let warp: WpPointerWarpV1 = globals.bind(&qh, 1..=1, ()).ok()?;
    let mut focus = PointerFocus::default();
    let mut sent = false;
    if let Ok(seat) = globals.bind::<wl_seat::WlSeat, _, _>(&qh, 5..=5, ()) {
        if queue.roundtrip(&mut focus).is_ok() && focus.available {
            let pointer = seat.get_pointer(&qh, ());
            if queue.roundtrip(&mut focus).is_ok()
                && let Some((entered, serial)) = focus.entered
                && entered == target
            {
                warp.warp_pointer(&target, &pointer, point.x.into(), point.y.into(), serial);
                sent = true;
            }
            pointer.release();
        }
        seat.release();
    }
    warp.destroy();
    connection.flush().ok()?;
    Some(sent)
}
