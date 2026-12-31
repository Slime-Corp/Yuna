//! The adaptor of `wp_presentation`.

use wayland_protocols::wp::presentation_time::server::{
    wp_presentation::{self, WpPresentation},
    wp_presentation_feedback::{self, WpPresentationFeedback},
};
use wayland_server::protocol::wl_output::WlOutput;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::presentation::{
    FeedbackEvent, FeedbackInterface, PresentationDispatch, PresentationRequest, VERSION,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Sends `event` to `object`, a `wp_presentation_feedback`; ignored if the object is already gone.
    pub fn send_presentation_feedback(&self, object: &ObjectId, event: FeedbackEvent) {
        let raw = object.raw().cloned();
        let asked = raw.map(|raw| WpPresentationFeedback::from_id(&self.handle, raw));
        let Some(Ok(asked)) = asked else {
            return;
        };
        match event {
            FeedbackEvent::SyncOutput(output) => {
                let raw = output.raw().cloned();
                let output = raw.map(|raw| WlOutput::from_id(&self.handle, raw));
                if let Some(Ok(output)) = output {
                    asked.sync_output(&output);
                }
            }
            FeedbackEvent::Presented {
                at,
                refresh,
                sequence,
            } => asked.presented(
                (at.as_secs() >> 32) as u32,
                at.as_secs() as u32,
                at.subsec_nanos(),
                refresh.as_nanos() as u32,
                (sequence >> 32) as u32,
                sequence as u32,
                wp_presentation_feedback::Kind::Vsync,
            ),
            FeedbackEvent::Discarded => asked.discarded(),
        }
    }
}

/// Creates the `wp_presentation` global on `display`, shown to every client.
pub fn create_presentation_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpPresentation, Global> + 'static,
{
    display.create_global::<D, WpPresentation, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WpPresentation, Global, D> for Adaptor
where
    D: PresentationDispatch + Dispatch<WpPresentation, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpPresentation>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        let presentation = data_init.init(resource, ());
        presentation.clock_id(state.presentation_clock());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpPresentation, (), D> for Adaptor
where
    D: PresentationDispatch + Dispatch<WpPresentationFeedback, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpPresentation,
        request: wp_presentation::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wp_presentation::Request::Destroy => PresentationRequest::Destroy,
            wp_presentation::Request::Feedback { surface, callback } => {
                let new = data_init.init(callback, ());
                PresentationRequest::Feedback {
                    surface: ObjectId::from_raw(surface.id()),
                    callback: NewObject::<FeedbackInterface>::new(handle_of(client, &new)),
                }
            }
            _ => return,
        };
        state.presentation_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpPresentationFeedback, (), D> for Adaptor
where
    D: PresentationDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpPresentationFeedback,
        _request: wp_presentation_feedback::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // It has none.
    }
}

/// Wires presentation's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`PresentationDispatch`].
#[macro_export]
macro_rules! delegate_presentation {
    ($state:ty) => {
        $crate::__delegate!($state, global WpPresentation, $crate::Global);
        $crate::__delegate!($state, object WpPresentation);
        $crate::__delegate!($state, object WpPresentationFeedback);
    };
}
