//! What a configuration says, once read: plain values, each at its default until the file sets it.

use std::collections::BTreeMap;
use std::time::Duration;

use yuna_types::{Scale, Tiling};

use crate::actions::Action;
use crate::keys::Key;

/// Every setting. [`Settings::default`] is Yuna's own configuration, which holds a terminal and a way
/// out.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The monitors that the file names, in its order, each name once.
    pub outputs: Vec<Output>,
    /// The workspaces that always exist, in the file's order, each name once,
    /// [`MAX_WORKSPACES`](crate::MAX_WORKSPACES) at most.
    pub workspaces: Vec<Workspace>,
    /// The keyboards.
    pub keyboard: Keyboard,
    /// The mice.
    pub mouse: Pointer,
    /// The touchpads.
    pub touchpad: Pointer,
    /// The cursor's theme.
    pub cursor: Cursor,
    /// How windows are laid out.
    pub layout: Layout,
    /// How what changes moves.
    pub animations: Animations,
    /// The variables of the programs that Yuna starts, over those that they would have.
    pub environment: BTreeMap<String, String>,
    /// The desktop's shell, started with the session and again when it falls.
    pub shell: Option<Program>,
    /// The one program that may take over a screen whose locker died.
    pub locker: Option<Program>,
    /// What starts once with the session, in the file's order.
    pub at_startup: Vec<Program>,
    /// The keys, each once.
    pub bindings: Vec<Binding>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            bindings: crate::binds::defaults(),
            ..Settings::without_keys()
        }
    }
}

impl Settings {
    /// The defaults, but for the keys, which are read from a text of their own.
    pub(crate) fn without_keys() -> Settings {
        Settings {
            outputs: Vec::new(),
            workspaces: Vec::new(),
            keyboard: Keyboard::default(),
            mouse: Pointer::default(),
            touchpad: Pointer::default(),
            cursor: Cursor::default(),
            layout: Layout::default(),
            animations: Animations::default(),
            // Java's AWT waits for a window manager that puts each window in a frame, as none does
            // here: without this its windows stay blank.
            environment: BTreeMap::from([(
                "_JAVA_AWT_WM_NONREPARENTING".to_owned(),
                "1".to_owned(),
            )]),
            shell: None,
            locker: None,
            at_startup: Vec::new(),
            bindings: Vec::new(),
        }
    }
}

/// A monitor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    /// The connector it is plugged in, `DP-2`.
    pub name: String,
    /// The monitor's own preferred mode when none.
    pub mode: Option<Mode>,
    /// Yuna's choice when none.
    pub scale: Option<Scale>,
    /// Its top-left corner, in logical pixels; to the right of the others when none.
    pub position: Option<(i32, i32)>,
    /// How far it is turned.
    pub turned: Turn,
    /// Left dark, as if unplugged.
    pub off: bool,
}

/// A monitor's mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    /// In physical pixels.
    pub width: u32,
    /// In physical pixels.
    pub height: u32,
    /// In Hz: the monitor's nearest is taken, its highest when none is given.
    pub rate: Option<f64>,
}

/// How far a monitor is turned, counter-clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs, reason = "each name says its turn")]
pub enum Turn {
    #[default]
    Upright,
    By90Degrees,
    By180Degrees,
    By270Degrees,
}

/// A workspace that always exists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Workspace {
    /// What it is called: a text, `1` among them, never a place in a list.
    pub name: String,
    /// The connector of the monitor it opens on; the first monitor when none.
    pub output: Option<String>,
}

/// The keyboards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    /// XKB's layouts, joined by commas; the machine's (`XKB_DEFAULT_LAYOUT`, else `us`) when none.
    pub layout: Option<String>,
    /// Their variants, joined by commas.
    pub variant: String,
    /// XKB's options, joined by commas.
    pub options: String,
    /// How long a key is held before it repeats.
    pub repeat_delay: Duration,
    /// How many times a second it then repeats; 0, never.
    pub repeat_rate: u32,
}

impl Default for Keyboard {
    fn default() -> Keyboard {
        Keyboard {
            layout: None,
            variant: String::new(),
            options: String::new(),
            repeat_delay: Duration::from_millis(600),
            repeat_rate: 25,
        }
    }
}

/// Mice, or touchpads.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pointer {
    /// The content follows the fingers.
    pub natural_scroll: bool,
    /// The device's own when none.
    pub acceleration: Option<Acceleration>,
    /// From −1, the slowest, to 1.
    pub speed: f64,
}

/// How a pointer's speed follows the hand's, as libinput names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acceleration {
    /// As far as the hand goes, whatever its speed.
    Flat,
    /// Farther when the hand is faster.
    Adaptive,
}

/// The cursor's theme.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cursor {
    /// The machine's, `XCURSOR_THEME`, when none.
    pub theme: Option<String>,
    /// In logical pixels; the machine's, `XCURSOR_SIZE`, when none.
    pub size: Option<u32>,
}

/// How windows are laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The tiling of a new workspace.
    pub tiling: Tiling,
    /// The space around windows.
    pub gaps: Gaps,
    /// A new column's width.
    pub default_column_width: Length,
    /// What `cycle-width` goes through, one at least.
    pub preset_column_widths: Vec<Length>,
    /// What `cycle-height` goes through, one at least.
    pub preset_window_heights: Vec<Length>,
    /// The line around each window.
    pub border: Border,
}

impl Default for Layout {
    fn default() -> Layout {
        let thirds = || {
            vec![
                Length::Share(1.0 / 3.0),
                Length::Share(0.5),
                Length::Share(2.0 / 3.0),
            ]
        };
        let mut widths = thirds();
        widths.push(Length::Share(1.0));
        Layout {
            tiling: Tiling::Dwindle,
            gaps: Gaps {
                inner: 16.0,
                outer: 16.0,
            },
            default_column_width: Length::Share(0.5),
            preset_column_widths: widths,
            preset_window_heights: thirds(),
            border: Border {
                width: 0.0,
                active: Colour([0x3a, 0x3a, 0x3a, 0xff]),
                inactive: Colour([0x1f, 0x1f, 0x1f, 0xff]),
            },
        }
    }
}

/// The space around windows, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gaps {
    /// Between two windows.
    pub inner: f64,
    /// Between a window and the screen's edge.
    pub outer: f64,
}

/// A width or a height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    /// A share of the screen's, above 0 and up to 1.
    Share(f64),
    /// In logical pixels.
    Pixels(f64),
}

/// The line around each window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// In logical pixels; 0 for none.
    pub width: f64,
    /// Around the window that has the focus.
    pub active: Colour,
    /// Around the others.
    pub inactive: Colour,
}

/// A colour of sRGB: red, green, blue and opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour(pub [u8; 4]);

/// How what changes moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animations {
    /// Everything changes at once.
    pub off: bool,
    /// Nothing crosses the screen, and fades stay.
    pub reduced_motion: bool,
    /// The view sliding along the columns.
    pub view_movement: Spring,
    /// A window going to its new place.
    pub window_movement: Spring,
    /// The slide from a workspace to another.
    pub workspace_switch: Spring,
    /// The special workspace, which fades in and out.
    pub special_fade: Fade,
}

impl Default for Animations {
    fn default() -> Animations {
        let spring = |stiffness| Spring {
            damping_ratio: 1.0,
            stiffness,
        };
        Animations {
            off: false,
            reduced_motion: false,
            view_movement: spring(800.0),
            window_movement: spring(800.0),
            workspace_switch: spring(1000.0),
            special_fade: Fade {
                duration: Duration::from_millis(200),
                curve: Curve::EaseOutCubic,
            },
        }
    }
}

/// A spring that something moves on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    /// 1 stops without a bounce; below, it bounces; above, it drags.
    pub damping_ratio: f64,
    /// The higher, the faster.
    pub stiffness: f64,
}

/// A fade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fade {
    /// How long it takes.
    pub duration: Duration,
    /// How it goes over that time.
    pub curve: Curve,
}

/// How a fade goes over its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs, reason = "CSS's names")]
pub enum Curve {
    Linear,
    EaseOutQuad,
    EaseOutCubic,
    EaseOutExpo,
}

/// A program and its arguments, started without a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Its path, or its name looked for in `PATH`.
    pub name: String,
    /// What it is given.
    pub arguments: Vec<String>,
}

/// A key and what it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    /// The key, with the modifiers held.
    pub key: Key,
    /// What it does.
    pub action: Action,
    /// Whether it does it again while it is held.
    pub repeats: bool,
    /// Whether it works on the lock screen.
    pub when_locked: bool,
    /// For how long after it acted it does nothing.
    pub cooldown: Duration,
}
