//! A column alone on its strip, once its clients answer: a window that drew itself to fill the
//! output is placed at the width it is asked as soon as another column comes, so that the view
//! never follows a width about to change; and the width its user gives a column alone goes with it.
//!
//! On an output of 1920 × 1080 at scale 1 with gaps of 16, a column alone is 1888 wide and one of
//! half the width 936; two halves are at x = 16 and 968.

use yuna_layout::{ColumnWidth, OpenOptions, Options, OutputInsets};
use yuna_types::{Direction, Size, Tiling};

use crate::harness::*;

const WHOLE: f64 = 1888.0;
const HALF: f64 = 936.0;
const TALL: f64 = 1048.0;

fn size(w: f64) -> Size {
    Size { w, h: TALL }
}

/// Window `n`'s client answers: it commits the size it is asked.
fn answer(m: &mut Model, n: u64) {
    let asked = m.placement(n).configure;
    m.ok(|l| l.commit_size(w(n), asked));
}

/// Opens window `n`, its client having drawn the size it was told while the output was empty.
fn open_told(m: &mut Model, n: u64, told: Size) {
    m.open_with(
        OWNER,
        n,
        OpenOptions {
            committed: Some(told),
            foretold: Some(told),
            ..OpenOptions::default()
        },
    );
}

/// What a window opening now would be told.
fn told_now(m: &Model) -> Size {
    m.layout
        .size_on_open(OWNER, &OpenOptions::default())
        .expect("a size")
}

/// The left edges of `windows`.
fn lefts(m: &Model, windows: &[u64]) -> Vec<f64> {
    windows.iter().map(|&n| m.rect(n).x).collect()
}

/// Opens windows 1 to `count`, each client answering at each step.
fn open_and_answer(m: &mut Model, count: u64) {
    for n in 1..=count {
        m.open(n);
        for opened in 1..=n {
            answer(m, opened);
        }
    }
}

#[test]
fn a_window_that_filled_stays_in_place_when_another_opens() {
    let mut m = Model::new();
    m.open(1);
    answer(&mut m, 1);
    assert_eq!(m.rect(1).w, WHOLE);
    assert!(!m.layout.awaits_commit(w(1)));
    m.open(2);
    // Before its client answers, already at the place and the width it is asked.
    assert_rect(m.rect(1), rect(16.0, 16.0, HALF, TALL));
    assert_eq!(m.rect(2).x, 968.0);
    assert!(m.layout.awaits_commit(w(1)));
    answer(&mut m, 1);
    assert!(!m.layout.awaits_commit(w(1)));
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
}

/// The second window closes before the first one's client answered: it fills again, as it drew.
#[test]
fn a_window_that_filled_fills_again_without_having_answered() {
    let mut m = Model::new();
    m.open(1);
    answer(&mut m, 1);
    m.open(2);
    m.ok(|l| l.close_window(w(2)));
    assert_rect(m.rect(1), rect(16.0, 16.0, WHOLE, TALL));
    assert!(!m.layout.awaits_commit(w(1)));
}

/// A client that keeps its width beside another column, without saying a minimum, is placed by
/// what it drew once it answered so: it covers no neighbour.
#[test]
fn a_client_that_keeps_its_width_is_placed_by_it_once_it_answers() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.commit_size(w(1), size(1200.0)));
    m.open(2);
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
    m.ok(|l| l.commit_size(w(1), size(1200.0)));
    assert_eq!(m.rect(2).x, 968.0, "the focused column stays");
    assert_eq!(m.rect(1).right(), 968.0 - 16.0);
}

/// Two windows started together are each told to fill the output, empty when they ask.
#[test]
fn two_windows_opened_together_both_show() {
    for answers in [[1, 2], [2, 1]] {
        let mut m = Model::new();
        let told = told_now(&m);
        assert_eq!(told.w, WHOLE);
        for n in 1..=2 {
            open_told(&mut m, n, told);
        }
        assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
        assert!(m.layout.awaits_commit(w(2)));
        for n in answers {
            assert_eq!(m.placement(n).configure.w, HALF);
            answer(&mut m, n);
        }
        assert_rect(m.rect(1), rect(16.0, 16.0, HALF, TALL));
        assert_rect(m.rect(2), rect(968.0, 16.0, HALF, TALL));
        assert_eq!(m.focused(), Some(2));
    }
}

/// Three halves do not fit: the view ends on the last one, as if they had opened one by one.
#[test]
fn three_windows_opened_together_leave_no_empty_half() {
    let mut m = Model::new();
    let told = told_now(&m);
    for n in 1..=3 {
        open_told(&mut m, n, told);
    }
    for n in 1..=3 {
        answer(&mut m, n);
    }
    assert_eq!(lefts(&m, &[1, 2, 3]), [-936.0, 16.0, 968.0]);
}

/// Whatever the output, the gap and the share, windows opened together end where they would have,
/// had each been told its own width.
#[test]
fn windows_opened_together_end_where_they_would_one_by_one() {
    for scale in [1.0, 1.2, 1.25, 1.5, 1.75, 2.0] {
        for width in [1280, 1366, 1920, 2560, 3440, 3841, 5120] {
            for (gap, share) in [(16.0, 0.5), (5.0, 0.5), (0.0, 0.5), (16.0, 1.0 / 3.0)] {
                let empty = || {
                    let mut m = Model::bare(Options {
                        gap,
                        default_width: ColumnWidth::Proportion(share),
                        ..scrolling_options()
                    });
                    m.ok(|l| l.add_seat(OWNER));
                    m.ok(|l| l.add_output(OWNER, MAIN, output(0.0, width, 1600, scale)));
                    let left = OutputInsets {
                        left: 49.0,
                        ..OutputInsets::default()
                    };
                    m.ok(|l| l.set_output_insets(MAIN, left));
                    m
                };
                let mut one_by_one = empty();
                for n in 1..=3 {
                    one_by_one.open(n);
                }
                let mut together = empty();
                let told = told_now(&together);
                for n in 1..=3 {
                    open_told(&mut together, n, told);
                }
                for n in 1..=3 {
                    answer(&mut one_by_one, n);
                    answer(&mut together, n);
                }
                for n in 1..=3 {
                    assert_eq!(
                        together.rect(n),
                        one_by_one.rect(n),
                        "window {n}: {width} wide at {scale}, gap {gap}, share {share}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_window_that_filled_moved_beside_two_columns_leaves_no_empty_half() {
    let mut m = Model::new();
    m.ok(|l| l.add_workspace(OWNER, "two", None).map(|_| ()));
    m.ok(|l| l.add_workspace(OWNER, "one", None).map(|_| ()));
    m.ok(|l| l.focus_workspace(OWNER, "two"));
    open_and_answer(&mut m, 2);
    m.ok(|l| l.focus_workspace(OWNER, "one"));
    m.open(3);
    answer(&mut m, 3);
    assert_eq!(m.rect(3).w, WHOLE);
    m.ok(|l| l.move_to_workspace(OWNER, "two"));
    m.ok(|l| l.focus_workspace(OWNER, "two"));
    for n in 1..=3 {
        answer(&mut m, n);
    }
    assert_eq!(lefts(&m, &[1, 2, 3]), [-936.0, 16.0, 968.0]);
}

/// Windows that answer while their special workspace is hidden are in place when it shows.
#[test]
fn windows_that_answer_hidden_both_show_later() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.move_to_special(OWNER, "s"));
    m.ok(|l| l.toggle_special(OWNER, "s"));
    answer(&mut m, 1);
    open_told(&mut m, 2, size(WHOLE));
    m.ok(|l| l.toggle_special(OWNER, "s"));
    for n in 1..=2 {
        m.ok(|l| l.commit_size(w(n), size(HALF)));
    }
    m.ok(|l| l.toggle_special(OWNER, "s"));
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
}

/// The view that a close leaves is niri's, with the first column out of it: no commit moves it, a
/// floating window's or a client's that rounds its own width.
#[test]
fn a_commit_moves_no_view() {
    let mut m = Model::new();
    open_and_answer(&mut m, 3);
    // Focus moved about: closing 3 does not bring the view back to before it opened.
    m.ok(|l| l.focus(OWNER, Direction::Left));
    m.ok(|l| l.focus(OWNER, Direction::Right));
    m.ok(|l| l.close_window(w(3)));
    assert_eq!(lefts(&m, &[1, 2]), [-936.0, 16.0]);
    m.open_with(
        OWNER,
        9,
        OpenOptions {
            floating: true,
            committed: Some(Size { w: 400.0, h: 300.0 }),
            ..OpenOptions::default()
        },
    );
    m.ok(|l| l.commit_size(w(9), Size { w: 401.0, h: 300.0 }));
    assert_eq!(lefts(&m, &[1, 2]), [-936.0, 16.0]);
    m.ok(|l| l.commit_size(w(2), size(935.0)));
    assert_eq!(lefts(&m, &[1, 2]), [-936.0, 16.0]);
}

/// The width its user gives a column alone goes with it while it stays alone: minimised and back,
/// fullscreen and back, on another workspace, once its output is gone.
#[test]
fn a_width_given_alone_follows_its_column() {
    let seven_tenths = (1904.0_f64 * 0.7 - 16.0).round();
    let mut m = Model::new();
    m.ok(|l| l.add_output(OWNER, SIDE, output(1920.0, 1920, 1080, 1.0)));
    m.ok(|l| l.focus_output(OWNER, SIDE));
    m.open(1);
    let asked = |m: &Model| m.placement(1).configure.w;
    m.ok(|l| l.change_width(w(1), -0.3));
    assert_eq!(asked(&m), seven_tenths);
    m.ok(|l| l.minimise(w(1)));
    m.ok(|l| l.focus_window(w(1)));
    assert_eq!(asked(&m), seven_tenths);
    m.ok(|l| l.set_fullscreen(w(1), true));
    m.ok(|l| l.set_fullscreen(w(1), false));
    assert_eq!(asked(&m), seven_tenths);
    m.ok(|l| l.move_to_workspace(OWNER, "elsewhere"));
    m.ok(|l| l.focus_workspace(OWNER, "elsewhere"));
    assert_eq!(asked(&m), seven_tenths);
    m.ok(|l| l.remove_output(SIDE));
    m.ok(|l| l.focus_window(w(1)));
    assert_eq!(asked(&m), seven_tenths);
    // Out of the strip, floating, the choice ends.
    m.ok(|l| l.set_floating(w(1), true));
    m.ok(|l| l.set_floating(w(1), false));
    assert_eq!(asked(&m), WHOLE);
}

/// Restored or moved beside another column, it has that width as its own, and the one that was
/// alone there has its own too; alone again, each fills.
#[test]
fn a_width_given_alone_ends_with_another_column() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.change_width(w(1), -0.3));
    m.ok(|l| l.minimise(w(1)));
    m.open(2);
    m.ok(|l| l.focus_window(w(1)));
    assert_eq!(m.placement(2).configure.w, HALF);
    m.ok(|l| l.close_window(w(2)));
    assert_eq!(m.placement(1).configure.w, WHOLE);
}

/// As wide as it goes: widening gives it no width of its own, so that a second one has its place.
#[test]
fn widening_a_column_that_fills_changes_nothing() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.change_width(w(1), 0.1));
    m.open(2);
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
}

/// A second window put there while the first is fullscreen, on a workspace that no output shows:
/// the width given alone ends there too.
#[test]
fn a_width_given_alone_ends_on_a_hidden_workspace_too() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.move_to_special(OWNER, "s"));
    m.ok(|l| l.toggle_special(OWNER, "s"));
    m.ok(|l| l.change_width(w(1), -0.3));
    m.ok(|l| l.set_fullscreen(w(1), true));
    m.ok(|l| l.toggle_special(OWNER, "s"));
    m.open(2);
    m.ok(|l| l.move_to_special(OWNER, "s"));
    m.ok(|l| l.close_window(w(2)));
    m.ok(|l| l.toggle_special(OWNER, "s"));
    m.ok(|l| l.set_fullscreen(w(1), false));
    assert_eq!(m.placement(1).configure.w, WHOLE);
}

/// A client that never filled, drawn narrower than its width beside another, is where it drew
/// itself: nothing waits for an answer that some clients never give.
#[test]
fn a_client_drawn_narrower_than_its_own_width_is_placed_by_what_it_drew() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.commit_size(w(1), size(400.0)));
    m.open(2);
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 432.0]);
    // Told to fill, opened beside another, drawn narrower too.
    m.open_with(
        OWNER,
        3,
        OpenOptions {
            committed: Some(size(300.0)),
            foretold: Some(size(WHOLE)),
            ..OpenOptions::default()
        },
    );
    assert_eq!(m.rect(3).w, 300.0);
}

/// Alone in dwindle, a window fills its output too: once the workspace scrolls, another column
/// finds it in its place, and it leaves no empty half beside two.
#[test]
fn a_window_that_filled_in_dwindle_stays_in_place_too() {
    let mut m = Model::new();
    m.ok(|l| l.set_tiling(OWNER, Tiling::Dwindle));
    m.open(1);
    answer(&mut m, 1);
    assert_eq!(m.rect(1).w, WHOLE);
    m.ok(|l| l.set_tiling(OWNER, Tiling::Scrolling));
    m.open(2);
    assert_eq!(lefts(&m, &[1, 2]), [16.0, 968.0]);
    assert!(m.layout.awaits_commit(w(1)));
    // In dwindle again, its slot clips it: nothing is awaited.
    m.ok(|l| l.set_tiling(OWNER, Tiling::Dwindle));
    assert!(!m.layout.awaits_commit(w(1)));
}

/// The strip is made anew after a turn in dwindle: the width given by hand is forgotten.
#[test]
fn a_width_given_alone_ends_with_a_turn_in_dwindle() {
    let mut m = Model::new();
    m.open(1);
    m.ok(|l| l.change_width(w(1), -0.3));
    m.ok(|l| l.set_tiling(OWNER, Tiling::Dwindle));
    m.ok(|l| l.set_tiling(OWNER, Tiling::Scrolling));
    assert_eq!(m.placement(1).configure.w, WHOLE);
}

/// A window that leaves fullscreen is wider than its column until its client answers: neither it nor
/// the column on its left leaves its place, before the answer or after.
#[test]
fn a_window_leaving_fullscreen_is_back_in_place_before_its_client_answers() {
    for columns in 1..=2 {
        let mut m = Model::new();
        open_and_answer(&mut m, columns);
        let all: Vec<u64> = (1..=columns).collect();
        let before = lefts(&m, &all);
        m.ok(|l| l.set_fullscreen(w(columns), true));
        answer(&mut m, columns);
        assert_eq!(m.rect(columns).w, 1920.0);
        assert!(!m.layout.awaits_commit(w(columns)));
        m.ok(|l| l.set_fullscreen(w(columns), false));
        assert_eq!(lefts(&m, &all), before);
        assert!(m.layout.awaits_commit(w(columns)));
        answer(&mut m, columns);
        assert_eq!(lefts(&m, &all), before);
    }
}
