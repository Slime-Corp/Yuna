//! A protocol's description, from its XML.
//!
//! What it does not know, an element, an attribute or a value, is refused rather than passed over: it may change
//! what goes on the wire. It is as strict as `wayland-scanner`, or more.

use std::collections::HashSet;

use uwui_xml::{Element, Error};

use crate::model::{Argument, Entry, Enumeration, Interface, Kind, Message, Protocol};

/// The most arguments of a message that libwayland carries, one written as three counted so.
const MAX_ARGUMENTS: usize = 20;

/// The most requests or events of an interface: a message's number has 16 bits.
const MAX_MESSAGES: usize = 1 << 16;

impl Protocol {
    /// Reads the description of a protocol.
    ///
    /// # Errors
    ///
    /// The first place where `text` is not well-formed XML, passes the reader's limits, or says what no protocol does.
    pub fn read(text: &str) -> Result<Self, Error> {
        let document = uwui_xml::read(text)?;
        Reader { text }.protocol(document.root())
    }
}

/// What the attributes of a message, an argument or an entry are read against.
#[derive(Clone, Copy)]
struct Within<'a> {
    interface: &'a str,
    version: u32,
}

struct Reader<'t> {
    text: &'t str,
}

impl Reader<'_> {
    fn protocol(&self, root: Element<'_, '_>) -> Result<Protocol, Error> {
        if root.name() != "protocol" {
            return Err(self.fault(root, format!("`{}` is not a protocol", root.name())));
        }
        self.knows(root, &["name"], &["copyright", "description", "interface"])?;
        self.description(root)?;
        let interfaces = self.all(root, "interface", |element| self.interface(element))?;
        self.distinct(root, "interface", interfaces.iter().map(|it| &*it.name))?;
        let copyright = self.only(root, "copyright")?;
        if let Some(copyright) = copyright {
            self.holds(copyright, &[], &[])?;
        }
        Ok(Protocol {
            name: self.name(root)?,
            copyright: copyright.map_or_else(String::new, |it| it.text().into_owned()),
            interfaces,
        })
    }

    fn interface(&self, element: Element<'_, '_>) -> Result<Interface, Error> {
        self.knows(
            element,
            &["name", "version", "frozen"],
            &["description", "request", "event", "enum"],
        )?;
        let frozen = self.flag(element, "frozen")?;
        let name = self.name(element)?;
        let version = self.number(element, "version")?.unwrap_or(0);
        if !(1..=i32::MAX.cast_unsigned()).contains(&version) {
            return Err(self.fault(element, format!("`{name}` has no version from 1")));
        }
        if frozen && version != 1 {
            return Err(self.fault(
                element,
                format!("`{name}` is frozen, and is not of version 1"),
            ));
        }
        let within = Within {
            interface: &name,
            version,
        };
        let messages = |of: &str| {
            let messages = self.all(element, of, |message| self.message(message, within))?;
            self.distinct(element, of, messages.iter().map(|it| &*it.name))?;
            if messages.len() > MAX_MESSAGES {
                return Err(self.fault(element, format!("`{name}` has too many of `{of}`")));
            }
            Ok(messages)
        };
        let (requests, events) = (messages("request")?, messages("event")?);
        let enumerations = self.all(element, "enum", |it| self.enumeration(it, within))?;
        self.distinct(element, "enum", enumerations.iter().map(|it| &*it.name))?;
        Ok(Interface {
            summary: self.summary(element)?,
            version,
            requests,
            events,
            enumerations,
            name,
        })
    }

    fn message(&self, element: Element<'_, '_>, within: Within<'_>) -> Result<Message, Error> {
        self.knows(
            element,
            &["name", "type", "since", "deprecated-since"],
            &["description", "arg"],
        )?;
        let name = self.name(element)?;
        let destructor = match element.attribute("type").as_deref() {
            None => false,
            Some("destructor") => true,
            Some(other) => {
                return Err(self.fault(element, format!("`{name}` is of no known type, `{other}`")));
            }
        };
        if name == "destroy" && !destructor {
            return Err(self.fault(element, "`destroy` does not end its object"));
        }
        let arguments = self.all(element, "arg", |it| self.argument(it, within))?;
        self.distinct(element, "arg", arguments.iter().map(|it| &*it.name))?;
        let untyped = |it: &&Argument| it.kind == Kind::NewObject { interface: None };
        if arguments.len() + 2 * arguments.iter().filter(untyped).count() > MAX_ARGUMENTS {
            let fault = format!("`{name}` has more than {MAX_ARGUMENTS} arguments");
            return Err(self.fault(element, fault));
        }
        let (since, deprecated_since) = self.versions(element, within)?;
        Ok(Message {
            since,
            deprecated_since,
            destructor,
            summary: self.summary(element)?,
            arguments,
            name,
        })
    }

    fn argument(&self, element: Element<'_, '_>, within: Within<'_>) -> Result<Argument, Error> {
        self.knows(
            element,
            &["name", "type", "summary", "interface", "allow-null", "enum"],
            &["description"],
        )?;
        let name = self.name(element)?;
        let fault = |what: &str| self.fault(element, format!("the argument `{name}` {what}"));
        let interface = match element.attribute("interface") {
            Some(interface) if is_a_name(&interface) => Some(interface.into_owned()),
            Some(_) => return Err(fault("has an interface that is no name")),
            None => None,
        };
        let nullable = self.flag(element, "allow-null")?;
        let (typed, may_be_absent) = (interface.is_some(), nullable);
        let kind = match element.attribute("type").as_deref() {
            Some("int") => Kind::Int,
            Some("uint") => Kind::Uint,
            Some("fixed") => Kind::Fixed,
            Some("string") => Kind::Text { nullable },
            Some("object") => Kind::Object {
                nullable,
                interface,
            },
            Some("new_id") => Kind::NewObject { interface },
            Some("array") => Kind::Array,
            Some("fd") => Kind::Descriptor,
            _ => return Err(fault("is of no known type")),
        };
        if typed && !matches!(kind, Kind::Object { .. } | Kind::NewObject { .. }) {
            return Err(fault("has an interface, and is no object"));
        }
        // An array may be too for `wayland-scanner`, but the wire does not tell none from an empty one.
        if may_be_absent && !matches!(kind, Kind::Object { .. } | Kind::Text { .. }) {
            return Err(fault("may be absent, and is neither an object nor a text"));
        }
        let enumeration = match element.attribute("enum") {
            Some(path) => {
                let (interface, name) = path.split_once('.').unwrap_or((within.interface, &path));
                if !is_a_name(interface) || !is_the_end_of_a_name(name) {
                    return Err(fault("has an enumeration that is no name"));
                }
                if !matches!(kind, Kind::Int | Kind::Uint) {
                    return Err(fault("has an enumeration, and is no whole number"));
                }
                Some((interface.to_owned(), name.to_owned()))
            }
            None => None,
        };
        Ok(Argument {
            summary: self.summary(element)?,
            kind,
            enumeration,
            name,
        })
    }

    fn enumeration(
        &self,
        element: Element<'_, '_>,
        within: Within<'_>,
    ) -> Result<Enumeration, Error> {
        self.knows(
            element,
            &["name", "since", "bitfield"],
            &["description", "entry"],
        )?;
        let name = self.later_name(element)?;
        // Checked alone: as for `wayland-scanner`, each entry has its own, and is of every version without one.
        self.versions(element, within)?;
        let entries = self.all(element, "entry", |it| self.entry(it, within))?;
        if entries.is_empty() {
            return Err(self.fault(element, format!("`{name}` has no entry")));
        }
        self.distinct(element, "entry", entries.iter().map(|it| &*it.name))?;
        let values = entries.iter().map(|it| it.value);
        if values.collect::<HashSet<_>>().len() < entries.len() {
            return Err(self.fault(element, format!("two entries of `{name}` have one value")));
        }
        Ok(Enumeration {
            bitfield: self.flag(element, "bitfield")?,
            summary: self.summary(element)?,
            entries,
            name,
        })
    }

    fn entry(&self, element: Element<'_, '_>, within: Within<'_>) -> Result<Entry, Error> {
        self.knows(
            element,
            &["name", "value", "summary", "since", "deprecated-since"],
            &["description"],
        )?;
        let name = self.later_name(element)?;
        let Some(value) = self.number(element, "value")? else {
            return Err(self.fault(element, format!("the entry `{name}` has no value")));
        };
        let (since, deprecated_since) = self.versions(element, within)?;
        Ok(Entry {
            value,
            since,
            deprecated_since,
            summary: self.summary(element)?,
            name,
        })
    }

    // The parts that several have.

    fn fault(&self, element: Element<'_, '_>, message: impl Into<String>) -> Error {
        Error::at(self.text, element.offset(), message)
    }

    /// Refuses an attribute or an element that is not of these, and any text.
    fn knows(
        &self,
        element: Element<'_, '_>,
        attributes: &[&str],
        elements: &[&str],
    ) -> Result<(), Error> {
        self.holds(element, attributes, elements)?;
        if element.text().trim().is_empty() {
            return Ok(());
        }
        Err(self.fault(element, format!("`{}` holds a text", element.name())))
    }

    /// Refuses an attribute or an element that is not of these.
    fn holds(
        &self,
        element: Element<'_, '_>,
        attributes: &[&str],
        elements: &[&str],
    ) -> Result<(), Error> {
        for (name, _) in element.attributes() {
            if !attributes.contains(&name) {
                let fault = format!("`{}` has an unknown attribute, `{name}`", element.name());
                return Err(self.fault(element, fault));
            }
        }
        for inner in element.elements() {
            if !elements.contains(&inner.name()) {
                let fault = format!("`{}` holds an unknown `{}`", element.name(), inner.name());
                return Err(self.fault(inner, fault));
            }
        }
        Ok(())
    }

    /// The element of this name that `element` holds, if any. Refuses two.
    fn only<'d, 't>(
        &self,
        element: Element<'d, 't>,
        name: &str,
    ) -> Result<Option<Element<'d, 't>>, Error> {
        let mut found = element.elements().filter(|inner| inner.name() == name);
        let first = found.next();
        match found.next() {
            Some(second) => Err(self.fault(second, format!("a second `{name}`"))),
            None => Ok(first),
        }
    }

    /// Reads each element of this name that `element` holds.
    fn all<'d, 't, T>(
        &self,
        element: Element<'d, 't>,
        name: &str,
        read: impl Fn(Element<'d, 't>) -> Result<T, Error>,
    ) -> Result<Vec<T>, Error> {
        element
            .elements()
            .filter(|inner| inner.name() == name)
            .map(read)
            .collect()
    }

    /// Refuses two of one name among what `element` holds.
    fn distinct<'n>(
        &self,
        element: Element<'_, '_>,
        what: &str,
        names: impl Iterator<Item = &'n str>,
    ) -> Result<(), Error> {
        let mut known = HashSet::new();
        for name in names {
            if !known.insert(name) {
                return Err(self.fault(element, format!("two of `{what}` have the name `{name}`")));
            }
        }
        Ok(())
    }

    fn name(&self, element: Element<'_, '_>) -> Result<String, Error> {
        self.name_that(element, is_a_name)
    }

    /// The name of what is named after its interface, `wl_output`'s `90`: a digit may begin it.
    fn later_name(&self, element: Element<'_, '_>) -> Result<String, Error> {
        self.name_that(element, is_the_end_of_a_name)
    }

    fn name_that(
        &self,
        element: Element<'_, '_>,
        is_right: fn(&str) -> bool,
    ) -> Result<String, Error> {
        match element.attribute("name") {
            Some(name) if is_right(&name) => Ok(name.into_owned()),
            Some(_) => Err(self.fault(
                element,
                format!("the name of this `{}` is not one", element.name()),
            )),
            None => Err(self.fault(element, format!("this `{}` has no name", element.name()))),
        }
    }

    /// An attribute that is `true` or `false`, false if there is none.
    fn flag(&self, element: Element<'_, '_>, attribute: &str) -> Result<bool, Error> {
        match element.attribute(attribute).as_deref() {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(self.fault(
                element,
                format!("`{attribute}` is neither `true` nor `false`"),
            )),
        }
    }

    /// An attribute that is a number, in base 10, or 16 after `0x`.
    fn number(&self, element: Element<'_, '_>, attribute: &str) -> Result<Option<u32>, Error> {
        let Some(written) = element.attribute(attribute) else {
            return Ok(None);
        };
        let (digits, radix) = match written.strip_prefix("0x") {
            Some(digits) => (digits, 16),
            None => (&*written, 10),
        };
        // In C, which `wayland-scanner` writes, `010` is 8.
        let octal = radix == 10 && digits.len() > 1 && digits.starts_with('0');
        // `from_str_radix` takes a sign.
        let number = Some(digits)
            .filter(|digits| !octal && digits.bytes().all(|it| it.is_ascii_hexdigit()))
            .and_then(|digits| u32::from_str_radix(digits, radix).ok());
        match number {
            Some(number) => Ok(Some(number)),
            None => Err(self.fault(element, format!("`{attribute}` is no number from 0"))),
        }
    }

    /// The first version that has a part of an interface, and the one that advises against it.
    fn versions(
        &self,
        element: Element<'_, '_>,
        within: Within<'_>,
    ) -> Result<(u32, Option<u32>), Error> {
        let since = self.number(element, "since")?.unwrap_or(1);
        let deprecated_since = self.number(element, "deprecated-since")?;
        let known = 1..=within.version;
        if !known.contains(&since) || deprecated_since.is_some_and(|it| !known.contains(&it)) {
            let fault = format!(
                "a version that `{}`, of version {}, does not have",
                within.interface, within.version
            );
            return Err(self.fault(element, fault));
        }
        if deprecated_since.is_some_and(|it| it <= since) {
            return Err(self.fault(element, "advised against before it is there"));
        }
        Ok((since, deprecated_since))
    }

    /// The summary of an element's description, if it has one.
    fn description(&self, element: Element<'_, '_>) -> Result<Option<String>, Error> {
        let Some(description) = self.only(element, "description")? else {
            return Ok(None);
        };
        self.holds(description, &["summary"], &[])?;
        match description.attribute("summary") {
            Some(summary) => Ok(Some(summary.into_owned())),
            None => Err(self.fault(description, "a description without its summary")),
        }
    }

    /// What an element is in a few words, on one line: its own `summary`, or its description's.
    fn summary(&self, element: Element<'_, '_>) -> Result<String, Error> {
        let described = self.description(element)?;
        let its_own = element.attribute("summary").map(|it| it.into_owned());
        let summary = its_own.or(described).unwrap_or_default();
        Ok(summary.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// Whether `text` may name something by itself.
fn is_a_name(text: &str) -> bool {
    is_the_end_of_a_name(text) && !text.starts_with(|first: char| first.is_ascii_digit())
}

/// Whether `text` may name something after another name.
fn is_the_end_of_a_name(text: &str) -> bool {
    let is_of_a_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    !text.is_empty() && text.bytes().all(is_of_a_name)
}
