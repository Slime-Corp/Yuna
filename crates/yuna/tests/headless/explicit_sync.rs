//! `wp_linux_drm_syncobj_v1` (`docs/rules/explicit-synchronisation.md`): a commit waits for the point that
//! says its buffer is drawn, and the buffer comes back by a point too, once nothing reads it.
//!
//! No GPU here: the test keeps the timelines, in the kernel's place.

use std::cell::RefCell;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::rc::Rc;
use std::time::Duration;

use rustix::event::{EventfdFlags, eventfd};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::linux_drm_syncobj::v1::client::{
    wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
};
use yuna_core::{Compositor, HeldFrames, TimelineDevice};
use yuna_types::PixelRect;

use crate::client::{Client, ProtocolError, sealed_memory_file};
use crate::dmabuf::{SHARED_SIDE, offers_linear_argb8888, shared_buffer};
use crate::{BLUE, OUTPUT, RED, assert_rests, manual_compositor, run_armed_deadlines};

const GREEN: u32 = 0xFF_00_FF_00;

/// What a timeline's file holds, before the timeline's number.
const TIMELINE: u32 = 0x54_49_4D_45;

/// The clients' timelines, each named by the number that its file holds.
#[derive(Clone, Default)]
struct Timelines(Rc<RefCell<Kept>>);

#[derive(Default)]
struct Kept {
    /// Those Yuna holds, one for each time that it took it.
    held: Vec<u32>,
    /// The points reached, by whom made the timeline and by Yuna.
    reached: Vec<(u32, u64)>,
    /// What is to be told of a point not reached yet.
    told: Vec<(u32, u64, OwnedFd)>,
}

impl TimelineDevice for Timelines {
    fn import(&self, file: OwnedFd) -> io::Result<u32> {
        let mut words = [[0; 4]; 2];
        File::from(file).read_exact_at(words.as_flattened_mut(), 0)?;
        let [kind, number] = words.map(u32::from_ne_bytes);
        if kind != TIMELINE {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.0.borrow_mut().held.push(number);
        Ok(number)
    }

    fn forget(&self, timeline: u32) {
        let held = &mut self.0.borrow_mut().held;
        let at = held.iter().position(|held| *held == timeline);
        held.remove(at.expect("a timeline that is held"));
    }

    fn reached(&self, timeline: u32, point: u64) -> io::Result<OwnedFd> {
        let told = eventfd(0, EventfdFlags::CLOEXEC)?;
        if self.is_reached(timeline, point) {
            rustix::io::write(&told, &1u64.to_ne_bytes())?;
        } else {
            let copy = told.try_clone()?;
            self.0.borrow_mut().told.push((timeline, point, copy));
        }
        Ok(told)
    }

    fn reach(&self, timeline: u32, point: u64) -> io::Result<()> {
        let mut kept = self.0.borrow_mut();
        kept.reached.push((timeline, point));
        for (of, at, told) in &kept.told {
            if (*of, true) == (timeline, *at <= point) {
                rustix::io::write(told, &1u64.to_ne_bytes())?;
            }
        }
        Ok(())
    }
}

impl Timelines {
    fn is_reached(&self, timeline: u32, point: u64) -> bool {
        let reached = &self.0.borrow().reached;
        let mut reached = reached.iter();
        reached.any(|(of, at)| *of == timeline && *at >= point)
    }

    /// The client's GPU has done what reaches the point.
    fn drawn(&self, timeline: u32, point: u64) {
        self.reach(timeline, point).expect("a descriptor written");
    }
}

/// The timeline whose points say that a buffer is drawn.
const DRAWN: u32 = 1;
/// Those whose points give a buffer back, one for each buffer.
const GIVEN_BACK: [u32; 2] = [2, 3];

fn timeline_file(number: u32) -> File {
    sealed_memory_file(&[TIMELINE, number])
}

type Subsurface = (WlSurface, WpLinuxDrmSyncobjSurfaceV1);

/// A client whose window gives points with its buffers.
struct Explicit {
    client: Client,
    window: usize,
    points: WpLinuxDrmSyncobjSurfaceV1,
    drawn: WpLinuxDrmSyncobjTimelineV1,
    given_back: [WpLinuxDrmSyncobjTimelineV1; 2],
}

impl Explicit {
    /// None where Yuna reads no dmabuf.
    fn connect(compositor: &mut Compositor) -> Option<Explicit> {
        let mut client = Client::connect(compositor);
        if !offers_linear_argb8888(compositor, &client) {
            return None;
        }
        let manager = client.bind_explicit_sync();
        let window = client.open_window(compositor);
        client.ack(window);
        let surface = client.window(window).surface.clone();
        let points = client.points_of(&manager, &surface);
        let [drawn, first, second] = [DRAWN, GIVEN_BACK[0], GIVEN_BACK[1]]
            .map(|number| client.import_timeline(&manager, &timeline_file(number)));
        // What it made of the global outlives it.
        manager.destroy();
        Some(Explicit {
            client,
            window,
            points,
            drawn,
            given_back: [first, second],
        })
    }

    /// Commits a buffer of `colour`, drawn at `point`, given back at the same of its own timeline.
    fn commit(&mut self, compositor: &mut Compositor, colour: u32, (buffer, point): (usize, u32)) {
        let shared = shared_buffer(&mut self.client, colour);
        self.client
            .attach_buffer(self.window, &shared, SHARED_SIDE, SHARED_SIDE);
        self.points.set_acquire_point(&self.drawn, 0, point);
        self.points
            .set_release_point(&self.given_back[buffer], 0, point);
        self.client.commit(self.window);
        self.settle(compositor);
    }

    /// Adds a synchronised subsurface to the window, whose points are given apart.
    fn add_subsurface(&mut self, compositor: &mut Compositor) -> Subsurface {
        let added = self.client.add_subsurface(self.window);
        self.client.commit(self.window);
        self.settle(compositor);
        self.client.subsurface(added).role.set_sync();
        let surface = self.client.subsurface(added).surface.clone();
        let manager = self.client.bind_explicit_sync();
        let points = self.client.points_of(&manager, &surface);
        manager.destroy();
        (surface, points)
    }

    fn attach_to(&mut self, (surface, _): &Subsurface, colour: u32) {
        let shared = shared_buffer(&mut self.client, colour);
        surface.attach(Some(&shared), 0, 0);
        surface.damage_buffer(0, 0, SHARED_SIDE, SHARED_SIDE);
    }

    /// Of a buffer drawn at `point`, given back at the same of the second buffer's timeline.
    fn give_points(&self, points: &WpLinuxDrmSyncobjSurfaceV1, point: u32) {
        points.set_acquire_point(&self.drawn, 0, point);
        points.set_release_point(&self.given_back[1], 0, point);
    }

    fn settle(&mut self, compositor: &mut Compositor) {
        self.client.roundtrip(compositor);
        run_armed_deadlines(compositor);
        self.client.roundtrip(compositor);
    }
}

fn shown(compositor: &mut Compositor) -> u32 {
    let pixel = compositor.read_pixels(OUTPUT, PixelRect::pixel(100, 100));
    let [red, green, blue, alpha] = pixel.expect("drawn")[..] else {
        panic!("one pixel");
    };
    u32::from_be_bytes([alpha, red, green, blue])
}

/// The clients' own word is taken: a commit waits for its point, whatever the buffer's fence says, and
/// Yuna rests meanwhile. The buffer that it takes the place of comes back by its point, and not before.
#[test]
fn a_commit_waits_for_its_point_and_gives_the_buffer_before_back_by_another() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let Some(mut client) = Explicit::connect(&mut compositor) else {
        return;
    };
    // By the fences, no buffer would ever be drawn.
    compositor.set_fence_of_buffer(|_| eventfd(0, EventfdFlags::CLOEXEC).ok());

    timelines.drawn(DRAWN, 1);
    client.commit(&mut compositor, GREEN, (0, 1));
    assert_eq!(compositor.fences_waited(), 0);
    assert_eq!(shown(&mut compositor), GREEN);

    client.commit(&mut compositor, BLUE, (1, 2));
    assert_eq!(compositor.fences_waited(), 1);
    assert_eq!(shown(&mut compositor), GREEN, "not drawn yet");
    assert!(!timelines.is_reached(GIVEN_BACK[0], 1), "it still shows");
    assert_rests(&mut compositor);

    timelines.drawn(DRAWN, 2);
    client.settle(&mut compositor);
    assert_eq!(shown(&mut compositor), BLUE);
    assert!(timelines.is_reached(GIVEN_BACK[0], 1));
    assert!(!timelines.is_reached(GIVEN_BACK[1], 2), "it shows");
    assert_rests(&mut compositor);
}

/// A frame still reads what it shows: its point is not reached before the GPU has done with it, though
/// another buffer took its place. It is then, with nothing asked by the client.
#[test]
fn a_late_frame_keeps_the_point_of_the_buffer_it_reads() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let Some(mut client) = Explicit::connect(&mut compositor) else {
        return;
    };
    timelines.drawn(DRAWN, 9);
    for (point, held) in [(1, HeldFrames::InFlight), (2, HeldFrames::Overdue)] {
        compositor.hold_frames(held);
        client.commit(&mut compositor, GREEN, (0, point));
        assert!(compositor.is_drawing(), "{held:?}");
        client.commit(&mut compositor, BLUE, (1, point));
        let point = u64::from(point);
        assert!(!timelines.is_reached(GIVEN_BACK[0], point), "{held:?}");

        compositor.hold_frames(HeldFrames::Free);
        compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
        // The renderer has let it go before its client may draw in it (ADR-0210).
        assert_eq!(compositor.imported_bytes(), 0, "{held:?}");
        compositor.flush();
        assert!(timelines.is_reached(GIVEN_BACK[0], point), "{held:?}");
        run_armed_deadlines(&mut compositor);
    }
}

/// A buffer that waits for a point never reached comes back as its surface goes, and nothing is kept of
/// a client that left.
#[test]
fn what_never_shows_comes_back_and_nothing_is_kept_of_a_client_gone() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let Some(mut client) = Explicit::connect(&mut compositor) else {
        return;
    };
    timelines.drawn(DRAWN, 1);
    client.commit(&mut compositor, GREEN, (0, 1));
    client.commit(&mut compositor, BLUE, (1, 2));
    assert_eq!(compositor.explicit_sync_records(), (1, 1, 3));
    assert_eq!(timelines.0.borrow().held, [DRAWN, 2, 3]);

    client.client.close(client.window);
    client.client.destroy_surface(client.window);
    client.settle(&mut compositor);
    for (buffer, point) in [(0, 1), (1, 2)] {
        assert!(timelines.is_reached(GIVEN_BACK[buffer], point), "{buffer}");
    }
    assert_eq!(compositor.explicit_sync_records(), (0, 1, 3));
    assert_eq!(compositor.fences_waited(), 0);

    drop(client);
    for _ in 0..2 {
        compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
        run_armed_deadlines(&mut compositor);
    }
    assert_eq!(compositor.explicit_sync_records(), (0, 0, 0));
    assert_eq!(timelines.0.borrow().held, [0; 0]);
    assert_rests(&mut compositor);
}

/// Images of a synchronised subsurface that others replace before its window commits: each comes back at
/// once, for its client may wait for a free one before it commits the window.
#[test]
fn a_synchronised_subsurfaces_replaced_images_come_back_at_once() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let Some(mut client) = Explicit::connect(&mut compositor) else {
        return;
    };
    timelines.drawn(DRAWN, 4);
    client.commit(&mut compositor, GREEN, (0, 1));
    let subsurface = client.add_subsurface(&mut compositor);
    for point in 2..=5 {
        // The last is not drawn yet.
        client.attach_to(&subsurface, BLUE);
        client.give_points(&subsurface.1, point);
        subsurface.0.commit();
        client.settle(&mut compositor);
    }
    let reached = |point| {
        timelines
            .0
            .borrow()
            .reached
            .contains(&(GIVEN_BACK[1], point))
    };
    assert_eq!([2, 3, 4, 5].map(reached), [true, true, true, false]);

    client.client.commit(client.window);
    client.settle(&mut compositor);
    assert_eq!(
        shown(&mut compositor),
        GREEN,
        "it waits with its subsurface"
    );
    timelines.drawn(DRAWN, 5);
    client.settle(&mut compositor);
    assert_eq!(shown(&mut compositor), BLUE);
    assert!(!reached(5), "it shows");
}

/// A window that commits between what its synchronised subsurface attaches and that subsurface's commit
/// takes the image with it, whether its points were given or not: the client did nothing wrong, and its
/// buffer comes back once another shows.
#[test]
fn a_window_that_commits_before_its_subsurface_ends_no_client() {
    for points_first in [true, false] {
        let mut compositor = manual_compositor();
        let timelines = Timelines::default();
        compositor.offer_explicit_sync(timelines.clone());
        let Some(mut client) = Explicit::connect(&mut compositor) else {
            return;
        };
        timelines.drawn(DRAWN, 9);
        client.commit(&mut compositor, GREEN, (0, 1));
        let subsurface = client.add_subsurface(&mut compositor);
        client.attach_to(&subsurface, BLUE);
        if points_first {
            client.give_points(&subsurface.1, 2);
        }
        client.client.commit(client.window);
        client.settle(&mut compositor);
        if !points_first {
            client.give_points(&subsurface.1, 2);
        }
        subsurface.0.commit();
        client.client.commit(client.window);
        client.settle(&mut compositor);
        assert_eq!(shown(&mut compositor), BLUE);
        assert!(!timelines.is_reached(GIVEN_BACK[1], 2), "it shows");

        client.attach_to(&subsurface, RED);
        client.give_points(&subsurface.1, 3);
        subsurface.0.commit();
        client.client.commit(client.window);
        client.settle(&mut compositor);
        assert_eq!(shown(&mut compositor), RED);
        assert!(timelines.is_reached(GIVEN_BACK[1], 2));
        assert!(!timelines.is_reached(GIVEN_BACK[1], 3), "it shows");
    }
}

/// A frame reads the buffer of a surface that goes, or of a client that leaves: its point is reached once
/// the GPU has done with it, and not before.
#[test]
fn a_frame_keeps_the_point_of_a_surface_or_a_client_gone() {
    for leaves in [false, true] {
        let mut compositor = manual_compositor();
        let timelines = Timelines::default();
        compositor.offer_explicit_sync(timelines.clone());
        let Some(mut client) = Explicit::connect(&mut compositor) else {
            return;
        };
        timelines.drawn(DRAWN, 9);
        compositor.hold_frames(HeldFrames::InFlight);
        client.commit(&mut compositor, GREEN, (0, 1));
        assert!(compositor.is_drawing());
        let mut round = || {
            let round = compositor.dispatch(Some(Duration::ZERO));
            round.expect("the compositor dispatches");
        };
        if leaves {
            drop(client);
        } else {
            client.client.close(client.window);
            client.client.destroy_surface(client.window);
            client.client.send();
        }
        for _ in 0..3 {
            round();
        }
        assert!(!timelines.is_reached(GIVEN_BACK[0], 1), "leaves: {leaves}");
        compositor.hold_frames(HeldFrames::Free);
        let round = compositor.dispatch(Some(Duration::ZERO));
        round.expect("the compositor dispatches");
        assert!(timelines.is_reached(GIVEN_BACK[0], 1), "leaves: {leaves}");
    }
}

/// Each ends its client alone: a file that is no timeline, and points given with shared memory.
#[test]
fn a_file_that_is_no_timeline_and_a_buffer_that_carries_no_point_are_errors() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let error = |interface: &str, code| ProtocolError {
        interface: interface.to_owned(),
        code,
    };
    let mut client = Client::connect(&mut compositor);
    let manager = client.bind_explicit_sync();
    client.import_timeline(&manager, &sealed_memory_file(&[0, 0]));
    assert_eq!(
        client.protocol_error(&mut compositor),
        error("wp_linux_drm_syncobj_manager_v1", 1)
    );

    let mut client = Client::connect(&mut compositor);
    let manager = client.bind_explicit_sync();
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let surface = client.window(window).surface.clone();
    let points = client.points_of(&manager, &surface);
    let timeline = client.import_timeline(&manager, &timeline_file(DRAWN));
    points.set_acquire_point(&timeline, 0, 1);
    points.set_release_point(&timeline, 0, 2);
    client.attach(window, 64, 64, RED);
    client.commit(window);
    assert_eq!(
        client.protocol_error(&mut compositor),
        error("wp_linux_drm_syncobj_surface_v1", 2)
    );
    drop(client);
    compositor
        .dispatch(Some(Duration::ZERO))
        .expect("the compositor lives");
}

/// The same in a subsurface of a synchronised subsurface, whose own commits show nothing: only the window's
/// does.
#[test]
fn a_nested_subsurfaces_replaced_images_come_back_at_once() {
    let mut compositor = manual_compositor();
    let timelines = Timelines::default();
    compositor.offer_explicit_sync(timelines.clone());
    let Some(mut client) = Explicit::connect(&mut compositor) else {
        return;
    };
    timelines.drawn(DRAWN, 100);
    client.commit(&mut compositor, GREEN, (0, 1));
    let (middle, _) = client.add_subsurface(&mut compositor);
    let inner = client.client.add_subsurface_to(&middle, (0, 0));
    client.client.subsurface(inner).role.set_sync();
    let surface = client.client.subsurface(inner).surface.clone();
    let manager = client.client.bind_explicit_sync();
    let points = client.client.points_of(&manager, &surface);
    let inner = (surface, points);
    for point in 2..=9 {
        client.attach_to(&inner, BLUE);
        client.give_points(&inner.1, point);
        inner.0.commit();
        middle.commit();
        client.settle(&mut compositor);
        for before in 2..point {
            let before = u64::from(before);
            assert!(
                timelines.is_reached(GIVEN_BACK[1], before),
                "{before}, {point}"
            );
        }
        assert!(!timelines.is_reached(GIVEN_BACK[1], point.into()));
    }
    client.client.commit(client.window);
    client.settle(&mut compositor);
    assert!(!timelines.is_reached(GIVEN_BACK[1], 9));
    assert_eq!(shown(&mut compositor), BLUE);
}

/// An image on its way to show is not given back for the next one, though its surface, or the one above it,
/// is synchronised again meanwhile.
#[test]
fn an_image_queued_while_desynchronised_is_held_until_it_goes() {
    for nested in [false, true] {
        let mut compositor = manual_compositor();
        let timelines = Timelines::default();
        compositor.offer_explicit_sync(timelines.clone());
        let Some(mut client) = Explicit::connect(&mut compositor) else {
            return;
        };
        timelines.drawn(DRAWN, 1);
        client.commit(&mut compositor, GREEN, (0, 1));
        let mut sub = client.add_subsurface(&mut compositor);
        // What is synchronised, then not, then again.
        let turned = client.client.subsurface(0).role.clone();
        let above = sub.0.clone();
        if nested {
            let inner = client.client.add_subsurface_to(&above, (0, 0));
            client.client.subsurface(inner).role.set_sync();
            let surface = client.client.subsurface(inner).surface.clone();
            let manager = client.client.bind_explicit_sync();
            sub = (surface.clone(), client.client.points_of(&manager, &surface));
        }
        client.attach_to(&sub, BLUE);
        client.give_points(&sub.1, 2);
        sub.0.commit();
        turned.set_desync();
        above.commit();
        turned.set_sync();
        client.attach_to(&sub, RED);
        client.give_points(&sub.1, 3);
        sub.0.commit();
        client.settle(&mut compositor);
        assert!(!timelines.is_reached(GIVEN_BACK[1], 2), "nested: {nested}");
        timelines.drawn(DRAWN, 2);
        client.settle(&mut compositor);
        assert_eq!(shown(&mut compositor), BLUE, "nested: {nested}");
        assert!(!timelines.is_reached(GIVEN_BACK[1], 2), "nested: {nested}");
        timelines.drawn(DRAWN, 3);
        client.client.commit(client.window);
        client.settle(&mut compositor);
        assert_eq!(shown(&mut compositor), RED, "nested: {nested}");
        assert!(timelines.is_reached(GIVEN_BACK[1], 2), "nested: {nested}");
    }
}

/// Where Yuna draws on the processor, no device takes timelines: nothing is offered.
#[test]
fn the_processor_offers_no_explicit_synchronisation() {
    let mut compositor = manual_compositor();
    let client = Client::connect(&mut compositor);
    assert!(!client.is_offered_explicit_sync());
}
