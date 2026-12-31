//! `wp_presentation`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the feedback that clients asked of each
//! surface's content, until a frame that shows it takes it.
//!
//! A feedback is of the content of its surface's next commit. Once that applies, the feedback of the
//! content it takes the place of is discarded, if no frame took it: that content never showed. A commit
//! that no feedback was asked of leaves what was asked of the one before, which the next frame that shows
//! the surface tells.
//!
//! What a client asks of a surface that it never commits, or of a synchronised subsurface whose parent
//! never does, is kept until the surface goes, [`MAX_FEEDBACK_PER_SURFACE`] at most.

use std::collections::VecDeque;

use rustc_hash::FxHashMap;
use yuna_surfaces::UpdateNumber;
use yuna_wayland::presentation::PresentationRequest;
use yuna_wayland::{ObjectHandle, ObjectId};

/// The most feedback that waits for the commits of a surface to apply. One past it is discarded at once,
/// as if its content never showed. A client asks one for each frame, and a window has 32 commits that wait at
/// most; a synchronised subsurface may commit without end before its window does.
const MAX_FEEDBACK_PER_SURFACE: usize = 128;

/// What this module reads of the core.
pub(crate) trait PresentationView {
    /// The number of the commit that will take what `surface`'s requests write now; none once the
    /// surface goes.
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber>;
}

/// What the module keeps of a surface, while feedback is asked of it.
#[derive(Debug, Default)]
struct Record {
    /// The feedback asked of the commits not applied yet, the oldest first.
    waiting: VecDeque<(UpdateNumber, Vec<ObjectHandle>)>,
    /// The feedback of the content applied, that no frame took yet.
    current: Vec<ObjectHandle>,
}

/// The feedback asked by every client, of what no frame has shown yet.
#[derive(Debug, Default)]
pub(crate) struct Presentation {
    by_surface: FxHashMap<ObjectId, Record>,
}

impl Presentation {
    /// The feedback to discard at once, if any.
    pub(crate) fn handle_request(
        &mut self,
        view: &impl PresentationView,
        request: PresentationRequest,
    ) -> Option<ObjectHandle> {
        let PresentationRequest::Feedback { surface, callback } = request else {
            return None;
        };
        let callback = callback.into_handle();
        let Some(commit) = view.next_commit(&surface) else {
            return Some(callback);
        };
        let waiting = &mut self.by_surface.entry(surface).or_default().waiting;
        let asked: usize = waiting.iter().map(|(_, asked)| asked.len()).sum();
        if asked >= MAX_FEEDBACK_PER_SURFACE {
            return Some(callback);
        }
        match waiting.back_mut() {
            Some((of, asked)) if *of == commit => asked.push(callback),
            _ => waiting.push_back((commit, vec![callback])),
        }
        None
    }

    /// The state of `surface` applied through its commit `commit`, asked only for a surface that
    /// feedback is asked of. The feedback to discard: of content that no frame showed.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) -> Vec<ObjectHandle> {
        let mut never_shown = Vec::new();
        let Some(record) = self.by_surface.get_mut(surface) else {
            return never_shown;
        };
        let commit = commit();
        while let Some((of, _)) = record.waiting.front()
            && *of <= commit
            && let Some((_, asked)) = record.waiting.pop_front()
        {
            never_shown.extend(std::mem::replace(&mut record.current, asked));
        }
        never_shown
    }

    /// Takes the feedback of the content that `surface` has now, for the frame that shows it.
    pub(crate) fn take(&mut self, surface: &ObjectId) -> Vec<ObjectHandle> {
        let Some(record) = self.by_surface.get_mut(surface) else {
            return Vec::new();
        };
        let taken = std::mem::take(&mut record.current);
        if record.waiting.is_empty() {
            self.by_surface.remove(surface);
        }
        taken
    }

    /// `surface` is destroyed. The feedback to discard: all that was asked of it.
    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) -> Vec<ObjectHandle> {
        let record = self.by_surface.remove(surface).unwrap_or_default();
        let waiting = record.waiting.into_iter().flat_map(|(_, asked)| asked);
        record.current.into_iter().chain(waiting).collect()
    }

    /// How many surfaces it keeps a record of.
    pub(crate) fn records(&self) -> usize {
        self.by_surface.len()
    }

    /// Whether no feedback waits for a frame: nearly always, since few clients ask any.
    pub(crate) fn is_idle(&self) -> bool {
        self.by_surface.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use yuna_wayland::NewObject;

    use super::*;

    const SURFACE: u32 = 3;

    /// A core whose surface has committed so many times, or went.
    struct FakeView(Cell<Option<u64>>);

    impl PresentationView for FakeView {
        fn next_commit(&self, _: &ObjectId) -> Option<UpdateNumber> {
            self.0.get().map(|commits| UpdateNumber(commits + 1))
        }
    }

    fn object(id: u32) -> ObjectHandle {
        ObjectHandle::synthetic(1, id, 2)
    }

    fn ask(module: &mut Presentation, view: &FakeView, callback: u32) -> Option<ObjectHandle> {
        let request = PresentationRequest::Feedback {
            surface: object(SURFACE).id().clone(),
            callback: NewObject::new(object(callback)),
        };
        module.handle_request(view, request)
    }

    fn applied(module: &mut Presentation, commit: u64) -> Vec<ObjectHandle> {
        module.surface_applied(object(SURFACE).id(), || UpdateNumber(commit))
    }

    fn take(module: &mut Presentation) -> Vec<ObjectHandle> {
        module.take(object(SURFACE).id())
    }

    #[test]
    fn a_frame_takes_the_feedback_of_the_content_applied() {
        let (mut module, view) = (Presentation::default(), FakeView(Cell::new(Some(0))));
        assert!(module.is_idle());
        assert_eq!(ask(&mut module, &view, 10), None);
        assert_eq!(ask(&mut module, &view, 11), None);
        assert_eq!(take(&mut module), [], "not applied yet");
        assert!(!module.is_idle());

        view.0.set(Some(1));
        ask(&mut module, &view, 12);
        assert_eq!(applied(&mut module, 1), []);
        assert_eq!(take(&mut module), [object(10), object(11)]);
        assert_eq!(take(&mut module), [], "taken once");
        assert!(!module.is_idle(), "the next commit's waits");
        assert_eq!(applied(&mut module, 2), []);
        assert_eq!(take(&mut module), [object(12)]);
        assert!(module.is_idle());
    }

    #[test]
    fn content_replaced_before_a_frame_never_showed() {
        let (mut module, view) = (Presentation::default(), FakeView(Cell::new(Some(0))));
        for commits in 0..3 {
            view.0.set(Some(commits));
            ask(&mut module, &view, 10 + commits as u32);
        }
        // Three commits that waited apply at once.
        assert_eq!(applied(&mut module, 3), [object(10), object(11)]);
        // One without feedback leaves the one before.
        assert_eq!(applied(&mut module, 4), []);
        assert_eq!(take(&mut module), [object(12)]);
    }

    /// A client that asks without end, of a surface that it never commits or of commits that wait.
    #[test]
    fn feedback_past_a_surfaces_bound_is_discarded_at_once() {
        let (mut module, view) = (Presentation::default(), FakeView(Cell::new(Some(0))));
        for id in 100..228 {
            view.0.set(Some(u64::from(id / 150)));
            assert_eq!(ask(&mut module, &view, id), None);
        }
        assert_eq!(ask(&mut module, &view, 300), Some(object(300)));
        assert_eq!(applied(&mut module, 1), []);
        assert_eq!(take(&mut module).len(), 50);
        assert_eq!(ask(&mut module, &view, 301), None, "there is room again");
    }

    #[test]
    fn all_that_was_asked_of_a_surface_gone_is_discarded() {
        let (mut module, view) = (Presentation::default(), FakeView(Cell::new(Some(0))));
        ask(&mut module, &view, 10);
        applied(&mut module, 1);
        view.0.set(Some(1));
        ask(&mut module, &view, 11);
        let gone = module.surface_destroyed(object(SURFACE).id());
        assert_eq!(gone, [object(10), object(11)]);
        assert!(module.is_idle());

        view.0.set(None);
        assert_eq!(ask(&mut module, &view, 12), Some(object(12)));
        assert!(module.is_idle());
    }
}
