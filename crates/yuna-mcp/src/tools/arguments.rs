//! Each tool's arguments, read with serde from a call's `arguments`: an enum tagged by `action`
//! for a tool that does several things, a struct otherwise, each refusing a field it does not
//! know; and the checks a value needs beyond its type.
//!
//! Its neighbours: `schemas.rs` names the same properties to the client; the server's modules
//! act on what is read here (`../mod.rs` names them).

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use yuna_types::{OutputId, WindowId};

use super::{
    DEFAULT_CLIPBOARD_BYTES, DEFAULT_STILL_WAIT, MAX_CLIPBOARD_BYTES, MAX_WAIT,
    MAX_WINDOWS_PER_PAGE, TEXT_TYPES,
};
use crate::events::Kind;
use yuna_core::{CaptureSize, CaptureTarget, LogicalRegion};
use yuna_types::Selection;

/// `seat`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SeatCall {
    Create {
        width: Option<u32>,
        height: Option<u32>,
        rate: Option<f64>,
        scale: Option<f64>,
        vrr_min: Option<f64>,
        hdr: Option<bool>,
        #[serde(default)]
        floating: bool,
        #[serde(default)]
        touch: bool,
    },
    List {},
    Close {
        seat: u64,
    },
}

/// `outputs`' arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputsCall {
    // Braces, so that `deny_unknown_fields` reaches it: serde ignores the fields of a unit
    // variant.
    List {
        seat: u64,
    },
    Create {
        seat: u64,
        width: Option<u32>,
        height: Option<u32>,
        rate: Option<f64>,
        scale: Option<f64>,
        vrr_min: Option<f64>,
        hdr: Option<bool>,
    },
    Configure {
        seat: u64,
        output: u64,
        width: Option<u32>,
        height: Option<u32>,
        rate: Option<f64>,
        scale: Option<f64>,
        vrr_min: Option<f64>,
        hdr: Option<bool>,
    },
    Remove {
        seat: u64,
        output: u64,
    },
    LoseGpu {
        seat: u64,
    },
}

/// `workspaces`' arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspacesCall {
    List {
        seat: u64,
    },
    Create {
        seat: u64,
        name: String,
        output: Option<u64>,
    },
    Remove {
        seat: u64,
        name: String,
    },
    Focus {
        seat: u64,
        name: String,
    },
    MoveWindow {
        seat: u64,
        window: u64,
        workspace: String,
    },
}

/// `pointer`'s arguments, whichever its action: [`PointerCall::target`] refuses what does not go
/// with it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointerCall {
    pub action: PointerAction,
    pub seat: u64,
    pub button: Option<Button>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
    output: Option<u64>,
    capture: Option<u64>,
    name: Option<String>,
    role: Option<String>,
    window: Option<u64>,
    pid: Option<i32>,
    wait_ms: Option<u64>,
    /// How long its answer waits at most for what it changes (`../watching.rs`).
    pub watch_ms: Option<u64>,
}

/// What a `pointer` call does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerAction {
    #[default]
    Get,
    Move,
    Press,
    Release,
    Click,
    Scroll,
}

/// Where a `pointer` action takes place.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Where the pointer is.
    Here,
    /// At a point of an output, the seat's first unless given, or of a capture's image.
    Point {
        x: f64,
        y: f64,
        output: Option<u64>,
        capture: Option<u64>,
    },
    /// At the centre of an element of a program's accessibility tree, once it is ready.
    Element(ElementAim),
}

/// An element a `pointer` action aims at: by its name, its role, or both.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ElementAim {
    pub name: Option<String>,
    pub role: Option<String>,
    pub window: Option<u64>,
    pub pid: Option<i32>,
    /// How long it is waited for at most; [`DEFAULT_STILL_WAIT`] by default.
    pub wait_ms: Option<u64>,
}

impl PointerCall {
    /// A call of `action` that gives nothing else.
    #[cfg(test)]
    pub fn of(action: PointerAction) -> PointerCall {
        PointerCall {
            action,
            ..PointerCall::default()
        }
    }

    /// Where it takes place, once what it gives goes with its action; the error says what is
    /// wrong, for the model to correct.
    pub fn target(&self) -> Result<Target, String> {
        let seat_alone = || PointerCall {
            seat: self.seat,
            ..PointerCall::default()
        };
        if self.action == PointerAction::Get && *self != seat_alone() {
            return Err("get takes a seat alone".to_owned());
        }
        let presses_or_releases = matches!(
            self.action,
            PointerAction::Press | PointerAction::Release | PointerAction::Click
        );
        if self.button.is_some() && !presses_or_releases {
            return Err("button is for press, release and click".to_owned());
        }
        if (self.dx.is_some() || self.dy.is_some()) && self.action != PointerAction::Scroll {
            return Err("dx and dy are for scroll".to_owned());
        }
        let target = self.place()?;
        if self.action == PointerAction::Move && target == Target::Here {
            return Err("move needs x and y, or an element's name or role".to_owned());
        }
        Ok(target)
    }

    /// The code of the button it presses or releases, the left one by default.
    pub fn button_code(&self) -> u32 {
        self.button.unwrap_or_default().code()
    }

    /// The place it gives: a point, an element, or neither, never both.
    fn place(&self) -> Result<Target, String> {
        let on_an_image = self.output.is_some() || self.capture.is_some();
        if self.name.is_some() || self.role.is_some() {
            if self.x.is_some() || self.y.is_some() || on_an_image {
                return Err("give a point, or an element's name and role, not both".to_owned());
            }
            return Ok(Target::Element(ElementAim {
                name: self.name.clone(),
                role: self.role.clone(),
                window: self.window,
                pid: self.pid,
                wait_ms: self.wait_ms,
            }));
        }
        if self.window.is_some() || self.pid.is_some() || self.wait_ms.is_some() {
            return Err("window, pid and wait_ms go with an element's name or role".to_owned());
        }
        match (self.x, self.y) {
            (Some(x), Some(y)) => Ok(Target::Point {
                x,
                y,
                output: self.output,
                capture: self.capture,
            }),
            (None, None) if !on_an_image => Ok(Target::Here),
            _ => Err("give x and y together".to_owned()),
        }
    }
}

/// `touch`'s arguments, whichever its action: [`TouchCall::aims`] refuses what does not go with it.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TouchCall {
    pub action: TouchAction,
    pub seat: u64,
    finger: Option<u32>,
    x: Option<f64>,
    y: Option<f64>,
    fingers: Option<Vec<FingerArgument>>,
    pub output: Option<u64>,
    pub capture: Option<u64>,
    /// How long its answer waits at most for what it changes (`../watching.rs`).
    pub watch_ms: Option<u64>,
}

/// What a `touch` call does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchAction {
    #[default]
    Get,
    Down,
    Move,
    Up,
    Tap,
    Cancel,
}

/// One of the fingers that a `touch` call moves at once.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct FingerArgument {
    finger: u32,
    x: Option<f64>,
    y: Option<f64>,
}

/// A finger that a `touch` call acts with, and the place that it gives it; none for one lifted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerAim {
    pub finger: u32,
    pub at: Option<(f64, f64)>,
}

impl TouchCall {
    /// The fingers that it acts with, finger 0 unless it says otherwise, once what it gives goes with
    /// its action; the error says what is wrong, for the model to correct.
    pub fn aims(&self) -> Result<Vec<FingerAim>, String> {
        let one = self.finger.is_some() || self.x.is_some() || self.y.is_some();
        let on_an_image = self.output.is_some() || self.capture.is_some();
        match self.action {
            TouchAction::Get if one || on_an_image || self.fingers.is_some() => {
                return Err("get takes a seat alone".to_owned());
            }
            TouchAction::Get if self.watch_ms.is_some() => {
                return Err("get takes a seat alone".to_owned());
            }
            TouchAction::Cancel if one || on_an_image || self.fingers.is_some() => {
                return Err("cancel takes every finger away: name none".to_owned());
            }
            TouchAction::Get | TouchAction::Cancel => return Ok(Vec::new()),
            _ => {}
        }
        let named = match &self.fingers {
            Some(_) if one => {
                return Err("give one finger, or fingers, not both".to_owned());
            }
            Some(fingers) if fingers.is_empty() => {
                return Err("fingers names one at least".to_owned());
            }
            Some(fingers) => fingers.clone(),
            None => vec![FingerArgument {
                finger: self.finger.unwrap_or(0),
                x: self.x,
                y: self.y,
            }],
        };
        let is_lifted = self.action == TouchAction::Up;
        if is_lifted && on_an_image {
            return Err("up lifts a finger where it is: move it first".to_owned());
        }
        named
            .into_iter()
            .map(|FingerArgument { finger, x, y }| match (x, y) {
                (None, None) if is_lifted => Ok(FingerAim { finger, at: None }),
                (Some(x), Some(y)) if !is_lifted => Ok(FingerAim {
                    finger,
                    at: Some((x, y)),
                }),
                _ if is_lifted => Err("up lifts a finger where it is: move it first".to_owned()),
                _ => Err(format!("give finger {finger} an x and a y")),
            })
            .collect()
    }
}

/// A pointer button, by name.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl Button {
    /// Its code, as Linux's `input-event-codes.h` numbers it.
    pub fn code(self) -> u32 {
        match self {
            Button::Left => yuna_core::BUTTON_LEFT,
            Button::Right => yuna_core::BUTTON_RIGHT,
            Button::Middle => yuna_core::BUTTON_MIDDLE,
            Button::Back => yuna_core::BUTTON_BACK,
            Button::Forward => yuna_core::BUTTON_FORWARD,
        }
    }

    /// Its name, as the tools give it.
    pub fn name_of(code: u32) -> Option<&'static str> {
        [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::Back,
            Button::Forward,
        ]
        .into_iter()
        .find(|button| button.code() == code)
        .map(|button| match button {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
            Button::Back => "back",
            Button::Forward => "forward",
        })
    }
}

/// `keyboard`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum KeyboardCall {
    Get {
        seat: u64,
    },
    Press {
        seat: u64,
        key: String,
        watch_ms: Option<u64>,
    },
    Release {
        seat: u64,
        key: String,
        watch_ms: Option<u64>,
    },
    Tap {
        seat: u64,
        keys: String,
        watch_ms: Option<u64>,
    },
    Type {
        seat: u64,
        text: String,
        watch_ms: Option<u64>,
    },
    Preedit {
        seat: u64,
        text: String,
        watch_ms: Option<u64>,
    },
    Layout {
        seat: u64,
        layout: String,
        variant: Option<String>,
        options: Option<String>,
    },
}

/// `spawn`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpawnCall {
    Start {
        seat: u64,
        command: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        cwd: Option<String>,
        /// Whether it joins its seat's accessibility bus, with its session bus.
        #[serde(default)]
        accessibility: bool,
        /// The bound on its memory, in MiB; 0 for none.
        max_memory_mb: Option<u32>,
    },
    List {
        seat: u64,
    },
    Stop {
        seat: u64,
        program: u64,
        #[serde(default)]
        force: bool,
    },
    Log {
        seat: u64,
        program: u64,
        from: Option<u64>,
        max_bytes: Option<u64>,
    },
    Freeze {
        seat: u64,
        program: u64,
    },
    Thaw {
        seat: u64,
        program: u64,
    },
    Slow {
        seat: u64,
        program: u64,
        run_percent: u8,
    },
}

/// `rest`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestCall {
    pub seat: Option<u64>,
    pub wait_ms: Option<u64>,
}

/// `events`' arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsCall {
    pub seat: u64,
    pub after: Option<u64>,
    pub kinds: Option<Vec<Kind>>,
    #[serde(default)]
    pub wait_ms: u64,
}

/// `frames`' arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FramesCall {
    pub seat: u64,
    pub output: u64,
    pub after: Option<u64>,
}

/// `windows`' arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsCall {
    pub seat: u64,
    pub app_id: Option<String>,
    pub pid: Option<i32>,
    /// Whether each window also gives its surfaces' colours.
    #[serde(default)]
    pub colour: bool,
    #[serde(default)]
    pub wait_ms: u64,
    /// The page's cursor: only windows whose id is above it.
    pub after: Option<u64>,
    /// How many windows the page lists at most.
    pub limit: Option<usize>,
}

impl WindowsCall {
    /// Whether the call asks for a page: `after` or `limit` given.
    pub fn pages(&self) -> bool {
        self.after.is_some() || self.limit.is_some()
    }

    /// How many windows its reply lists at most: every one when it does not page.
    pub fn page_size(&self) -> usize {
        match (self.pages(), self.limit) {
            (false, _) => usize::MAX,
            (true, limit) => limit.unwrap_or(MAX_WINDOWS_PER_PAGE),
        }
    }
}

/// `accessibility`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessibilityCall {
    pub seat: u64,
    pub window: Option<u64>,
    pub pid: Option<i32>,
    pub name: Option<String>,
    pub role: Option<String>,
    #[serde(default)]
    pub states: Vec<String>,
    pub max_nodes: Option<u64>,
    #[serde(default)]
    pub wait_ms: u64,
}

/// `capture`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureCall {
    pub seat: u64,
    pub output: Option<u64>,
    pub window: Option<u64>,
    pub region: Option<RegionArgument>,
    #[serde(default)]
    pub size: SizeArgument,
    /// The most pixels on the image's longer side.
    pub max_size: Option<NonZeroU32>,
    /// Whether what shows at the pointer is in the image.
    #[serde(default)]
    pub cursor: bool,
    /// How long the picture must have been still.
    pub still_ms: Option<u64>,
    /// How long that is waited for at most.
    pub wait_ms: Option<u64>,
}

/// A capture's region, in whole logical units.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionArgument {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A capture's size, by name.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeArgument {
    #[default]
    Logical,
    Physical,
}

impl CaptureCall {
    /// What the call captures; refused for a window given with an output or a region.
    pub fn target(&self) -> Result<CaptureTarget, String> {
        match (self.window, self.output, self.region) {
            (Some(window), None, None) => Ok(CaptureTarget::Window(WindowId(window))),
            (Some(_), _, _) => Err("give a window, or an output and a region, not both".to_owned()),
            (None, output, region) => Ok(CaptureTarget::Output {
                output: output.map(OutputId),
                region: region.map(|r| LogicalRegion {
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                }),
            }),
        }
    }

    /// How long the picture must be still before it is captured, and how long that is waited for at
    /// most, [`DEFAULT_STILL_WAIT`](super::DEFAULT_STILL_WAIT) by default; none for a capture now.
    /// Refused for no time at all, a wait shorter than the stillness or past [`MAX_WAIT`], and a
    /// wait for nothing.
    pub fn stillness(&self) -> Result<Option<(Duration, Duration)>, String> {
        let wait = self.wait_ms.map(Duration::from_millis);
        let Some(still) = self.still_ms.map(Duration::from_millis) else {
            return match wait {
                None => Ok(None),
                Some(_) => Err("wait_ms is how long still_ms waits at most: give both".to_owned()),
            };
        };
        let wait = wait.unwrap_or(DEFAULT_STILL_WAIT.max(still));
        if still.is_zero() || still > wait || wait > MAX_WAIT {
            return Err(format!(
                "still_ms is from 1 to wait_ms, and wait_ms at most {}",
                MAX_WAIT.as_millis()
            ));
        }
        Ok(Some((still, wait)))
    }

    /// The image's size.
    pub fn size(&self) -> CaptureSize {
        match self.size {
            SizeArgument::Logical => CaptureSize::Logical,
            SizeArgument::Physical => CaptureSize::Physical,
        }
    }
}

/// `clipboard`'s arguments.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClipboardCall {
    Get {
        seat: u64,
        #[serde(default)]
        selection: SelectionArgument,
        mime: Option<String>,
        max_bytes: Option<u64>,
    },
    Set {
        seat: u64,
        #[serde(default)]
        selection: SelectionArgument,
        text: String,
    },
    Clear {
        seat: u64,
        #[serde(default)]
        selection: SelectionArgument,
    },
}

impl ClipboardCall {
    /// The seat it acts on.
    pub fn seat(&self) -> u64 {
        match self {
            ClipboardCall::Get { seat, .. }
            | ClipboardCall::Set { seat, .. }
            | ClipboardCall::Clear { seat, .. } => *seat,
        }
    }

    /// Which of the seat's selections it acts on.
    pub fn selection(&self) -> Selection {
        let (ClipboardCall::Get { selection, .. }
        | ClipboardCall::Set { selection, .. }
        | ClipboardCall::Clear { selection, .. }) = self;
        match selection {
            SelectionArgument::Clipboard => Selection::Clipboard,
            SelectionArgument::Primary => Selection::Primary,
        }
    }
}

/// One of a seat's selections, by name.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionArgument {
    #[default]
    Clipboard,
    Primary,
}

/// `max_bytes` of `clipboard get`, [`DEFAULT_CLIPBOARD_BYTES`] when left out; refused outside 1
/// to [`MAX_CLIPBOARD_BYTES`].
pub fn clipboard_bytes(max_bytes: Option<u64>) -> Result<usize, String> {
    match max_bytes {
        None => Ok(DEFAULT_CLIPBOARD_BYTES),
        Some(bytes) => usize::try_from(bytes)
            .ok()
            .filter(|bytes| (1..=MAX_CLIPBOARD_BYTES).contains(bytes))
            .ok_or_else(|| format!("max_bytes is from 1 to {MAX_CLIPBOARD_BYTES}")),
    }
}

/// The text type `clipboard get` reads when it names none: the first of [`TEXT_TYPES`] that
/// `mime_types` holds.
pub fn first_text_type(mime_types: &[String]) -> Option<String> {
    TEXT_TYPES
        .into_iter()
        .find(|text| mime_types.iter().any(|mime_type| mime_type == text))
        .map(str::to_owned)
}

/// `clock`'s arguments. `seat` names whose clock, for the front, which holds a Yuna for each
/// seat; a server's own seats share its one clock.
///
/// Read through [`ClockArguments`], not by its tag as the other tools' are: serde copies a tagged
/// enum's fields before it reads them, and an agent that steps a manual clock calls this at every
/// frame.
#[derive(Debug, Deserialize)]
#[serde(try_from = "ClockArguments")]
pub enum ClockCall {
    Now {
        seat: Option<u64>,
    },
    Advance {
        seat: Option<u64>,
        by_ns: Option<u64>,
        by_ms: Option<f64>,
    },
}

/// `clock`'s arguments, whatever its action.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClockArguments {
    action: ClockAction,
    seat: Option<u64>,
    by_ns: Option<u64>,
    by_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ClockAction {
    Now,
    Advance,
}

impl TryFrom<ClockArguments> for ClockCall {
    type Error = &'static str;

    fn try_from(arguments: ClockArguments) -> Result<ClockCall, &'static str> {
        let ClockArguments {
            action,
            seat,
            by_ns,
            by_ms,
        } = arguments;
        match action {
            ClockAction::Now if by_ns.is_some() || by_ms.is_some() => {
                Err("`by_ns` and `by_ms` are for `advance` alone")
            }
            ClockAction::Now => Ok(ClockCall::Now { seat }),
            ClockAction::Advance => Ok(ClockCall::Advance { seat, by_ns, by_ms }),
        }
    }
}

impl ClockCall {
    /// The seat it names, if any.
    pub fn seat(&self) -> Option<u64> {
        match self {
            ClockCall::Now { seat } | ClockCall::Advance { seat, .. } => *seat,
        }
    }
}

/// Reads a tool's arguments; the error says what is wrong, for the model to correct.
pub fn arguments<T: DeserializeOwned>(arguments: Map<String, Value>) -> Result<T, String> {
    serde_json::from_value(Value::Object(arguments))
        .map_err(|error| format!("invalid arguments: {error}"))
}

/// An advance's length from its arguments: exactly one of nanoseconds or milliseconds, more
/// than zero.
pub fn advance_length(by_ns: Option<u64>, by_ms: Option<f64>) -> Result<Duration, String> {
    match (by_ns, by_ms) {
        (Some(ns), None) if ns > 0 => Ok(Duration::from_nanos(ns)),
        (None, Some(ms)) if ms.is_finite() && ms > 0.0 => {
            Duration::try_from_secs_f64(ms / 1_000.0).map_err(|e| format!("by_ms: {e}"))
        }
        (Some(_), Some(_)) => Err("give by_ns or by_ms, not both".to_owned()),
        (None, None) => Err("advance needs by_ns or by_ms".to_owned()),
        _ => Err("an advance is longer than zero".to_owned()),
    }
}
