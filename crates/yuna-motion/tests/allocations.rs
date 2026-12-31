//! Following the layout allocates nothing, once warm: an operation's update, the arrangement and
//! the windows told read back, and each frame of the motion it starts, for the operations of the
//! parity script's `motion` and the others an owner repeats, on two outputs, in every tiling, with
//! motion whole and reduced.
//!
//! The operations themselves are not counted: one may allocate, as a new column or a workspace
//! made does. Nor is a workspace arranged for the first time, which takes the memory it keeps. The count comes from a global allocator that counts while the check turns it on: a
//! test binary of its own with no test harness (`Cargo.toml`), so that no other thread allocates
//! while it counts.

#![expect(
    unsafe_code,
    reason = "a counting global allocator implements `GlobalAlloc`, an unsafe trait, by calling the system's"
)]

use std::alloc::{GlobalAlloc, Layout as Memory, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use yuna_layout::{Layout, LayoutError, OpenOptions, Options, OutputConfig};
use yuna_motion::{Change, Frame, Motion, Settings};
use yuna_types::{Direction, OutputId, Point, Scale, SeatId, Tiling, WindowId};

const SEAT: SeatId = SeatId(1);
const OUTPUTS: [OutputId; 2] = [OutputId(1), OutputId(2)];

/// The system's allocator, counting the allocations made while counting is on.
struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every method hands its arguments unchanged to the system allocator, which upholds
// `GlobalAlloc`'s contract; counting touches no memory the allocator hands out.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, memory: Memory) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` received it.
        unsafe { System.alloc(memory) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, memory: Memory) {
        // SAFETY: a block this allocator, that is the system's, gave with this layout.
        unsafe { System.dealloc(pointer, memory) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations made while `work` runs.
fn allocations_of(work: impl FnOnce()) -> u64 {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    COUNTING.store(true, Ordering::Relaxed);
    work();
    COUNTING.store(false, Ordering::Relaxed);
    ALLOCATIONS.load(Ordering::Relaxed) - before
}

type Operation = fn(&mut Layout) -> Result<(), LayoutError>;

/// One round: each operation with its name. A round ends as it began, but for the order of the
/// windows of a workspace.
const ROUND: [(&str, Operation); 24] = [
    ("two shown", |l| l.focus_workspace(SEAT, "two")),
    ("one shown", |l| l.focus_workspace(SEAT, "one")),
    ("a window moved to two", |l| {
        l.move_to_workspace(SEAT, "two")
    }),
    ("two shown with it", |l| l.focus_workspace(SEAT, "two")),
    ("the window moved back", |l| {
        l.move_to_workspace(SEAT, "one")
    }),
    ("one shown with it", |l| l.focus_workspace(SEAT, "one")),
    ("the focus left", |l| l.focus(SEAT, Direction::Left)),
    ("a window moved", |l| l.move_focused(SEAT, Direction::Right)),
    ("a window floated", |l| l.set_floating(WindowId(1), true)),
    ("a window pinned", |l| l.set_pinned(WindowId(1), true)),
    ("a window no longer pinned", |l| {
        l.set_pinned(WindowId(1), false)
    }),
    ("a window tiled", |l| l.set_floating(WindowId(1), false)),
    ("a window fullscreen", |l| {
        l.set_fullscreen(WindowId(2), true)
    }),
    ("a window no longer so", |l| {
        l.set_fullscreen(WindowId(2), false)
    }),
    ("a window to the special", |l| {
        l.move_to_special(SEAT, "aside")
    }),
    ("the special shown", |l| l.toggle_special(SEAT, "aside")),
    ("the special hidden", |l| l.toggle_special(SEAT, "aside")),
    ("the special shown again", |l| {
        l.toggle_special(SEAT, "aside")
    }),
    ("its window floated", |l| float_focused(l, true)),
    ("its window tiled", |l| float_focused(l, false)),
    ("its window moved back", |l| {
        l.move_to_workspace(SEAT, "one")
    }),
    ("the special left", |l| l.focus_workspace(SEAT, "one")),
    ("a window minimised", |l| l.minimise(WindowId(3))),
    ("a window back", |l| l.focus_window(WindowId(3))),
];

fn float_focused(layout: &mut Layout, floating: bool) -> Result<(), LayoutError> {
    let focused = layout
        .focused(SEAT)
        .expect("the special workspace's window");
    layout.set_floating(focused, floating)
}

/// The rounds before the counted ones: the memory kept from one update to the next has met every
/// size the operations ask, on each of the two sides it turns between.
const WARM_ROUNDS: usize = 6;

fn a_layout(tiling: Tiling) -> Layout {
    let mut layout = Layout::new(Options {
        default_tiling: tiling,
        ..Options::default()
    })
    .expect("the options are valid");
    layout.add_seat(SEAT).expect("a seat added");
    for (n, output) in OUTPUTS.into_iter().enumerate() {
        let config = OutputConfig {
            position: Point {
                x: 1920.0 * n as f64,
                y: 0.0,
            },
            physical_width: 1920,
            physical_height: 1080,
            scale: Scale::ONE,
        };
        layout.add_output(SEAT, output, config).expect("an output");
    }
    for name in ["two", "one"] {
        layout.focus_workspace(SEAT, name).expect("a workspace");
    }
    for n in 1..=7 {
        layout
            .open_window(SEAT, WindowId(n), OpenOptions::default())
            .expect("a window opened");
    }
    // One stays on the special workspace, which lasts as the others do.
    layout
        .move_to_special(SEAT, "aside")
        .expect("a window aside");
    layout
}

fn main() {
    // The counter counts: one box is one allocation.
    let boxed = allocations_of(|| drop(black_box(Box::new(7u64))));
    assert_eq!(boxed, 1);

    let mut allocating = Vec::new();
    let reduced = [false, true];
    let cases = [Tiling::Scrolling, Tiling::Dwindle]
        .into_iter()
        .flat_map(|tiling| reduced.map(|reduced_motion| (tiling, reduced_motion)));
    for (tiling, reduced_motion) in cases {
        let mut layout = a_layout(tiling);
        let mut motion = Motion::new(Settings {
            reduced_motion,
            ..Settings::default()
        });
        let mut now = Duration::from_secs(10);
        motion.update(&layout, now, Change::Instant);
        let mut frame = Frame::default();
        for round in 0..WARM_ROUNDS + 2 {
            for (name, operation) in ROUND {
                operation(&mut layout).unwrap_or_else(|error| panic!("{name}: {error:?}"));
                let updating = allocations_of(|| motion.update(&layout, now, Change::Animated));
                let mut moving = false;
                let drawing = allocations_of(|| {
                    // Past a frame or two alone, so that the next operation meets a motion under
                    // way; every other round, until it rests.
                    for _ in 0..if round % 2 == 0 { 3 } else { 400 } {
                        now += Duration::from_micros(4167);
                        for output in OUTPUTS {
                            motion.frame_into(output, now, &mut frame);
                            moving |= motion.end(output, now).is_some();
                            black_box(motion.arranged(output));
                            black_box(motion.told_visible(output, now));
                        }
                    }
                });
                if round >= WARM_ROUNDS && (updating, drawing) != (0, 0) {
                    allocating.push(format!(
                        "{tiling:?}, reduced: {reduced_motion}, {name}, round {round}: {updating} updating, {drawing} \
                         drawing, moving: {moving}"
                    ));
                }
            }
        }
        layout.check_invariants().expect("the layout holds");
    }
    assert!(
        allocating.is_empty(),
        "following the layout allocated, once warm:\n{}",
        allocating.join("\n")
    );
    println!("following the layout allocates nothing, once warm");
}
