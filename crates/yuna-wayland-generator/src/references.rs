//! What the protocols say of one another.

use crate::model::{Interface, Kind, Protocol};

/// Checks that every interface and every enumeration named by `protocol` is there, in itself or in `others`, and that
/// one whose meanings add up is of an unsigned number.
///
/// # Errors
///
/// In words, the first name that is not.
pub fn check_references(protocol: &Protocol, others: &[&Protocol]) -> Result<(), String> {
    for interface in &protocol.interfaces {
        for message in interface.requests.iter().chain(&interface.events) {
            for argument in &message.arguments {
                let place = format!("{}.{}, `{}`", interface.name, message.name, argument.name);
                if let Kind::Object {
                    interface: Some(named),
                    ..
                }
                | Kind::NewObject {
                    interface: Some(named),
                } = &argument.kind
                    && find(named, protocol, others).is_none()
                {
                    return Err(format!("{place}: no interface `{named}`"));
                }
                let Some((of, name)) = &argument.enumeration else {
                    continue;
                };
                let enumeration = find(of, protocol, others).and_then(|(_, interface)| {
                    let mut known = interface.enumerations.iter();
                    known.find(|known| known.name == *name)
                });
                match enumeration {
                    None => return Err(format!("{place}: no enumeration `{of}.{name}`")),
                    Some(it) if it.bitfield && argument.kind != Kind::Uint => {
                        return Err(format!("{place}: `{of}.{name}` adds up, and it has a sign"));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    Ok(())
}

/// The interface of this name and its protocol: `protocol`'s own first, since two protocols may use one name.
pub(crate) fn find<'p>(
    name: &str,
    protocol: &'p Protocol,
    others: &[&'p Protocol],
) -> Option<(&'p Protocol, &'p Interface)> {
    std::iter::once(protocol)
        .chain(others.iter().copied())
        .find_map(|protocol| {
            let mut interfaces = protocol.interfaces.iter();
            Some((protocol, interfaces.find(|it| it.name == name)?))
        })
}
