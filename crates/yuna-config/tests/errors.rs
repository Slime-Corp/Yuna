//! What a wrong file is told, and what holds all the same.

mod common;

use common::{read, rest_time};
use yuna_config::{MAX_ERRORS, MAX_OUTPUTS, MAX_WORKSPACES, Settings, Severity};

/// The one error of `text`, and the settings that hold.
fn error(text: &str) -> (Settings, u32, u32, String, String) {
    let reading = read(text);
    let errors: Vec<_> = reading.errors().cloned().collect();
    let [error] = errors.as_slice() else {
        panic!("{text}\none error: {errors:#?}");
    };
    let (what, fix) = (error.what.clone(), error.fix.clone());
    (reading.settings, error.line, error.column, what, fix)
}

/// Each wrong setting is told at its place with what to write, and leaves every default.
#[test]
fn a_wrong_setting_is_told_at_its_place_and_takes_its_default() {
    for (text, place, what, fix) in [
        (
            "cursr { size 32; }",
            (1, 1),
            "the file has no setting \"cursr\"",
            "write `cursor`",
        ),
        (
            "gaps 6",
            (1, 1),
            "the file has no setting \"gaps\"",
            "put it in `layout`",
        ),
        (
            "input { off; }",
            (1, 9),
            "`input` has no setting \"off\"",
            "`input` takes keyboard, mouse, touchpad",
        ),
        (
            "layout {\n  gasp 6\n}",
            (2, 3),
            "`layout` has no setting \"gasp\"",
            "write `gaps`",
        ),
        (
            "layout { tiling \"dwindel\"; }",
            (1, 17),
            "`tiling` takes \"scrolling\" or \"dwindle\", not \"dwindel\"",
            "write `tiling \"dwindle\"`",
        ),
        (
            "layout { tiling 3; }",
            (1, 17),
            "`tiling` takes \"scrolling\" or \"dwindle\", not 3",
            "write `tiling \"scrolling\"`",
        ),
        (
            "layout { gaps -1; }",
            (1, 15),
            "`gaps` takes numbers of logical pixels, not -1",
            "write `gaps 6`, or `gaps inner=6 outer=12`, from 0 to 200",
        ),
        (
            "layout { gaps 201; }",
            (1, 15),
            "`gaps` takes numbers of logical pixels, not 201",
            "write `gaps 6`, or `gaps inner=6 outer=12`, from 0 to 200",
        ),
        (
            "layout { default-column-width { fixed 99; }; }",
            (1, 33),
            "`fixed` takes one number from 100 to 100000",
            "write `proportion 0.5`, or `fixed 1200`",
        ),
        (
            "layout { gaps inner=3; }",
            (1, 10),
            "`gaps` takes one number, or `inner=` and `outer=`",
            "write `gaps 6`, or `gaps inner=6 outer=12`, from 0 to 200",
        ),
        (
            "layout { gaps #nan; }",
            (1, 15),
            "`gaps` takes numbers of logical pixels, not #nan",
            "write `gaps 6`, or `gaps inner=6 outer=12`, from 0 to 200",
        ),
        (
            "layout { default-column-width { proportion 1.5; }; }",
            (1, 33),
            "`proportion` takes one number from 0.05 to 1",
            "write `proportion 0.5`, or `fixed 1200`",
        ),
        (
            "layout { preset-column-widths; }",
            (1, 10),
            "`preset-column-widths` holds none: the defaults stay",
            "write `preset-column-widths { proportion 0.5; proportion 1; }`",
        ),
        (
            "cursor { size 0; }",
            (1, 15),
            "`size` takes a whole number of logical pixels from 1 to 512, not 0",
            "write `size 32`",
        ),
        (
            "cursor { size 24.5; }",
            (1, 15),
            "`size` takes a whole number of logical pixels from 1 to 512, not 24.5",
            "write `size 32`",
        ),
        (
            "cursor { size; }",
            (1, 10),
            "`size` lacks its value",
            "write `size 32`",
        ),
        (
            "cursor { size 24 25; }",
            (1, 18),
            "`size` takes one value",
            "write `size 32`",
        ),
        (
            "cursor { theme \"../../x\"; }",
            (1, 16),
            "\"../../x\" is no theme's name",
            "write the name of the theme's folder, such as `theme \"Adwaita\"`",
        ),
        (
            "animations { off #true; }",
            (1, 18),
            "`off` takes no value",
            "write `off` alone, or leave it out",
        ),
        (
            "animations { special-fade { curve \"ease_out_quad\"; }; }",
            (1, 35),
            "`curve` takes \"linear\" or \"ease-out-quad\" or \"ease-out-cubic\" or \"ease-out-expo\", not \"ease_out_quad\"",
            "write `curve \"ease-out-quad\"`",
        ),
        (
            "animations { view-movement { spring damping-ratio=1; }; }",
            (1, 30),
            "`stiffness` takes a number from 1 to 100000",
            "write `view-movement { spring damping-ratio=1 stiffness=800; }`",
        ),
        (
            "animations { view-movement { spring damping-ratio=1 stiffness=4; }; }",
            (1, 30),
            "this spring takes 5.0 s to cross the largest screen, more than 1.5 s",
            "raise its stiffness, or bring its damping ratio nearer to 1",
        ),
        (
            "input { keyboard { xkb { layout \"us,,ca\"; }; }; }",
            (1, 33),
            "\"us,,ca\" holds what no name of XKB does",
            "write XKB's names joined by commas, such as `layout \"us\"`",
        ),
        (
            "workspace 1",
            (1, 11),
            "`workspace` is named by a text, not 1",
            "write `workspace \"1\"`",
        ),
        (
            "workspace \"\"",
            (1, 11),
            "a workspace's name is empty",
            "write a name, such as \"1\"",
        ),
        (
            "environment { A 1; }",
            (1, 15),
            "the variable \"A\" takes one text",
            "write its value between quotes: `NIXOS_OZONE_WL \"1\"`",
        ),
        (
            "shell",
            (1, 1),
            "`shell` names no program",
            "write each part as a text: `shell \"program\" \"argument\"`",
        ),
        (
            "binds { }",
            (1, 1),
            "`binds` binds nothing: Yuna's own keys stay",
            "bind a key, such as `Mod+Q { close-window; }`, or take the block out",
        ),
    ] {
        let (settings, line, column, told, told_fix) = error(text);
        assert_eq!(
            ((line, column), told.as_str(), told_fix.as_str()),
            (place, what, fix),
            "{text}"
        );
        assert_eq!(settings, Settings::default(), "{text}");
    }
}

/// A setting whose value is known holds, whatever is wrong beside it.
#[test]
fn what_is_wrong_beside_a_value_leaves_the_value() {
    let (settings, _, column, what, _) = error("layout { gaps 6 round=#true; }");
    assert_eq!((settings.layout.gaps.inner, column), (6.0, 17));
    assert_eq!(what, "`gaps` has no property \"round\"");
    let (settings, _, _, what, _) = error("cursor { size 30; size 40; }");
    assert_eq!(settings.cursor.size, Some(30));
    assert_eq!(what, "`size` is given twice, first at line 1");
    let (settings, _, _, _, _) =
        error("layout { preset-column-widths { proportion 0.5; proportion 2; }; }");
    assert_eq!(settings.layout.preset_column_widths.len(), 1);
    let (settings, _, _, _, _) = error("output \"DP-1\" { mode \"big\"; scale 2; }");
    assert_eq!(settings.outputs[0].mode, None);
    assert_eq!(
        settings.outputs[0].scale.map(|scale| scale.get()),
        Some(2.0)
    );
    let (settings, _, _, what, _) = error("workspace \"a\"\nworkspace \"b\"\nworkspace \"a\"");
    assert_eq!(settings.workspaces.len(), 2);
    assert_eq!(what, "a workspace named \"a\" is given above");
}

/// A wrong line of `binds` binds nothing, its error names its key, and the others hold.
#[test]
fn a_wrong_line_of_the_keys_binds_nothing_and_the_others_hold() {
    for (line, what, fix) in [
        (
            "Mod+Z { close-windw; }",
            "\"Mod+Z\" binds nothing: \"close-windw\" is no action",
            "write `close-window`",
        ),
        (
            "Mod+Z { focus \"lefft\"; }",
            "\"Mod+Z\" binds nothing: `focus` takes \"left\", \"right\", \"up\" or \"down\"",
            "write `focus \"left\"`",
        ),
        (
            "Mod+Z { focus-workspace 1; }",
            "\"Mod+Z\" binds nothing: `focus-workspace` takes a workspace's name, such as \"1\"",
            "write `focus-workspace \"1\"`",
        ),
        (
            "Mod+Z { close-window; minimise; }",
            "\"Mod+Z\" binds nothing: a key does one action",
            "keep one, or bind another key",
        ),
        (
            "Mod+Z",
            "\"Mod+Z\" binds nothing: it has no action",
            "write `Mod+Q { close-window; }`",
        ),
        (
            "Mod+Z \"close-window\"",
            "\"Mod+Z\" binds nothing: an action goes between braces",
            "write `Mod+Q { close-window; }`",
        ),
        (
            "Mod+Z repeat=1 { close-window; }",
            "\"Mod+Z\" binds nothing: `repeat` takes #true or #false",
            "write `repeat=#true`",
        ),
        (
            "Mod+Z cooldown-ms=-1 { close-window; }",
            "\"Mod+Z\" binds nothing: `cooldown-ms` takes a whole number of milliseconds from 0 to 60000",
            "write `cooldown-ms=150`",
        ),
        (
            "Mod+Z allow-when-loked=#true { close-window; }",
            "`Mod+Z` has no property \"allow-when-loked\"",
            "write `allow-when-locked`",
        ),
        (
            "Super+Z { close-window; }",
            "\"Super+Z\" binds nothing: \"Super\" is no modifier",
            "write Mod",
        ),
        (
            "Ctrl+Alt+F2 { close-window; }",
            "\"Ctrl+Alt+F2\" binds nothing: Ctrl+Alt+F2 always changes the console",
            "name another key",
        ),
        (
            "mod+q { minimise; }",
            "the key Mod+Q is bound twice, first at line 2",
            "keep one of the two lines",
        ),
    ] {
        let text =
            format!("binds {{\n  Mod+Q {{ close-window; }}\n  {line}\n  Mod+W {{ minimise; }}\n}}");
        let (settings, told_line, _, told, told_fix) = error(&text);
        assert_eq!(
            (told_line, told.as_str(), told_fix.as_str()),
            (3, what, fix),
            "{line}"
        );
        let keys: Vec<String> = settings
            .bindings
            .iter()
            .map(|binding| binding.key.to_string())
            .collect();
        assert_eq!(keys, ["Mod+Q", "Mod+W"], "{line}");
    }
}

/// A block whose every line is wrong would leave the owner without a key.
#[test]
fn a_block_that_binds_nothing_leaves_yunas_own_keys() {
    let reading = read("binds {\n  Mod+Z { close-windw; }\n}");
    assert_eq!(reading.settings.bindings, Settings::default().bindings);
    assert_eq!(reading.errors().count(), 2);
}

/// Neither a word of a megabyte nor a control character reaches a terminal or a log.
#[test]
fn an_error_repeats_a_short_and_harmless_word() {
    for text in [
        format!("\"{}\" 1", "a".repeat(100_000)),
        format!(
            "binds {{ \"{}\" {{ close-window; }}; }}",
            "é".repeat(100_000)
        ),
        format!(
            "binds {{ Mod+Q \"{}\"=1 {{ close-window; }}; }}",
            "a".repeat(100_000)
        ),
        format!("environment {{ \"{}\" 1 2; }}", "a".repeat(100_000)),
        format!("cursor {{ size {}; }}", "9".repeat(100_000)),
        "\"\\u{1b}[31m\" 1".to_owned(),
        "binds { \"\\u{1b}[31m\" x=1; }".to_owned(),
        "environment { \"\\u{1b}[31m\" y=1; }".to_owned(),
    ] {
        for message in read(&text).messages {
            let told = message.to_string();
            assert!(told.len() < 1_000, "{} bytes", told.len());
            assert!(
                !told.replace('\n', "").contains(char::is_control),
                "{told:?}"
            );
        }
    }
}

/// The same of a text that is no KDL, whose error comes from its reader.
#[test]
fn an_error_of_the_text_itself_is_short() {
    for text in [
        "a".repeat(1 << 20),
        format!("a #{}", "b".repeat(1_000_000)),
        format!("a 1{}", "é".repeat(500_000)),
    ] {
        let told = match yuna_config::read(&text, &rest_time) {
            Ok(reading) => reading.messages[0].to_string(),
            Err(error) => error.to_string(),
        };
        assert!(told.len() < 2_000, "{} bytes", told.len());
        if text.starts_with("a ") {
            assert!(told.contains(" is no "), "it says why: {told}");
        }
    }
}

#[test]
fn a_file_with_a_thousand_errors_tells_the_first_ones_and_counts_the_rest() {
    let text = "nothing\n".repeat(1_000);
    let reading = read(&text);
    assert_eq!(reading.messages.len(), MAX_ERRORS);
    assert_eq!(reading.errors_left_out, 1_000 - MAX_ERRORS);
    assert_eq!(reading.settings, Settings::default());
}

/// An empty name of XKB's says what holds without it; an empty layout says nothing.
#[test]
fn an_empty_variant_and_no_option_are_read() {
    let reading = read("input { keyboard { xkb { variant \"\"; options \"\"; }; }; }");
    assert_eq!(reading.errors().count(), 0);
    assert_eq!(reading.settings, Settings::default());
    error("input { keyboard { xkb { layout \"\"; }; }; }");
}

#[test]
fn a_file_describes_100_monitors_at_most() {
    let text: String = (0..=MAX_OUTPUTS)
        .map(|name| format!("output \"{name}\"\n"))
        .collect();
    let (settings, line, ..) = error(&text);
    assert_eq!(settings.outputs.len(), MAX_OUTPUTS);
    assert_eq!(line as usize, MAX_OUTPUTS + 1);
}

#[test]
fn a_file_names_100_workspaces_at_most() {
    let text: String = (0..=MAX_WORKSPACES)
        .map(|name| format!("workspace \"{name}\"\n"))
        .collect();
    let (settings, line, ..) = error(&text);
    assert_eq!(settings.workspaces.len(), MAX_WORKSPACES);
    assert_eq!(line as usize, MAX_WORKSPACES + 1);
}

/// What is no KDL, or holds nothing, says one error and gives no settings: whoever reads files then takes
/// the last one that could be read.
#[test]
fn a_file_cut_emptied_or_huge_gives_no_settings() {
    let example = include_str!("../../../docs/example.kdl");
    let cut = &example[..example.find("Mod+Shift+K").expect("a key") + 13];
    let deep = "a {".repeat(100_000);
    let huge = "// nothing\n".repeat(100_000);
    let many = "a\n".repeat(100_000);
    let zeros = "\0".repeat(4_096);
    for text in [
        "",
        " \n\t",
        "\u{feff}",
        cut,
        &deep,
        &huge,
        &many,
        &zeros,
        "{\"gaps\": 6}",
    ] {
        let refused = yuna_config::read(text, &rest_time);
        let error = refused.expect_err(&text[..text.len().min(20)]);
        assert_eq!(error.severity, Severity::Error);
        assert!(!error.fix.is_empty());
    }
    assert_eq!(read("// Every default.").settings, Settings::default());
}
