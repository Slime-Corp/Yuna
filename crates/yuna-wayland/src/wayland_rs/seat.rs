//! The adaptor of `wl_seat`, its devices and `cursor-shape-v1`.

use std::os::fd::BorrowedFd;

use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
};
use wayland_server::protocol::wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard};
use wayland_server::protocol::wl_pointer::{self, AxisRelativeDirection, ButtonState, WlPointer};
use wayland_server::protocol::wl_seat::{self, WlSeat};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::protocol::wl_touch::{self, WlTouch};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::seat::{
    Axis, AxisSource, CURSOR_SHAPE_VERSION, Capabilities, CursorShapeRequest, KeyboardEvent,
    PointerEvent, PointerRequest, SEAT_VERSION, SeatDispatch, SeatEvent, SeatOutbox, SeatRequest,
    TouchEvent,
};
use crate::{NewObject, ObjectId, Serial};

/// Creates the `wl_seat` global on `display`, shown to every client.
pub fn create_seat_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WlSeat, Global> + 'static,
{
    display.create_global::<D, WlSeat, _>(SEAT_VERSION, Global::for_all());
}

/// Creates the `wp_cursor_shape_manager_v1` global on `display`, shown to every client.
pub fn create_cursor_shape_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpCursorShapeManagerV1, Global> + 'static,
{
    display.create_global::<D, WpCursorShapeManagerV1, _>(CURSOR_SHAPE_VERSION, Global::for_all());
}

impl Display {
    /// The object of `id`, while it lives.
    fn resource<R: Resource>(&self, id: &ObjectId) -> Option<R> {
        R::from_id(&self.handle, id.raw()?.clone()).ok()
    }
}

impl SeatOutbox for Display {
    fn seat_event(&mut self, object: &ObjectId, event: SeatEvent<'_>) {
        let Some(seat) = self.resource::<WlSeat>(object) else {
            return;
        };
        match event {
            SeatEvent::Capabilities(Capabilities {
                pointer,
                keyboard,
                touch,
            }) => {
                let mut told = wl_seat::Capability::empty();
                told.set(wl_seat::Capability::Pointer, pointer);
                told.set(wl_seat::Capability::Keyboard, keyboard);
                told.set(wl_seat::Capability::Touch, touch);
                seat.capabilities(told);
            }
            SeatEvent::Name(name) => seat.name(name.to_owned()),
        }
    }

    fn pointer_event(&mut self, object: &ObjectId, event: PointerEvent<'_>) {
        let last = self.pointer.take();
        let last = last.filter(|pointer| object.raw() == Some(&pointer.id()));
        let Some(pointer) = last.or_else(|| self.resource(object)) else {
            return;
        };
        match event {
            PointerEvent::Enter {
                serial,
                surface,
                at: (x, y),
            } => {
                if let Some(surface) = self.resource::<WlSurface>(surface) {
                    pointer.enter(serial.0, &surface, x, y);
                }
            }
            PointerEvent::Leave { serial, surface } => {
                if let Some(surface) = self.resource::<WlSurface>(surface) {
                    pointer.leave(serial.0, &surface);
                }
            }
            PointerEvent::Motion { time, at: (x, y) } => pointer.motion(time, x, y),
            PointerEvent::Button {
                serial,
                time,
                button,
                pressed,
            } => {
                let state = match pressed {
                    true => ButtonState::Pressed,
                    false => ButtonState::Released,
                };
                pointer.button(serial.0, time, button, state);
            }
            PointerEvent::Axis { time, axis, value } => pointer.axis(time, axis.into(), value),
            PointerEvent::Frame => pointer.frame(),
            PointerEvent::AxisSource(source) => pointer.axis_source(source.into()),
            PointerEvent::AxisStop { time, axis } => pointer.axis_stop(time, axis.into()),
            PointerEvent::AxisDiscrete { axis, steps } => {
                pointer.axis_discrete(axis.into(), steps);
            }
            PointerEvent::AxisValue120 { axis, value } => {
                pointer.axis_value120(axis.into(), value);
            }
            PointerEvent::AxisRelativeDirection { axis, inverted } => {
                let direction = match inverted {
                    true => AxisRelativeDirection::Inverted,
                    false => AxisRelativeDirection::Identical,
                };
                pointer.axis_relative_direction(axis.into(), direction);
            }
        }
        self.pointer = Some(pointer);
    }

    fn keyboard_event(&mut self, object: &ObjectId, event: KeyboardEvent<'_>) {
        let Some(keyboard) = self.resource::<WlKeyboard>(object) else {
            return;
        };
        match event {
            KeyboardEvent::Keymap { file, size } => {
                let file: BorrowedFd<'_> = file;
                keyboard.keymap(KeymapFormat::XkbV1, file, size);
            }
            KeyboardEvent::Enter {
                serial,
                surface,
                keys,
            } => {
                if let Some(surface) = self.resource::<WlSurface>(surface) {
                    let keys = keys.iter().flat_map(|key| key.to_ne_bytes()).collect();
                    keyboard.enter(serial.0, &surface, keys);
                }
            }
            KeyboardEvent::Leave { serial, surface } => {
                if let Some(surface) = self.resource::<WlSurface>(surface) {
                    keyboard.leave(serial.0, &surface);
                }
            }
            KeyboardEvent::Key {
                serial,
                time,
                key,
                pressed,
            } => {
                let state = match pressed {
                    true => KeyState::Pressed,
                    false => KeyState::Released,
                };
                keyboard.key(serial.0, time, key, state);
            }
            KeyboardEvent::Modifiers {
                serial,
                depressed,
                latched,
                locked,
                group,
            } => keyboard.modifiers(serial.0, depressed, latched, locked, group),
            KeyboardEvent::RepeatInfo { rate, delay } => keyboard.repeat_info(rate, delay),
        }
    }

    fn touch_event(&mut self, object: &ObjectId, event: TouchEvent<'_>) {
        let Some(touch) = self.resource::<WlTouch>(object) else {
            return;
        };
        // The wire counts fingers in a signed number; the seat has a few alone.
        match event {
            TouchEvent::Down {
                serial,
                time,
                surface,
                id,
                at: (x, y),
            } => {
                if let Some(surface) = self.resource::<WlSurface>(surface) {
                    touch.down(serial.0, time, &surface, id as i32, x, y);
                }
            }
            TouchEvent::Up { serial, time, id } => touch.up(serial.0, time, id as i32),
            TouchEvent::Motion {
                time,
                id,
                at: (x, y),
            } => touch.motion(time, id as i32, x, y),
            TouchEvent::Frame => touch.frame(),
            TouchEvent::Cancel => touch.cancel(),
        }
    }
}

impl From<Axis> for wl_pointer::Axis {
    fn from(axis: Axis) -> Self {
        match axis {
            Axis::Vertical => wl_pointer::Axis::VerticalScroll,
            Axis::Horizontal => wl_pointer::Axis::HorizontalScroll,
        }
    }
}

impl From<AxisSource> for wl_pointer::AxisSource {
    fn from(source: AxisSource) -> Self {
        match source {
            AxisSource::Wheel => wl_pointer::AxisSource::Wheel,
            AxisSource::Finger => wl_pointer::AxisSource::Finger,
            AxisSource::Continuous => wl_pointer::AxisSource::Continuous,
            AxisSource::WheelTilt => wl_pointer::AxisSource::WheelTilt,
        }
    }
}

impl<D> GlobalDispatch<WlSeat, Global, D> for Adaptor
where
    D: SeatDispatch + Dispatch<WlSeat, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        client: &Client,
        resource: New<WlSeat>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        let seat = data_init.init(resource, ());
        state.seat_bound(&handle_of(client, &seat));
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WlSeat, (), D> for Adaptor
where
    D: SeatDispatch
        + Dispatch<WlPointer, ()>
        + Dispatch<WlKeyboard, ()>
        + Dispatch<WlTouch, ()>
        + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WlSeat,
        request: wl_seat::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wl_seat::Request::GetPointer { id } => SeatRequest::GetPointer {
                id: NewObject::new(handle_of(client, &data_init.init(id, ()))),
            },
            wl_seat::Request::GetKeyboard { id } => SeatRequest::GetKeyboard {
                id: NewObject::new(handle_of(client, &data_init.init(id, ()))),
            },
            wl_seat::Request::GetTouch { id } => SeatRequest::GetTouch {
                id: NewObject::new(handle_of(client, &data_init.init(id, ()))),
            },
            // Its release.
            _ => return,
        };
        state.seat_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WlPointer, (), D> for Adaptor
where
    D: SeatDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WlPointer,
        request: wl_pointer::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wl_pointer::Request::SetCursor {
                serial,
                surface,
                hotspot_x,
                hotspot_y,
            } => PointerRequest::SetCursor {
                serial: Serial(serial),
                surface: surface.map(|surface| ObjectId::from_raw(surface.id())),
                hotspot: (hotspot_x, hotspot_y),
            },
            // Its release.
            _ => return,
        };
        state.pointer_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WlPointer,
        _data: &(),
    ) {
        state.pointer_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WlKeyboard, (), D> for Adaptor
where
    D: SeatDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WlKeyboard,
        _request: wl_keyboard::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its release alone.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WlKeyboard,
        _data: &(),
    ) {
        state.keyboard_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WlTouch, (), D> for Adaptor
where
    D: SeatDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WlTouch,
        _request: wl_touch::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its release alone.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WlTouch,
        _data: &(),
    ) {
        state.touch_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> GlobalDispatch<WpCursorShapeManagerV1, Global, D> for Adaptor
where
    D: SeatDispatch + Dispatch<WpCursorShapeManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpCursorShapeManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpCursorShapeManagerV1, (), D> for Adaptor
where
    D: SeatDispatch + Dispatch<WpCursorShapeDeviceV1, ()> + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpCursorShapeManagerV1,
        request: wp_cursor_shape_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            wp_cursor_shape_manager_v1::Request::GetPointer {
                cursor_shape_device,
                ..
            }
            | wp_cursor_shape_manager_v1::Request::GetTabletToolV2 {
                cursor_shape_device,
                ..
            } => {
                data_init.init(cursor_shape_device, ());
            }
            // Its destruction, which leaves its devices.
            _ => {}
        }
    }
}

impl<D> Dispatch<WpCursorShapeDeviceV1, (), D> for Adaptor
where
    D: SeatDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpCursorShapeDeviceV1,
        request: wp_cursor_shape_device_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wp_cursor_shape_device_v1::Request::SetShape { serial, shape } => {
                CursorShapeRequest::SetShape {
                    serial: Serial(serial),
                    shape: u32::from(shape),
                }
            }
            _ => return,
        };
        state.cursor_shape_request(&handle_of(client, resource), request);
    }
}

/// Wires the interfaces of `wl_seat` and `cursor-shape-v1` on `$state` through [`Adaptor`], so that
/// `$state` only implements [`SeatDispatch`].
#[macro_export]
macro_rules! delegate_seat {
    ($state:ty) => {
        $crate::__delegate!($state, global WlSeat, $crate::Global);
        $crate::__delegate!($state, object WlSeat);
        $crate::__delegate!($state, object WlPointer);
        $crate::__delegate!($state, object WlKeyboard);
        $crate::__delegate!($state, object WlTouch);
        $crate::__delegate!($state, global WpCursorShapeManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpCursorShapeManagerV1);
        $crate::__delegate!($state, object WpCursorShapeDeviceV1);
    };
}
