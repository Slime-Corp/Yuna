//! What goes past an edge of a popup's output, on the output beside: drawn, taken away and called back.

use std::time::Duration;

use yuna_clock::ClockMode;
use yuna_core::{Compositor, Config, OutputMode};
use yuna_ipc::Command;
use yuna_types::{Direction, OutputId, PixelRect};

use super::{BLUE_PIXEL, GREEN, GREEN_PIXEL, RED_PIXEL};
use crate::client::{Client, ConstraintAdjustment, Parent, Placement};
use crate::motion::{animations, full_hd, open_full_width_columns, settle, window_id};
use crate::{
    BLUE, OUTPUT, RED, assert_rests, manual_compositor, open_and_commit, owner, run_armed_deadlines,
};

/// The default output, of 2,560 × 1,440 logical units at scale 1.5, and one of 1,920 × 1,080 at 1 on its right;
/// a window on the first, and a client.
struct Story {
    compositor: Compositor,
    client: Client,
    beside: OutputId,
    window: usize,
    /// The colour of the second where nothing shows.
    empty: [u8; 4],
}

impl Story {
    /// The second output refreshes `rate` times a second.
    fn at(rate: f64) -> Story {
        let mut compositor = manual_compositor();
        let mode = OutputMode::new(1920, 1080, rate, 1.0).expect("a valid mode");
        let beside = compositor.add_output(mode).expect("the output fits");
        let mut client = Client::connect(&mut compositor);
        let window = open_and_commit(&mut compositor, &mut client, RED);
        let mut story = Story {
            compositor,
            client,
            beside,
            window,
            empty: [0; 4],
        };
        story.settle();
        story.empty = story.beside_at((300.0, 60.0));
        story
    }

    /// The client asks what it has to, everything is drawn, and it hears of it.
    fn settle(&mut self) {
        self.client.roundtrip(&mut self.compositor);
        settle(&mut self.compositor, |compositor| {
            self.client.roundtrip(compositor);
        });
        self.client.roundtrip(&mut self.compositor);
    }

    /// The colour at `at`, in logical units, on the second output.
    fn beside_at(&mut self, at: (f64, f64)) -> [u8; 4] {
        colour_at(&mut self.compositor, self.beside, at, 1.0)
    }

    /// A popup of `size` from `corner`, from the window's, wherever that puts it.
    fn popup(&mut self, corner: (i32, i32), size: (i32, i32), argb: u32) -> usize {
        let popup = self.client.map_popup(
            &mut self.compositor,
            Parent::Window(self.window),
            at(corner, size),
            argb,
        );
        self.settle();
        popup
    }

    fn command(&mut self, command: Command) {
        let done = self.compositor.command(owner(), command);
        done.expect("a command");
        self.settle();
    }
}

/// A popup of `size` with its corner at `corner`.
fn at(corner: (i32, i32), size: (i32, i32)) -> Placement {
    Placement::below_right(size, (corner.0 - 1, corner.1 - 1, 1, 1))
}

/// The colour at `(x, y)`, in logical units, on `output` at `scale`.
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
    let mut story = Story::at(240.0);
    let p = story.popup((1201, 11), (2000, 100), GREEN);
    let shows = |story: &mut Story, colour| {
        let own = colour_at(&mut story.compositor, OUTPUT, (2559.0, 60.0), 1.5);
        assert_eq!(own, colour);
        let empty = story.empty;
        for (at, shown) in [
            ((0.0, 27.0), colour),
            ((656.0, 126.0), colour),
            ((657.0, 60.0), empty),
            ((300.0, 26.0), empty),
            ((300.0, 127.0), empty),
        ] {
            assert_eq!(story.beside_at(at), shown, "{at:?}");
        }
    };
    shows(&mut story, GREEN_PIXEL);
    assert_eq!(story.client.popup(p).on_outputs, 2);

    story.client.attach_popup(p, 2000, 100, BLUE);
    story.client.commit_popup(p);
    story.settle();
    shows(&mut story, BLUE_PIXEL);
    assert_rests(&mut story.compositor);

    story.command(Command::FocusOutput(story.beside));
    let mut game = Client::connect(&mut story.compositor);
    let g = game.open_window(&mut story.compositor);
    for on in [true, false] {
        game.set_fullscreen(g, on);
        game.roundtrip(&mut story.compositor);
        story.settle();
        game.roundtrip(&mut story.compositor);
        game.ack(g);
        game.attach(g, 1920, 1080, RED);
        game.commit(g);
        game.roundtrip(&mut story.compositor);
        story.settle();
        let (shown, outputs) = if on { (RED_PIXEL, 1) } else { (BLUE_PIXEL, 2) };
        assert_eq!(story.beside_at((300.0, 60.0)), shown);
        assert_eq!(story.client.popup(p).on_outputs, outputs);
    }
    game.unmap(g);
    game.roundtrip(&mut story.compositor);
    story.settle();

    story.client.destroy_popup(p);
    story.settle();
    assert_eq!(story.beside_at((300.0, 60.0)), story.empty);
    assert_rests(&mut story.compositor);
}

/// A menu that its client only moves, without a new image, moves on the output beside too. So does the submenu on
/// one that shows on its own output alone.
#[test]
fn a_popup_moved_without_an_image_moves_on_the_output_beside() {
    let mut story = Story::at(240.0);
    let menu = story.popup((1201, 11), (200, 100), GREEN);
    // Its corner is that of the window's geometry, less the menu's: at the same height as the menu.
    let on_it = at((1, 1), (2000, 100));
    let submenu = Parent::Popup(menu);
    let submenu = story
        .client
        .map_popup(&mut story.compositor, submenu, on_it, BLUE);
    story.settle();
    assert_eq!(story.beside_at((300.0, 60.0)), BLUE_PIXEL);
    assert_eq!(story.client.popup(menu).on_outputs, 1);
    assert_eq!(story.client.popup(submenu).on_outputs, 2);

    for (y, token) in [(311, 1), (11, 2)] {
        let moved = at((1201, y), (200, 100));
        story.client.reposition_popup(menu, moved, token);
        story.settle();
        story.client.ack_popup(menu);
        story.client.commit_popup(menu);
        story.settle();
        let is_down = y == 311;
        for (at, is_in) in [((300.0, 60.0), !is_down), ((300.0, 360.0), is_down)] {
            let shown = if is_in { BLUE_PIXEL } else { story.empty };
            assert_eq!(story.beside_at(at), shown, "{at:?}, moved to {y}");
        }
    }
    story.client.destroy_popup(submenu);
    story.client.destroy_popup(menu);

    let menu = story.popup((1201, 11), (2000, 100), GREEN);
    assert_eq!(story.beside_at((300.0, 60.0)), GREEN_PIXEL);
    let moved = at((1201, 311), (2000, 100));
    story.client.reposition_popup(menu, moved, 3);
    story.settle();
    story.client.ack_popup(menu);
    story.client.commit_popup(menu);
    story.settle();
    assert_eq!(story.beside_at((300.0, 60.0)), story.empty);
    assert_eq!(story.beside_at((300.0, 360.0)), GREEN_PIXEL);
    assert_rests(&mut story.compositor);
}

/// A subsurface moves inside its menu, which covers no more nor less for it: it moves on the output beside too.
#[test]
fn a_subsurface_moved_in_its_popup_moves_on_the_output_beside() {
    let mut story = Story::at(240.0);
    let p = story.popup((1201, 11), (2000, 100), BLUE);
    let surface = story.client.popup(p).surface.clone();
    // From 1,217 + 1,443 = 2,660, it starts 100 into the second output; then 300.
    let sub = story.client.add_subsurface_to(&surface, (1443, 25));
    story.client.commit_popup(p);
    story.settle();
    assert_eq!(story.beside_at((110.0, 60.0)), GREEN_PIXEL);
    assert_eq!(story.beside_at((310.0, 60.0)), BLUE_PIXEL);

    // Desynchronised, it moves with its own commit (`docs/debt.md`), without an image.
    story.client.subsurface(sub).role.set_position(1643, 25);
    story.client.subsurface(sub).surface.commit();
    story.settle();
    assert_eq!(story.beside_at((110.0, 60.0)), BLUE_PIXEL);
    assert_eq!(story.beside_at((310.0, 60.0)), GREEN_PIXEL);
    assert_rests(&mut story.compositor);
}

/// A window goes to the output that shows its menu beside: the menu is then on that one alone, as its client is told,
/// and nothing of it stays on the other.
#[test]
fn a_popup_stays_on_the_output_beside_as_its_window_goes_there() {
    let mut story = Story::at(240.0);
    let p = story.popup((1201, 11), (2000, 100), GREEN);
    assert_eq!(story.client.popup(p).on_outputs, 2);
    let output = story.beside;
    let window = None;
    story.command(Command::MoveWindowToOutput { window, output });
    assert_eq!(story.beside_at((1900.0, 60.0)), GREEN_PIXEL);
    let left = colour_at(&mut story.compositor, OUTPUT, (2559.0, 60.0), 1.5);
    assert_ne!(left, GREEN_PIXEL);
    assert_eq!(story.client.popup(p).on_outputs, 1);

    let output = OUTPUT;
    story.command(Command::MoveWindowToOutput { window, output });
    assert_eq!(story.beside_at((300.0, 60.0)), GREEN_PIXEL);
    assert_eq!(story.client.popup(p).on_outputs, 2);
}

/// A menu's subsurface, 50 × 50, goes past the edge alone, then its client destroys it: the output beside shows it no
/// more, at once, and it is told so.
#[test]
fn a_popups_subsurface_destroyed_leaves_the_output_beside() {
    let mut story = Story::at(240.0);
    let p = story.popup((2101, 11), (400, 100), RED);
    assert_eq!(story.client.popup(p).on_outputs, 1);
    let surface = story.client.popup(p).surface.clone();
    // From 2,117 + 420 = 2,537, 27 of it is past 2,560.
    let sub = story.client.add_subsurface_to(&surface, (420, 10));
    story.client.commit_popup(p);
    story.settle();
    assert_eq!(story.beside_at((26.0, 60.0)), GREEN_PIXEL);
    assert_eq!(story.beside_at((27.0, 60.0)), story.empty);
    let told = story.client.subsurface(sub);
    assert_eq!((told.enters, told.leaves), (2, 0));

    story.client.subsurface(sub).role.destroy();
    story.settle();
    assert_eq!(story.beside_at((26.0, 60.0)), story.empty);
    let told = story.client.subsurface(sub);
    assert_eq!((told.enters, told.leaves), (2, 2));
    assert_rests(&mut story.compositor);
}

/// The first output narrows, which moves the second, its window and that window's reactive menu together: the
/// menu's place from the window does not change, and its client is told nothing.
#[test]
fn a_reactive_popup_hears_nothing_as_another_output_changes() {
    let mut story = Story::at(240.0);
    let output = story.beside;
    let window = None;
    story.command(Command::MoveWindowToOutput { window, output });
    let slid = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        is_reactive: true,
        ..at((1201, 11), (1000, 100))
    };
    let parent = Parent::Window(story.window);
    let p = story
        .client
        .map_popup(&mut story.compositor, parent, slid, GREEN);
    story.settle();
    let told = story.client.popup(p).configures.clone();
    assert_eq!(told.len(), 1);

    story
        .compositor
        .configure_output(OUTPUT, full_hd())
        .expect("the mode fits");
    story.settle();
    assert_eq!(story.client.popup(p).configures, told);
    assert_eq!(story.client.popup(p).on_outputs, 1);
}

/// A menu is called back at the rate of its own output, not at that of the one beside: of a window at 60 Hz, past
/// the left edge onto an output at 240 Hz, no two come closer than that one's 16.6 ms.
#[test]
fn a_popup_is_called_back_by_its_own_output_alone() {
    let mut story = Story::at(60.0);
    let output = story.beside;
    let window = None;
    story.command(Command::MoveWindowToOutput { window, output });
    let p = story.popup((-399, 11), (600, 100), GREEN);
    assert_eq!(story.client.popup(p).on_outputs, 2);
    let start = story.compositor.now();
    let mut colours = [BLUE, GREEN].into_iter().cycle();
    let mut called = Vec::new();
    story.client.request_popup_frame(p);
    story.client.commit_popup(p);
    story.client.roundtrip(&mut story.compositor);
    while story.compositor.now() < start + Duration::from_millis(250) {
        let next = story.compositor.next_deadline().expect("a deadline");
        let wait = next.saturating_sub(story.compositor.now());
        story.compositor.advance(wait).expect("the clock moves");
        story.client.roundtrip(&mut story.compositor);
        if story.client.popup(p).frames.len() > called.len() {
            called.push(story.compositor.now() - start);
            let colour = colours.next().expect("a colour");
            story.client.attach_popup(p, 600, 100, colour);
            story.client.request_popup_frame(p);
            story.client.commit_popup(p);
            story.client.roundtrip(&mut story.compositor);
        }
    }
    assert!(called.len() >= 14, "{called:?}");
    let apart = called.windows(2).map(|two| two[1] - two[0]);
    assert!(apart.min() >= Some(Duration::from_millis(16)), "{called:?}");
}

/// A column that scrolls out goes over the output beside, where nothing of it shows: its menu leaves that one as the
/// scroll begins, and does not follow it there.
#[test]
fn a_popup_leaves_the_output_beside_as_its_window_scrolls_out() {
    let mut compositor = Compositor::new(Config {
        outputs: vec![full_hd(), full_hd()],
        clock: ClockMode::Manual,
        listen: false,
        animations: animations(),
        ..crate::checked()
    })
    .expect("the compositor starts");
    let beside = OutputId(2);
    let mut client = Client::connect(&mut compositor);
    let columns = open_full_width_columns(&mut compositor, &mut client, &[RED, RED]);
    let empty = colour_at(&mut compositor, beside, (100.0, 100.0), 1.0);
    let parent = Parent::Window(columns[1]);
    let placement = at((1501, 11), (800, 200));
    let p = client.map_popup(&mut compositor, parent, placement, GREEN);
    settle(&mut compositor, |compositor| client.roundtrip(compositor));
    assert_eq!(
        colour_at(&mut compositor, beside, (100.0, 100.0), 1.0),
        GREEN_PIXEL
    );
    assert_eq!(client.popup(p).on_outputs, 2);
    assert_eq!(
        compositor.layout().focused(yuna_core::OWNER_SEAT),
        Some(window_id(columns[1]))
    );

    compositor
        .command(owner(), Command::Focus(Direction::Left))
        .expect("the scroll");
    run_armed_deadlines(&mut compositor);
    client.roundtrip(&mut compositor);
    assert_eq!(client.popup(p).on_outputs, 1, "the scroll has begun");
    // Where it was, and where it would be with its window.
    let mut shown = || [100.0, 1600.0].map(|x| colour_at(&mut compositor, beside, (x, 100.0), 1.0));
    assert_eq!(shown(), [empty; 2]);
    settle(&mut compositor, |compositor| client.roundtrip(compositor));
    assert_eq!(client.popup(p).on_outputs, 0);
    let shown = [100.0, 1600.0].map(|x| colour_at(&mut compositor, beside, (x, 100.0), 1.0));
    assert_eq!(shown, [empty; 2]);
}

/// A reactive menu kept within its output hears nothing as its window scrolls out, where it would no longer fit, nor
/// as it comes back to where it was.
#[test]
fn a_reactive_popup_hears_nothing_as_its_window_scrolls_out_and_back() {
    let mut compositor = Compositor::new(Config {
        outputs: vec![full_hd(), full_hd()],
        clock: ClockMode::Manual,
        listen: false,
        animations: animations(),
        ..crate::checked()
    })
    .expect("the compositor starts");
    let mut client = Client::connect(&mut compositor);
    let columns = open_full_width_columns(&mut compositor, &mut client, &[RED, RED]);
    let slid = Placement {
        adjustment: ConstraintAdjustment::SlideX,
        is_reactive: true,
        ..at((1501, 11), (800, 200))
    };
    let parent = Parent::Window(columns[1]);
    let p = client.map_popup(&mut compositor, parent, slid, GREEN);
    settle(&mut compositor, |compositor| client.roundtrip(compositor));
    let told = client.popup(p).configures.clone();
    assert_eq!(told.len(), 1);

    for (direction, outputs) in [(Direction::Left, 0), (Direction::Right, 1)] {
        compositor
            .command(owner(), Command::Focus(direction))
            .expect("the scroll");
        settle(&mut compositor, |compositor| client.roundtrip(compositor));
        client.roundtrip(&mut compositor);
        assert_eq!(client.popup(p).on_outputs, outputs, "{direction:?}");
        assert_eq!(client.popup(p).configures, told, "{direction:?}");
    }
}

/// The output beside goes: what shows there leaves it, as a window leaves its own, and closes on none.
#[test]
fn a_popup_leaves_the_output_beside_that_is_removed() {
    let mut story = Story::at(240.0);
    let p = story.popup((1201, 11), (2000, 100), GREEN);
    assert_eq!(story.client.popup(p).on_outputs, 2);
    story.command(Command::RemoveOutput(story.beside));
    assert_eq!(story.client.popup(p).on_outputs, 1, "the output is gone");
    story.client.destroy_popup_role(p);
    story.settle();
    assert_eq!(story.client.popup(p).on_outputs, 0, "the popup is closed");
}
