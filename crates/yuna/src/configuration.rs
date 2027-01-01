//! The configuration file: finds it, reads it once as Yuna starts, keeps a copy of the last one that
//! could be read, and turns its settings into the layout's, the motion's and the cursor's
//! ([the rules](../../../docs/rules/configuration.md)). `yuna-config` gives the text its meaning.
//!
//! **No file leaves its user without a session.** One that is missing, that cannot be opened, or whose
//! text is not KDL gives way to the copy, else to Yuna's own defaults. What is wrong goes to the log and
//! to the socket's `configuration`.
//!
//! The file is only read. The copy is replaced whole, by a rename, and only when it would change. The
//! user's own file alone has one: a file named on the command line never takes its place.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use yuna_config::{Length, Reading, Settings, Severity, Spring};
use yuna_core::{Compositor, MonitorMode, MonitorSettings, OWNER_SEAT};
use yuna_cursor::Theme;
use yuna_ipc::{Caller, Command};
use yuna_layout::ColumnWidth;
use yuna_motion::{CurveParams, Easing, SpringParams};
use yuna_socket::{Configuration, ConfigurationMessage, ConfigurationSource};

/// The file's name in `yuna`, in the folder of the user's configuration.
const FILE_NAME: &str = "config.kdl";
/// The folder of the copies, in `yuna`, in the folder of the programs' state. A copy has there the whole
/// path of its file: a test's profile, whose `XDG_CONFIG_HOME` alone is its own, never replaces the user's.
const COPIES: &str = "last-read";

/// Which file is asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// The user's own: `yuna/config.kdl` in `XDG_CONFIG_HOME`, else in `~/.config`.
    Own,
    /// This one alone.
    At(PathBuf),
}

/// What a Yuna starts from.
pub struct Loaded {
    /// The settings in force.
    pub settings: Settings,
    /// Where they come from, and what is wrong in the file.
    pub report: Configuration,
}

/// The file asked, and where the copy of the last one that could be read is kept, if anywhere.
struct Places {
    file: PathBuf,
    copy: Option<PathBuf>,
}

/// Why a file gives no settings, as its message says it.
struct Unread {
    /// Whether nothing is there at all.
    is_missing: bool,
    message: ConfigurationMessage,
}

/// Reads the file asked, or what takes its place: this always gives settings. Its errors and its
/// warnings are logged.
pub fn load(asked: &Asked) -> Loaded {
    let places = match Places::of(asked, |name| std::env::var_os(name)) {
        Ok(places) => places,
        Err(message) => {
            let report = Configuration {
                source: ConfigurationSource::Defaults,
                file: None,
                messages: vec![message],
                errors_left_out: 0,
            };
            log(&report);
            return Loaded {
                settings: Settings::default(),
                report,
            };
        }
    };
    let loaded = load_from(&places);
    log(&loaded.report);
    loaded
}

/// `yuna --check-config`: prints what is wrong in the file asked, and what waits, without starting. It
/// fails for an error alone.
pub fn check(asked: &Asked) -> ExitCode {
    let places = match Places::of(asked, |name| std::env::var_os(name)) {
        Ok(places) => places,
        Err(message) => {
            crate::print_error(&format!("yuna: {}\n", message.message));
            return ExitCode::FAILURE;
        }
    };
    let file = places.file.display().to_string();
    let (messages, left_out) = match read_file(&places.file) {
        Ok((_, reading)) => (messages_of(&reading), reading.errors_left_out),
        Err(unread) => (vec![unread.message], 0),
    };
    let errors = messages.iter().filter(|message| message.is_error).count() + left_out;
    let warnings = messages.iter().filter(|message| !message.is_error).count();
    let mut text = String::new();
    for message in &messages {
        text.push_str(&line_of(&file, message));
        text.push('\n');
    }
    text.push_str(&format!(
        "{file}: {}, {}\n",
        counted(errors, "error"),
        counted(warnings, "warning")
    ));
    let printed = crate::print(text);
    if errors > 0 {
        ExitCode::FAILURE
    } else {
        printed
    }
}

/// What `settings` ask of the monitors, in the file's order.
pub fn monitors(settings: &Settings) -> Vec<MonitorSettings> {
    let monitors = settings.outputs.iter().map(|output| MonitorSettings {
        name: output.name.clone(),
        mode: output.mode.map(|mode| MonitorMode {
            width: mode.width,
            height: mode.height,
            rate: mode.rate,
        }),
        scale: output.scale,
        position: output.position,
        off: output.off,
    });
    monitors.collect()
}

/// How windows are laid out by `settings`.
pub fn layout_options(settings: &Settings) -> yuna_layout::Options {
    let width = |length: &Length| match *length {
        Length::Share(share) => ColumnWidth::Proportion(share),
        Length::Pixels(pixels) => ColumnWidth::Fixed(pixels),
    };
    let layout = &settings.layout;
    yuna_layout::Options {
        gap: layout.gaps.inner,
        default_width: width(&layout.default_column_width),
        preset_widths: layout.preset_column_widths.iter().map(width).collect(),
        default_tiling: layout.tiling,
        ..yuna_layout::Options::default()
    }
}

/// How changes move by `settings`.
pub fn motion_settings(settings: &Settings) -> yuna_motion::Settings {
    let animations = &settings.animations;
    let defaults = yuna_motion::Settings::default();
    // The reader holds each number to the range that motion takes, as a test checks: the defaults are
    // for a range that would differ one day, and never a panic.
    let spring = |spring, default| params_of(spring).unwrap_or(default);
    let easing = match animations.special_fade.curve {
        yuna_config::Curve::Linear => Easing::Linear,
        yuna_config::Curve::EaseOutQuad => Easing::EaseOutQuad,
        yuna_config::Curve::EaseOutCubic => Easing::EaseOutCubic,
        yuna_config::Curve::EaseOutExpo => Easing::EaseOutExpo,
    };
    yuna_motion::Settings {
        off: animations.off,
        reduced_motion: animations.reduced_motion,
        camera: spring(animations.view_movement, defaults.camera),
        windows: spring(animations.window_movement, defaults.windows),
        workspace_switch: spring(animations.workspace_switch, defaults.workspace_switch),
        special_fade: CurveParams::new(easing, animations.special_fade.duration)
            .unwrap_or(defaults.special_fade),
    }
}

/// The cursor's theme that `settings` name, what they leave out as the environment has it, whose variables
/// `variable` gives.
pub fn cursor_theme(settings: &Settings, variable: impl Fn(&str) -> Option<OsString>) -> Theme {
    let cursor = &settings.cursor;
    Theme::of_the_environment(|name| {
        let set = match name {
            "XCURSOR_THEME" => cursor.theme.clone(),
            "XCURSOR_SIZE" => cursor.size.map(|size| size.to_string()),
            _ => None,
        };
        set.map(OsString::from).or_else(|| variable(name))
    })
}

/// Makes the workspaces that `settings` name on the owner's seat, each on its output where there is one of that
/// name, and shows the first of each output. Before any program connects.
pub fn make_workspaces(settings: &Settings, compositor: &mut Compositor) {
    let owner = Caller::on_seat(OWNER_SEAT);
    let outputs = compositor.output_descriptions();
    let mut run = |command: Command, name: &str| {
        if let Err(refusal) = compositor.command(owner, command) {
            tracing::warn!(workspace = name, %refusal, "a workspace of the configuration is not made");
        }
    };
    // The first workspace named on each output.
    let mut first = Vec::new();
    for workspace in &settings.workspaces {
        let named = workspace.output.as_ref();
        let output = named.and_then(|name| outputs.iter().find(|output| output.name == *name));
        if let (Some(name), None) = (named, output) {
            tracing::info!(
                workspace = workspace.name,
                output = name,
                "this output is not there"
            );
        }
        let output = output.or(outputs.first()).map(|output| output.id);
        let command = Command::AddWorkspace {
            name: workspace.name.clone(),
            output,
        };
        run(command, &workspace.name);
        if !first.iter().any(|(shown_on, _)| *shown_on == output) {
            first.push((output, &workspace.name));
        }
    }
    // The file's first one last: it has the focus.
    for (_, name) in first.into_iter().rev() {
        run(Command::FocusWorkspace(name.clone()), name);
    }
}

impl Places {
    /// Where the file asked is, and its copy, by the variables that `variable` gives. An XDG folder that
    /// is not an absolute path counts as not set, as the XDG specification asks.
    fn of(
        asked: &Asked,
        variable: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Places, ConfigurationMessage> {
        if let Asked::At(file) = asked {
            return Ok(Places {
                file: file.clone(),
                copy: None,
            });
        }
        let absolute = |name: &str| {
            variable(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute("HOME");
        let folder = |name: &str, in_home: &str| {
            absolute(name)
                .or_else(|| home.as_ref().map(|home| home.join(in_home)))
                .map(|folder| folder.join("yuna"))
        };
        let Some(folder_of_file) = folder("XDG_CONFIG_HOME", ".config") else {
            return Err(ConfigurationMessage {
                is_error: true,
                place: None,
                message: "neither XDG_CONFIG_HOME nor HOME says where the configuration is"
                    .to_owned(),
                fix: "set HOME".to_owned(),
            });
        };
        let file = folder_of_file.join(FILE_NAME);
        // A `..` would lead out of the copies' folder: it has a name of its own there.
        let names = file.components().filter_map(|part| match part {
            Component::Normal(name) => Some(name),
            Component::ParentDir => Some(OsStr::new("...")),
            _ => None,
        });
        let copy = folder("XDG_STATE_HOME", ".local/state")
            .map(|folder| folder.join(COPIES).join(names.collect::<PathBuf>()));
        Ok(Places { file, copy })
    }
}

/// Reads `places`' file, else its copy, else the defaults.
fn load_from(places: &Places) -> Loaded {
    let file = Some(places.file.display().to_string());
    let unread = match read_file(&places.file) {
        Ok((text, reading)) => {
            if let Some(copy) = &places.copy
                && let Err(error) = keep_copy(copy, &text)
            {
                tracing::warn!(%error, copy = %copy.display(), "the configuration has no copy, which a damaged file needs");
            }
            let report = Configuration {
                source: ConfigurationSource::File,
                file,
                messages: messages_of(&reading),
                errors_left_out: reading.errors_left_out,
            };
            return Loaded {
                settings: reading.settings,
                report,
            };
        }
        Err(unread) => unread,
    };
    let last_read = places.copy.as_ref().and_then(|copy| match read_file(copy) {
        Ok((_, reading)) => Some((copy, reading.settings)),
        Err(unread) if unread.is_missing => None,
        Err(unread) => {
            let copy = copy.display();
            tracing::warn!(%copy, reason = unread.message.message, "the configuration's copy cannot be read either");
            None
        }
    });
    let mut message = unread.message;
    let (source, settings) = match last_read {
        Some((copy, settings)) => {
            message.message.push_str(&format!(
                "; the last configuration that could be read is in force, {}",
                copy.display()
            ));
            (ConfigurationSource::LastRead, settings)
        }
        None => {
            message
                .message
                .push_str("; Yuna's own defaults are in force");
            (ConfigurationSource::Defaults, Settings::default())
        }
    };
    // Who has no file yet did nothing wrong; who named one, or had one, did expect it.
    let expected = places.copy.is_none() || source == ConfigurationSource::LastRead;
    message.is_error = !unread.is_missing || expected;
    Loaded {
        settings,
        report: Configuration {
            source,
            file,
            messages: vec![message],
            errors_left_out: 0,
        },
    }
}

/// The text of the file at `path`, and what it says.
fn read_file(path: &Path) -> Result<(String, Reading), Unread> {
    let text = read_text(path)?;
    match yuna_config::read(&text, &rest_time) {
        Ok(reading) => Ok((text, reading)),
        Err(message) => Err(Unread {
            is_missing: false,
            message: message_of(&message),
        }),
    }
}

/// The text of the file at `path`: a regular file, of [`yuna_config::MAX_TEXT`] bytes at most, in UTF-8.
/// Anything else is refused without waiting on it: a pipe nobody writes in would hold Yuna's start.
fn read_text(path: &Path) -> Result<String, Unread> {
    let refused = |message: &str, fix: &str| Unread {
        is_missing: false,
        message: ConfigurationMessage {
            is_error: true,
            place: None,
            message: message.to_owned(),
            fix: fix.to_owned(),
        },
    };
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => Unread {
            is_missing: true,
            ..refused(
                "there is no such file",
                "write one: docs/example.kdl is an example",
            )
        },
        _ => refused(&format!("it cannot be read: {error}"), "make it readable"),
    };
    let not_a_file = || refused("this is not a file", "put a file of text there");
    // Asked before it is opened too: to open a device may act on it.
    if !fs::metadata(path).map_err(failed)?.is_file() {
        return Err(not_a_file());
    }
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)
        .map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(not_a_file());
    }
    let mut bytes = Vec::new();
    file.take(yuna_config::MAX_TEXT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() > yuna_config::MAX_TEXT {
        let most = yuna_config::MAX_TEXT;
        return Err(refused(
            &format!("it is longer than {most} bytes, the most that Yuna reads"),
            "shorten it",
        ));
    }
    String::from_utf8(bytes).map_err(|error| {
        let before = &error.as_bytes()[..error.utf8_error().valid_up_to()];
        let line = before.iter().filter(|byte| **byte == b'\n').count() + 1;
        refused(
            &format!("it is not text in UTF-8, from its line {line}"),
            "save it in UTF-8",
        )
    })
}

/// Keeps `text` at `copy`, unless it is there already: written whole beside it, then renamed, so that a
/// power cut leaves the old copy or the new one.
fn keep_copy(copy: &Path, text: &str) -> io::Result<()> {
    if read_text(copy).is_ok_and(|kept| kept == text) {
        return Ok(());
    }
    let folder = copy.parent().unwrap_or(Path::new("/"));
    // The user's alone: the environment that a file sets may hold a secret.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    // Its own name for each Yuna: two may start at once.
    let written = folder.join(format!("{FILE_NAME}.{}", std::process::id()));
    let write = || {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&written)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&written, copy)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&written);
    })?;
    File::open(folder)?.sync_all()
}

/// How long `spring` takes to cross the largest output there can be, from corner to corner, to half a
/// pixel: a distance of its own, so that a file is right or wrong whatever the monitor.
fn rest_time(spring: Spring) -> Duration {
    let side = f64::from(yuna_core::MAX_OUTPUT_SIDE);
    params_of(spring).map_or(Duration::ZERO, |params| {
        params.time_to_rest(side.hypot(side), 0.5)
    })
}

fn params_of(spring: Spring) -> Option<SpringParams> {
    SpringParams::new(spring.damping_ratio, spring.stiffness).ok()
}

fn messages_of(reading: &Reading) -> Vec<ConfigurationMessage> {
    reading.messages.iter().map(message_of).collect()
}

fn message_of(message: &yuna_config::Message) -> ConfigurationMessage {
    ConfigurationMessage {
        is_error: message.severity == Severity::Error,
        place: Some((message.line, message.column)),
        message: message.what.clone(),
        fix: message.fix.clone(),
    }
}

/// `file:12:5: error: what is wrong`, then what to write instead on a line of its own.
fn line_of(file: &str, message: &ConfigurationMessage) -> String {
    let mut line = file.to_owned();
    if let Some((row, column)) = message.place {
        line.push_str(&format!(":{row}:{column}"));
    }
    let severity = if message.is_error { "error" } else { "warning" };
    line.push_str(&format!(": {severity}: {}", message.message));
    if !message.fix.is_empty() {
        line.push_str(&format!("\n  fix: {}", message.fix));
    }
    line
}

fn counted(count: usize, what: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {what}{plural}")
}

fn log(report: &Configuration) {
    let file = report.file.as_deref().unwrap_or_default();
    for message in &report.messages {
        let (line, column) = message.place.unzip();
        let (fix, what) = (&message.fix, &message.message);
        if message.is_error {
            tracing::error!(file, line, column, fix, "the configuration: {what}");
        } else {
            tracing::warn!(file, line, column, "the configuration: {what}");
        }
    }
    if report.errors_left_out > 0 {
        let more = report.errors_left_out;
        tracing::error!(file, more, "the configuration holds more errors");
    }
    tracing::info!(file, source = ?report.source, "the configuration is read");
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A folder of one test's, removed at its end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let folder = std::env::temp_dir().join(format!("yuna-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir(&folder).expect("a test's folder");
            Folder(folder)
        }

        /// The places of a file and its copy in it, neither written.
        fn places(&self) -> Places {
            Places {
                file: self.0.join(FILE_NAME),
                copy: Some(self.0.join("state/yuna").join(COPIES).join(FILE_NAME)),
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What happened to a file, and what makes it so at its path.
    type Damage<'a> = (&'a str, &'a dyn Fn(&Path));

    const GAPS_OF_6: &str = "layout { gaps 6; }\n";

    /// What `yuna_config` and Yuna's parts hold when nothing is set is written twice, in each: this is
    /// what keeps the two the same.
    #[test]
    fn the_defaults_are_those_of_the_layout_and_of_the_motion() {
        let settings = Settings::default();
        assert_eq!(layout_options(&settings), yuna_layout::Options::default());
        assert_eq!(motion_settings(&settings), yuna_motion::Settings::default());
    }

    /// Every setting of the layout and of the cursor reaches the part of Yuna that it is for.
    #[test]
    fn each_setting_reaches_the_layout_and_the_cursor() {
        let read = |text| yuna_config::read(text, &rest_time).expect("KDL").settings;
        let settings = read(
            "layout { tiling \"scrolling\"; gaps 7; default-column-width { fixed 300; }
              preset-column-widths { proportion 0.25; fixed 400; } }
             cursor { theme \"Named\"; size 40; }",
        );
        assert_eq!(
            layout_options(&settings),
            yuna_layout::Options {
                gap: 7.0,
                default_width: ColumnWidth::Fixed(300.0),
                preset_widths: vec![ColumnWidth::Proportion(0.25), ColumnWidth::Fixed(400.0)],
                default_tiling: yuna_types::Tiling::Scrolling,
                ..yuna_layout::Options::default()
            }
        );

        let variables = |theme: &'static str, size: &'static str| {
            move |name: &str| match name {
                "XCURSOR_THEME" => Some(OsString::from(theme)),
                "XCURSOR_SIZE" => Some(OsString::from(size)),
                "XCURSOR_PATH" => Some(OsString::from("/cursors")),
                _ => None,
            }
        };
        let of_the_environment = |theme, size| Theme::of_the_environment(variables(theme, size));
        for (text, theme, size) in [
            ("cursor { theme \"Named\"; size 40; }", "Named", "40"),
            ("cursor { theme \"Named\"; }", "Named", "30"),
            ("cursor { size 40; }", "Outside", "40"),
            ("// nothing", "Outside", "30"),
        ] {
            assert_eq!(
                cursor_theme(&read(text), variables("Outside", "30")),
                of_the_environment(theme, size),
                "{text}"
            );
        }
    }

    /// Two profiles that share the folder of the state keep a copy each, inside that folder whatever their paths.
    #[test]
    fn each_file_has_its_own_copy() {
        let copy_of = |config: &'static str| {
            let variable = |name: &str| match name {
                "XDG_CONFIG_HOME" => Some(OsString::from(config)),
                "HOME" => Some(OsString::from("/home/user")),
                _ => None,
            };
            let places = Places::of(&Asked::Own, variable);
            let places = places.unwrap_or_else(|message| panic!("{message:?}"));
            places.copy.expect("a copy")
        };
        let copies = Path::new("/home/user/.local/state/yuna/last-read");
        assert_eq!(
            copy_of(""),
            copies.join("home/user/.config/yuna/config.kdl")
        );
        assert_eq!(copy_of("/profile"), copies.join("profile/yuna/config.kdl"));
        assert_eq!(
            copy_of("/../../x"),
            copies.join(".../.../x/yuna/config.kdl")
        );
    }

    /// The ranges that the reader accepts are those of the layout and of the motion: at each end of
    /// each, a file is read without an error and Yuna starts with what it says.
    #[test]
    fn the_layout_and_the_motion_take_the_ends_of_every_range() {
        for (gaps, share, pixels) in [("0", "0.05", "100"), ("200", "1", "100000")] {
            let widths = format!("proportion {share}; fixed {pixels}");
            for one in [format!("proportion {share}"), format!("fixed {pixels}")] {
                let text = format!(
                    "layout {{ gaps {gaps}; default-column-width {{ {one}; }}
                      preset-column-widths {{ {widths}; }} }}"
                );
                let reading = yuna_config::read(&text, &rest_time).expect("KDL");
                assert_eq!(reading.errors().count(), 0, "{text}");
                let options = layout_options(&reading.settings);
                assert!(yuna_layout::Layout::new(options).is_ok(), "{text}");
            }
        }
        for (damping_ratio, stiffness, duration) in [
            ("0.05", "100000", "1"),
            ("20", "100000", "1500"),
            ("1", "100000", "1"),
        ] {
            let text = format!(
                "animations {{ view-movement {{ spring damping-ratio={damping_ratio} stiffness={stiffness}; }}
                 special-fade {{ duration-ms {duration}; }} }}"
            );
            let reading = yuna_config::read(&text, &rest_time).expect("KDL");
            let asked = reading.settings.animations;
            let motion = motion_settings(&reading.settings);
            // Its time to rest may refuse a spring, never the range of its numbers.
            for error in reading.errors() {
                assert!(error.what.contains("1.5 s"), "{text}: {error}");
            }
            assert_eq!(
                motion.camera.damping_ratio(),
                asked.view_movement.damping_ratio
            );
            assert_eq!(motion.camera.stiffness(), asked.view_movement.stiffness);
            let fade = CurveParams::new(Easing::EaseOutCubic, asked.special_fade.duration);
            assert_eq!(Ok(motion.special_fade), fade, "{text}");
        }
    }

    /// A spring that would still move when the next change comes is refused, by the time that the motion
    /// itself gives it.
    #[test]
    fn a_spring_too_slow_is_refused() {
        let read = |stiffness: u32| {
            let text = format!(
                "animations {{ window-movement {{ spring damping-ratio=1 stiffness={stiffness}; }} }}"
            );
            yuna_config::read(&text, &rest_time).expect("KDL")
        };
        let slow = read(50);
        assert_eq!(slow.errors().count(), 1, "{:?}", slow.messages);
        assert_eq!(slow.settings.animations, Settings::default().animations);
        let brisk = read(400);
        assert_eq!(brisk.messages, []);
        assert_eq!(brisk.settings.animations.window_movement.stiffness, 400.0);
    }

    /// Each key that a file may name is one that XKB knows, by that very name.
    #[test]
    fn every_key_name_is_xkbs() {
        use xkbcommon::xkb;
        for name in yuna_config::KEY_NAMES {
            let key = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
            assert_ne!(key, xkb::Keysym::NoSymbol, "{name}");
        }
    }

    /// An action has one name in the file and on the socket, but for its dashes: each command has its
    /// action, or its reason here.
    #[test]
    fn every_command_is_an_action_under_its_own_name() {
        let without = [
            ("focus_window", "takes a window's id, which no file knows"),
            ("focus_output", "takes an output's id, which no file knows"),
            (
                "add_output",
                "makes a virtual output, on a seat without a screen",
            ),
            ("remove_output", "removes a virtual output"),
            (
                "configure_output",
                "changes a virtual output: a file has `output`",
            ),
        ];
        let actions: BTreeSet<String> = yuna_config::action_names()
            .map(|(name, _)| name.replace('-', "_"))
            .collect();
        let call = yuna_socket::KINDS.iter().position(|kind| *kind == "call");
        for kind in &yuna_socket::KINDS[call.expect("the last kind before the commands") + 1..] {
            let excused = without.iter().any(|(command, _)| command == kind);
            assert_ne!(
                actions.contains(*kind),
                excused,
                "{kind}: an action of yuna-config's table, or a reason here, and not both"
            );
        }
    }

    /// An action gives the command that has its name: `focus` and `focus-workspace` never swapped.
    #[test]
    fn an_action_gives_the_command_of_its_name() {
        let settings = Settings::default();
        let mut commands = 0;
        for binding in &settings.bindings {
            if let yuna_config::Action::Command(command) = &binding.action {
                let kind = yuna_socket::command_kind(command).replace('_', "-");
                assert!(
                    yuna_config::action_names().any(|(name, built)| name == kind && built),
                    "{kind}"
                );
                commands += 1;
            }
        }
        assert!(
            commands > 10,
            "{commands} of Yuna's own keys give a command"
        );
    }

    /// A first start: no file is no fault, and gives Yuna's defaults, which hold a terminal and a way out.
    #[test]
    fn no_file_gives_the_defaults() {
        let folder = Folder::new("config-none");
        let loaded = load_from(&folder.places());
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.report.source, ConfigurationSource::Defaults);
        let [message] = &loaded.report.messages[..] else {
            panic!("{:?}", loaded.report.messages);
        };
        assert!(!message.is_error, "{message:?}");
        assert!(!folder.places().copy.expect("a copy").exists());
    }

    /// Every way for a file to be unreadable gives the last one that could be read, else the defaults, and
    /// says so.
    #[test]
    fn a_file_that_cannot_be_read_gives_the_last_one_that_could() {
        let folder = Folder::new("config-damaged");
        let places = folder.places();
        let huge = format!("// {}\n", "x".repeat(yuna_config::MAX_TEXT));
        let damage: [Damage<'_>; 7] = [
            ("empty", &|file| fs::write(file, "").expect("written")),
            ("cut", &|file| {
                fs::write(file, "layout { gaps 6").expect("written")
            }),
            ("not UTF-8", &|file| {
                fs::write(file, b"gaps\n\xff").expect("written")
            }),
            ("zeros", &|file| {
                fs::write(file, [0; 4096]).expect("written")
            }),
            ("huge", &|file| fs::write(file, &huge).expect("written")),
            ("a folder", &|file| fs::create_dir(file).expect("made")),
            ("a pipe", &|file| {
                let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
                rustix::fs::mkfifoat(rustix::fs::CWD, file, mode).expect("made");
            }),
        ];
        let write = |write: &dyn Fn(&Path)| {
            let _ = fs::remove_file(&places.file);
            let _ = fs::remove_dir(&places.file);
            write(&places.file);
        };
        for (what, damaged) in &damage {
            write(damaged);
            let loaded = load_from(&places);
            assert_eq!(loaded.settings, Settings::default(), "{what}");
            assert_eq!(
                loaded.report.source,
                ConfigurationSource::Defaults,
                "{what}"
            );
            assert!(loaded.report.messages[0].is_error, "{what}");
        }

        write(&|file| fs::write(file, GAPS_OF_6).expect("written"));
        let good = load_from(&places);
        assert_eq!(good.report.source, ConfigurationSource::File);
        assert_eq!(good.settings.layout.gaps.inner, 6.0);

        let missing: Damage<'_> = ("missing", &|_| {});
        for (what, damaged) in damage.iter().chain([&missing]) {
            write(damaged);
            let loaded = load_from(&places);
            assert_eq!(loaded.settings, good.settings, "{what}");
            assert_eq!(
                loaded.report.source,
                ConfigurationSource::LastRead,
                "{what}"
            );
            let [message] = &loaded.report.messages[..] else {
                panic!("{what}: {:?}", loaded.report.messages);
            };
            assert!(message.is_error, "{what}");
            assert!(message.message.contains(COPIES), "{what}: {message:?}");
        }
    }

    /// The copy is the last file that could be read, its errors included, the user's alone to read, with
    /// nothing left beside it; and it is not written again when it would not change.
    #[test]
    fn the_copy_is_the_last_file_that_could_be_read() {
        let folder = Folder::new("config-copy");
        let places = folder.places();
        let copy = places.copy.clone().expect("a copy");
        for text in [GAPS_OF_6, "layout { gasp 6; }\n"] {
            fs::write(&places.file, text).expect("written");
            load_from(&places);
            assert_eq!(fs::read_to_string(&copy).expect("a copy"), text);
        }
        let of_copy = fs::metadata(&copy).expect("a copy");
        assert_eq!(of_copy.permissions().mode() & 0o777, 0o600);
        let beside = fs::read_dir(copy.parent().expect("its folder")).expect("its folder");
        assert_eq!(beside.count(), 1);

        load_from(&places);
        let again = fs::metadata(&copy).expect("a copy");
        let inode = std::os::unix::fs::MetadataExt::ino;
        assert_eq!(inode(&again), inode(&of_copy), "it was written again");
    }

    /// Where no copy can be written, the file is read all the same.
    #[test]
    fn a_copy_that_cannot_be_written_changes_nothing() {
        let folder = Folder::new("config-no-copy");
        let places = folder.places();
        fs::write(folder.0.join("state"), "a file where the folder goes").expect("written");
        fs::write(&places.file, GAPS_OF_6).expect("written");
        let loaded = load_from(&places);
        assert_eq!(loaded.report.source, ConfigurationSource::File);
        assert_eq!(loaded.settings.layout.gaps.inner, 6.0);
    }

    /// A file named on the command line is read alone: it takes neither the user's copy nor its place.
    #[test]
    fn a_file_named_has_no_copy() {
        let set = |_: &str| Some(OsString::from("/home/user"));
        let places = Places::of(&Asked::At("mine.kdl".into()), set).expect("a file");
        assert_eq!((places.file, places.copy), ("mine.kdl".into(), None));
    }

    #[test]
    fn the_users_file_is_in_the_xdg_folders_else_in_the_home() {
        let places = |variables: &[(&str, &str)]| {
            let variables: Vec<(String, String)> = variables
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            Places::of(&Asked::Own, |asked| {
                let found = variables.iter().find(|(name, _)| name == asked);
                found.map(|(_, value)| value.into())
            })
        };
        let at = |variables| {
            let places = places(variables).unwrap_or_else(|message| panic!("{message:?}"));
            (places.file, places.copy.expect("a copy"))
        };
        let in_home = (
            PathBuf::from("/h/.config/yuna/config.kdl"),
            PathBuf::from("/h/.local/state/yuna/last-read/h/.config/yuna/config.kdl"),
        );
        assert_eq!(at(&[("HOME", "/h")]), in_home);
        // As the XDG specification asks, a path that does not begin at the root counts for nothing.
        assert_eq!(
            at(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "relative")]),
            in_home
        );
        let elsewhere = at(&[("XDG_CONFIG_HOME", "/c"), ("XDG_STATE_HOME", "/s")]);
        assert_eq!(elsewhere.0, PathBuf::from("/c/yuna/config.kdl"));
        assert_eq!(
            elsewhere.1,
            PathBuf::from("/s/yuna/last-read/c/yuna/config.kdl")
        );
        assert!(places(&[]).is_err());
    }
}
