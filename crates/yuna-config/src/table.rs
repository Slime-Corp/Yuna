//! Everything that a file may set, but for the keys: the one list that the reader follows, that an
//! error's fix is found in, and that the reference page is written from.

use std::ops::RangeInclusive;
use std::time::Duration;

use uwui_kdl::{Entry, Fault, Node, Value};
use yuna_types::{Scale, Tiling};

use crate::actions::workspace_name;
use crate::reader::{Reader, named, quoted};
use crate::reference::Row;
use crate::settings::{
    Acceleration, Colour, Curve, Gaps, Length, Mode, Output, Settings, Spring, Turn, Workspace,
};

/// The most workspaces that a file names: more than anyone reaches with keys.
pub const MAX_WORKSPACES: usize = 100;

/// The most monitors that a file describes: more than a machine has.
pub const MAX_OUTPUTS: usize = 100;

/// The widest gap, in logical pixels: a small screen, 1280 by 720, still shows a window between two.
const MAX_GAP: f64 = 200.0;

/// The most widths, or heights, that a key goes through.
const MAX_PRESETS: usize = 16;

/// The longest that a spring may take from one end of the largest screen to the other: past it a
/// change would still move when the next one comes.
const LONGEST_SPRING: Duration = Duration::from_millis(1_500);

/// Something that a block sets in a `T`.
pub(crate) struct Setting<T: 'static> {
    pub name: &'static str,
    pub content: Content<T>,
    pub default: Default,
    /// What brings it, when it is known and not built.
    pub waits: Option<&'static str>,
    /// What it does, in a sentence or two.
    pub about: &'static str,
    /// A line that sets it, as a file writes it.
    pub example: &'static str,
}

/// What holds when a file does not set it.
#[derive(Clone, Copy)]
pub(crate) enum Default {
    /// This line, which a test reads and compares with the defaults of [`Settings`].
    Line(&'static str),
    /// In words, for what no line says.
    Words(&'static str),
}

/// How a setting is written, and what it changes.
pub(crate) enum Content<T: 'static> {
    /// Its name alone.
    Flag(fn(&mut T)),
    /// One of these words, by its place among them.
    Word(&'static [&'static str], fn(&mut T, usize)),
    /// A text, which may be refused.
    Text {
        form: &'static str,
        set: fn(&mut T, String) -> Result<(), Fault>,
    },
    /// A whole number.
    Whole {
        range: RangeInclusive<u32>,
        unit: &'static str,
        set: fn(&mut T, u32),
    },
    /// A number.
    Number {
        range: RangeInclusive<f64>,
        unit: &'static str,
        set: fn(&mut T, f64),
    },
    /// Settings of its own.
    Block(&'static [Setting<T>]),
    /// Anything else.
    Other {
        /// What is written, in words.
        form: &'static str,
        /// Whether it may be given several times.
        repeats: bool,
        /// Its own settings, for the reference page.
        inside: fn() -> Vec<Row>,
        read: Read<T>,
    },
}

/// Reads a node into a `T`, or says what is wrong at which byte.
type Read<T> = fn(&mut T, &mut Reader<'_>, &Node<'_, '_>) -> Result<(), (usize, Fault)>;

impl<T> Content<T> {
    pub(crate) fn repeats(&self) -> bool {
        matches!(self, Content::Other { repeats: true, .. })
    }

    /// What is written after the name, in words.
    pub(crate) fn form(&self) -> String {
        let unit = |unit: &str| match unit {
            "" => String::new(),
            unit => format!(" {unit}"),
        };
        match self {
            Content::Flag(_) => "nothing: its name turns it on".to_owned(),
            Content::Word(words, _) => {
                let words: Vec<String> = words.iter().map(|word| format!("{word:?}")).collect();
                words.join(" or ")
            }
            Content::Text { form, .. } | Content::Other { form, .. } => (*form).to_owned(),
            Content::Whole {
                range, unit: of, ..
            } => {
                let (least, most) = (range.start(), range.end());
                format!("a whole number{} from {least} to {most}", unit(of))
            }
            Content::Number {
                range, unit: of, ..
            } => {
                let (least, most) = (range.start(), range.end());
                format!("a number{} from {least} to {most}", unit(of))
            }
            Content::Block(_) => "a block".to_owned(),
        }
    }
}

impl<T> Setting<T> {
    /// Why `value` is refused, and what to write.
    pub(crate) fn expected(&self, value: &Value<'_, '_>) -> Fault {
        let fix = match (&self.content, value) {
            (Content::Word(words, _), Value::String(word)) => {
                crate::nearest::nearest(&word.text(), words.iter().copied())
                    .map(|meant| format!("write `{} {meant:?}`", self.name))
            }
            _ => None,
        };
        Fault::new(
            format!(
                "`{}` takes {}, not {}",
                self.name,
                self.content.form(),
                shown(value)
            ),
            fix.unwrap_or_else(|| format!("write `{}`", self.example)),
        )
    }
}

/// `value` as an error repeats it.
fn shown(value: &Value<'_, '_>) -> String {
    match value {
        Value::String(text) => quoted(&text.text()),
        other => {
            let mut text = other.to_string();
            if text.len() > 40 {
                // A number: ASCII alone.
                text.truncate(40);
                text.push('…');
            }
            text
        }
    }
}

const STAGE_6: Option<&str> = Some("Stage 6, with the effects");

/// The file itself.
#[rustfmt::skip]
pub(crate) const FILE: &[Setting<Settings>] = &[
    Setting {
        name: "output",
        content: Content::Other {
            form: "the connector's name, then a block",
            repeats: true,
            inside: || crate::reference::rows(OUTPUT),
            read: read_output,
        },
        default: Default::Words("each monitor's own mode, side by side"),
        waits: Some("M2.35"),
        about: "A monitor, by the connector it is plugged in, such as \"DP-2\". Once for each monitor.",
        example: "output \"DP-2\" { scale 1.5; }",
    },
    Setting {
        name: "workspace",
        content: Content::Other {
            form: "its name, then a block, which may be left out",
            repeats: true,
            inside: || crate::reference::rows(WORKSPACE),
            read: read_workspace,
        },
        default: Default::Words("no named workspace"),
        waits: None,
        about: "A workspace that always exists, by its name, a text: \"1\" is a name like another. The first of the file is \
                shown. Once for each, 100 at most.",
        example: "workspace \"1\" { open-on-output \"DP-2\"; }",
    },
    Setting {
        name: "input",
        content: Content::Block(INPUT),
        default: Default::Words("what its settings say"),
        waits: Some("M2.33"),
        about: "The keyboards, the mice and the touchpads.",
        example: "input { }",
    },
    Setting {
        name: "cursor",
        content: Content::Block(CURSOR),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "The cursor that programs only name, an arrow or a hand.",
        example: "cursor { size 24; }",
    },
    Setting {
        name: "layout",
        content: Content::Block(LAYOUT),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "How windows are laid out.",
        example: "layout { gaps 6; }",
    },
    Setting {
        name: "animations",
        content: Content::Block(ANIMATIONS),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "How what changes moves.",
        example: "animations { reduced-motion; }",
    },
    Setting {
        name: "environment",
        content: Content::Other {
            form: "a block of variables, each a name and a text",
            repeats: false,
            inside: Vec::new,
            read: read_environment,
        },
        default: Default::Line("environment { _JAVA_AWT_WM_NONREPARENTING \"1\"; }"),
        waits: Some("M2.32"),
        about: "Variables for the programs that Yuna starts, over those that they would have. The one that Java's windows \
                need to show is always given, unless this block gives it.",
        example: "environment { NIXOS_OZONE_WL \"1\"; }",
    },
    Setting {
        name: "shell",
        content: Content::Other {
            form: "a program, then its arguments, each a text",
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.shell = Some(read_program(reader, node, "shell")?);
                Ok(())
            },
        },
        default: Default::Words("none"),
        waits: Some("M2.32"),
        about: "The desktop's shell: started with the session, and again if it falls.",
        example: "shell \"amane\" \"run\"",
    },
    Setting {
        name: "locker",
        content: Content::Other {
            form: "a program, then its arguments, each a text",
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.locker = Some(read_program(reader, node, "locker")?);
                Ok(())
            },
        },
        default: Default::Words("none"),
        waits: Some("M2.38"),
        about: "What locks the session, and the only program that may take over a screen whose locker died.",
        example: "locker \"hyprlock\" \"--immediate-render\"",
    },
    Setting {
        name: "spawn-at-startup",
        content: Content::Other {
            form: "a program, then its arguments, each a text",
            repeats: true,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.at_startup.push(read_program(reader, node, "spawn-at-startup")?);
                Ok(())
            },
        },
        default: Default::Words("nothing"),
        waits: Some("M2.32"),
        about: "A program started once with the session. Once for each program.",
        example: "spawn-at-startup \"awww-daemon\"",
    },
    Setting {
        name: "binds",
        content: Content::Other {
            form: "a block of keys, each with an action",
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                crate::binds::read(settings, reader, node);
                Ok(())
            },
        },
        default: Default::Words("[Yuna's own keys](#without-a-binds-block)"),
        waits: Some("M2.33"),
        about: "The keys. This block takes the place of Yuna's own keys, whole.",
        example: "binds { Mod+Q { close-window; }; }",
    },
];

#[rustfmt::skip]
const OUTPUT: &[Setting<Output>] = &[
    Setting {
        name: "mode",
        content: Content::Text {
            form: "a text, \"WIDTHxHEIGHT@RATE\" or \"WIDTHxHEIGHT\", in pixels and Hz",
            set: |output, text| {
                output.mode = Some(read_mode(&text).ok_or_else(|| Fault::new(
                    format!("{} is no mode", quoted(&text)),
                    "write `mode \"1920x1080@60\"`",
                ))?);
                Ok(())
            },
        },
        default: Default::Words("the mode that the monitor prefers"),
        waits: None,
        about: "Its size and its rate. The monitor's nearest rate is taken.",
        example: "mode \"3840x2160@240\"",
    },
    Setting {
        name: "scale",
        // The range is that of `Scale`, so that each number in it is one.
        content: Content::Number { range: 0.25..=8.0, unit: "", set: |output, scale| output.scale = Scale::nearest(scale) },
        default: Default::Words("chosen from the monitor's size"),
        waits: None,
        about: "How many of its pixels one logical pixel spans, taken at the nearest 120th.",
        example: "scale 1.5",
    },
    Setting {
        name: "position",
        content: Content::Other {
            form: "`x=` and `y=`, whole numbers of logical pixels",
            repeats: false,
            inside: Vec::new,
            read: read_position,
        },
        default: Default::Words("to the right of the others"),
        waits: None,
        about: "Where its top-left corner is among the monitors.",
        example: "position x=2560 y=0",
    },
    Setting {
        name: "transform",
        content: Content::Word(&["normal", "90", "180", "270"], |output, index| {
            output.turned = [Turn::Upright, Turn::By90Degrees, Turn::By180Degrees, Turn::By270Degrees][index];
        }),
        default: Default::Words("not turned"),
        waits: Some("M2.36"),
        about: "Turned by this many degrees, counter-clockwise.",
        example: "transform \"90\"",
    },
    Setting {
        name: "off",
        content: Content::Flag(|output| output.off = true),
        default: Default::Words("lit"),
        waits: None,
        about: "Left dark, as if it were unplugged.",
        example: "off",
    },
];

#[rustfmt::skip]
const WORKSPACE: &[Setting<Workspace>] = &[
    Setting {
        name: "open-on-output",
        content: Content::Text {
            form: "a connector's name",
            set: |workspace, name| {
                workspace.output = Some(connector(&name)?);
                Ok(())
            },
        },
        default: Default::Words("the first monitor"),
        waits: None,
        about: "The monitor it opens on. While that one is unplugged, the workspace is on another.",
        example: "open-on-output \"DP-2\"",
    },
];

#[rustfmt::skip]
const INPUT: &[Setting<Settings>] = &[
    Setting {
        name: "keyboard",
        content: Content::Block(KEYBOARD),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "Every keyboard.",
        example: "keyboard { repeat-rate 25; }",
    },
    Setting {
        name: "mouse",
        content: Content::Block(&[
            Setting {
                name: "accel-profile",
                content: Content::Word(ACCELERATIONS, |settings, index| settings.mouse.acceleration = Some(acceleration(index))),
                default: Default::Words("the mouse's own"),
                waits: None,
                about: ACCELERATION,
                example: "accel-profile \"flat\"",
            },
            Setting {
                name: "accel-speed",
                content: Content::Number { range: -1.0..=1.0, unit: "", set: |settings, speed| settings.mouse.speed = speed },
                default: Default::Line("accel-speed 0"),
                waits: None,
                about: "How fast the pointer goes: -1 is the slowest.",
                example: "accel-speed 0.2",
            },
            Setting {
                name: "natural-scroll",
                content: Content::Flag(|settings| settings.mouse.natural_scroll = true),
                default: Default::Words("off"),
                waits: None,
                about: "What is shown follows the wheel, rather than the other way.",
                example: "natural-scroll",
            },
        ]),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "Every mouse.",
        example: "mouse { accel-profile \"flat\"; }",
    },
    Setting {
        name: "touchpad",
        content: Content::Block(&[
            Setting {
                name: "accel-profile",
                content: Content::Word(ACCELERATIONS, |settings, index| settings.touchpad.acceleration = Some(acceleration(index))),
                default: Default::Words("the touchpad's own"),
                waits: None,
                about: ACCELERATION,
                example: "accel-profile \"adaptive\"",
            },
            Setting {
                name: "accel-speed",
                content: Content::Number { range: -1.0..=1.0, unit: "", set: |settings, speed| settings.touchpad.speed = speed },
                default: Default::Line("accel-speed 0"),
                waits: None,
                about: "How fast the pointer goes: -1 is the slowest.",
                example: "accel-speed 0.2",
            },
            Setting {
                name: "natural-scroll",
                content: Content::Flag(|settings| settings.touchpad.natural_scroll = true),
                default: Default::Words("off"),
                waits: None,
                about: "What is shown follows the fingers, rather than the other way.",
                example: "natural-scroll",
            },
        ]),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "Every touchpad.",
        example: "touchpad { natural-scroll; }",
    },
];

const ACCELERATIONS: &[&str] = &["flat", "adaptive"];

const ACCELERATION: &str = "With \"flat\" the pointer goes as far as the hand, whatever its speed; with \"adaptive\", \
                            farther when the hand is faster.";

fn acceleration(index: usize) -> Acceleration {
    [Acceleration::Flat, Acceleration::Adaptive][index]
}

#[rustfmt::skip]
const KEYBOARD: &[Setting<Settings>] = &[
    Setting {
        name: "xkb",
        content: Content::Block(&[
            Setting {
                name: "layout",
                content: Content::Text {
                    form: "a text, one layout or several joined by commas",
                    set: |settings, names| {
                        settings.keyboard.layout = Some(xkb_names(&names, "layout \"us\"", false)?);
                        Ok(())
                    },
                },
                default: Default::Words("the machine's, `XKB_DEFAULT_LAYOUT`, else \"us\""),
                waits: None,
                about: "XKB's name of the layout. `switch-keyboard-layout` goes through several.",
                example: "layout \"ca,us\"",
            },
            Setting {
                name: "variant",
                content: Content::Text {
                    form: "a text, one variant for each layout, joined by commas",
                    set: |settings, names| {
                        settings.keyboard.variant = xkb_names(&names, "variant \"dvorak\"", false)?;
                        Ok(())
                    },
                },
                default: Default::Words("each layout's own"),
                waits: None,
                about: "XKB's name of a layout's variant.",
                example: "variant \"multix\"",
            },
            Setting {
                name: "options",
                content: Content::Text {
                    form: "a text, XKB's options joined by commas",
                    set: |settings, names| {
                        settings.keyboard.options = xkb_names(&names, "options \"ctrl:nocaps\"", true)?;
                        Ok(())
                    },
                },
                default: Default::Words("none"),
                waits: None,
                about: "What XKB changes in every layout, such as Caps Lock made a Ctrl.",
                example: "options \"ctrl:nocaps\"",
            },
        ]),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "What the keys type, by XKB's names.",
        example: "xkb { layout \"us\"; }",
    },
    Setting {
        name: "repeat-delay",
        content: Content::Whole {
            range: 1..=10_000,
            unit: "of milliseconds",
            set: |settings, delay| settings.keyboard.repeat_delay = Duration::from_millis(delay.into()),
        },
        default: Default::Line("repeat-delay 600"),
        waits: None,
        about: "How long a key is held before it repeats.",
        example: "repeat-delay 300",
    },
    Setting {
        name: "repeat-rate",
        content: Content::Whole { range: 0..=200, unit: "", set: |settings, rate| settings.keyboard.repeat_rate = rate },
        default: Default::Line("repeat-rate 25"),
        waits: None,
        about: "How many times a second a held key repeats; 0, never.",
        example: "repeat-rate 40",
    },
];

#[rustfmt::skip]
const CURSOR: &[Setting<Settings>] = &[
    Setting {
        name: "theme",
        content: Content::Text {
            form: "a text, the theme's folder",
            set: |settings, name| {
                // A folder's name, looked for in the folders of themes: never a path out of them.
                if name.is_empty() || name.len() > 255 || name.starts_with('.') || name.contains(['/', '\0']) {
                    return Err(Fault::new(
                        format!("{} is no theme's name", quoted(&name)),
                        "write the name of the theme's folder, such as `theme \"Adwaita\"`",
                    ));
                }
                settings.cursor.theme = Some(name);
                Ok(())
            },
        },
        default: Default::Words("the machine's, `XCURSOR_THEME`, else \"default\""),
        waits: None,
        about: "The theme that draws the cursors. Without it on the machine, Yuna's own arrow shows.",
        example: "theme \"phinger-cursors-dark\"",
    },
    Setting {
        name: "size",
        content: Content::Whole { range: 1..=512, unit: "of logical pixels", set: |settings, size| settings.cursor.size = Some(size) },
        default: Default::Words("the machine's, `XCURSOR_SIZE`, else 24"),
        waits: None,
        about: "The cursor's size: the theme's nearest is drawn.",
        example: "size 32",
    },
];

#[rustfmt::skip]
const LAYOUT: &[Setting<Settings>] = &[
    Setting {
        name: "tiling",
        content: Content::Word(&["scrolling", "dwindle"], |settings, index| {
            settings.layout.tiling = [Tiling::Scrolling, Tiling::Dwindle][index];
        }),
        default: Default::Line("tiling \"dwindle\""),
        waits: None,
        about: "How a new workspace lays its windows out: \"scrolling\" puts them in columns side by side, on a strip that \
                scrolls; with \"dwindle\" each new one splits the space of the window that has the focus.",
        example: "tiling \"scrolling\"",
    },
    Setting {
        name: "gaps",
        content: Content::Other {
            form: "a number of logical pixels from 0 to 200, or `inner=` and `outer=`",
            repeats: false,
            inside: Vec::new,
            read: read_gaps,
        },
        default: Default::Line("gaps 16"),
        waits: None,
        about: "The space between two windows, `inner`, and at the screen's edges, `outer`; one number for both. An `outer` \
                of its own waits for M2.42: `inner` is taken for both until then.",
        example: "gaps inner=6 outer=12",
    },
    Setting {
        name: "default-column-width",
        content: Content::Other {
            form: LENGTH,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.layout.default_column_width = read_length(reader, node, "default-column-width")?;
                Ok(())
            },
        },
        default: Default::Line("default-column-width { proportion 0.5; }"),
        waits: None,
        about: "A new column's width. A column alone fills the screen.",
        example: "default-column-width { fixed 1200; }",
    },
    Setting {
        name: "preset-column-widths",
        content: Content::Other {
            form: LENGTHS,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.layout.preset_column_widths = read_lengths(reader, node, "preset-column-widths")?;
                Ok(())
            },
        },
        default: Default::Words("a third, a half, two thirds, the whole"),
        waits: Some("M2.33"),
        about: "What `cycle-width` goes through.",
        example: "preset-column-widths { proportion 0.5; proportion 1; }",
    },
    Setting {
        name: "preset-window-heights",
        content: Content::Other {
            form: LENGTHS,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.layout.preset_window_heights = read_lengths(reader, node, "preset-window-heights")?;
                Ok(())
            },
        },
        default: Default::Words("a third, a half, two thirds"),
        waits: Some("M2.42"),
        about: "What `cycle-height` goes through.",
        example: "preset-window-heights { proportion 0.5; proportion 1; }",
    },
    Setting {
        name: "border",
        content: Content::Block(&[
            Setting {
                name: "width",
                content: Content::Number { range: 0.0..=100.0, unit: "of logical pixels", set: |settings, width| settings.layout.border.width = width },
                default: Default::Line("width 0"),
                waits: None,
                about: "How thick it is; 0 for none.",
                example: "width 2",
            },
            Setting {
                name: "active-color",
                content: Content::Text {
                    form: COLOUR,
                    set: |settings, text| {
                        settings.layout.border.active = colour(&text)?;
                        Ok(())
                    },
                },
                default: Default::Line("active-color \"#3a3a3a\""),
                waits: None,
                about: "Around the window that has the focus.",
                example: "active-color \"#7aa2f7\"",
            },
            Setting {
                name: "inactive-color",
                content: Content::Text {
                    form: COLOUR,
                    set: |settings, text| {
                        settings.layout.border.inactive = colour(&text)?;
                        Ok(())
                    },
                },
                default: Default::Line("inactive-color \"#1f1f1f\""),
                waits: None,
                about: "Around the others.",
                example: "inactive-color \"#1f1f1f80\"",
            },
        ]),
        default: Default::Words("what its settings say"),
        waits: STAGE_6,
        about: "The line around each window.",
        example: "border { width 2; }",
    },
];

const COLOUR: &str = "a text, \"#rrggbb\", or \"#rrggbbaa\" with its opacity";
const LENGTH: &str = "a block that holds `proportion`, a share of the screen from 0.05 to 1, or `fixed`, a number of logical \
                      pixels from 100 to 100000";
const LENGTHS: &str = "a block of `proportion`, shares of the screen from 0.05 to 1, and `fixed`, numbers of logical pixels \
                       from 100 to 100000, 16 at most";
const SPRING: &str = "a block that holds `spring damping-ratio= stiffness=`";

#[rustfmt::skip]
const ANIMATIONS: &[Setting<Settings>] = &[
    Setting {
        name: "off",
        content: Content::Flag(|settings| settings.animations.off = true),
        default: Default::Words("animated"),
        waits: None,
        about: "Everything changes at once.",
        example: "off",
    },
    Setting {
        name: "reduced-motion",
        content: Content::Flag(|settings| settings.animations.reduced_motion = true),
        default: Default::Words("whole motion"),
        waits: None,
        about: "Nothing crosses the screen, and fades stay.",
        example: "reduced-motion",
    },
    Setting {
        name: "view-movement",
        content: Content::Other {
            form: SPRING,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.animations.view_movement = read_spring(reader, node, "view-movement")?;
                Ok(())
            },
        },
        default: Default::Line("view-movement { spring damping-ratio=1 stiffness=800; }"),
        waits: None,
        about: "The view that slides along the columns. A damping ratio of 1, from 0.05 to 20, stops without a bounce, and a \
                lower one bounces; a higher stiffness, from 1 to 100000, is faster. A spring that would take more than 1.5 s \
                to cross the largest screen is an error.",
        example: "view-movement { spring damping-ratio=0.8 stiffness=600; }",
    },
    Setting {
        name: "window-movement",
        content: Content::Other {
            form: SPRING,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.animations.window_movement = read_spring(reader, node, "window-movement")?;
                Ok(())
            },
        },
        default: Default::Line("window-movement { spring damping-ratio=1 stiffness=800; }"),
        waits: None,
        about: "A window that goes to its new place, as `view-movement` is written.",
        example: "window-movement { spring damping-ratio=0.8 stiffness=600; }",
    },
    Setting {
        name: "workspace-switch",
        content: Content::Other {
            form: SPRING,
            repeats: false,
            inside: Vec::new,
            read: |settings, reader, node| {
                settings.animations.workspace_switch = read_spring(reader, node, "workspace-switch")?;
                Ok(())
            },
        },
        default: Default::Line("workspace-switch { spring damping-ratio=1 stiffness=1000; }"),
        waits: None,
        about: "The slide from a workspace to another, as `view-movement` is written.",
        example: "workspace-switch { spring damping-ratio=1 stiffness=1200; }",
    },
    Setting {
        name: "special-fade",
        content: Content::Block(&[
            Setting {
                name: "duration-ms",
                content: Content::Whole {
                    range: 1..=1_500,
                    unit: "of milliseconds",
                    set: |settings, duration| settings.animations.special_fade.duration = Duration::from_millis(duration.into()),
                },
                default: Default::Line("duration-ms 200"),
                waits: None,
                about: "How long it takes; half of it with `reduced-motion`.",
                example: "duration-ms 150",
            },
            Setting {
                name: "curve",
                content: Content::Word(&["linear", "ease-out-quad", "ease-out-cubic", "ease-out-expo"], |settings, index| {
                    settings.animations.special_fade.curve =
                        [Curve::Linear, Curve::EaseOutQuad, Curve::EaseOutCubic, Curve::EaseOutExpo][index];
                }),
                default: Default::Line("curve \"ease-out-cubic\""),
                waits: None,
                about: "How it goes over that time, by CSS's names.",
                example: "curve \"linear\"",
            },
        ]),
        default: Default::Words("what its settings say"),
        waits: None,
        about: "A special workspace that comes and goes.",
        example: "special-fade { duration-ms 150; }",
    },
];

/// The name that `node`, a monitor's or a workspace's, starts with, and where it is.
fn read_name(
    node: &Node<'_, '_>,
    kind: &str,
    check: fn(&str) -> Result<String, Fault>,
) -> Result<(usize, String), (usize, Fault)> {
    let example = format!("write `{kind} \"name\" {{`");
    let mut arguments = node.arguments();
    let Some(first) = arguments.next() else {
        return Err((
            node.span().start,
            Fault::new(format!("`{kind}` lacks its name"), example),
        ));
    };
    if let Some(surplus) = arguments.next() {
        return Err((
            surplus.span().start,
            Fault::new(format!("`{kind}` takes one name"), example),
        ));
    }
    let offset = first.span().start;
    match first.value() {
        Value::String(name) => check(&name.text())
            .map(|name| (offset, name))
            .map_err(|fault| (offset, fault)),
        other => Err((
            offset,
            Fault::new(
                format!("`{kind}` is named by a text, not {}", shown(&other)),
                format!("write `{kind} \"{}\"`", shown(&other)),
            ),
        )),
    }
}

/// A connector's name, or that of a virtual output.
fn connector(name: &str) -> Result<String, Fault> {
    let named = (1..=64).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_graphic());
    if named {
        Ok(name.to_owned())
    } else {
        Err(Fault::new(
            format!("{} is no connector", quoted(name)),
            "write a connector's name, such as \"DP-2\"",
        ))
    }
}

/// Why the name at `offset` is refused: it is taken.
fn taken(kind: &str, name: &str, offset: usize) -> (usize, Fault) {
    (
        offset,
        Fault::new(
            format!("a {kind} named {} is given above", quoted(name)),
            "keep one of them",
        ),
    )
}

fn read_output(
    settings: &mut Settings,
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
) -> Result<(), (usize, Fault)> {
    let (offset, name) = read_name(node, "output", connector)?;
    reader.no_properties(node, "output", &[]);
    if settings.outputs.iter().any(|output| output.name == name) {
        return Err(taken("monitor", &name, offset));
    }
    if settings.outputs.len() == MAX_OUTPUTS {
        return Err((
            offset,
            Fault::new(
                format!("a file describes {MAX_OUTPUTS} monitors at most"),
                "take this one out",
            ),
        ));
    }
    let mut output = Output {
        name,
        ..Output::default()
    };
    reader.block(node.children(), OUTPUT, "output", &mut output);
    settings.outputs.push(output);
    Ok(())
}

fn read_workspace(
    settings: &mut Settings,
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
) -> Result<(), (usize, Fault)> {
    let (offset, name) = read_name(node, "workspace", workspace_name)?;
    reader.no_properties(node, "workspace", &[]);
    if settings.workspaces.iter().any(|known| known.name == name) {
        return Err(taken("workspace", &name, offset));
    }
    if settings.workspaces.len() == MAX_WORKSPACES {
        return Err((
            offset,
            Fault::new(
                format!("a file names {MAX_WORKSPACES} workspaces at most"),
                "take this one out",
            ),
        ));
    }
    let mut workspace = Workspace { name, output: None };
    reader.block(node.children(), WORKSPACE, "workspace", &mut workspace);
    settings.workspaces.push(workspace);
    Ok(())
}

/// `3840x2160@240`, or `3840x2160`.
fn read_mode(text: &str) -> Option<Mode> {
    let (size, rate) = match text.split_once('@') {
        Some((size, rate)) => (size, Some(rate)),
        None => (text, None),
    };
    let side = |digits: &str| {
        let digits = Some(digits).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()));
        digits?
            .parse()
            .ok()
            .filter(|side| (1..=65_535).contains(side))
    };
    let (width, height) = size.split_once('x')?;
    let rate = match rate {
        Some(rate) => {
            let plain = rate
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.');
            let rate = plain.then_some(rate)?.parse::<f64>().ok()?;
            Some(Some(rate).filter(|rate| (1.0..=1000.0).contains(rate))?)
        }
        None => None,
    };
    Some(Mode {
        width: side(width)?,
        height: side(height)?,
        rate,
    })
}

/// `rrggbb` or `rrggbbaa` after a `#`.
fn colour(text: &str) -> Result<Colour, Fault> {
    let read = || {
        let digits = text.strip_prefix('#')?;
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let number = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(Colour((number << 8 | 0xff).to_be_bytes())),
            8 => Some(Colour(number.to_be_bytes())),
            _ => None,
        }
    };
    read().ok_or_else(|| {
        Fault::new(
            format!("{} is no colour", quoted(text)),
            "write \"#rrggbb\", such as \"#3a3a3a\"",
        )
    })
}

/// The names of XKB's layouts, variants or options, joined by commas.
fn xkb_names(names: &str, example: &str, options: bool) -> Result<String, Fault> {
    let known = |character: char| {
        character.is_ascii_alphanumeric()
            || matches!(character, '_' | '-' | ',')
            || (options && character == ':')
    };
    // An empty variant is a layout's own, no option is none, and an empty layout is no layout.
    let whole = !example.starts_with("layout") || names.split(',').all(|name| !name.is_empty());
    if names.len() <= 256 && names.chars().all(known) && whole {
        Ok(names.to_owned())
    } else {
        Err(Fault::new(
            format!("{} holds what no name of XKB does", quoted(names)),
            format!("write XKB's names joined by commas, such as `{example}`"),
        ))
    }
}

fn read_position(
    output: &mut Output,
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
) -> Result<(), (usize, Fault)> {
    const EXAMPLE: &str = "write `position x=0 y=0`, from -100000 to 100000";
    reader.no_children(node, "position");
    let [x, y] = reader.properties(node, "position", ["x", "y"]);
    if let Some(surplus) = node.arguments().next() {
        let fault = Fault::new("`position` takes `x=` and `y=`", EXAMPLE);
        return Err((surplus.span().start, fault));
    }
    let coordinate = |entry: Option<Entry<'_, '_>>, name: &str| {
        let Some(entry) = entry else {
            let fault = Fault::new(format!("`position` lacks `{name}`"), EXAMPLE);
            return Err((node.span().start, fault));
        };
        let value = entry.value();
        let whole = match &value {
            Value::Number(number) => number.to_i64(),
            _ => None,
        };
        whole
            .and_then(|whole| i32::try_from(whole).ok())
            .filter(|whole| (-100_000..=100_000).contains(whole))
            .ok_or_else(|| {
                let what = format!("`{name}` takes a whole number, not {}", shown(&value));
                (entry.span().start, Fault::new(what, EXAMPLE))
            })
    };
    output.position = Some((coordinate(x, "x")?, coordinate(y, "y")?));
    Ok(())
}

fn read_environment(
    settings: &mut Settings,
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
) -> Result<(), (usize, Fault)> {
    reader.no_entries(node, "environment");
    let mut given = std::collections::BTreeSet::new();
    for variable in node.children() {
        let start = variable.span().start;
        let name = variable.name().text();
        reader.no_annotation(&variable);
        reader.no_children(&variable, &named(&name));
        reader.no_properties(&variable, &named(&name), &[]);
        if name.is_empty() || name.len() > 256 || name.contains(['=', '\0']) {
            let what = format!("{} is no variable's name", quoted(&name));
            reader.error(
                start,
                Fault::new(what, "write a name such as `NIXOS_OZONE_WL`"),
            );
            continue;
        }
        let mut arguments = variable.arguments();
        let value = match (
            arguments.next().map(|first| first.value()),
            arguments.next(),
        ) {
            (Some(Value::String(value)), None) if !value.text().contains('\0') => value.text(),
            _ => {
                reader.error(
                    start,
                    Fault::new(
                        format!("the variable {} takes one text", quoted(&name)),
                        "write its value between quotes: `NIXOS_OZONE_WL \"1\"`",
                    ),
                );
                continue;
            }
        };
        if !given.insert(name.clone()) {
            let what = format!("the variable {} is given above", quoted(&name));
            reader.error(start, Fault::new(what, "keep one of them"));
            continue;
        }
        settings
            .environment
            .insert(name.into_owned(), value.into_owned());
    }
    Ok(())
}

fn read_program(
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
    name: &str,
) -> Result<crate::settings::Program, (usize, Fault)> {
    reader.no_children(node, name);
    reader.no_properties(node, name, &[]);
    reader.program(node, name)
}

fn read_gaps(
    settings: &mut Settings,
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
) -> Result<(), (usize, Fault)> {
    const EXAMPLE: &str = "write `gaps 6`, or `gaps inner=6 outer=12`, from 0 to 200";
    reader.no_children(node, "gaps");
    let [inner, outer] = reader.properties(node, "gaps", ["inner", "outer"]);
    let pixels = |entry: &Entry<'_, '_>| {
        let value = entry.value();
        let number = match &value {
            Value::Number(number) => Some(number.to_f64()),
            _ => None,
        };
        number
            .filter(|number| (0.0..=MAX_GAP).contains(number))
            .ok_or_else(|| {
                let what = format!(
                    "`gaps` takes numbers of logical pixels, not {}",
                    shown(&value)
                );
                (entry.span().start, Fault::new(what, EXAMPLE))
            })
    };
    let mut arguments = node.arguments();
    let start = node.span().start;
    let gaps = match (arguments.next(), arguments.next(), inner, outer) {
        (Some(both), None, None, None) => {
            let both = pixels(&both)?;
            Gaps {
                inner: both,
                outer: both,
            }
        }
        (None, _, Some(inner), Some(outer)) => {
            let place = outer.span().start;
            let gaps = Gaps {
                inner: pixels(&inner)?,
                outer: pixels(&outer)?,
            };
            if gaps.inner != gaps.outer {
                reader.waits(place, "gaps", "outer", "M2.42");
            }
            gaps
        }
        _ => {
            let what = "`gaps` takes one number, or `inner=` and `outer=`";
            return Err((start, Fault::new(what, EXAMPLE)));
        }
    };
    settings.layout.gaps = gaps;
    Ok(())
}

/// One `proportion` or `fixed`.
fn length(reader: &mut Reader<'_>, node: &Node<'_, '_>) -> Result<Length, (usize, Fault)> {
    const EXAMPLE: &str = "write `proportion 0.5`, or `fixed 1200`";
    let name = node.name().text();
    let start = node.span().start;
    let (range, length): (_, fn(f64) -> Length) = match name.as_ref() {
        "proportion" => (0.05..=1.0, Length::Share),
        "fixed" => (100.0..=100_000.0, Length::Pixels),
        _ => {
            let what = format!("{} is no width nor height", quoted(&name));
            return Err((start, Fault::new(what, EXAMPLE)));
        }
    };
    reader.no_annotation(node);
    reader.no_children(node, &name);
    reader.no_properties(node, &name, &[]);
    let mut arguments = node.arguments();
    match (
        arguments.next().map(|first| first.value()),
        arguments.next(),
    ) {
        (Some(Value::Number(number)), None) if range.contains(&number.to_f64()) => {
            Ok(length(number.to_f64()))
        }
        _ => {
            let what = format!(
                "`{name}` takes one number from {} to {}",
                range.start(),
                range.end()
            );
            Err((start, Fault::new(what, EXAMPLE)))
        }
    }
}

fn read_length(
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
    name: &str,
) -> Result<Length, (usize, Fault)> {
    reader.no_entries(node, name);
    let mut children = node.children();
    match (children.next(), children.next()) {
        (Some(only), None) => length(reader, &only),
        _ => Err((
            node.span().start,
            Fault::new(
                format!("`{name}` takes one width"),
                format!("write `{name} {{ proportion 0.5; }}`"),
            ),
        )),
    }
}

/// The lengths that hold, one at least; the others are noted.
fn read_lengths(
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
    name: &str,
) -> Result<Vec<Length>, (usize, Fault)> {
    reader.no_entries(node, name);
    let start = node.span().start;
    let example = || format!("write `{name} {{ proportion 0.5; proportion 1; }}`");
    let mut lengths = Vec::new();
    for child in node.children() {
        if lengths.len() == MAX_PRESETS {
            let what = format!("`{name}` takes {MAX_PRESETS} at most");
            reader.error(child.span().start, Fault::new(what, "take out the rest"));
            break;
        }
        match length(reader, &child) {
            Ok(length) => lengths.push(length),
            Err((offset, fault)) => reader.error(offset, fault),
        }
    }
    if lengths.is_empty() {
        let what = format!("`{name}` holds none: the defaults stay");
        return Err((start, Fault::new(what, example())));
    }
    Ok(lengths)
}

fn read_spring(
    reader: &mut Reader<'_>,
    node: &Node<'_, '_>,
    name: &str,
) -> Result<Spring, (usize, Fault)> {
    let example = || format!("write `{name} {{ spring damping-ratio=1 stiffness=800; }}`");
    let start = node.span().start;
    reader.no_entries(node, name);
    let mut children = node.children();
    let spring = match (children.next(), children.next()) {
        (Some(only), None) if only.name().text() == "spring" => only,
        _ => {
            let what = format!("`{name}` takes one `spring`");
            return Err((start, Fault::new(what, example())));
        }
    };
    let start = spring.span().start;
    reader.no_annotation(&spring);
    reader.no_children(&spring, "spring");
    if let Some(surplus) = spring.arguments().next() {
        let what = "`spring` takes `damping-ratio=` and `stiffness=`";
        return Err((surplus.span().start, Fault::new(what, example())));
    }
    let [damping_ratio, stiffness] =
        reader.properties(&spring, "spring", ["damping-ratio", "stiffness"]);
    let number = |entry: Option<Entry<'_, '_>>, name: &str, range: RangeInclusive<f64>| {
        let what = format!(
            "`{name}` takes a number from {} to {}",
            range.start(),
            range.end()
        );
        let offset = entry.map_or(start, |entry| entry.span().start);
        match entry.map(|entry| entry.value()) {
            Some(Value::Number(number)) if range.contains(&number.to_f64()) => Ok(number.to_f64()),
            _ => Err((offset, Fault::new(what, example()))),
        }
    };
    let spring = Spring {
        damping_ratio: number(damping_ratio, "damping-ratio", 0.05..=20.0)?,
        stiffness: number(stiffness, "stiffness", 1.0..=100_000.0)?,
    };
    let takes = (reader.rest_time)(spring);
    if takes > LONGEST_SPRING {
        let what = format!(
            "this spring takes {:.1} s to cross the largest screen, more than {:.1} s",
            takes.as_secs_f64(),
            LONGEST_SPRING.as_secs_f64()
        );
        let fix = "raise its stiffness, or bring its damping ratio nearer to 1";
        return Err((start, Fault::new(what, fix)));
    }
    Ok(spring)
}
