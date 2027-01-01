use proptest::prelude::*;

use super::{Adjustments, Along, MOST, Place, Positioner, Side, Span};

/// The output, from the window's corner: 1,000 long, 100 of them before it.
const AREA: Span = Span {
    at: -100,
    length: 1000,
};

const EVERY: Adjustments = Adjustments {
    flip: true,
    slide: true,
    resize: true,
};

/// A popup 200 long that hangs from the end of a button 40 long at `at`, towards the end.
fn hangs_from(at: i32) -> Along {
    Along {
        size: 200,
        anchor_rect: Span::new(at, 40),
        anchor: Side::End,
        gravity: Side::End,
        ..Along::default()
    }
}

fn with(along: Along, adjustments: Adjustments) -> Span {
    Along {
        adjustments,
        ..along
    }
    .within(AREA)
}

#[test]
fn the_anchor_the_gravity_and_the_offset_say_where_it_goes() {
    let at = |anchor, gravity| {
        let along = Along {
            anchor,
            gravity,
            offset: 3,
            ..hangs_from(10)
        };
        along.unadjusted().at
    };
    assert_eq!(at(Side::Start, Side::End), 13);
    assert_eq!(at(Side::Middle, Side::End), 33);
    assert_eq!(at(Side::End, Side::End), 53);
    assert_eq!(at(Side::End, Side::Middle), -47);
    assert_eq!(at(Side::Start, Side::Start), -187);
}

#[test]
fn one_that_fits_stays_and_so_does_one_that_nothing_may_adjust() {
    assert_eq!(with(hangs_from(10), EVERY), Span::new(50, 200));
    // Up to the very edge.
    assert_eq!(with(hangs_from(660), EVERY), Span::new(700, 200));
    assert_eq!(
        with(hangs_from(800), Adjustments::default()),
        Span::new(840, 200)
    );
}

#[test]
fn it_flips_to_the_other_side_of_its_anchor_if_it_fits_there() {
    let flip = Adjustments {
        flip: true,
        ..Adjustments::default()
    };
    assert_eq!(with(hangs_from(800), flip), Span::new(600, 200));
    // Neither side holds it: the flip is undone, then it slides.
    let long = Along {
        size: 890,
        ..hangs_from(500)
    };
    assert_eq!(with(long, flip), Span::new(540, 890));
    assert_eq!(with(long, EVERY), Span::new(10, 890));
}

#[test]
fn a_flip_keeps_its_offset_as_the_protocol_says() {
    let flip = Adjustments {
        flip: true,
        ..Adjustments::default()
    };
    let along = Along {
        offset: 5,
        ..hangs_from(800)
    };
    assert_eq!(with(along, flip), Span::new(605, 200));
}

#[test]
fn it_slides_until_it_fits_and_a_longer_one_no_further_than_it_must() {
    let slide = Adjustments {
        slide: true,
        ..Adjustments::default()
    };
    assert_eq!(with(hangs_from(800), slide), Span::new(700, 200));
    assert_eq!(with(hangs_from(-400), slide), Span::new(-100, 200));
    let longer = Along {
        size: 1200,
        ..hangs_from(10)
    };
    assert_eq!(with(longer, slide), Span::new(-100, 1200));
    // From 800 towards the start: its end shows, beside its anchor.
    let before = Along {
        anchor_rect: Span::new(800, 40),
        anchor: Side::Start,
        gravity: Side::Start,
        ..longer
    };
    assert_eq!(with(before, slide), Span::new(-300, 1200));
    // Past both edges already.
    let both = Along {
        offset: -200,
        ..longer
    };
    assert_eq!(with(both, slide), Span::new(-150, 1200));
}

#[test]
fn it_is_cut_to_the_area_unless_it_is_wholly_out() {
    let resize = Adjustments {
        resize: true,
        ..Adjustments::default()
    };
    assert_eq!(with(hangs_from(800), resize), Span::new(840, 60));
    assert_eq!(with(hangs_from(-200), resize), Span::new(-100, 140));
    assert_eq!(with(hangs_from(2000), resize), Span::new(2040, 200));
    let longer = Along {
        size: 3000,
        ..hangs_from(10)
    };
    assert_eq!(with(longer, EVERY), AREA);
}

#[test]
fn a_size_is_needed_and_an_anchor_rectangle_of_no_size_is_not() {
    let sane = Positioner {
        x: hangs_from(0),
        y: hangs_from(0),
        is_reactive: false,
    };
    assert!(sane.is_sane());
    let mut point = sane;
    point.x.anchor_rect.length = 0;
    assert!(point.is_sane());
    let mut unset = sane;
    unset.y.size = 0;
    assert!(!unset.is_sane());
    let mut far = sane;
    far.x.offset = MOST as i32 + 1;
    assert!(!far.is_sane());
    far.x.offset = i32::MIN;
    assert!(!far.is_sane());
}

fn side() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::Start), Just(Side::Middle), Just(Side::End)]
}

fn value() -> impl Strategy<Value = i32> {
    prop_oneof![40 => -2000..2000, 1 => any::<i32>()]
}

prop_compose! {
    fn along()(
        size in prop_oneof![40 => 1..2000, 1 => any::<i32>()],
        rect in (value(), value()),
        (anchor, gravity) in (side(), side()),
        offset in value(),
        (flip, slide, resize) in any::<(bool, bool, bool)>(),
    ) -> Along {
        Along {
            size,
            anchor_rect: Span::new(rect.0, rect.1),
            anchor,
            gravity,
            offset,
            adjustments: Adjustments { flip, slide, resize },
        }
    }
}

proptest! {
    /// No value panics, and a popup that holds sane ones ends where it is allowed to.
    #[test]
    fn it_ends_within_the_area_when_it_may(x in along(), y in along(), at in value(), length in 1..5000) {
        let positioner = Positioner {
            x,
            y,
            is_reactive: false,
        };
        let area = Span::new(at, length);
        let placed = positioner.place(Some(Place { x: area, y: area }));
        if !positioner.is_sane() || at.unsigned_abs() > MOST {
            return Ok(());
        }
        for (along, placed) in [(x, placed.x), (y, placed.y)] {
            prop_assert!(placed.length > 0 && placed.length <= along.size);
            let free = along.unadjusted();
            if area.holds(free) {
                prop_assert_eq!(placed, free);
            }
            if along.adjustments.slide && along.size <= length {
                prop_assert!(area.holds(placed));
            }
            if along.adjustments.slide && along.adjustments.resize {
                prop_assert!(area.holds(placed));
            }
            if along.adjustments == Adjustments::default() {
                prop_assert_eq!(placed, free);
            }
        }
    }
}
