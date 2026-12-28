//! What a `pointer` action aimed at an element decides after each walk: which element, when it is
//! ready, and what it says when it is not.

use yuna_types::Rect;

use super::super::reader::{Filter, Node};
use super::super::tests::{app, chromiums_window};
use super::super::{MAX_TEXT, NoRect};
use super::*;
use crate::compositor::WindowDescription;

/// A button of window 1 with `name`, `states` and a place, as the walk after it finds it.
#[derive(Clone)]
struct Button {
    name: &'static str,
    states: &'static [&'static str],
    rect: Result<Rect, NoRect>,
}

const READY: &[&str] = &["enabled", "sensitive", "showing", "focusable"];

/// A button named `name`, ready, 80 × 40 at (`x`, 100).
fn button(name: &'static str, x: f64) -> Button {
    Button {
        name,
        states: READY,
        rect: Ok(Rect::new(x, 100.0, 80.0, 40.0)),
    }
}

/// `AT-SPI`'s words for `states`.
fn words(states: &[&str]) -> Vec<u32> {
    let mut words = vec![0_u32; 2];
    for state in states {
        let bit = names::STATES.iter().position(|name| name == state);
        let bit = bit.expect("a state AT-SPI names");
        words[bit / 32] |= 1 << (bit % 32);
    }
    words
}

/// The element `aiming` has ready once a walk found `buttons`, all in window 1 of a 1280 × 720 output,
/// `under` being the window that takes the pointer everywhere.
fn look(aiming: &mut Aiming, buttons: &[Button], under: Option<u64>) -> Option<ReadyElement> {
    look_when(aiming, buttons, under, |_| {})
}

/// As [`look`], the walk's application as `change` makes it.
fn look_when(
    aiming: &mut Aiming,
    buttons: &[Button],
    under: Option<u64>,
    change: impl Fn(&mut AppWalk),
) -> Option<ReadyElement> {
    let (windows, outputs, _) = chromiums_window();
    let role = names::ROLES.iter().position(|role| *role == "button");
    let node = |button: &Button| {
        let mut node = Node::default();
        node.role = role.and_then(|role| u32::try_from(role).ok());
        node.name = Some(clipped(button.name));
        node.states = Some(words(button.states));
        node
    };
    let filter = Filter {
        name: aiming.name.clone(),
        whole_name: true,
        ..Filter::default()
    };
    let mut walk = Walk::ended(app(), filter, buttons.iter().map(node).collect());
    change(&mut walk.apps[0]);
    let matches: Vec<Match<'_>> = buttons
        .iter()
        .enumerate()
        .map(|(node, button)| Match {
            app: 0,
            node,
            window: Some(&windows[0] as &WindowDescription),
            rect: button.rect.clone(),
        })
        .collect();
    aiming.look(&walk, &matches, &outputs, |_, _| under.map(WindowId))
}

fn click(name: &str) -> Aiming {
    Aiming::new(PointerCall::of(PointerAction::Click), Some(name.to_owned()))
}

/// What `aiming` says it lacks.
fn missing(aiming: &Aiming) -> String {
    let failure = aiming.failure();
    assert!(failure.contains("nothing was done"), "{failure}");
    failure
}

#[test]
fn an_element_is_acted_on_once_two_walks_found_it_ready_at_one_place() {
    let mut aiming = click("Save");
    assert!(!aiming.to_confirm());
    let still = [button("Save", 100.0)];
    assert_eq!(look(&mut aiming, &still, Some(1)), None);
    assert!(aiming.to_confirm());
    // It moved: looked at again.
    let moved = [button("Save", 130.0)];
    assert_eq!(look(&mut aiming, &moved, Some(1)), None);
    assert!(missing(&aiming).contains("moved"), "{aiming:?}");
    let element = look(&mut aiming, &moved, Some(1)).expect("found twice at one place");
    // Its action held back by another, it is confirmed at the next look, as soon as may be.
    assert!(aiming.to_confirm());
    assert!(missing(&aiming).contains("another action"), "{aiming:?}");
    assert_eq!(look(&mut aiming, &moved, Some(1)), Some(element.clone()));
    assert_eq!(element.output, OutputId(1));
    assert_eq!(element.centre, (170.0, 120.0));
    assert_eq!(
        element.told,
        json!({
            "name": "Save", "role": "button", "window": 1,
            "rect": { "x": 130.0, "y": 100.0, "width": 80.0, "height": 40.0 },
        })
    );
}

/// `Save as` alone is not `Save`: it is told, never pressed, while a window loads or for good.
/// Once `Save` is there, the other does not make it ambiguous.
#[test]
fn only_the_exact_name_is_acted_on() {
    let mut aiming = click("Save");
    let near = [button("Save as", 300.0), button("save", 400.0)];
    for _ in 0..3 {
        assert_eq!(look(&mut aiming, &near, Some(1)), None);
        assert!(!aiming.to_confirm());
    }
    let said = missing(&aiming);
    assert!(said.contains("none has exactly this name"), "{said}");
    assert!(said.contains(r#"button "Save as" in window 1"#), "{said}");
    assert!(said.contains(r#"button "save""#), "{said}");
    let both = [button("Save as", 300.0), button("Save", 100.0)];
    assert_eq!(look(&mut aiming, &both, Some(1)), None);
    assert!(look(&mut aiming, &both, Some(1)).is_some());
    // A name longer than a walk keeps is still its own.
    let long: &'static str = Box::leak("n".repeat(2 * MAX_TEXT).into_boxed_str());
    let mut aiming = click(long);
    look(&mut aiming, &[button(long, 0.0)], Some(1));
    let again = look(&mut aiming, &[button(long, 0.0)], Some(1));
    assert!(again.is_some());
}

/// Nothing is done while several elements bear the name, each told; one that its program hides,
/// another tab's say, leaves the other, as does a label beside the button that can take the focus.
#[test]
fn elements_the_call_does_not_tell_apart_are_told() {
    let mut aiming = click("OK");
    let two = [button("OK", 100.0), button("OK", 300.0)];
    for _ in 0..3 {
        assert_eq!(look(&mut aiming, &two, Some(1)), None);
    }
    let said = missing(&aiming);
    assert!(said.contains("2 elements are so named"), "{said}");
    assert!(said.contains("at (100, 100), button"), "{said}");
    assert!(said.contains("at (300, 100). Give"), "{said}");

    let changed = |states: &'static [&'static str]| {
        let mut other = two.clone();
        other[0].states = states;
        let mut aiming = click("OK");
        look(&mut aiming, &other, Some(1));
        let element = look(&mut aiming, &other, Some(1)).expect("one alone is left");
        assert_eq!(element.centre, (340.0, 120.0));
    };
    changed(&["enabled", "sensitive", "focusable"]);
    changed(&["enabled", "sensitive", "showing"]);

    // A button that cannot take the focus while it is disabled is waited for beside its label.
    let mut aiming = click("OK");
    let mut beside = two.clone();
    beside[0].states = &["enabled", "sensitive", "showing"];
    beside[1].states = &["showing"];
    assert_eq!(look(&mut aiming, &beside, Some(1)), None);
    let said = missing(&aiming);
    assert!(said.contains("at (300, 100), disabled"), "{said}");
    beside[1].states = READY;
    look(&mut aiming, &beside, Some(1));
    assert!(look(&mut aiming, &beside, Some(1)).is_some());

    // Many are counted, a few named.
    let mut aiming = click("OK");
    let many = vec![button("OK", 100.0); 30];
    look(&mut aiming, &many, Some(1));
    let said = missing(&aiming);
    assert!(said.contains("22 more"), "{said}");
}

/// A tree read in part may hold another element of that name, or the one missing: nothing is done,
/// and the program is told; once the tree is read whole, the element is acted on.
#[test]
fn nothing_is_done_while_a_tree_was_not_read_whole() {
    let one = [button("Save", 100.0)];
    type Part = fn(&mut AppWalk);
    let parts: [(&str, Part); 5] = [
        ("read in part", |app| app.left_out = true),
        ("cut at max_nodes", |app| app.cut = true),
        ("no answer within", |app| app.timed_out = true),
        ("failed: gone", |app| app.failed = Some("gone".to_owned())),
        ("not answering", |app| app.not_answering = Some(3)),
    ];
    for (why, part) in parts {
        let mut aiming = click("Save");
        for _ in 0..3 {
            assert_eq!(look_when(&mut aiming, &one, Some(1), part), None);
        }
        let said = missing(&aiming);
        assert!(said.contains(why), "{said}");
        assert!(said.contains("Give the window or the pid"), "{said}");
        look(&mut aiming, &one, Some(1));
        assert!(look(&mut aiming, &one, Some(1)).is_some());

        let mut aiming = click("Save");
        look_when(&mut aiming, &[button("Save as", 100.0)], Some(1), part);
        let said = missing(&aiming);
        assert!(said.contains("Save as") && said.contains(why), "{said}");
    }
}

/// An element that did not say its states may be the one shown: the other is not taken for it.
#[test]
fn nothing_is_done_while_an_element_of_that_name_says_no_state() {
    let mut aiming = click("Save");
    let two = [button("Save", 100.0), button("Save", 300.0)];
    for _ in 0..3 {
        let silent = |app: &mut AppWalk| app.nodes[1].states = None;
        assert_eq!(look_when(&mut aiming, &two, Some(1), silent), None);
    }
    let said = missing(&aiming);
    assert!(said.contains("is not known"), "{said}");
    assert!(said.contains("at (300, 100). Give"), "{said}");
}

/// More elements of that name than a walk keeps: those it left out are not known.
#[test]
fn nothing_is_done_when_more_bear_the_name_than_a_walk_keeps() {
    let mut aiming = click("OK");
    let mut many = vec![button("OK", 100.0); MAX_MATCHES + 1];
    for hidden in &mut many[1..] {
        hidden.states = &["enabled"];
    }
    for _ in 0..2 {
        assert_eq!(look(&mut aiming, &many, Some(1)), None);
    }
    let said = missing(&aiming);
    assert!(said.contains("more than 256 elements"), "{said}");
}

/// What an element lacks is said, and it is waited for until it has it.
#[test]
fn an_element_that_is_not_ready_is_waited_for_and_says_why() {
    let lacks = |change: &dyn Fn(&mut Button), under: Option<u64>| {
        let mut aiming = click("Save");
        let mut element = button("Save", 100.0);
        change(&mut element);
        for _ in 0..2 {
            let decision = look(&mut aiming, &[element.clone()], under);
            assert_eq!(decision, None);
        }
        missing(&aiming)
    };
    let unchanged = |_: &mut Button| {};
    let disabled = lacks(&|button| button.states = &["showing"], Some(1));
    assert!(disabled.contains("disabled"), "{disabled}");
    let hidden = lacks(&|button| button.states = &["enabled"], Some(1));
    assert!(hidden.contains("does not show it"), "{hidden}");
    let reason = NoRect::Lasting("its window is minimised".to_owned());
    let placeless = lacks(&|button| button.rect = Err(reason.clone()), Some(1));
    assert!(placeless.contains("window is minimised"), "{placeless}");
    let covered = lacks(&unchanged, Some(7));
    assert!(covered.contains("window 7 covers"), "{covered}");
    let nowhere = lacks(&unchanged, None);
    assert!(nowhere.contains("does not take the pointer"), "{nowhere}");
    let far = Rect::new(1250.0, 100.0, 80.0, 40.0);
    let outside = lacks(&|button| button.rect = Ok(far), Some(1));
    assert!(outside.contains("outside output 1"), "{outside}");

    let mut aiming = click("Save");
    look(&mut aiming, &[], Some(1));
    let said = missing(&aiming);
    assert!(said.contains("none was found"), "{said}");
}

/// Only a press needs an element enabled: a disabled one may be pointed at, for what it shows then.
#[test]
fn a_move_reaches_a_disabled_element() {
    let mut aiming = Aiming::new(
        PointerCall::of(PointerAction::Move),
        Some("Save".to_owned()),
    );
    let mut disabled = button("Save", 100.0);
    disabled.states = &["showing"];
    look(&mut aiming, &[disabled.clone()], Some(1));
    assert!(look(&mut aiming, &[disabled], Some(1)).is_some());
}
