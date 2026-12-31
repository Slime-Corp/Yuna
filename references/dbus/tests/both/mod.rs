//! What the tests share: messages made of the same values by both clients.

#![allow(dead_code, reason = "each test file uses its part of it")]

use proptest::prelude::*;
use uwui_dbus::{ObjectPath, Variant};
use yuna_dbus_reference::replaced;
use zbus::wire::{OwnedObjectPath, Variant as OldVariant};

/// The same body, written by each client.
#[derive(Debug, Clone)]
pub struct Bodies {
    pub replaced: replaced::Body,
    pub uwui: uwui_dbus::Body,
}

/// A body of each shape that Yuna sends or reads, of `texts` and `numbers`.
pub fn bodies(texts: &[String], numbers: &[u32], fraction: f64) -> Vec<Bodies> {
    let text = |at: usize| texts.get(at).cloned().unwrap_or_default();
    let number = |at: usize| numbers.get(at).copied().unwrap_or_default();
    let signed = |at: usize| number(at).cast_signed();
    let path = |at: usize| format!("/a/n{}", number(at));
    let old_path = |at: usize| OwnedObjectPath::try_from(path(at)).expect("a path");
    let new_path = |at: usize| ObjectPath::new(path(at)).expect("a path");
    let flag = number(0) % 2 == 0;
    macro_rules! both {
        ($signature:literal, $old:expr, $new:expr) => {
            Bodies {
                replaced: replaced::Body::new($signature, $old).expect("a body"),
                uwui: uwui_dbus::Body::new($new).expect("a body"),
            }
        };
    }
    let old_references: Vec<_> = (0..numbers.len())
        .map(|at| (text(at), old_path(at)))
        .collect();
    let new_references: Vec<_> = (0..numbers.len())
        .map(|at| (text(at), new_path(at)))
        .collect();
    vec![
        Bodies {
            replaced: replaced::Body::empty(),
            uwui: uwui_dbus::Body::empty(),
        },
        both!("s", &text(0), (text(0),)),
        both!("u", &number(0), (number(0),)),
        both!("i", &signed(0), (signed(0),)),
        both!("b", &flag, (flag,)),
        both!("o", &old_path(0), (new_path(0),)),
        both!("su", &(text(0), number(0)), (text(0), number(0))),
        both!("ii", &(signed(0), signed(1)), (signed(0), signed(1))),
        both!("ss", &(text(0), text(1)), (text(0), text(1))),
        both!(
            "sss",
            &(text(0), text(1), text(2)),
            (text(0), text(1), text(2))
        ),
        both!("as", &texts.to_vec(), (texts.to_vec(),)),
        both!("au", &numbers.to_vec(), (numbers.to_vec(),)),
        both!(
            "(iiii)",
            &(signed(0), signed(1), signed(2), signed(3)),
            ((signed(0), signed(1), signed(2), signed(3)),)
        ),
        both!("(so)", &(text(0), old_path(0)), ((text(0), new_path(0)),)),
        both!("a(so)", &old_references, (new_references.clone(),)),
        both!("v", &OldVariant::from(text(0)), (Variant::new(text(0)),)),
        both!("v", &OldVariant::from(flag), (Variant::new(flag),)),
        both!(
            "v",
            &OldVariant::from(signed(0)),
            (Variant::new(signed(0)),)
        ),
        both!("v", &OldVariant::from(fraction), (Variant::new(fraction),)),
        both!(
            "a{sv}",
            &std::collections::HashMap::from([(text(0), OldVariant::from(number(0)))]),
            (std::collections::HashMap::from([(
                text(0),
                Variant::new(number(0))
            )]),)
        ),
        both!(
            "uoss",
            &(number(0), old_path(0), text(0), text(1)),
            (number(0), new_path(0), text(0), text(1))
        ),
        // `StartTransientUnit`'s, whose variants hold each type that Yuna gives systemd.
        both!(
            "ssa(sv)a(sa(sv))",
            &(
                text(0),
                "fail",
                vec![
                    ("PIDs", OldVariant::from(numbers.to_vec())),
                    ("Delegate", OldVariant::from(flag)),
                    ("MemoryMax", OldVariant::from(u64::from(number(1)) << 9)),
                ],
                Vec::<(String, Vec<(String, OldVariant<'_>)>)>::new()
            ),
            (
                text(0),
                "fail",
                vec![
                    ("PIDs", Variant::new(numbers.to_vec())),
                    ("Delegate", Variant::new(flag)),
                    ("MemoryMax", Variant::new(u64::from(number(1)) << 9)),
                ],
                Vec::<(String, Vec<(String, Variant)>)>::new()
            )
        ),
    ]
}

/// The same message, made by each client.
#[derive(Debug)]
pub struct Messages {
    pub replaced: replaced::Message,
    pub uwui: uwui_dbus::Message,
}

/// The names of a message's header, some of which break the rules.
#[derive(Debug, Clone)]
pub struct Names {
    pub destination: String,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub sender: Option<String>,
}

/// A message of each kind, of `names`, `body` and `flags`: a call, its reply, its error and a signal.
pub fn messages(names: &Names, body: &Bodies, flags: u8) -> Vec<Messages> {
    macro_rules! four {
        ($client:ident, $body:expr) => {{
            use $client::Message;
            let mut call = Message::method_call(
                &names.destination,
                &names.path,
                &names.interface,
                &names.member,
                $body,
            );
            call.serial = 77;
            call.flags = flags;
            call.sender = names.sender.clone();
            let reply = Message::method_return(&call, $body);
            let error = Message::error(&call, &names.interface, &names.member);
            let mut signal = Message::signal(&names.path, &names.interface, &names.member, $body);
            signal.sender = names.sender.clone();
            [call, reply, error, signal]
        }};
    }
    let replaced = four!(replaced, body.replaced.clone());
    let uwui = four!(uwui_dbus, body.uwui.clone());
    replaced
        .into_iter()
        .zip(uwui)
        .map(|(replaced, uwui)| Messages { replaced, uwui })
        .collect()
}

/// Texts that programs give: any but for the zero, which no string of D-Bus holds.
pub fn texts() -> impl Strategy<Value = Vec<String>> {
    proptest::collection::vec("[^\\x00]{0,12}", 0..5)
}

/// Names that hold to the rules, with now and then one that does not.
pub fn names() -> impl Strategy<Value = Names> {
    let bus_name = || {
        prop_oneof![
            6 => ":1\\.[0-9]{1,3}",
            4 => "[a-z_-]{1,4}(\\.[a-z0-9_]{1,4}){1,2}",
            1 => "[^\\x00]{0,6}",
        ]
    };
    (
        bus_name(),
        prop_oneof![8 => "(/[A-Za-z0-9_]{1,5}){1,3}", 1 => Just("/".to_owned()), 1 => "[/a.]{0,6}"],
        prop_oneof![8 => "[a-z]{1,4}(\\.[a-z0-9_]{1,4}){1,2}", 1 => "[^\\x00]{0,6}"],
        prop_oneof![8 => "[A-Za-z_][A-Za-z0-9_]{0,8}", 1 => "[^\\x00]{0,6}"],
        proptest::option::of(bus_name()),
    )
        .prop_map(|(destination, path, interface, member, sender)| Names {
            destination,
            path,
            interface,
            member,
            sender,
        })
}
