//! What a description may not say, and that nothing it says makes the generator crash.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use yuna_wayland_generator::{Protocol, write};

/// A description that uses each part of the language.
const WHOLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<protocol name="test">
  <copyright>Someone</copyright>
  <description summary="tests">Words.</description>
  <interface name="test_thing" version="3" frozen="false">
    <description summary="a [thing] of `tests` &lt;b&gt;">Words.</description>
    <enum name="error"><entry name="late" value="0x1" summary="too late" since="2" deprecated-since="3"/></enum>
    <enum name="90" bitfield="true"><entry name="self" value="1"/><entry name="2x" value="6" since="3"/></enum>
    <request name="destroy" type="destructor"/>
    <request name="type">
      <arg name="fn" type="int" enum="error"/>
      <arg name="b" type="uint" enum="test_thing.90"/>
      <arg name="c" type="fixed"/>
      <arg name="d" type="string" allow-null="true"/>
      <arg name="e" type="object" interface="test_thing"/>
      <arg name="f" type="object" interface="test_thing" allow-null="true"/>
      <arg name="g" type="new_id" interface="test_thing"/>
      <arg name="h" type="array"/>
      <arg name="i" type="fd"><description summary="a file"/></arg>
    </request>
    <event name="said" since="2" deprecated-since="3"><arg name="self" type="string"/></event>
  </interface>
</protocol>
"#;

/// Reads a description and writes its code. What refuses it, in words.
fn generated(text: &str) -> Result<String, String> {
    let protocol = Protocol::read(text).map_err(|error| error.to_string())?;
    write(&protocol, &[]).map_err(|error| error.to_string())
}

#[test]
fn a_description_that_uses_everything_is_written() {
    let code = generated(WHOLE).expect("written");
    let code = yuna_wayland_generator::format(&code).expect("code that rustfmt reads");
    for expected in [
        "// Someone",
        "/// `test_thing`: a \\[thing\\] of \\`tests\\` \\<b\\>",
        "pub struct _90(u32);",
        "pub const SELF: Self = Self(1);",
        "wire::is_known(raw, version, &[(1, 0x1), (3, 0x6)])",
        "(1, 2..) => Self::Late,",
        "r#fn: i32,",
        "d: Option<&'a [u8]>,",
        "i: std::os::fd::OwnedFd,",
        "self_: &'a [u8],",
        "/// Since version 2. Advised against since version 3.",
    ] {
        assert!(code.contains(expected), "no {expected:?} in\n{code}");
    }
}

/// Each makes one change in [`WHOLE`].
#[test]
fn what_no_protocol_says_is_refused() {
    for (part, instead, refusal) in [
        ("<protocol name=\"test\">", "<protocol>", "has no name"),
        (
            "<protocol name=\"test\">",
            "<protocol name=\"test\" x=\"\">",
            "unknown attribute",
        ),
        (
            "<copyright>Someone</copyright>",
            "<licence/>",
            "unknown `licence`",
        ),
        ("version=\"3\" frozen", "frozen", "no version"),
        ("version=\"3\" frozen", "version=\"0\" frozen", "no version"),
        ("version=\"3\" frozen", "version=\"03\" frozen", "no number"),
        ("version=\"3\" frozen", "version=\"+3\" frozen", "no number"),
        (
            "version=\"3\" frozen",
            "version=\"4294967295\" frozen",
            "no version",
        ),
        (
            "version=\"3\" frozen",
            "version=\"4294967296\" frozen",
            "no number",
        ),
        (
            "version=\"3\" frozen",
            "version=\"1\" frozen",
            "does not have",
        ),
        ("frozen=\"false\"", "frozen=\"yes\"", "neither"),
        ("frozen=\"false\"", "frozen=\"true\"", "not of version 1"),
        ("name=\"said\"", "name=\"destroy\"", "does not end"),
        ("Someone", "Some<b/>one", "unknown `b`"),
        ("<copyright>", "<copyright x=\"\">", "unknown attribute"),
        (
            "</copyright>",
            "</copyright><copyright/>",
            "a second `copyright`",
        ),
        ("</copyright>", "</copyright>words", "holds a text"),
        (
            "<description summary=\"tests\">",
            "<description>",
            "without its summary",
        ),
        (
            "<description summary=\"a file\"/>",
            "<description/>",
            "without its summary",
        ),
        (
            "<description summary=\"a file\"/>",
            "<description summary=\"a\"/><description summary=\"b\"/>",
            "a second `description`",
        ),
        (
            "</protocol>",
            "<interface name=\"wire\" version=\"1\"/></protocol>",
            "would be named `wire`",
        ),
        (
            "<enum name=\"90\" bitfield",
            "<enum name=\"fn_once\"><entry name=\"a\" value=\"0\"/></enum><enum name=\"90\" bitfield",
            "would be named `FnOnce`",
        ),
        (
            "name=\"test_thing\" version",
            "name=\"3d\" version",
            "not one",
        ),
        (
            "name=\"test_thing\" version",
            "name=\"a-b\" version",
            "not one",
        ),
        (
            "name=\"test_thing\" version",
            "name=\"é\" version",
            "not one",
        ),
        (
            "name=\"test_thing\" version",
            "name=\"\" version",
            "not one",
        ),
        ("destroy\" type=\"destructor\"", "destroy\"", "does not end"),
        (
            "destroy\" type=\"destructor\"",
            "destroy\" type=\"end\"",
            "no known type",
        ),
        ("name=\"type\"", "name=\"destroy\"", "does not end"),
        (
            "name=\"b\" type=\"uint\"",
            "name=\"b\" type=\"int\"",
            "it has a sign",
        ),
        (
            "name=\"b\" type=\"uint\"",
            "name=\"b\" type=\"fixed\"",
            "no whole number",
        ),
        ("name=\"b\" type=\"uint\"", "name=\"b\"", "no known type"),
        (
            "name=\"b\" type=\"uint\"",
            "name=\"b\" type=\"u32\"",
            "no known type",
        ),
        (
            "name=\"b\" type=\"uint\"",
            "name=\"c\" type=\"uint\"",
            "the name `c`",
        ),
        (
            "name=\"c\" type=\"fixed\"",
            "name=\"B\" type=\"fixed\"",
            "would be named `b`",
        ),
        (
            "name=\"c\" type=\"fixed\"",
            "name=\"c\" type=\"fixed\" interface=\"a\"",
            "no object",
        ),
        (
            "name=\"c\" type=\"fixed\"",
            "name=\"c\" type=\"fixed\" allow-null=\"true\"",
            "neither",
        ),
        (
            "type=\"array\"",
            "type=\"array\" allow-null=\"true\"",
            "neither",
        ),
        (
            "type=\"new_id\" interface=\"test_thing\"",
            "type=\"new_id\"",
            "no interface",
        ),
        (
            "type=\"new_id\" interface=\"test_thing\"",
            "type=\"new_id\" interface=\"b\"",
            "no interface `b`",
        ),
        (
            "enum=\"error\"",
            "enum=\"b\"",
            "no enumeration `test_thing.b`",
        ),
        (
            "enum=\"error\"",
            "enum=\"b.error\"",
            "no enumeration `b.error`",
        ),
        ("enum=\"error\"", "enum=\"a.b.c\"", "no name"),
        (
            "<enum name=\"90\" bitfield",
            "<enum name=\"request\"><entry name=\"a\" value=\"0\"/></enum><enum name=\"90\" bitfield",
            "would be named `Request`",
        ),
        ("name=\"error\"", "name=\"90\"", "the name `90`"),
        ("value=\"0x1\"", "value=\"-1\"", "no number"),
        ("value=\"0x1\"", "value=\"0x\"", "no number"),
        ("value=\"0x1\"", "value=\"\"", "no number"),
        ("value=\"0x1\"", "", "no value"),
        ("value=\"6\"", "value=\"1\"", "one value"),
        ("name=\"2x\"", "name=\"SELF\"", "would be named `SELF`"),
        (
            "<entry name=\"self\" value=\"1\"/><entry name=\"2x\" value=\"6\" since=\"3\"/>",
            "",
            "no entry",
        ),
        (
            "since=\"2\" deprecated-since=\"3\"/>",
            "since=\"3\" deprecated-since=\"3\"/>",
            "before it is there",
        ),
        (
            "since=\"2\" deprecated-since=\"3\"/>",
            "since=\"2\" deprecated-since=\"4\"/>",
            "does not have",
        ),
        (
            "since=\"2\" deprecated-since=\"3\"/>",
            "since=\"0\"/>",
            "does not have",
        ),
        (
            "name=\"self\" type=\"string\"",
            "name=\"send_as\" type=\"string\"",
            "the generator's own",
        ),
        (
            "</protocol>",
            "<interface name=\"test_thing\" version=\"1\"/></protocol>",
            "the name `test_thing`",
        ),
    ] {
        assert_eq!(WHOLE.matches(part).count(), 1, "{part}");
        let error = generated(&WHOLE.replace(part, instead)).expect_err(instead);
        assert!(error.contains(refusal), "{instead}: {error}");
    }
}

/// Each would hide what the code of its interface means by the same name.
#[test]
fn an_enumeration_takes_no_name_that_the_code_uses() {
    for name in [
        "request",
        "event",
        "option",
        "some",
        "none",
        "result",
        "ok",
        "err",
        "fn_once",
        "INTERFACE",
        "PLACE",
        "self",
    ] {
        let enumeration = format!("<enum name=\"{name}\"><entry name=\"a\" value=\"0\"/></enum>");
        let text = WHOLE.replace(
            "<enum name=\"90\"",
            &format!("{enumeration}<enum name=\"90\""),
        );
        let error = generated(&text).expect_err(name);
        assert!(error.contains("would be named"), "{name}: {error}");
    }
}

#[test]
fn a_message_has_as_many_arguments_as_libwayland_carries() {
    let with = |count: usize| {
        let arguments: String = (0..count)
            .map(|at| format!("<arg name=\"a{at}\" type=\"int\"/>"))
            .collect();
        generated(&format!(
            "<protocol name='p'><interface name='i' version='1'><event name='e'>{arguments}</event></interface></protocol>"
        ))
    };
    assert!(with(20).is_ok());
    assert!(with(21).expect_err("too many").contains("more than 20"));
}

/// The largest that the reader of XML takes, and one nested without end.
#[test]
fn a_huge_description_ends_soon() {
    let start = Instant::now();
    let requests: String = (0..=1 << 16)
        .map(|at| format!("<request name='r{at}'/>"))
        .collect();
    let of = |held: &str| {
        format!("<protocol name='p'><interface name='i' version='1'>{held}</interface></protocol>")
    };
    assert!(
        generated(&of(&requests))
            .expect_err("too many")
            .contains("too many")
    );
    assert!(
        generated(&of(&" ".repeat(16 << 20)))
            .expect_err("too long")
            .contains("bytes")
    );
    let nested = "<protocol name='p'>".repeat(1 << 18);
    assert!(generated(&nested).expect_err("too deep").contains("nested"));
    assert!(start.elapsed() < Duration::from_secs(20));
}

proptest! {
    /// Pieces taken away, doubled, or moved: whatever is read is written, or refused in words.
    #[test]
    fn a_damaged_description_never_crashes(
        damages in prop::collection::vec((0..WHOLE.len(), 0..40usize, 0..WHOLE.len(), any::<bool>()), 1..4)
    ) {
        let mut text = WHOLE.as_bytes().to_vec();
        for (from, length, to, taken) in damages {
            let from = from.min(text.len());
            let piece = text[from..(from + length).min(text.len())].to_vec();
            if taken {
                text.drain(from..from + piece.len());
            }
            let to = to.min(text.len());
            text.splice(to..to, piece);
        }
        // The description is ASCII, and so is every piece.
        let text = String::from_utf8(text).expect("ASCII");
        let _ = generated(&text);
    }
}
