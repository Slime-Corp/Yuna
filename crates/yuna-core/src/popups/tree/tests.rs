use proptest::prelude::*;
use yuna_wayland::ObjectId;

use super::{Popups, Refused};
use crate::{MAX_POPUP_DEPTH, MAX_POPUPS_PER_WINDOW};

fn id(number: u32) -> ObjectId {
    ObjectId::synthetic(1, number)
}

const ROOT: u32 = 1000;

/// Opens the popup `popup`, which shows its own number, on the popup `parent`, or on [`ROOT`].
fn open(popups: &mut Popups<u32>, popup: u32, parent: Option<u32>) -> Result<(), Refused> {
    let on = id(parent.unwrap_or(ROOT));
    popups.open(id(popup), popup, &on, parent.is_some())
}

fn shown(popups: &Popups<u32>) -> Vec<u32> {
    popups.of(&id(ROOT)).iter().map(|it| it.shown).collect()
}

#[test]
fn a_new_popup_is_over_all_those_before_it_wherever_it_hangs() {
    let mut popups = Popups::default();
    open(&mut popups, 1, None).unwrap();
    open(&mut popups, 2, None).unwrap();
    open(&mut popups, 3, Some(1)).unwrap();
    assert_eq!(shown(&popups), [1, 2, 3]);
    assert_eq!(popups.root_of(&id(3)), Some(&id(ROOT)));
    assert_eq!(popups.check(), Ok(()));
}

#[test]
fn a_popup_that_moves_takes_those_on_it_along() {
    let mut popups = Popups::default();
    open(&mut popups, 1, None).unwrap();
    open(&mut popups, 2, None).unwrap();
    assert!(popups.moved(&id(1), (10, 20), (0, 0)));
    assert!(!popups.moved(&id(1), (10, 20), (1, 1)));
    assert!(!popups.moved(&id(1), (10, 20), (0, 0)));
    open(&mut popups, 3, Some(1)).unwrap();
    popups.moved(&id(3), (5, 5), (2, 3));
    popups.moved(&id(1), (100, 200), (0, 0));
    let at = |popup| popups.get(&id(popup)).unwrap().at;
    assert_eq!((at(1), at(2), at(3)), ((100, 200), (0, 0), (105, 205)));
    assert_eq!(popups.get(&id(3)).unwrap().geometry, (2, 3));
    assert_eq!(popups.check(), Ok(()));
}

#[test]
fn a_popup_closes_with_those_on_it_the_topmost_first() {
    let mut popups = Popups::default();
    open(&mut popups, 1, None).unwrap();
    open(&mut popups, 2, Some(1)).unwrap();
    open(&mut popups, 3, None).unwrap();
    open(&mut popups, 4, Some(2)).unwrap();
    let closed: Vec<u32> = popups.close(&id(1)).iter().map(|it| it.shown).collect();
    assert_eq!(closed, [4, 2, 1]);
    assert_eq!(shown(&popups), [3]);
    assert!(popups.close(&id(1)).is_empty());
    let closed: Vec<u32> = popups
        .close_all(&id(ROOT))
        .iter()
        .map(|it| it.shown)
        .collect();
    assert_eq!(closed, [3]);
    assert_eq!(popups.roots().count(), 0);
    assert_eq!(popups.check(), Ok(()));
}

#[test]
fn a_popup_opens_on_no_closed_one_nor_twice_nor_past_the_bounds() {
    let mut popups = Popups::default();
    assert_eq!(open(&mut popups, 2, Some(1)), Err(Refused::ParentClosed));
    open(&mut popups, 1, None).unwrap();
    assert_eq!(open(&mut popups, 1, None), Err(Refused::Open));
    // On itself: it is open already.
    assert_eq!(open(&mut popups, 1, Some(1)), Err(Refused::Open));

    let deepest = MAX_POPUP_DEPTH as u32;
    for popup in 2..=deepest {
        open(&mut popups, popup, Some(popup - 1)).unwrap();
    }
    let next = deepest + 1;
    assert_eq!(
        open(&mut popups, next, Some(deepest)),
        Err(Refused::TooDeep)
    );
    let most = MAX_POPUPS_PER_WINDOW as u32;
    for popup in next..=most {
        open(&mut popups, popup, None).unwrap();
    }
    assert_eq!(open(&mut popups, most + 1, None), Err(Refused::TooMany));
    assert_eq!(popups.check(), Ok(()));
}

proptest! {
    /// Whatever opens, moves and closes, in any order, the two indexes agree and each popup is at the
    /// sum of the places from its root.
    #[test]
    fn it_holds_together(steps in prop::collection::vec((0u8..9, 0u32..12, 0u32..12, any::<i32>()), 0..80)) {
        let mut popups = Popups::default();
        for (step, popup, parent, by) in steps {
            match step {
                0..3 => drop(open(&mut popups, popup, (parent != popup).then_some(parent))),
                3..5 => drop(open(&mut popups, popup, None)),
                5 | 6 => {
                    popups.moved(&id(popup), (by, by), (0, 0));
                }
                7 => drop(popups.close(&id(popup))),
                _ if by % 4 == 0 => drop(popups.close_all(&id(ROOT))),
                _ => {}
            }
            prop_assert_eq!(popups.check(), Ok(()));
        }
    }
}
