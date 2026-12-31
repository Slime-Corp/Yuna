//! What Yuna adds to uwui's client of D-Bus (`uwui-dbus`), through which it speaks on the accessibility bus
//! and the session bus of an agent's seat (`accessibility/`), and with the user's systemd
//! (`programs/memory/scope.rs`):
//!
//! - [`find_daemon`]: which `dbus-daemon` runs a seat's bus: the one [`DAEMON_VARIABLE`] names, which
//!   Yuna's package and its development shell set to nixpkgs' own, else the first on `PATH`;
//! - [`connect`]: a connection to a bus, which takes no file descriptor;
//! - [`structure`]: one structure, read as either of the two ways in which programs write it;
//! - [`explained`]: an error with its causes, for a log or an agent;
//! - the names of the errors that Yuna answers with.
//!
//! What comes from a bus is not trusted: `uwui-dbus`'s documentation says what it refuses, and its
//! bounds. A message is 4 MiB at most ([`MAX_MESSAGE`]), as the seats' buses' own limit; 8 MiB wait to
//! be written at most. Its owner calls `Connection::flush` after each read, which says that it failed: the
//! messages that came before an end are given first, and the socket of a connection that failed may stay
//! silent.

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) use uwui_dbus::NO_REPLY_EXPECTED;
pub(crate) use uwui_dbus::{
    Address, Arguments, BUS_INTERFACE, BUS_NAME, BUS_PATH, Body, Connection, ConnectionError,
    FromBus, Kind, MAX_MESSAGE, Message, MessageError, ObjectPath, ToBus, Variant,
};

use std::error::Error;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// The error a bus gives a call of a method its object does not have.
pub(crate) const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";

/// The error of a call refused for its arguments.
pub(crate) const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

/// The error of a call Yuna refuses, saying why.
pub(crate) const FAILED: &str = "org.freedesktop.DBus.Error.Failed";

/// The error of a call of something Yuna does not do.
pub(crate) const NOT_SUPPORTED: &str = "org.freedesktop.DBus.Error.NotSupported";

/// The error of a call to an object Yuna does not have.
pub(crate) const UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";

/// The error of a call of an interface an object does not have.
pub(crate) const UNKNOWN_INTERFACE: &str = "org.freedesktop.DBus.Error.UnknownInterface";

/// The error of `Properties.Get` for a property an interface does not have.
pub(crate) const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";

/// The error of `Properties.Set` for a property that cannot be written.
pub(crate) const PROPERTY_READ_ONLY: &str = "org.freedesktop.DBus.Error.PropertyReadOnly";

/// Why Yuna refuses a call: an error's name, and its text.
pub(crate) type Refusal = (&'static str, String);

/// `arguments` as the body of an answer; what cannot be written is the call's failure.
pub(crate) fn encoded<T: Arguments + ToBus>(arguments: T) -> Result<Body, Refusal> {
    Body::new(arguments).map_err(|error| (FAILED, error.to_string()))
}

/// `call`'s arguments; others are the caller's mistake.
pub(crate) fn asked<T: Arguments + FromBus>(call: &Message) -> Result<T, Refusal> {
    call.body().map_err(invalid)
}

/// A call refused for its arguments, which `error` says are wrong.
pub(crate) fn invalid(error: MessageError) -> Refusal {
    (INVALID_ARGS, error.to_string())
}

/// Connects to the bus at `address`, without waiting. File descriptors that come are closed: nothing
/// that Yuna asks answers with one. A bus of Yuna's own sends it none, since closing one may wait
/// (`accessibility/bus.rs`).
pub(crate) fn connect(address: &Address) -> Result<Connection, ConnectionError> {
    Connection::connect(address, uwui_dbus::Descriptors::Refused)
}

/// `message`'s one argument, the structure `T`. Its fields given as so many arguments are taken too,
/// `so` for `(so)`: the bytes are the same, and zbus writes them so for a program that gives it the structure alone.
pub(crate) fn structure<T: Arguments + FromBus>(message: &Message) -> Result<T, MessageError> {
    if message.signature().starts_with('(') {
        message.body::<(T,)>().map(|(value,)| value)
    } else {
        message.body()
    }
}

/// `error` and its causes, on one line.
pub(crate) fn explained(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text.push_str(&format!(": {error}"));
        cause = error.source();
    }
    text
}

/// The variable that names the `dbus-daemon` Yuna runs, by its absolute path: Yuna's package and
/// its development shell set it to nixpkgs' own, so that the host's is never used.
pub(crate) const DAEMON_VARIABLE: &str = "YUNA_DBUS_DAEMON";

/// The `dbus-daemon` to run: the one [`DAEMON_VARIABLE`] names, which must be an absolute path to
/// an executable file; without the variable, the first on `PATH`. The error says what is wrong.
pub(crate) fn find_daemon() -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os(DAEMON_VARIABLE).filter(|named| !named.is_empty()) {
        let path = PathBuf::from(&named);
        let executable = path.is_absolute()
            && std::fs::metadata(&path)
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0);
        return if executable {
            Ok(path)
        } else {
            Err(format!(
                "{DAEMON_VARIABLE} names {}, which is not an absolute path to an executable file",
                path.display()
            ))
        };
    }
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    yuna_process::find_program("dbus-daemon", &search_path).ok_or_else(|| {
        format!(
            "accessibility needs dbus-daemon, which neither {DAEMON_VARIABLE} names nor Yuna's PATH \
             holds: Yuna's Nix package and development shell set {DAEMON_VARIABLE}"
        )
    })
}
