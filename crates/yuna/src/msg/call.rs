//! `yuna msg call`: one of MCP's tools, called on an agent's seat from a script.
//!
//! The command line is read against the tools' own schemas ([`yuna_mcp::tool_definitions`]), so
//! that a tool or an argument is written once: `ACTION` alone is the argument `action`,
//! `--max-bytes 10` the argument `max_bytes`, a list is an option given again for each item, and
//! what follows `--` is `spawn`'s `command`. Whether an argument goes with an action is the
//! tool's to say, as it says it to an agent.

use std::ffi::OsString;
use std::path::PathBuf;

use serde_json::{Map, Value, json};

/// A tool's call, as the command line gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// The tool's name.
    pub tool: String,
    /// Its arguments, as MCP takes them.
    pub arguments: Map<String, Value>,
    /// Where a capture's image goes: `--to`.
    pub to: Option<PathBuf>,
}

impl Call {
    /// The socket's request that asks it.
    pub fn request(&self) -> Value {
        json!({ "kind": "call", "tool": self.tool, "arguments": self.arguments })
    }
}

/// The definition of the tool `name`, or a usage error that names them all.
fn definition(name: &str) -> Result<Value, String> {
    let Value::Array(tools) = yuna_mcp::tool_definitions() else {
        return Err("msg call: this yuna has no tools".to_owned());
    };
    let names: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    tools
        .into_iter()
        .find(|tool| tool["name"] == name)
        .ok_or_else(|| format!("msg call: no tool {name:?}: {}", names.join(", ")))
}

/// Reads a call from the arguments that follow `call`; a usage error says what is wrong. `json`
/// says whether the reply is printed as it came, a capture's image within it.
pub fn read(arguments: &[&OsString], json: bool) -> Result<Call, String> {
    let texts: Vec<&str> = arguments
        .iter()
        .map(|argument| {
            argument
                .to_str()
                .ok_or_else(|| format!("msg call: {argument:?} is not UTF-8"))
        })
        .collect::<Result<_, _>>()?;
    let Some((&tool, rest)) = texts.split_first() else {
        return Err("msg call needs a tool: see yuna msg call --help".to_owned());
    };
    let definition = definition(tool)?;
    let properties = &definition["inputSchema"]["properties"];
    let failed = |reason: String| format!("msg call {tool}: {reason}");
    let mut arguments = Map::new();
    let mut to = None;
    let mut rest = rest.iter().copied().peekable();
    if let Some(action) = rest.next_if(|word| !word.starts_with("--")) {
        if properties.get("action").is_none() {
            return Err(failed(format!("{action:?} is not an option, --NAME VALUE")));
        }
        arguments.insert("action".to_owned(), json!(action));
    }
    while let Some(option) = rest.next() {
        if option == "--" {
            if properties.get("command").is_none() {
                return Err(failed("-- goes before spawn's command alone".to_owned()));
            }
            arguments.insert("command".to_owned(), json!(rest.collect::<Vec<_>>()));
            break;
        }
        let Some(name) = option.strip_prefix("--") else {
            return Err(failed(format!("{option:?} is not an option, --NAME VALUE")));
        };
        if name == "to" && tool == "capture" {
            let file = rest
                .next()
                .ok_or_else(|| failed("--to needs a file".to_owned()))?;
            if to.replace(PathBuf::from(file)).is_some() {
                return Err(failed("--to is given twice".to_owned()));
            }
            continue;
        }
        let name = name.replace('-', "_");
        let Some(schema) = properties.get(&name) else {
            return Err(failed(format!(
                "no option {option}: see yuna msg call {tool} --help"
            )));
        };
        let value = if schema["type"] == "boolean" {
            // `--hdr` alone is true.
            match rest.next_if(|word| matches!(*word, "true" | "false")) {
                Some(word) => json!(word == "true"),
                None => json!(true),
            }
        } else {
            let text = rest
                .next()
                .ok_or_else(|| failed(format!("{option} needs a value")))?;
            value(schema, text)
                .map_err(|expected| failed(format!("{option} {text:?}: {expected} was expected")))?
        };
        add(&mut arguments, name, value)
            .map_err(|()| failed(format!("{option} is given twice")))?;
    }
    if tool == "capture" && to.is_none() && !json {
        return Err(failed(
            "--to FILE says where the image goes, a PNG; with --json, it is in the reply"
                .to_owned(),
        ));
    }
    Ok(Call {
        tool: tool.to_owned(),
        arguments,
        to,
    })
}

/// Adds `value` as the argument `name`: a list or an object given again grows, anything else is
/// given once.
fn add(arguments: &mut Map<String, Value>, name: String, value: Value) -> Result<(), ()> {
    match (arguments.get_mut(&name), value) {
        (None, value) => {
            arguments.insert(name, value);
            Ok(())
        }
        (Some(Value::Array(held)), Value::Array(more)) => {
            held.extend(more);
            Ok(())
        }
        (Some(Value::Object(held)), Value::Object(more)) => {
            held.extend(more);
            Ok(())
        }
        _ => Err(()),
    }
}

/// `text` as a value of `schema`'s type; what was expected otherwise.
fn value(schema: &Value, text: &str) -> Result<Value, &'static str> {
    match schema["type"].as_str() {
        Some("integer") => text
            .parse::<i64>()
            .map(|number| json!(number))
            .map_err(|_| "a whole number"),
        Some("number") => text
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .map(|number| json!(number))
            .ok_or("a number"),
        // One item: the option is given again for the next.
        Some("array") => Ok(json!([value(&schema["items"], text)?])),
        Some("object") => match schema.get("properties") {
            // Named by the caller, such as `env`: one NAME=VALUE at a time.
            None => {
                let (name, value) = text.split_once('=').ok_or("NAME=VALUE")?;
                Ok(json!({ name: value }))
            }
            Some(properties) => {
                let mut object = Map::new();
                for pair in text.split(',') {
                    let (name, text) = pair.split_once('=').ok_or("NAME=VALUE,…")?;
                    let schema = properties.get(name).ok_or("NAME=VALUE,… of its names")?;
                    object.insert(name.to_owned(), value(schema, text)?);
                }
                Ok(Value::Object(object))
            }
        },
        _ => Ok(json!(text)),
    }
}

/// What `yuna msg call --help` prints, or `yuna msg call TOOL --help` for `tool`.
pub fn help(tool: Option<&str>) -> Result<String, String> {
    let Some(tool) = tool else {
        let mut text = String::from(
            "Call one of MCP's tools on the agent's seat whose socket is asked.\n\n\
             Usage: yuna msg [--json] call TOOL [ACTION] [--ARGUMENT VALUE]... [-- COMMAND...]\n\
             \x20      yuna msg call TOOL --help\n\nTools, and their actions:\n",
        );
        text.push_str(&tools_listed());
        return Ok(text);
    };
    let definition = definition(tool)?;
    let schema = &definition["inputSchema"];
    let mut text = format!(
        "{}\n\nArguments, seat the socket's own when left out:\n",
        wrapped(definition["description"].as_str().unwrap_or_default(), 0)
    );
    for (name, property) in schema["properties"].as_object().into_iter().flatten() {
        if name == "action" {
            text.push_str(&format!("  ACTION: {}\n", choices(property)));
            continue;
        }
        let value = match property["type"].as_str() {
            Some("boolean") => " [true|false]".to_owned(),
            Some("integer") => " INTEGER".to_owned(),
            Some("number") => " NUMBER".to_owned(),
            Some("array") => match fields(&property["items"]) {
                Some(fields) => format!(" {fields}, again for each"),
                None => " ITEM, again for each".to_owned(),
            },
            Some("object") => match fields(property) {
                Some(fields) => format!(" {fields}"),
                None => " NAME=VALUE, again for each".to_owned(),
            },
            _ if property.get("enum").is_some() => format!(" {}", choices(property)),
            _ => " TEXT".to_owned(),
        };
        let option = if name == "command" {
            "-- COMMAND...".to_owned()
        } else {
            format!("--{}{value}", name.replace('_', "-"))
        };
        text.push_str(&format!("  {option}\n"));
        if let Some(description) = property["description"].as_str() {
            text.push_str(&format!("{}\n", wrapped(description, 6)));
        }
    }
    if tool == "capture" {
        text.push_str("  --to FILE\n      where the image goes, a PNG; needed without --json\n");
    }
    Ok(text)
}

/// Every tool with its actions, a line each.
pub fn tools_listed() -> String {
    let mut text = String::new();
    for tool in yuna_mcp::tool_definitions()
        .as_array()
        .into_iter()
        .flatten()
    {
        let actions = &tool["inputSchema"]["properties"]["action"];
        text.push_str(
            format!(
                "  {:<14}{}",
                tool["name"].as_str().unwrap_or_default(),
                choices(actions)
            )
            .trim_end(),
        );
        text.push('\n');
    }
    text
}

/// How the fields that an object's schema names are written, `x=N,y=N`; none for one that names none.
fn fields(schema: &Value) -> Option<String> {
    let names = schema.get("properties")?.as_object()?.keys();
    let fields: Vec<String> = names.map(|name| format!("{name}=N")).collect();
    Some(fields.join(","))
}

/// The values a schema's `enum` takes, `a|b`.
fn choices(schema: &Value) -> String {
    let values: Vec<&str> = schema["enum"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    values.join("|")
}

/// `text` in lines of 90 columns at most, each after `indent` spaces.
fn wrapped(text: &str, indent: usize) -> String {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("one line at least");
        if line.is_empty() {
            line.push_str(word);
        } else if indent + line.chars().count() + 1 + word.chars().count() <= 90 {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_owned());
        }
    }
    let space = " ".repeat(indent);
    lines
        .iter()
        .map(|line| format!("{space}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The bytes of base64 `text`, as RFC 4648 writes them, padded: a capture's image in a reply.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let text = text.trim_end_matches('=').as_bytes();
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut bits = 0u32;
        for &byte in chunk {
            bits = bits << 6 | u32::from(digit(byte)?);
        }
        bits <<= 6 * (4 - chunk.len());
        bytes.extend_from_slice(&bits.to_be_bytes()[1..chunk.len()]);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(words: &[&str]) -> Result<Call, String> {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        read(&words.iter().collect::<Vec<_>>(), false)
    }

    fn arguments(words: &[&str]) -> Value {
        Value::Object(call(words).expect("a call").arguments)
    }

    /// Each type a schema gives is read from the command line as MCP takes it.
    #[test]
    fn a_call_is_read_against_its_tools_schema() {
        assert_eq!(
            arguments(&[
                "pointer",
                "click",
                "--capture",
                "3",
                "--x",
                "12.5",
                "--y",
                "-4"
            ]),
            json!({"action": "click", "capture": 3, "x": 12.5, "y": -4.0})
        );
        assert_eq!(
            arguments(&[
                "spawn",
                "start",
                "--env",
                "A=1",
                "--env",
                "B=x=y",
                "--accessibility",
                "--",
                "sh",
                "-c",
                "--help"
            ]),
            json!({"action": "start", "env": {"A": "1", "B": "x=y"}, "accessibility": true,
                   "command": ["sh", "-c", "--help"]})
        );
        assert_eq!(
            arguments(&[
                "events",
                "--kinds",
                "focus",
                "--kinds",
                "window_opened",
                "--wait-ms",
                "9"
            ]),
            json!({"kinds": ["focus", "window_opened"], "wait_ms": 9})
        );
        assert_eq!(
            arguments(&[
                "capture",
                "--region",
                "x=1,y=2,width=30,height=40",
                "--to",
                "a.png"
            ]),
            json!({"region": {"x": 1, "y": 2, "width": 30, "height": 40}})
        );
        assert_eq!(
            arguments(&[
                "touch",
                "move",
                "--fingers",
                "finger=0,x=1.5,y=2",
                "--fingers",
                "finger=1,x=3,y=4"
            ]),
            json!({"action": "move", "fingers": [
                {"finger": 0, "x": 1.5, "y": 2.0}, {"finger": 1, "x": 3.0, "y": 4.0}
            ]})
        );
        assert_eq!(
            arguments(&["windows", "--colour", "false", "--limit", "4"]),
            json!({"colour": false, "limit": 4})
        );
        assert_eq!(
            call(&["capture", "--to", "a.png"]).expect("a call").to,
            Some(PathBuf::from("a.png"))
        );
    }

    /// A list of objects says which fields each takes, as an object does.
    #[test]
    fn a_tools_help_names_an_items_fields() {
        for (tool, line) in [
            ("touch", "  --fingers finger=N,x=N,y=N, again for each\n"),
            ("events", "  --kinds ITEM, again for each\n"),
            ("spawn", "  --env NAME=VALUE, again for each\n"),
        ] {
            let help = help(Some(tool)).expect("a tool");
            assert!(help.contains(line), "{help}");
        }
    }

    #[test]
    fn a_wrong_call_is_a_usage_error() {
        for (words, why) in [
            (&[][..], "needs a tool"),
            (&["paint"], "no tool \"paint\""),
            (&["windows", "list"], "not an option"),
            (&["pointer", "click", "4"], "not an option"),
            (&["pointer", "click", "--z", "4"], "no option --z"),
            (&["pointer", "click", "--x"], "--x needs a value"),
            (
                &["pointer", "click", "--x", "left"],
                "a number was expected",
            ),
            (&["pointer", "click", "--x", "inf"], "a number was expected"),
            (
                &["pointer", "click", "--x", "1", "--x", "2"],
                "--x is given twice",
            ),
            (&["spawn", "start", "--env", "A"], "NAME=VALUE was expected"),
            (&["windows", "--", "sh"], "spawn's command alone"),
            (&["capture"], "--to FILE"),
            (
                &["capture", "--region", "x=1,z=2", "--to", "a"],
                "of its names",
            ),
            (&["windows", "--to", "a"], "no option --to"),
        ] {
            let error = call(words).expect_err("refused");
            assert!(error.contains(why), "{words:?}: {error}");
        }
    }

    #[test]
    fn base64_is_read_back() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (&[0xFF, 0xFE, 0xFD], "//79"),
        ] {
            assert_eq!(decode_base64(text).as_deref(), Some(bytes));
        }
        assert_eq!(decode_base64("Z"), None);
        assert_eq!(decode_base64("Z!=="), None);
    }
}
