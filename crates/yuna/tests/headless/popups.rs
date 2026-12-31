//! Popups: placed by their positioner within their window's output, drawn just above their
//! window, called back with it, grabbing the keyboard only with a serial Yuna sent, and
//! dismissed with their window or when they cannot be placed.
//!
//! The first window is a half-width column at (16, 16) logical units, after a gap: (24, 24) in
//! pixels at scale 1.5. A popup's place is relative to its parent's window geometry.

use std::time::Duration;

use yuna_core::{Compositor, MAX_POPUP_DEPTH, MAX_POPUPS_PER_WINDOW, OWNER_SEAT, OutputMode};
use yuna_ipc::Command;
use yuna_types::{OutputId, PixelRect, WindowId};

use crate::client::{Client, ConstraintAdjustment, Feedback, Kind, Parent, Placement};
use crate::on_output;
use crate::{
    BLUE, LEAD, OUTPUT, PERIOD, RED, advance_to, assert_rests, boundary,
    first_boundary_at_or_after, manual_compositor, millis, open_and_commit, owner,
    run_armed_deadlines,
};

const GREEN: u32 = 0xFF_00_FF_00;
const RED_PIXEL: [u8; 4] = [255, 0, 0, 255];
const GREEN_PIXEL: [u8; 4] = [0, 255, 0, 255];
const BLUE_PIXEL: [u8; 4] = [0, 0, 255, 255];

/// A menu of 200 × 100 under a 1 × 1 button at (10, 10) of its parent: at (11, 11).
fn menu() -> Placement {
    Placement::below_right((200, 100), (10, 10, 1, 1))
}

/// The pixel at (`x`, `y`) of the default output's last frame: R, G, B, A.
pub(crate) fn pixel(compositor: &mut Compositor, x: i32, y: i32) -> [u8; 4] {
    let bytes = compositor
        .read_pixels(OUTPUT, PixelRect::pixel(on_output(x), on_output(y)))
        .expect("the pixel reads");
    bytes.try_into().expect("four bytes")
}

/// Creates a menu on `parent` that asks a grab with the client's last keyboard `enter` serial,
/// and makes its initial commit.
fn open_grabbing_popup(compositor: &mut Compositor, client: &mut Client, parent: Parent) -> usize {
    let popup = client.create_popup(parent, menu());
    client.grab_popup(popup, client.enter_serial());
    client.commit_popup(popup);
    client.roundtrip(compositor);
    popup
}

/// Opens a window, draws it at boundary 1, and checks it is where these stories expect it.
fn mapped_window(compositor: &mut Compositor, client: &mut Client, start: Duration) -> usize {
    let w = open_and_commit(compositor, client, RED);
    advance_to(compositor, client, boundary(start, 1));
    let placed = compositor.layout().arrange(OUTPUT).expect("the output");
    let rect = placed[0].rect;
    assert_eq!((rect.x, rect.y), (16.0, 16.0));
    w
}

/// Story 1: a popup of a mapped window gets its configure at its initial commit: (11, 11),
/// 200 × 100. Its first buffer is drawn in exactly one frame at the next boundary, over its
/// window: its corner at 16 + 11 = 27 logical units, 40.5 pixels, rounded to 41; 300 × 150
/// pixels. Its frame callback and presentation feedback come at that boundary; then rest.
#[test]
fn a_popup_is_placed_drawn_over_its_window_and_called_back() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);

    let p = client.open_popup(&mut compositor, Parent::Window(w), menu());
    let configures = &client.popup(p).configures;
    assert_eq!(configures.len(), 1);
    let first = configures[0];
    assert_eq!(
        (first.x, first.y, first.width, first.height),
        (11, 11, 200, 100)
    );
    // Popups are not windows of the layout.
    assert_eq!(compositor.layout().window(WindowId(2)), None);

    client.ack_popup(p);
    client.attach_popup(p, 200, 100, GREEN);
    client.request_popup_frame(p);
    client.request_popup_feedback(p);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    let drawn_before = compositor.counters().frames_drawn;
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(compositor.counters().frames_drawn, drawn_before + 1);

    let popup = client.popup(p);
    assert_eq!(popup.frames, vec![millis(boundary(start, 2) - LEAD)]);
    assert_eq!(
        popup.feedback,
        vec![Feedback::Presented {
            time: boundary(start, 2),
            refresh: PERIOD,
            seq: 2,
            flags: Kind::Vsync,
        }]
    );
    assert_eq!(pixel(&mut compositor, 41, 41), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 340, 190), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 40, 41), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 41, 40), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 341, 100), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 100, 191), RED_PIXEL);
    assert_rests(&mut compositor);
}

/// Story 2: a popup 2,000 wide hanging from (1200, 10) would end at 16 + 1201 + 2,000 = 3,217,
/// past the output's right edge at 2,560. With `slide_x` it moves left by the 657 it overflows:
/// to x 544, its right edge on the output's, at 3,840 pixels. It is not cut to its window, which
/// ends at 1,272 logical units, 1,908 pixels.
#[test]
fn a_popup_past_the_output_slides_back_inside() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);

    let placement = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        ..Placement::below_right((2000, 100), (1200, 10, 1, 1))
    };
    let p = client.map_popup(&mut compositor, Parent::Window(w), placement, GREEN);
    let configure = client.popup(p).configures[0];
    assert_eq!(
        (configure.x, configure.y, configure.width, configure.height),
        (544, 11, 2000, 100)
    );
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    let background = pixel(&mut compositor, 3839, 2159);
    // 16 + 544 = 560 logical units: 840 pixels.
    assert_eq!(pixel(&mut compositor, 839, 41), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 840, 41), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 1000, 41), GREEN_PIXEL);
    // Past the window's right edge, over the background.
    assert_eq!(pixel(&mut compositor, 2000, 41), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 3839, 190), GREEN_PIXEL);

    // Without an adjustment allowed, the popup stays where its positioner puts it, past the edge.
    let unadjusted = client.open_popup(
        &mut compositor,
        Parent::Window(w),
        Placement::below_right((2000, 100), (1200, 10, 1, 1)),
    );
    assert_eq!(client.popup(unadjusted).configures[0].x, 1201);

    // Placed again, as its client asks: the answer carries the token.
    client.reposition_popup(p, menu(), 7);
    client.roundtrip(&mut compositor);
    let popup = client.popup(p);
    assert_eq!(popup.repositioned, vec![7]);
    let moved = popup.configures.last().expect("a configure");
    assert_eq!(
        (moved.x, moved.y, moved.width, moved.height),
        (11, 11, 200, 100)
    );

    client.ack_popup(p);
    client.attach_popup(p, 200, 100, GREEN);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 3));
    assert_eq!(pixel(&mut compositor, 41, 41), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 1000, 41), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 2000, 41), background);
    assert_rests(&mut compositor);
}

/// Story 3: a popup that asks a grab with a serial Yuna never sent is dismissed, without a
/// configure; one that asks it with its window's keyboard `enter` serial gets it, and the
/// keyboard goes to the popup; when the popup goes, the keyboard comes back to the window.
#[test]
fn a_popup_grab_needs_a_serial_yuna_sent() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let window_surface = client.window(w).surface.clone();
    assert_eq!(
        client.keyboard_focus().surface,
        Some(window_surface.clone())
    );
    let enter = client.enter_serial();

    let refused = client.create_popup(Parent::Window(w), menu());
    // Serials are counted from 1 upwards by one counter: this one is far ahead of any sent.
    client.grab_popup(refused, enter.wrapping_add(1_000_000));
    client.commit_popup(refused);
    client.roundtrip(&mut compositor);
    assert!(client.popup(refused).done);
    assert!(client.popup(refused).configures.is_empty());
    assert_eq!(
        client.keyboard_focus().surface,
        Some(window_surface.clone())
    );
    client.destroy_popup(refused);

    let granted = client.create_popup(Parent::Window(w), menu());
    client.grab_popup(granted, enter);
    client.commit_popup(granted);
    client.roundtrip(&mut compositor);
    assert!(!client.popup(granted).done);
    assert_eq!(client.popup(granted).configures.len(), 1);
    let popup_surface = client.popup(granted).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(popup_surface));

    client.ack_popup(granted);
    client.attach_popup(granted, 200, 100, GREEN);
    client.commit_popup(granted);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(pixel(&mut compositor, 41, 41), GREEN_PIXEL);

    client.destroy_popup(granted);
    client.roundtrip(&mut compositor);
    assert_eq!(client.keyboard_focus().surface, Some(window_surface));
    advance_to(&mut compositor, &mut client, boundary(start, 3));
    assert_eq!(pixel(&mut compositor, 41, 41), RED_PIXEL);
    assert_rests(&mut compositor);
}

/// A second grabbing popup on the window while a first holds the grab: xdg-shell allows it, so
/// the first is dismissed and the second takes the keyboard, rather than Smithay's protocol
/// error ending the client.
#[test]
fn a_new_grab_on_the_window_ends_the_older_one() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);

    let first = client.create_popup(Parent::Window(w), menu());
    client.grab_popup(first, client.enter_serial());
    client.commit_popup(first);
    client.roundtrip(&mut compositor);
    let first_surface = client.popup(first).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(first_surface));

    let second = client.create_popup(Parent::Window(w), menu());
    client.grab_popup(second, client.enter_serial());
    client.commit_popup(second);
    client.roundtrip(&mut compositor);
    assert!(client.popup(first).done);
    assert!(!client.popup(second).done);
    let second_surface = client.popup(second).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(second_surface));
    // The popups' commits armed their window's next boundary.
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_rests(&mut compositor);
}

/// Story 4: while its window is on a workspace not shown, a popup that keeps asking gets one
/// frame callback a second, as the window would, and its content updates are discarded; when the
/// window unmaps, its popup is dismissed.
#[test]
fn a_hidden_windows_popups_are_called_back_once_a_second_and_go_with_it() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let p = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(
        client.popup(p).frames,
        vec![millis(boundary(start, 2) - LEAD)]
    );
    // It asks again at once, as a game's overlay may.
    client.request_popup_frame(p);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);

    compositor
        .command(
            owner(),
            Command::MoveWindowToSpecial {
                window: None,
                special: "scratch".to_owned(),
            },
        )
        .expect("the window moves");
    advance_to(&mut compositor, &mut client, boundary(start, 3));
    let drawn_when_hidden = compositor.counters().frames_drawn;
    let hidden_at = compositor.now();
    let mut answered = client.popup(p).frames.len();
    while compositor.now() < hidden_at + Duration::from_secs(3) {
        let step = compositor.now() + Duration::from_millis(10);
        advance_to(&mut compositor, &mut client, step);
        if client.popup(p).frames.len() > answered {
            answered = client.popup(p).frames.len();
            client.request_popup_frame(p);
            client.request_popup_feedback(p);
            client.commit_popup(p);
            client.roundtrip(&mut compositor);
        }
    }
    let since_hidden = &client.popup(p).frames[1..];
    let expected: Vec<u32> = (1..=3)
        .map(|second| millis(boundary(start, 2) - LEAD + Duration::from_secs(second)))
        .collect();
    assert_eq!(since_hidden, expected.as_slice());
    assert_eq!(compositor.counters().frames_drawn, drawn_when_hidden);
    let feedback = &client.popup(p).feedback;
    assert_eq!(feedback.len(), 4);
    assert!(feedback[1..].iter().all(|f| *f == Feedback::Discarded));

    client.unmap(w);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    // The last callback asked is answered within the second; then nothing runs.
    advance_to(
        &mut compositor,
        &mut client,
        hidden_at + Duration::from_secs(5),
    );
    assert_rests(&mut compositor);
}

/// Story 5: popups whose parent goes first, a popup of a window not mapped, popups nested three
/// deep, and a parent popup destroyed before its child, which xdg-shell makes a protocol error:
/// Yuna survives each, and a second client keeps getting its frame callbacks.
#[test]
fn popups_misused_take_nothing_down() {
    let mut compositor = manual_compositor();
    let mut other = Client::connect(&mut compositor);
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let steady = open_and_commit(&mut compositor, &mut other, BLUE);
    advance_to(&mut compositor, &mut other, boundary(start, 1));
    // From here, each step asks a frame of the steady window and checks it comes at the next
    // boundary.
    let mut k = 1;
    let mut next_boundary = |compositor: &mut Compositor, other: &mut Client| {
        other.request_frame(steady);
        other.commit(steady);
        other.roundtrip(compositor);
        let frames = other.window(steady).frames.len();
        k += 1;
        advance_to(compositor, other, boundary(start, k));
        assert_eq!(other.window(steady).frames.len(), frames + 1);
    };
    next_boundary(&mut compositor, &mut other);

    // A toplevel destroyed before its popup.
    let w = open_and_commit(&mut compositor, &mut client, RED);
    next_boundary(&mut compositor, &mut other);
    let p = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    client.close(w);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    client.destroy_popup(p);
    next_boundary(&mut compositor, &mut other);

    // A toplevel's surface destroyed before its popup.
    let w = open_and_commit(&mut compositor, &mut client, RED);
    next_boundary(&mut compositor, &mut other);
    let p = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    client.destroy_surface(w);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    client.destroy_popup(p);
    next_boundary(&mut compositor, &mut other);

    // A popup of a window not mapped: dismissed at once, never configured.
    let unmapped = client.open_window(&mut compositor);
    let p = client.open_popup(&mut compositor, Parent::Window(unmapped), menu());
    assert!(client.popup(p).done);
    assert!(client.popup(p).configures.is_empty());
    client.destroy_popup(p);
    next_boundary(&mut compositor, &mut other);

    // Popups nested three deep, each at (11, 11) of its parent.
    let w = open_and_commit(&mut compositor, &mut client, RED);
    next_boundary(&mut compositor, &mut other);
    let first = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let second = client.map_popup(&mut compositor, Parent::Popup(first), menu(), BLUE);
    let third = client.map_popup(&mut compositor, Parent::Popup(second), menu(), GREEN);
    for popup in [first, second, third] {
        let configure = client.popup(popup).configures[0];
        assert_eq!((configure.x, configure.y), (11, 11));
        assert!(!client.popup(popup).done);
    }
    next_boundary(&mut compositor, &mut other);
    client.roundtrip(&mut compositor);
    for popup in [first, second, third] {
        assert_eq!(client.popup(popup).frames.len(), 1);
    }
    for popup in [third, second, first] {
        client.destroy_popup(popup);
    }
    next_boundary(&mut compositor, &mut other);

    // A parent popup destroyed while its child lives: a protocol error ends this client alone.
    let first = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let second = client.map_popup(&mut compositor, Parent::Popup(first), menu(), BLUE);
    assert!(!client.popup(second).done);
    client.destroy_popup_role(first);
    // `xdg_wm_base.not_the_topmost_popup`.
    let error = client.protocol_error(&mut compositor);
    assert_eq!((error.interface.as_str(), error.code), ("xdg_wm_base", 2));
    drop(client);
    next_boundary(&mut compositor, &mut other);
    next_boundary(&mut compositor, &mut other);
    assert_eq!(compositor.layout().focused(OWNER_SEAT), Some(WindowId(1)));
    assert_rests(&mut compositor);
}

/// A cycle of popup parents, which xdg-shell forbids but Smithay does not refuse: each popup's
/// `xdg_surface` is the other's parent before it has a role. Both are dismissed, and Yuna does
/// not walk the cycle for ever.
#[test]
fn a_cycle_of_popup_parents_is_dismissed() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let (a, b) = client.create_popup_cycle(menu());
    client.commit_popup(a);
    client.commit_popup(b);
    client.roundtrip(&mut compositor);
    assert!(client.popup(a).done);
    assert!(client.popup(b).done);

    // The window and its own popups still work.
    let p = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(
        client.popup(p).frames,
        vec![millis(boundary(start, 2) - LEAD)]
    );
    assert_rests(&mut compositor);
}

/// Popups nest at most [`MAX_POPUP_DEPTH`] deep: the next one is dismissed.
#[test]
fn a_popup_nested_past_the_limit_is_dismissed() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let mut parent = Parent::Window(w);
    for _ in 0..MAX_POPUP_DEPTH {
        let popup = client.create_popup(parent, menu());
        parent = Parent::Popup(popup);
    }
    let too_deep = client.create_popup(parent, menu());
    client.roundtrip(&mut compositor);
    assert_eq!(MAX_POPUP_DEPTH, 32);
    assert!(!client.popup(too_deep - 1).done);
    assert!(client.popup(too_deep).done);
    assert_rests(&mut compositor);
}

/// A window has at most [`MAX_POPUPS_PER_WINDOW`] popups, 64, all depths together: four nested
/// and sixty beside them make 64, and none is dismissed; a 65th, nested under the deepest, is
/// dismissed at once. A second client keeps getting its frame callbacks.
#[test]
fn a_window_has_at_most_64_popups() {
    assert_eq!(MAX_POPUPS_PER_WINDOW, 64);
    let mut compositor = manual_compositor();
    let mut other = Client::connect(&mut compositor);
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let steady = open_and_commit(&mut compositor, &mut other, BLUE);
    let w = open_and_commit(&mut compositor, &mut client, RED);
    advance_to(&mut compositor, &mut other, boundary(start, 1));
    client.roundtrip(&mut compositor);

    let mut popups = Vec::new();
    let mut parent = Parent::Window(w);
    for _ in 0..4 {
        let popup = client.create_popup(parent, menu());
        parent = Parent::Popup(popup);
        popups.push(popup);
    }
    for _ in 0..60 {
        popups.push(client.create_popup(Parent::Window(w), menu()));
    }
    client.roundtrip(&mut compositor);
    assert_eq!(popups.len(), 64);
    assert!(popups.iter().all(|&popup| !client.popup(popup).done));

    let too_many = client.create_popup(parent, menu());
    client.roundtrip(&mut compositor);
    assert!(client.popup(too_many).done);
    assert!(popups.iter().all(|&popup| !client.popup(popup).done));

    other.request_frame(steady);
    other.commit(steady);
    other.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut other, boundary(start, 2));
    assert_eq!(
        other.window(steady).frames,
        vec![
            millis(boundary(start, 1) - LEAD),
            millis(boundary(start, 2) - LEAD)
        ]
    );
    client.roundtrip(&mut compositor);
    assert_rests(&mut compositor);
}

/// A popup dismissed at its creation, here for a positioner 2^21 wide, past the values Yuna
/// places, takes no grab, even with its window's keyboard `enter` serial: the keyboard stays on
/// the window, and the popup gets no configure.
#[test]
fn a_popup_dismissed_at_its_creation_takes_no_grab() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let window_surface = client.window(w).surface.clone();

    let too_wide = Placement::below_right((1 << 21, 100), (10, 10, 1, 1));
    let p = client.create_popup(Parent::Window(w), too_wide);
    client.grab_popup(p, client.enter_serial());
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    assert!(client.popup(p).configures.is_empty());
    assert_eq!(
        client.keyboard_focus().surface,
        Some(window_surface.clone())
    );

    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    assert_eq!(client.keyboard_focus().surface, Some(window_surface));
    // A popup's destruction arms its window's next boundary.
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_rests(&mut compositor);
}

/// A grab asked by a popup whose parent is not the topmost grabbing popup ends the older grab,
/// and dismisses its popups. The third popup here hangs from the first, under the second's grab:
/// it is dismissed with the first and takes no grab; the keyboard goes back to the window.
#[test]
fn a_popup_dismissed_with_the_older_grab_takes_no_grab() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let window_surface = client.window(w).surface.clone();

    let first = open_grabbing_popup(&mut compositor, &mut client, Parent::Window(w));
    let second = open_grabbing_popup(&mut compositor, &mut client, Parent::Popup(first));
    let second_surface = client.popup(second).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(second_surface));

    let third = open_grabbing_popup(&mut compositor, &mut client, Parent::Popup(first));
    for popup in [first, second, third] {
        assert!(client.popup(popup).done);
    }
    assert!(client.popup(third).configures.is_empty());
    assert_eq!(client.keyboard_focus().surface, Some(window_surface));

    for popup in [third, second, first] {
        client.destroy_popup(popup);
    }
    client.roundtrip(&mut compositor);
    // The popups' commits and their destruction armed their window's next boundary.
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_rests(&mut compositor);
}

/// A popup that commits without a buffer is unmapped: the popup over it is dismissed, neither is told a
/// configure, the keyboard its grab held goes back to the window, and the next boundary draws the
/// window without them. It is not dismissed itself: a commit without a buffer has it configured
/// again, and it shows again.
#[test]
fn a_popup_that_commits_without_a_buffer_is_drawn_away_and_may_show_again() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let window_surface = client.window(w).surface.clone();

    let p = open_grabbing_popup(&mut compositor, &mut client, Parent::Window(w));
    client.ack_popup(p);
    client.attach_popup(p, 200, 100, GREEN);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    // Over the first, at (11, 11) of it: 16 + 11 + 11 = 38 logical units, 57 pixels.
    let over = client.map_popup(&mut compositor, Parent::Popup(p), menu(), BLUE);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(pixel(&mut compositor, 41, 41), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 60, 60), BLUE_PIXEL);
    let popup_surface = client.popup(p).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(popup_surface));
    let configures = (
        client.popup(p).configures.len(),
        client.popup(over).configures.len(),
    );

    client.unmap_popup(p);
    client.roundtrip(&mut compositor);
    assert!(!client.popup(p).done);
    assert!(client.popup(over).done);
    assert_eq!(
        (
            client.popup(p).configures.len(),
            client.popup(over).configures.len()
        ),
        configures
    );
    assert_eq!(client.keyboard_focus().surface, Some(window_surface));

    advance_to(&mut compositor, &mut client, boundary(start, 3));
    assert_eq!(pixel(&mut compositor, 41, 41), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 60, 60), RED_PIXEL);
    client.destroy_popup(over);

    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(p).configures.len(), configures.0 + 1);
    client.ack_popup(p);
    client.attach_popup(p, 200, 100, GREEN);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 4));
    assert_eq!(pixel(&mut compositor, 41, 41), GREEN_PIXEL);
    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 5));
    assert_eq!(pixel(&mut compositor, 41, 41), RED_PIXEL);
    assert_rests(&mut compositor);
}

/// A grab asked while the keyboard is on another window is refused, even with the last `enter`
/// serial: the popup is dismissed without a configure, and the keyboard stays where it is.
#[test]
fn a_grab_is_refused_while_the_keyboard_is_on_another_window() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let a = open_and_commit(&mut compositor, &mut client, RED);
    let b = open_and_commit(&mut compositor, &mut client, BLUE);
    advance_to(&mut compositor, &mut client, boundary(start, 1));
    client.bind_keyboard(&mut compositor);
    let b_surface = client.window(b).surface.clone();
    assert_eq!(client.keyboard_focus().surface, Some(b_surface.clone()));

    let p = client.create_popup(Parent::Window(a), menu());
    client.grab_popup(p, client.enter_serial());
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    assert!(client.popup(p).configures.is_empty());
    assert_eq!(client.keyboard_focus().surface, Some(b_surface));
    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    // Its dismissal and its destruction armed its window's next boundary.
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_rests(&mut compositor);
}

/// A nested popup asks to be placed again: it is placed relative to its parent popup, at (11, 11)
/// of the window, and kept within the output from there. 2,000 wide, hanging from (1200, 10) of
/// its parent, it would end at 16 + 11 + 1201 + 2,000 = 3,228, past the output's edge at 2,560:
/// `slide_x` moves it left by 668, to x 533 of its parent, 560 logical units, 840 pixels.
#[test]
fn a_nested_popup_is_placed_again_relative_to_its_parent() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let parent = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let nested = client.map_popup(&mut compositor, Parent::Popup(parent), menu(), BLUE);
    let first = client.popup(nested).configures[0];
    assert_eq!(
        (first.x, first.y, first.width, first.height),
        (11, 11, 200, 100)
    );

    let wide = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        ..Placement::below_right((2000, 100), (1200, 10, 1, 1))
    };
    client.reposition_popup(nested, wide, 3);
    client.roundtrip(&mut compositor);
    let popup = client.popup(nested);
    assert_eq!(popup.repositioned, vec![3]);
    let moved = popup.configures.last().expect("a configure");
    assert_eq!(
        (moved.x, moved.y, moved.width, moved.height),
        (533, 11, 2000, 100)
    );

    client.ack_popup(nested);
    client.attach_popup(nested, 2000, 100, BLUE);
    client.commit_popup(nested);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    // 16 + 11 + 11 = 38 logical units down: 57 pixels.
    assert_eq!(pixel(&mut compositor, 839, 60), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 840, 60), BLUE_PIXEL);
    assert_eq!(pixel(&mut compositor, 3839, 60), BLUE_PIXEL);
    assert_rests(&mut compositor);
}

/// A menu that is placed again takes the popup on it along, which its client says nothing of: 30
/// further each way, the one at 38 logical units is at 68, 102 pixels.
#[test]
fn a_popup_follows_its_parent_popup() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let parent = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    client.map_popup(&mut compositor, Parent::Popup(parent), menu(), BLUE);

    let further = Placement::below_right((200, 100), (40, 40, 1, 1));
    client.reposition_popup(parent, further, 1);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    // Not before its client answers.
    assert_eq!(pixel(&mut compositor, 60, 60), BLUE_PIXEL);
    client.ack_popup(parent);
    client.commit_popup(parent);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 3));
    assert_eq!(pixel(&mut compositor, 60, 60), RED_PIXEL);
    assert_eq!(pixel(&mut compositor, 101, 101), GREEN_PIXEL);
    assert_eq!(pixel(&mut compositor, 102, 102), BLUE_PIXEL);
    assert_rests(&mut compositor);
}

/// A reactive popup is told its new place as its window moves, once, without the answer to a `reposition`
/// that it did not ask; one that is not stays where it was placed. A window that stays where it is, or is
/// hidden, tells it nothing.
#[test]
fn a_reactive_popup_is_placed_again_as_its_window_moves() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    // As wide as most of the output: slid against its right edge, wherever the window is.
    let slid = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        is_reactive: true,
        ..Placement::below_right((2000, 100), (1200, 10, 1, 1))
    };
    let still = Placement {
        is_reactive: false,
        ..slid
    };
    let follows = client.map_popup(&mut compositor, Parent::Window(w), slid, GREEN);
    let stays = client.map_popup(&mut compositor, Parent::Window(w), still, BLUE);
    assert_eq!(client.popup(follows).configures.len(), 1);
    assert_eq!(client.popup(follows).configures[0].x, 544);

    let mut turn = 2;
    let mut after = |compositor: &mut Compositor, client: &mut Client, command| {
        compositor.command(owner(), command).expect("a command");
        for _ in 0..60 {
            advance_to(compositor, client, boundary(start, turn));
            turn += 1;
        }
    };
    let float = |on| Command::SetFloating { window: None, on };
    after(&mut compositor, &mut client, float(true));
    let placed = compositor.layout().arrange(OUTPUT).expect("the output");
    let against_the_edge = 560 - placed[0].rect.x.round() as i32;
    assert_ne!(against_the_edge, 544);
    let popup = client.popup(follows);
    assert_eq!(popup.configures.len(), 2);
    let moved = popup.configures[1];
    assert_eq!((moved.x, moved.width), (against_the_edge, 2000));
    assert_eq!(popup.repositioned, Vec::<u32>::new());

    after(&mut compositor, &mut client, float(true));
    assert_eq!(client.popup(follows).configures.len(), 2);
    let aside = Command::MoveWindowToSpecial {
        window: None,
        special: "aside".to_owned(),
    };
    after(&mut compositor, &mut client, aside);
    assert_eq!(client.popup(follows).configures.len(), 2);
    assert_eq!(client.popup(stays).configures.len(), 1);
}

/// A reactive submenu is placed again as the menu it is on moves, once the menu's client shows it there.
#[test]
fn a_reactive_popup_follows_the_popup_it_is_on() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let menu_on = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let wide = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        is_reactive: true,
        ..Placement::below_right((2000, 100), (1200, 10, 1, 1))
    };
    let nested = client.map_popup(&mut compositor, Parent::Popup(menu_on), wide, BLUE);
    assert_eq!(client.popup(nested).configures[0].x, 533);

    let further = Placement::below_right((200, 100), (40, 40, 1, 1));
    client.reposition_popup(menu_on, further, 1);
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(nested).configures.len(), 1);
    client.ack_popup(menu_on);
    client.commit_popup(menu_on);
    client.roundtrip(&mut compositor);
    // 30 further to the right: 30 less to go.
    let configures = &client.popup(nested).configures;
    assert_eq!(configures.len(), 2);
    assert_eq!(configures[1].x, 503);
}

/// The colour at (`x`, `y`), in logical units, of `output`'s last frame, at `scale`: R, G, B, A.
fn colour_at(
    compositor: &mut Compositor,
    output: OutputId,
    (x, y): (f64, f64),
    scale: f64,
) -> [u8; 4] {
    let pixel = PixelRect::pixel((x * scale) as u32, (y * scale) as u32);
    let bytes = compositor.read_pixels(output, pixel);
    bytes.expect("the pixel").try_into().expect("four bytes")
}

/// A menu that goes past its output's edge shows on the output beside, at that one's own scale: 2,000 wide from
/// 16 + 1,201 = 1,217, it ends 657 into the second. It enters both, and shows there what its client draws until it
/// closes; but not over a window that is fullscreen there.
#[test]
fn a_popup_past_the_edge_shows_on_the_output_beside() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let mode = OutputMode::new(1920, 1080, 240.0, 1.0).expect("a valid mode");
    let beside = compositor.add_output(mode).expect("the output fits");
    let w = mapped_window(&mut compositor, &mut client, start);
    // From now on: the checks at rest move the clock on by themselves.
    let settle = |compositor: &mut Compositor, client: &mut Client| {
        let next = first_boundary_at_or_after(start, compositor.now()) + 1;
        for turn in next..next + 60 {
            advance_to(compositor, client, boundary(start, turn));
        }
    };
    settle(&mut compositor, &mut client);
    let empty = colour_at(&mut compositor, beside, (300.0, 60.0), 1.0);

    let wide = Placement::below_right((2000, 100), (1200, 10, 1, 1));
    let p = client.map_popup(&mut compositor, Parent::Window(w), wide, GREEN);
    settle(&mut compositor, &mut client);
    let shows = |compositor: &mut Compositor, colour| {
        assert_eq!(colour_at(compositor, OUTPUT, (2559.0, 60.0), 1.5), colour);
        for (at, shown) in [
            ((0.0, 27.0), colour),
            ((656.0, 126.0), colour),
            ((657.0, 60.0), empty),
            ((300.0, 26.0), empty),
            ((300.0, 127.0), empty),
        ] {
            assert_eq!(colour_at(compositor, beside, at, 1.0), shown, "{at:?}");
        }
    };
    shows(&mut compositor, GREEN_PIXEL);
    assert_eq!(client.popup(p).on_outputs, 2);

    client.attach_popup(p, 2000, 100, BLUE);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    settle(&mut compositor, &mut client);
    shows(&mut compositor, BLUE_PIXEL);
    run_armed_deadlines(&mut compositor);
    assert_rests(&mut compositor);

    compositor
        .command(owner(), Command::FocusOutput(beside))
        .expect("the output takes the focus");
    let mut game = Client::connect(&mut compositor);
    let g = game.open_window(&mut compositor);
    for on in [true, false] {
        game.set_fullscreen(g, on);
        game.roundtrip(&mut compositor);
        settle(&mut compositor, &mut client);
        game.roundtrip(&mut compositor);
        game.ack(g);
        game.attach(g, 1920, 1080, RED);
        game.commit(g);
        game.roundtrip(&mut compositor);
        settle(&mut compositor, &mut client);
        let shown = if on { RED_PIXEL } else { BLUE_PIXEL };
        assert_eq!(
            colour_at(&mut compositor, beside, (300.0, 60.0), 1.0),
            shown
        );
        assert_eq!(client.popup(p).on_outputs, if on { 1 } else { 2 });
    }
    game.unmap(g);
    game.roundtrip(&mut compositor);
    settle(&mut compositor, &mut client);

    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    settle(&mut compositor, &mut client);
    assert_eq!(
        colour_at(&mut compositor, beside, (300.0, 60.0), 1.0),
        empty
    );
    run_armed_deadlines(&mut compositor);
    assert_rests(&mut compositor);
}

/// A positioner whose anchor rectangle ends past `i32::MAX`: Yuna's bound on positioner values
/// dismisses the popup. The client keeps its window, and Yuna rests.
#[test]
fn a_positioner_past_i32_max_is_dismissed_not_a_panic() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let placement = Placement::below_right((200, 100), (i32::MAX - 5, i32::MAX - 5, 10, 10));
    let p = client.create_popup(Parent::Window(w), placement);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    assert!(client.popup(p).configures.is_empty());
    client.destroy_popup(p);
    client.roundtrip(&mut compositor);
    assert!(compositor.layout().window(WindowId(1)).is_some());
    run_armed_deadlines(&mut compositor);
    assert_rests(&mut compositor);
}

/// A window's surface is destroyed before its popup: the popup is dismissed. A
/// grab it asks then, with the window's last `enter` serial, is refused, the keyboard goes
/// nowhere, and the next boundary draws without them.
#[test]
fn a_popup_of_a_destroyed_surface_takes_no_grab() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let enter = client.enter_serial();
    let p = client.open_popup(&mut compositor, Parent::Window(w), menu());
    client.destroy_surface(w);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
    assert_eq!(compositor.check_popups_and_keyboard(), Ok(()));

    client.grab_popup(p, enter);
    client.ack_popup(p);
    client.attach_popup(p, 200, 100, GREEN);
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    assert_eq!(client.keyboard_focus().enter_serial, Some(enter));
    assert_eq!(compositor.check_popups_and_keyboard(), Ok(()));
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(
        compositor
            .layout()
            .arrange(OUTPUT)
            .map(|placed| placed.len()),
        Ok(0)
    );
    assert_rests(&mut compositor);
}

/// Three menus open on one place: one on the window, a second on the window, then a third on the
/// first. xdg-shell stacks a new popup over all those before it: the third shows over the second.
#[test]
fn a_new_popup_shows_over_all_those_before_it() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let first = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let on_the_first = client.map_popup(&mut compositor, Parent::Popup(first), menu(), BLUE);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    // 16 + 11 + 11 = 38 logical units: 57 pixels.
    assert_eq!(pixel(&mut compositor, 60, 60), BLUE_PIXEL);
    assert_eq!(pixel(&mut compositor, 50, 50), GREEN_PIXEL);
    assert_eq!(compositor.check_popups_and_keyboard(), Ok(()));

    client.destroy_popup(on_the_first);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 3));
    assert_eq!(pixel(&mut compositor, 60, 60), GREEN_PIXEL);
    assert_rests(&mut compositor);
}

/// A surface that shows no more is told that it left its output, though it lives on: a popup's whose
/// `xdg_popup` is destroyed, one's that is dismissed, and a subsurface's whose role is destroyed.
#[test]
fn a_surface_that_loses_its_role_leaves_its_output() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let destroyed = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let unmapped = client.map_popup(&mut compositor, Parent::Window(w), menu(), GREEN);
    let subsurface = client.add_subsurface(w);
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(destroyed).on_outputs, 1);
    assert_eq!(client.popup(unmapped).on_outputs, 1);
    assert_eq!(client.subsurface(subsurface).enters, 1);

    client.unmap_popup(unmapped);
    client.destroy_popup_role(destroyed);
    client.subsurface(subsurface).role.destroy();
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(destroyed).on_outputs, 0);
    assert_eq!(client.popup(unmapped).on_outputs, 0);
    assert_eq!(client.subsurface(subsurface).leaves, 1);
}

/// A menu unmapped, then asked again with a grab, is a new one: it takes the keyboard.
#[test]
fn a_popup_shown_again_takes_its_grab() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.bind_keyboard(&mut compositor);
    let p = open_grabbing_popup(&mut compositor, &mut client, Parent::Window(w));
    let popup_surface = client.popup(p).surface.clone();
    show(&mut compositor, &mut client, p);
    assert_eq!(client.keyboard_focus().surface, Some(popup_surface.clone()));
    client.unmap_popup(p);
    client.roundtrip(&mut compositor);
    assert_ne!(client.keyboard_focus().surface, Some(popup_surface.clone()));

    client.grab_popup(p, client.enter_serial());
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    show(&mut compositor, &mut client, p);
    assert!(!client.popup(p).done);
    assert_eq!(client.keyboard_focus().surface, Some(popup_surface));
}

/// Answers the last configure of `popup` with a first buffer.
fn show(compositor: &mut Compositor, client: &mut Client, popup: usize) {
    client.ack_popup(popup);
    client.attach_popup(popup, 200, 100, GREEN);
    client.commit_popup(popup);
    client.roundtrip(compositor);
}

/// A popup asked on a window whose `wl_surface` is gone is dismissed; its client is not ended.
#[test]
fn a_popup_on_a_window_without_its_surface_is_dismissed() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    client.destroy_surface(w);
    let p = client.create_popup(Parent::Window(w), menu());
    client.commit_popup(p);
    client.roundtrip(&mut compositor);
    assert!(client.popup(p).done);
}

/// A client that answers no configure is told 64 of them; once it answers one, it is told where its
/// popup and its window are by then.
#[test]
fn configures_past_the_bound_are_told_once_one_is_answered() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let w = mapped_window(&mut compositor, &mut client, start);
    let p = client.open_popup(&mut compositor, Parent::Window(w), menu());
    for token in 1..=100 {
        client.reposition_popup(p, menu(), token);
    }
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(p).configures.len(), 64);
    client.ack_first_of_popup(p);
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(p).configures.len(), 65);
    assert_eq!(client.popup(p).repositioned.last(), Some(&100));

    client.ack(w);
    let answered = client.window(w).configures.len();
    for k in 0..101 {
        client.set_fullscreen(w, k % 2 == 0);
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, 2 + k));
    }
    let configures = &client.window(w).configures;
    assert_eq!(configures.len(), answered + 64);
    let first = configures[answered].serial;
    client.ack_serial(w, first);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 104));
    let configures = &client.window(w).configures;
    assert_eq!(configures.len(), answered + 65);
    let last = configures.last().expect("the one owed");
    assert_eq!((last.width, last.height), (2560, 1440));
}
