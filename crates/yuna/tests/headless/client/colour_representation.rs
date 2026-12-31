//! The test client's `color-representation-v1`: what it says of how its pictures are coded.

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::wp::color_representation::v1::client::{
    wp_color_representation_manager_v1::{Event, WpColorRepresentationManagerV1},
    wp_color_representation_surface_v1::WpColorRepresentationSurfaceV1,
};

use super::{Client, ClientState};

const INTERFACE: &str = "wp_color_representation_manager_v1";

/// What a client is told that it may say, by the protocol's numbers, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offered {
    AlphaMode(u32),
    CoefficientsAndRange(u32, u32),
    Done,
}

impl Client {
    pub fn bind_colour_representation(&mut self) -> WpColorRepresentationManagerV1 {
        let mut globals = self.state.announced_globals.iter();
        let &(name, _) = globals
            .find(|(_, interface)| interface == INTERFACE)
            .expect("wp_color_representation_manager_v1");
        self.registry.bind(name, 1, &self.queue.handle(), ())
    }

    /// The object that says how `surface`'s pictures are coded.
    pub fn colour_representation_of(
        &mut self,
        manager: &WpColorRepresentationManagerV1,
        surface: &WlSurface,
    ) -> WpColorRepresentationSurfaceV1 {
        manager.get_surface(surface, &self.queue.handle(), ())
    }
}

impl Dispatch<WpColorRepresentationManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _: &WpColorRepresentationManagerV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.codings_offered.push(match event {
            Event::SupportedAlphaMode { alpha_mode } => Offered::AlphaMode(alpha_mode.into()),
            Event::SupportedCoefficientsAndRanges {
                coefficients,
                range,
            } => Offered::CoefficientsAndRange(coefficients.into(), range.into()),
            Event::Done => Offered::Done,
            other => panic!("{other:?}"),
        });
    }
}

delegate_noop!(ClientState: WpColorRepresentationSurfaceV1);
