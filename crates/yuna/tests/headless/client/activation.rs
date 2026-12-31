//! The test client's `xdg-activation-v1`: tokens asked with or without a serial and a surface,
//! and activation requests.

use wayland_client::protocol::{wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};
use yuna_core::Compositor;

use super::{Client, ClientState};

impl Client {
    /// Asks an activation token, with the seat's `serial` and for `window`'s surface when given,
    /// and waits for it.
    pub fn request_token(
        &mut self,
        compositor: &mut Compositor,
        serial: Option<u32>,
        window: Option<usize>,
    ) -> String {
        let surface = window.map(|window| self.state.windows[window].surface.clone());
        self.request_token_for_surface(compositor, serial, surface.as_ref())
    }

    /// Asks an activation token, with the seat's `serial` and for `surface` when given, whatever
    /// the surface is (a popup's), and waits for it.
    pub fn request_token_for_surface(
        &mut self,
        compositor: &mut Compositor,
        serial: Option<u32>,
        surface: Option<&wl_surface::WlSurface>,
    ) -> String {
        let index = self.ask_token(serial, surface);
        self.roundtrip(compositor);
        self.token(index).expect("a token").to_owned()
    }

    /// Asks an activation token with `serial` of `seat`, any `wl_seat` of the connection, for
    /// `window`'s surface, and waits for it.
    pub fn request_token_on(
        &mut self,
        compositor: &mut Compositor,
        seat: &wl_seat::WlSeat,
        serial: u32,
        window: usize,
    ) -> String {
        let surface = self.state.windows[window].surface.clone();
        let index = self.ask_token_on(Some(seat), Some(serial), Some(&surface));
        self.roundtrip(compositor);
        self.token(index).expect("a token").to_owned()
    }

    /// Asks an activation token, with the seat's `serial` and for `surface` when given, without
    /// waiting for it, and returns its index for [`Client::token`]. Its object is destroyed once
    /// the token comes.
    pub fn ask_token(
        &mut self,
        serial: Option<u32>,
        surface: Option<&wl_surface::WlSurface>,
    ) -> usize {
        self.ask_token_on(None, serial, surface)
    }

    /// [`Client::ask_token`] with `seat` rather than the client's own `wl_seat` when given.
    fn ask_token_on(
        &mut self,
        seat: Option<&wl_seat::WlSeat>,
        serial: Option<u32>,
        surface: Option<&wl_surface::WlSurface>,
    ) -> usize {
        let qh = self.queue.handle();
        let index = self.state.tokens.len();
        self.state.tokens.push(None);
        let token = self
            .state
            .activation
            .as_ref()
            .expect("xdg_activation_v1")
            .get_activation_token(&qh, index);
        if let Some(serial) = serial {
            let seat = seat.or(self.state.seat.as_ref()).expect("wl_seat");
            token.set_serial(serial, seat);
        }
        if let Some(surface) = surface {
            token.set_surface(surface);
        }
        token.commit();
        index
    }

    /// Asks an activation token with the seat's `serial` for `window`'s surface, which it destroys,
    /// its role first, before it commits the token; waits for the token.
    pub fn request_token_of_destroyed_window(
        &mut self,
        compositor: &mut Compositor,
        serial: u32,
        window: usize,
    ) -> String {
        let qh = self.queue.handle();
        let index = self.state.tokens.len();
        self.state.tokens.push(None);
        let token = self
            .state
            .activation
            .as_ref()
            .expect("xdg_activation_v1")
            .get_activation_token(&qh, index);
        token.set_serial(serial, self.state.seat.as_ref().expect("wl_seat"));
        token.set_surface(&self.state.windows[window].surface);
        self.close(window);
        self.state.windows[window].surface.destroy();
        token.commit();
        self.roundtrip(compositor);
        self.token(index).expect("a token").to_owned()
    }

    /// Asks a token twice of one object, which is an error.
    pub fn ask_token_twice(&mut self) {
        let qh = self.queue.handle();
        let index = self.state.tokens.len();
        self.state.tokens.push(None);
        let activation = self.state.activation.as_ref().expect("xdg_activation_v1");
        let token = activation.get_activation_token(&qh, index);
        token.commit();
        token.commit();
    }

    /// The token asked `index`th, once it came.
    pub fn token(&self, index: usize) -> Option<&str> {
        self.state.tokens.get(index)?.as_deref()
    }

    /// How many tokens the client asked.
    pub fn tokens_asked(&self) -> usize {
        self.state.tokens.len()
    }

    /// Asks that `window` be activated with `token`.
    pub fn activate(&self, token: &str, window: usize) {
        self.activate_surface(token, &self.state.windows[window].surface);
    }

    /// Asks that the window of `surface` be activated with `token`, whatever the surface is.
    pub fn activate_surface(&self, token: &str, surface: &wl_surface::WlSurface) {
        self.state
            .activation
            .as_ref()
            .expect("xdg_activation_v1")
            .activate(token.to_owned(), surface);
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, usize> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.tokens[*index] = Some(token);
            proxy.destroy();
        }
    }
}

impl Dispatch<xdg_activation_v1::XdgActivationV1, ()> for ClientState {
    fn event(
        _: &mut Self,
        _: &xdg_activation_v1::XdgActivationV1,
        _: xdg_activation_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
