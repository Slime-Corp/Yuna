//! `wp_presentation`: a client asks when the content of a commit shows.
//!
//! The feedback asked is `protocol.rs`'s until a frame shows its content. The frame then takes it
//! ([`TakenFeedback`]) and tells it at the refresh that shows the frame (`showing.rs`).

mod protocol;

use std::fmt;
use std::time::Duration;

use rustix::time::ClockId;
use yuna_output::{RefreshAt, RefreshLength};
use yuna_surfaces::UpdateNumber;
use yuna_wayland::presentation::{FeedbackEvent, PresentationDispatch, PresentationRequest};
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::state::State;
pub(crate) use protocol::Presentation;
use protocol::PresentationView;

/// The version of a `wp_presentation_feedback` since which a varying refresh may be told.
const VARIABLE_REFRESH_SINCE: u32 = 2;

impl PresentationView for State {
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber> {
        let surface = self.wl_surface_of(surface)?;
        Some(crate::waits::next_commit(&surface))
    }
}

impl PresentationDispatch for State {
    fn presentation_clock(&self) -> u32 {
        // The clock of Yuna's own times (`clock.rs`).
        ClockId::Monotonic as u32
    }

    fn presentation_request(&mut self, _: &ObjectHandle, request: PresentationRequest) {
        // Lent out, so that it can read the rest of the state.
        let mut presentation = std::mem::take(&mut self.presentation);
        let never_shown = presentation.handle_request(self, request);
        self.presentation = presentation;
        self.discard_feedback(never_shown);
    }
}

yuna_wayland::delegate_presentation!(State);

impl State {
    /// Tells the clients of `never_shown` that the content they ask of never showed.
    pub(crate) fn discard_feedback(&self, never_shown: impl IntoIterator<Item = ObjectHandle>) {
        let mut never_shown = never_shown.into_iter().peekable();
        if never_shown.peek().is_some() {
            discard(
                &Display::from_wayland(self.display_handle.clone()),
                never_shown,
            );
        }
    }
}

fn discard(display: &Display, never_shown: impl IntoIterator<Item = ObjectHandle>) {
    for asked in never_shown {
        display.send_presentation_feedback(asked.id(), FeedbackEvent::Discarded);
    }
}

/// The feedback of what one frame of an output shows, taken to be told when it shows. Each client
/// hears of its content once, whatever becomes of the frame: what was not told shown is discarded with it.
pub(crate) struct TakenFeedback {
    display: Display,
    /// By surface, in the order of the frame's.
    asked: Vec<(ObjectId, Vec<ObjectHandle>)>,
}

impl TakenFeedback {
    pub(crate) fn new(display: Display, asked: Vec<(ObjectId, Vec<ObjectHandle>)>) -> Self {
        TakenFeedback { display, asked }
    }

    /// The frame showed at the refresh `at`, of `length`. `outputs_of` gives the client's objects of
    /// the frame's output, from a surface of its own; none for a surface gone, whose feedback is discarded.
    pub(crate) fn presented(
        mut self,
        at: RefreshAt,
        length: RefreshLength,
        outputs_of: impl Fn(&ObjectId) -> Option<Vec<ObjectId>>,
    ) {
        for (surface, asked) in std::mem::take(&mut self.asked) {
            let Some(outputs) = outputs_of(&surface) else {
                discard(&self.display, asked);
                continue;
            };
            for feedback in asked {
                let send = |event| {
                    self.display
                        .send_presentation_feedback(feedback.id(), event)
                };
                for output in &outputs {
                    send(FeedbackEvent::SyncOutput(output.clone()));
                }
                let refresh = match length {
                    RefreshLength::Fixed(period) => period,
                    RefreshLength::Variable(shortest)
                        if feedback.version() >= VARIABLE_REFRESH_SINCE =>
                    {
                        shortest
                    }
                    RefreshLength::Variable(_) => Duration::ZERO,
                };
                send(FeedbackEvent::Presented {
                    at: at.at,
                    refresh,
                    sequence: at.seq,
                });
            }
        }
    }
}

impl Drop for TakenFeedback {
    fn drop(&mut self) {
        discard(
            &self.display,
            self.asked.drain(..).flat_map(|(_, asked)| asked),
        );
    }
}

impl fmt::Debug for TakenFeedback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TakenFeedback")
            .field("asked", &self.asked)
            .finish_non_exhaustive()
    }
}
