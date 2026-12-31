//! `docs/example.kdl`, the file whose words the owner agreed to, and the page that gives them all.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::read;
use yuna_config::{Acceleration, Action, Binding, KeyName, Length, Settings, Severity};
use yuna_ipc::Command;
use yuna_types::{Direction, Tiling};

fn document(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(name);
    fs::read_to_string(path).expect(name)
}

#[test]
fn the_example_is_read_without_an_error_and_names_what_waits() {
    let reading = read(&document("example.kdl"));
    let errors: Vec<_> = reading.errors().collect();
    assert!(errors.is_empty(), "{errors:?}");
    let warnings: BTreeSet<&str> = reading
        .messages
        .iter()
        .map(|message| {
            assert_eq!(message.severity, Severity::Warning);
            message.what.as_str()
        })
        .collect();
    assert_eq!(warnings.len(), reading.messages.len(), "each is told once");
    let expected = [
        ("`output`", "M2.31"),
        ("`input`", "M2.33"),
        ("`environment`", "M2.32"),
        ("`shell`", "M2.32"),
        ("`spawn-at-startup`", "M2.32"),
        ("`locker`", "M2.38"),
        ("`binds`", "M2.33"),
        ("`preset-column-widths` of `layout`", "M2.33"),
        ("`preset-window-heights` of `layout`", "M2.42"),
        ("`border` of `layout`", "Stage 6, with the effects"),
        ("`spawn` of `binds`", "M2.33"),
        ("`wrap` of `focus`", "M2.33"),
        ("`switch-focus-floating` of `binds`", "M2.33"),
        ("`join-or-leave-column` of `binds`", "M2.33"),
        ("`move-window-to-workspace-relative` of `binds`", "M2.33"),
        ("`toggle-floating` of `binds`", "M2.33"),
        ("`toggle-full-width` of `binds`", "M2.33"),
        ("`toggle-fullscreen` of `binds`", "M2.33"),
        ("`toggle-pinned` of `binds`", "M2.33"),
        ("`cycle-width` of `binds`", "M2.33"),
        ("`change-width` of `binds`", "M2.33"),
        ("`cycle-height` of `binds`", "M2.42"),
        ("`change-height` of `binds`", "M2.42"),
        ("`turn-split` of `binds`", "M2.42"),
        ("`move-window-to-output` of `binds`", "M2.33"),
        ("`lock` of `binds`", "M2.38"),
        ("`log-out` of `binds`", "M2.32"),
        ("`turn-off-outputs` of `binds`", "M2.36"),
    ]
    .map(|(name, brings)| format!("{name} is known and not built yet ({brings}): it does nothing"));
    let expected: BTreeSet<&str> = expected.iter().map(String::as_str).collect();
    assert_eq!(warnings, expected);
}

/// The binding of the example whose key is written `key`.
fn bound<'s>(settings: &'s Settings, key: &str) -> &'s Binding {
    settings
        .bindings
        .iter()
        .find(|binding| binding.key.to_string() == key)
        .unwrap_or_else(|| panic!("{key} is not bound"))
}

#[test]
fn the_example_says_what_the_owner_agreed_to() {
    let settings = read(&document("example.kdl")).settings;

    let [large, small] = settings.outputs.as_slice() else {
        panic!("two monitors: {:?}", settings.outputs);
    };
    assert_eq!((large.name.as_str(), small.name.as_str()), ("DP-2", "DP-1"));
    let mode = large.mode.expect("a mode");
    assert_eq!(
        (mode.width, mode.height, mode.rate),
        (3840, 2160, Some(240.0))
    );
    assert_eq!(large.scale.map(|scale| scale.get()), Some(1.5));
    assert_eq!(small.position, Some((2560, 0)));
    assert!(!small.off);

    let workspaces: Vec<_> = settings
        .workspaces
        .iter()
        .map(|workspace| (workspace.name.as_str(), workspace.output.as_deref()))
        .collect();
    assert_eq!(workspaces.len(), 10);
    assert_eq!(workspaces[0], ("1", Some("DP-2")));
    assert_eq!(workspaces[9], ("10", Some("DP-1")));

    assert_eq!(settings.keyboard.layout.as_deref(), Some("ca"));
    assert_eq!(settings.mouse.acceleration, Some(Acceleration::Flat));
    assert!(settings.touchpad.natural_scroll && !settings.mouse.natural_scroll);
    assert_eq!(
        settings.cursor.theme.as_deref(),
        Some("phinger-cursors-dark")
    );
    assert_eq!(settings.layout.tiling, Tiling::Scrolling);
    assert_eq!(
        (settings.layout.gaps.inner, settings.layout.gaps.outer),
        (6.0, 6.0)
    );
    assert_eq!(settings.layout.default_column_width, Length::Share(0.5));
    assert_eq!(settings.layout.preset_column_widths.len(), 4);
    assert_eq!(settings.environment["NIXOS_OZONE_WL"], "1");
    assert_eq!(settings.environment["_JAVA_AWT_WM_NONREPARENTING"], "1");
    let shell = settings.shell.as_ref().expect("a shell");
    assert_eq!((shell.name.as_str(), shell.arguments.len()), ("amane", 1));
    assert_eq!(settings.at_startup.len(), 1);

    assert_eq!(settings.bindings.len(), 87);
    let left = bound(&settings, "Mod+Left");
    assert_eq!(
        left.action,
        Action::Command(Command::Focus(Direction::Left))
    );
    assert!(left.repeats && !left.when_locked);
    let aside = bound(&settings, "Mod+Shift+X");
    assert!(!aside.repeats, "a step stopped by its line");
    let quit = bound(&settings, "Mod+Q");
    assert_eq!(quit.action, Action::Command(Command::CloseWindow(None)));
    assert!(!quit.repeats);
    let volume = bound(&settings, "XF86AudioRaiseVolume");
    assert!(volume.repeats && volume.when_locked);
    assert_eq!(volume.action, Action::NotBuilt("spawn"));
    let wheel = bound(&settings, "Mod+WheelScrollUp");
    assert_eq!(wheel.key.name, KeyName::Wheel(Direction::Up));
    assert_eq!(wheel.cooldown, Duration::from_millis(150));
}

#[test]
fn the_reference_page_is_the_one_that_the_tables_write() {
    assert!(
        document("configuration.md") == yuna_config::reference(),
        "docs/configuration.md is old: cargo run -p yuna-config --example reference"
    );
}

#[test]
fn a_file_of_an_older_yuna_is_read_without_an_error() {
    let files = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let mut read_files = 0;
    for file in fs::read_dir(files).expect("the older files") {
        let path = file.expect("a file").path();
        if path.extension().is_some_and(|extension| extension == "kdl") {
            let reading = read(&fs::read_to_string(&path).expect("an older file"));
            let errors: Vec<_> = reading.errors().collect();
            assert!(errors.is_empty(), "{}: {errors:?}", path.display());
            read_files += 1;
        }
    }
    assert!(read_files > 0);
}

/// Another Yuna's file, newer than this one: what it adds everywhere is told, and nothing else changes.
#[test]
fn a_newer_file_keeps_all_that_this_yuna_knows() {
    let known = document("example.kdl");
    let mut newer = known
        .replace("gaps 6 ", "gaps 6 animated=#true ")
        .replace("tiling \"scrolling\"", "tiling \"scrolling\"\n    shadow { radius 8; }")
        .replace("scale 1.5", "scale 1.5\n    brightness 0.8")
        .replace("Mod+Q {", "Mod+Shift+Q { peek-at \"desktop\"; }\n    Mod+Alt+Q on-release=#true { close-window; }\n    Mod+Q {");
    newer.push_str(
        "\nwindow-rule { match app-id=\"mpv\"; open-floating; }\ngestures (new)\"three\" 3 #null\n",
    );
    let (known, newer) = (read(&known), read(&newer));
    assert_eq!(newer.settings, known.settings);
    let told: Vec<String> = newer.errors().map(ToString::to_string).collect();
    assert_eq!(told.len(), 7, "{told:#?}");
}
