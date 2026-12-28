//! A `pointer` action aimed at an element of a program's accessibility tree, by its name, its role,
//! or both: the call walks the trees as one that reads them, again and again until the element is
//! ready, then the server acts at its centre (`../input.rs`).
//!
//! **Which element.** The one that bears exactly the name asked, never one whose name only holds
//! it: while a window loads, `Delete all` may be there before `Delete`. Among several, those its
//! program shows; then those that can take the focus, since a button's label, or a field's, often
//! bears its name. While several are left, nothing is done; nor while a tree was not read whole,
//! which may hold another.
//!
//! **Ready**, looked at after each walk: its program shows it and, for a press, has it enabled; its
//! rectangle is known; its centre is on its output, where its own window, or a popup of it, takes
//! the pointer; and the walk before found the same, so that it does not move. Two walks at least,
//! [`REWALK_AFTER`](super::REWALK_AFTER) apart. When the wait ends first, the failure says what was
//! missing, or names the elements to choose between.
//!
//! What covers the element inside its own window's picture, a dialog its program draws itself, is
//! not known: no program tells it.

use serde_json::{Value, json};
use yuna_types::{OutputId, WindowId};

use super::names;
use super::reader::{AppWalk, MAX_MATCHES, Walk};
use super::{Match, app_status, clipped, no_rect_reason};
use crate::compositor::OutputDescription;
use crate::events::cut;
use crate::mcp::tools::{PointerAction, PointerCall};

/// How many elements a refusal names.
const MAX_NAMED: usize = 8;

/// A `pointer` action waiting for the element it aims at.
#[derive(Debug)]
pub(super) struct Aiming {
    pub action: PointerCall,
    /// The name the element must bear.
    pub name: Option<String>,
    /// The element, as the last walk found it ready, to be found so again by the next.
    seen: Option<ReadyElement>,
    /// Why the element was not ready at the last walk.
    missing: String,
}

/// An element ready to be acted on.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::mcp) struct ReadyElement {
    pub window: WindowId,
    pub output: OutputId,
    /// Its centre, in the output's logical units from its corner.
    pub centre: (f64, f64),
    /// The element, as the action's answer tells it.
    pub told: Value,
}

impl Aiming {
    pub(super) fn new(action: PointerCall, name: Option<String>) -> Aiming {
        Aiming {
            action,
            name,
            seen: None,
            missing: "no walk of the programs' trees ended".to_owned(),
        }
    }

    /// Whether the next walk is due as soon as may be: the last found what it only has to confirm.
    pub(super) fn to_confirm(&self) -> bool {
        self.seen.is_some()
    }

    /// Looks at what `walk`, whole, found: `matches`, the nodes whose name holds the one asked;
    /// `window_at` gives the window that takes the pointer at a place of an output. Gives the
    /// element once it is ready, else none: to walk again. An action that cannot be done yet, another
    /// being under way, walks again as soon as may be, and has the element at the next.
    pub(super) fn look(
        &mut self,
        walk: &Walk,
        matches: &[Match<'_>],
        outputs: &[OutputDescription],
        window_at: impl Fn(OutputId, (f64, f64)) -> Option<WindowId>,
    ) -> Option<ReadyElement> {
        let last = self.seen.take();
        let found = self
            .the_one(walk, matches)
            .and_then(|found| self.ready(walk, found, outputs, window_at));
        match found {
            Ok(element) if last.as_ref() == Some(&element) => {
                self.missing = "it was ready, but another action was under way".to_owned();
                self.seen = Some(element.clone());
                return Some(element);
            }
            Ok(element) => {
                self.missing = "it moved or changed between two looks".to_owned();
                self.seen = Some(element);
            }
            Err(missing) => self.missing = missing,
        }
        None
    }

    /// The one element of `matches` that the call means, or why there is not one.
    fn the_one<'a, 'b>(
        &self,
        walk: &Walk,
        matches: &'a [Match<'b>],
    ) -> Result<&'a Match<'b>, String> {
        let named: Vec<&Match<'_>> = matches
            .iter()
            .filter(|found| self.bears_the_name(walk, found))
            .collect();
        if named.is_empty() {
            return Err(none_found(walk, matches));
        }
        // The one found may not be the only one.
        let unread = trees_unread(walk);
        if !unread.is_empty() {
            return Err(format!(
                "another element may be so named in what was not read{unread}. Give the window or \
                 the pid of the program meant, if it is another one, or x and y"
            ));
        }
        let gave_no_states = |found: &&Match<'_>| {
            let node = &walk.apps[found.app].nodes[found.node];
            node.states.is_none()
        };
        if let Some(silent) = named.iter().copied().find(gave_no_states) {
            return Err(format!(
                "whether its program shows it is not known, an element so named not having said: \
                 {}. Give the role, the window or the pid of the one meant, if it is another, or x \
                 and y",
                listed(walk, &[silent])
            ));
        }
        if walk.has_more() {
            return Err(format!(
                "more than {MAX_MATCHES} elements are so named. Give the role or the pid that \
                 tells it apart, or x and y"
            ));
        }
        let with_state = |among: &[&'a Match<'b>], state: &str| -> Vec<&'a Match<'b>> {
            let has = |found: &&Match<'_>| has_state(walk, found, state);
            among.iter().copied().filter(has).collect()
        };
        let shown = with_state(&named, "showing");
        let focusable = with_state(&shown, "focusable");
        match (shown.as_slice(), focusable.as_slice()) {
            ([], _) => Err("its program does not show it".to_owned()),
            ([only], _) | (_, [only]) => Ok(only),
            _ => Err(format!(
                "{} elements are so named: {}. Give the role, the window or the pid that tells it \
                 apart, or x and y",
                shown.len(),
                listed(walk, &shown)
            )),
        }
    }

    /// What the action is told when it was not done.
    pub(super) fn failure(&self) -> String {
        format!(
            "the element was not ready, and nothing was done: {}",
            self.missing
        )
    }

    /// Whether `found` bears the name asked; a name past what a walk keeps is compared as kept.
    fn bears_the_name(&self, walk: &Walk, found: &Match<'_>) -> bool {
        let Some(asked) = &self.name else {
            return true;
        };
        let name = &walk.apps[found.app].nodes[found.node].name;
        name.as_deref() == Some(clipped(asked).as_str())
    }

    /// `found` as an element ready to be acted on, or what it lacks.
    fn ready(
        &self,
        walk: &Walk,
        found: &Match<'_>,
        outputs: &[OutputDescription],
        window_at: impl Fn(OutputId, (f64, f64)) -> Option<WindowId>,
    ) -> Result<ReadyElement, String> {
        let presses = matches!(
            self.action.action,
            PointerAction::Press | PointerAction::Click
        );
        if presses && !is_enabled(walk, found) {
            return Err("it is disabled".to_owned());
        }
        let rect = found.rect.as_ref().map_err(|why| {
            format!(
                "where it is, is not known: {}. Else give x and y",
                no_rect_reason(why)
            )
        })?;
        // A node with a rectangle has a window, on an output.
        let (window, output) = found
            .window
            .and_then(|window| Some((window.id, window.output?)))
            .ok_or("it has no window")?;
        let centre = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let on_output = outputs
            .iter()
            .find(|described| described.id == output)
            .is_some_and(|described| {
                (0.0..described.rect.w).contains(&centre.0)
                    && (0.0..described.rect.h).contains(&centre.1)
            });
        let place = format!("its centre, ({:.0}, {:.0})", centre.0, centre.1);
        if !on_output {
            return Err(format!(
                "{place}, is outside output {}: bring window {} into view, by its focus or a \
                 larger output",
                output.0, window.0
            ));
        }
        match window_at(output, centre) {
            Some(under) if under == window => {}
            Some(over) => {
                return Err(format!(
                    "window {} covers {place}, in window {}",
                    over.0, window.0
                ));
            }
            None => {
                return Err(format!(
                    "at {place}, its window {} does not take the pointer",
                    window.0
                ));
            }
        }
        let node = &walk.apps[found.app].nodes[found.node];
        let told = json!({
            "name": node.name,
            "role": node.role.map(names::role_name),
            "window": window.0,
            "rect": super::rect_json(rect),
        });
        Ok(ReadyElement {
            window,
            output,
            centre,
            told,
        })
    }
}

/// Whether its program has `found` enabled: toolkits say it by one state or both.
fn is_enabled(walk: &Walk, found: &Match<'_>) -> bool {
    has_state(walk, found, "sensitive") || has_state(walk, found, "enabled")
}

/// Whether the program of `found` gives it `state`.
fn has_state(walk: &Walk, found: &Match<'_>, state: &str) -> bool {
    let states = &walk.apps[found.app].nodes[found.node].states;
    states
        .as_deref()
        .is_some_and(|words| names::state_names(words).contains(&state))
}

/// Why no element bears the name: the first whose name holds it, `near`, else what was walked;
/// and the trees that may hold it, not read whole.
fn none_found(walk: &Walk, near: &[Match<'_>]) -> String {
    let near: Vec<&Match<'_>> = near.iter().collect();
    let said = if near.is_empty() {
        let nodes: usize = walk.apps.iter().map(|app| app.nodes.len()).sum();
        let programs = walk.apps.len();
        format!("none was found among the {nodes} nodes of {programs} programs")
    } else {
        format!(
            "none has exactly this name; the first whose name holds it: {}",
            listed(walk, &near)
        )
    };
    said + &trees_unread(walk)
}

/// Which programs' trees were not read whole, and why; empty when all were.
fn trees_unread(walk: &Walk) -> String {
    let mut said = String::new();
    let partly = |app: &&AppWalk| app_status(app) != "complete";
    for app in walk.apps.iter().filter(partly).take(MAX_NAMED) {
        let pid = app.app.pid.map_or("?".to_owned(), |pid| pid.to_string());
        said.push_str(&format!("; process {pid}: {}", cut(&app_status(app))));
    }
    said
}

/// The first of `found`, each by its role, its name and its window.
fn listed(walk: &Walk, found: &[&Match<'_>]) -> String {
    let mut said: Vec<String> = found
        .iter()
        .take(MAX_NAMED)
        .map(|found| {
            let node = &walk.apps[found.app].nodes[found.node];
            let role = node.role.map_or("node".to_owned(), names::role_name);
            let name = cut(node.name.as_deref().unwrap_or_default());
            let window = match found.window {
                Some(window) => format!(" in window {}", window.id.0),
                None => String::new(),
            };
            let place = match &found.rect {
                Ok(rect) => format!(" at ({:.0}, {:.0})", rect.x, rect.y),
                Err(_) => String::new(),
            };
            let disabled = if node.states.is_none() || is_enabled(walk, found) {
                ""
            } else {
                ", disabled"
            };
            format!("{role} {name:?}{window}{place}{disabled}")
        })
        .collect();
    if found.len() > MAX_NAMED {
        said.push(format!("{} more", found.len() - MAX_NAMED));
    }
    said.join(", ")
}

#[cfg(test)]
mod tests;
