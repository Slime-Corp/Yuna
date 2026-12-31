//! Yuna on a seat's session bus, the bus of the programs started with accessibility
//! ([ADR-0190](../../../../docs/adr/0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md)):
//! it owns `org.a11y.Bus`, as at-spi's bus launcher does on a desktop, and answers at once that
//! accessibility is on and where the seat's accessibility bus is. AccessKit, egui's among others,
//! turns its accessibility on only once that status says so, read on its session bus: its older
//! versions, egui 0.36's among them, once a screen reader runs, the newer ones once accessibility
//! is enabled ([survey](../../../../docs/survey.md#the-agents-toolbox)). Yuna says both: the
//! agent that reads the tree is the screen reader. Chromium reads it when its variables are not
//! set.
//!
//! | Call on `/org/a11y/bus` | Yuna's answer |
//! |---|---|
//! | `Properties.Get(ss)` of `org.a11y.Status`, `IsEnabled` or `ScreenReaderEnabled` | `true` |
//! | `Properties.GetAll(s)` of `org.a11y.Status` | both; of `org.a11y.Bus`, none |
//! | `Properties.Set(ssv)` | `PropertyReadOnly`: accessibility is on for every program on this bus, and only for them |
//! | `org.a11y.Bus.GetAddress()` | the seat's accessibility bus's address, the same while that bus starts again or is absent |
//! | `Peer.Ping()`, on any path | an empty reply, as the registry gives |
//!
//! Anything else that waits for a reply is refused: `UnknownObject` on another path,
//! `UnknownInterface` for an interface the object does not have, `UnknownMethod` for a method it
//! does not have, `UnknownProperty` for a property it does not have. Yuna sends nothing unasked
//! there, never `PropertiesChanged`: what it says never changes.

use std::collections::HashMap;

use crate::dbus::{
    Body, Kind, Message, PROPERTY_READ_ONLY, Refusal, UNKNOWN_INTERFACE, UNKNOWN_METHOD,
    UNKNOWN_OBJECT, UNKNOWN_PROPERTY, Variant, asked, encoded,
};

/// The name Yuna owns on each seat's session bus.
pub(super) const STATUS_NAME: &str = "org.a11y.Bus";
/// The one object Yuna serves there.
const OBJECT_PATH: &str = "/org/a11y/bus";
/// `GetAddress`'s interface.
const BUS: &str = "org.a11y.Bus";
/// The interface of the accessibility's status, two properties.
const STATUS: &str = "org.a11y.Status";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const PEER: &str = "org.freedesktop.DBus.Peer";

/// The status's properties and their values: accessibility on, and read as a screen reader does.
const STATUS_PROPERTIES: [(&str, bool); 2] = [("IsEnabled", true), ("ScreenReaderEnabled", true)];

/// Yuna's reply to `call`, a message on the session bus, when it is a method call that waits for
/// one; `accessibility_address` is the seat's accessibility bus's.
pub(super) fn answer(call: &Message, accessibility_address: &str) -> Option<Message> {
    if call.kind != Kind::MethodCall || !call.expects_reply() {
        return None;
    }
    let path = call.path.as_deref().unwrap_or_default();
    let interface = call.interface.as_deref().unwrap_or_default();
    let member = call.member.as_deref().unwrap_or_default();
    let reply = match (path, interface, member) {
        (_, PEER, "Ping") => Ok(Body::empty()),
        (OBJECT_PATH, BUS, "GetAddress") => encoded((accessibility_address,)),
        (OBJECT_PATH, PROPERTIES, "Get") => property(call),
        (OBJECT_PATH, PROPERTIES, "GetAll") => properties(call),
        (OBJECT_PATH, PROPERTIES, "Set") => Err((
            PROPERTY_READ_ONLY,
            "Yuna's accessibility status cannot be changed: accessibility is on for every \
             program on this bus"
                .to_owned(),
        )),
        (OBJECT_PATH, BUS | STATUS | PROPERTIES | PEER, _) => Err((
            UNKNOWN_METHOD,
            format!("Yuna's {OBJECT_PATH} has no {interface}.{member}"),
        )),
        (OBJECT_PATH, "", _) => Err((
            UNKNOWN_METHOD,
            format!("Yuna's {OBJECT_PATH} has no {member} without an interface"),
        )),
        (OBJECT_PATH, _, _) => Err((
            UNKNOWN_INTERFACE,
            format!("Yuna's {OBJECT_PATH} has no interface {interface}"),
        )),
        _ => Err((
            UNKNOWN_OBJECT,
            format!("Yuna has no object at {path} on this bus, only {OBJECT_PATH}"),
        )),
    };
    Some(match reply {
        Ok(body) => Message::method_return(call, body),
        Err((name, text)) => Message::error(call, name, &text),
    })
}

/// One property, as `Properties.Get(ss)` asks.
fn property(call: &Message) -> Result<Body, Refusal> {
    let (interface, name) = asked::<(String, String)>(call)?;
    match interface.as_str() {
        STATUS => {}
        BUS => return Err(no_property(&interface, &name)),
        _ => return Err(no_interface(&interface)),
    }
    let (_, value) = STATUS_PROPERTIES
        .into_iter()
        .find(|(known, _)| *known == name)
        .ok_or_else(|| no_property(&interface, &name))?;
    encoded((Variant::new(value),))
}

/// Every property of an interface, as `Properties.GetAll(s)` asks.
fn properties(call: &Message) -> Result<Body, Refusal> {
    let (interface,) = asked::<(String,)>(call)?;
    let properties: HashMap<&str, Variant> = match interface.as_str() {
        STATUS => STATUS_PROPERTIES
            .into_iter()
            .map(|(name, value)| (name, Variant::new(value)))
            .collect(),
        BUS => HashMap::new(),
        _ => return Err(no_interface(&interface)),
    };
    encoded((properties,))
}

fn no_interface(interface: &str) -> Refusal {
    (
        UNKNOWN_INTERFACE,
        format!("Yuna's {OBJECT_PATH} has no interface {interface}"),
    )
}

fn no_property(interface: &str, name: &str) -> Refusal {
    (
        UNKNOWN_PROPERTY,
        format!("{interface} has no property {name}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus::{INVALID_ARGS, NO_REPLY_EXPECTED};

    const ADDRESS: &str = "unix:path=/run/user/1000/yuna-mcp-7/seat-2.a11y/bus";

    /// A call from a program, as it arrives: encoded, then decoded, with a serial.
    fn call(path: &str, interface: &str, member: &str, body: Body) -> Message {
        let call = Message::method_call(STATUS_NAME, path, interface, member, body);
        let mut message = Message::decode(&call.encode(3).expect("encoded")).expect("decoded");
        message.sender = Some(":1.4".to_owned());
        message
    }

    /// Yuna's reply as the caller reads it.
    fn read(reply: Option<Message>) -> Message {
        let reply = reply.expect("a reply");
        Message::decode(&reply.encode(11).expect("encoded")).expect("decoded")
    }

    fn get(interface: &str, name: &str) -> Message {
        let body = Body::new((interface, name)).expect("a body");
        read(answer(&call(OBJECT_PATH, PROPERTIES, "Get", body), ADDRESS))
    }

    fn error_name(reply: &Message) -> Option<&str> {
        assert_eq!(reply.kind, Kind::Error, "{reply:?}");
        reply.error_name.as_deref()
    }

    /// AccessKit turns on only when one of them is true: `ScreenReaderEnabled` for its older
    /// versions, `IsEnabled` for the newer.
    #[test]
    fn get_says_accessibility_is_on_and_a_screen_reader_runs() {
        let enabled = get(STATUS, "IsEnabled");
        assert_eq!(enabled.kind, Kind::MethodReturn);
        let (value,) = enabled.body::<(Variant,)>().expect("a variant");
        assert_eq!(value, Variant::new(true));
        let (reader,) = get(STATUS, "ScreenReaderEnabled")
            .body::<(Variant,)>()
            .expect("a variant");
        assert_eq!(reader, Variant::new(true));
        assert_eq!(
            error_name(&get(STATUS, "Elsewhere")),
            Some(UNKNOWN_PROPERTY)
        );
        assert_eq!(error_name(&get(BUS, "IsEnabled")), Some(UNKNOWN_PROPERTY));
        assert_eq!(
            error_name(&get("org.example.Other", "IsEnabled")),
            Some(UNKNOWN_INTERFACE)
        );
        // A body of the wrong signature is refused for its arguments.
        let wrong = Body::new((STATUS,)).expect("a body");
        let reply = read(answer(
            &call(OBJECT_PATH, PROPERTIES, "Get", wrong),
            ADDRESS,
        ));
        assert_eq!(error_name(&reply), Some(INVALID_ARGS));
    }

    /// A proxy that caches its properties reads them all at once: both of the status's; the bus's
    /// interface has none.
    #[test]
    fn get_all_gives_the_status_whole() {
        let get_all = |interface: &str| {
            let body = Body::new((interface,)).expect("a body");
            read(answer(
                &call(OBJECT_PATH, PROPERTIES, "GetAll", body),
                ADDRESS,
            ))
        };
        let (status,) = get_all(STATUS)
            .body::<(HashMap<String, Variant>,)>()
            .expect("a dictionary");
        assert_eq!(status.len(), 2, "{status:?}");
        assert_eq!(status["IsEnabled"], Variant::new(true));
        assert_eq!(status["ScreenReaderEnabled"], Variant::new(true));
        let (bus,) = get_all(BUS)
            .body::<(HashMap<String, Variant>,)>()
            .expect("a dictionary");
        assert!(bus.is_empty(), "{bus:?}");
        assert_eq!(
            error_name(&get_all("org.example.Other")),
            Some(UNKNOWN_INTERFACE)
        );
    }

    /// No program turns accessibility off, or on, for the others: `Set` is refused.
    #[test]
    fn set_is_refused() {
        let body = Body::new((STATUS, "IsEnabled", Variant::new(false))).expect("a body");
        let reply = read(answer(&call(OBJECT_PATH, PROPERTIES, "Set", body), ADDRESS));
        assert_eq!(error_name(&reply), Some(PROPERTY_READ_ONLY));
        assert!(
            reply.error_text().contains("cannot be changed"),
            "{reply:?}"
        );
    }

    /// `GetAddress` names the seat's accessibility bus.
    #[test]
    fn get_address_names_the_accessibility_bus() {
        let reply = read(answer(
            &call(OBJECT_PATH, BUS, "GetAddress", Body::empty()),
            ADDRESS,
        ));
        assert_eq!(reply.kind, Kind::MethodReturn);
        assert_eq!(reply.body::<(String,)>().expect("a string").0, ADDRESS);
    }

    /// A method, an interface or an object Yuna does not have is refused with the error that
    /// names which; `Ping` is answered on any path, as the registry answers it.
    #[test]
    fn an_unknown_method_interface_or_object_is_refused() {
        let unknown = |path: &str, interface: &str, member: &str| {
            let reply = read(answer(
                &call(path, interface, member, Body::empty()),
                ADDRESS,
            ));
            reply.error_name.clone()
        };
        assert_eq!(
            unknown(OBJECT_PATH, BUS, "Shout").as_deref(),
            Some(UNKNOWN_METHOD)
        );
        assert_eq!(
            unknown(OBJECT_PATH, STATUS, "Enable").as_deref(),
            Some(UNKNOWN_METHOD)
        );
        assert_eq!(
            unknown(
                OBJECT_PATH,
                "org.freedesktop.DBus.Introspectable",
                "Introspect"
            )
            .as_deref(),
            Some(UNKNOWN_INTERFACE)
        );
        assert_eq!(
            unknown("/org/a11y/atspi/registry", BUS, "GetAddress").as_deref(),
            Some(UNKNOWN_OBJECT)
        );
        assert_eq!(
            unknown("/", STATUS, "IsEnabled").as_deref(),
            Some(UNKNOWN_OBJECT)
        );
        let ping = read(answer(
            &call("/anywhere", PEER, "Ping", Body::empty()),
            ADDRESS,
        ));
        assert_eq!(ping.kind, Kind::MethodReturn);
    }

    /// A call that asks for no reply, a reply, an error or a signal gets none.
    #[test]
    fn only_a_call_that_waits_is_answered() {
        let mut quiet = call(OBJECT_PATH, BUS, "GetAddress", Body::empty());
        quiet.flags |= NO_REPLY_EXPECTED;
        assert!(answer(&quiet, ADDRESS).is_none());
        let asked = call(OBJECT_PATH, BUS, "GetAddress", Body::empty());
        let returned = Message::method_return(&asked, Body::empty());
        assert!(answer(&returned, ADDRESS).is_none());
        let signal = Message::signal(OBJECT_PATH, STATUS, "Changed", Body::empty());
        assert!(answer(&signal, ADDRESS).is_none());
    }

    /// Each answer goes byte for byte as recorded, but for the two properties asked together, in no
    /// order.
    #[test]
    fn the_status_goes_as_recorded() {
        let property = |name: &str| Body::new((STATUS, name)).expect("a body");
        let asked = [
            (PEER, "Ping", Body::empty()),
            (BUS, "GetAddress", Body::empty()),
            (PROPERTIES, "Get", property("IsEnabled")),
            (PROPERTIES, "Get", property("Missing")),
            (PROPERTIES, "GetAll", Body::new((BUS,)).expect("a body")),
        ];
        let answers: Vec<(String, Message)> = asked
            .into_iter()
            .enumerate()
            .map(|(rank, (interface, member, body))| {
                let reply = answer(&call(OBJECT_PATH, interface, member, body), ADDRESS);
                (format!("status {rank} {member}"), reply.expect("a reply"))
            })
            .collect();
        crate::dbus::tests::assert_sent_as_recorded(&answers);
    }
}
