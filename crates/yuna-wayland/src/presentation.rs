//! `wp_presentation` (version 2): requests, events and the small dispatch trait implemented by the core.
//! It has no error that a request of a live client can make.

use std::time::Duration;

use crate::{NewObject, ObjectHandle, ObjectId};

/// The version of `wp_presentation` Yuna offers.
pub const VERSION: u32 = 2;

/// Marker type for a newly created `wp_presentation_feedback`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedbackInterface;

/// Requests on `wp_presentation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresentationRequest {
    /// The client destroys its handle of the global; the feedback it asked is still told.
    Destroy,
    /// Tell when the content of a surface's next commit shows.
    Feedback {
        /// The `wl_surface`.
        surface: ObjectId,
        /// The newly created `wp_presentation_feedback`.
        callback: NewObject<FeedbackInterface>,
    },
}

/// Events on `wp_presentation_feedback`. The last two end the object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedbackEvent {
    /// The output that the time is of, one of its client's `wl_output`.
    SyncOutput(ObjectId),
    /// The content showed, in step with the output's refresh: Yuna shows no frame torn.
    Presented {
        /// When, on the clock that [`PresentationDispatch::presentation_clock`] names.
        at: Duration,
        /// The time until the output's next refresh; zero when none can be told.
        refresh: Duration,
        /// The number of the refresh.
        sequence: u64,
    },
    /// The content never showed.
    Discarded,
}

/// Small dispatch trait for `wp_presentation`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait PresentationDispatch {
    /// The clock of the times told, as `clock_gettime` numbers it: a client hears it as it binds.
    fn presentation_clock(&self) -> u32;

    /// Handles a request on a `wp_presentation`.
    fn presentation_request(&mut self, object: &ObjectHandle, request: PresentationRequest);
}
