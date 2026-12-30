//! What messages cost on Yuna's wire, on libwayland and on wayland-rs, which it is to replace: one of them, one kind of
//! message, a number of them. `references/wayland/cost.sh` runs it under valgrind and gives the cost of one.
//!
//! The client writes and reads bytes made before: what it costs is the same for the three, and small.

mod libwayland;
mod wayland_rs;
mod yuna;

use std::io::{ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

/// The numbers of the client's objects.
const REGISTRY: u32 = 2;
const COMPOSITOR: u32 = 3;
const SURFACE: u32 = 4;
/// The first of those that [`AT_ONCE`] callbacks take.
const FIRST_CALLBACK: u32 = 5;

/// The messages of a burst: one read of any of the three takes them whole.
const AT_ONCE: u32 = 100;

/// The version bound of `wl_compositor`, the first whose surfaces tell their scale.
const VERSION: u32 = 6;

/// A compositor that offers `wl_compositor`. It does nothing of a request but count it, and answers each
/// `wl_surface.frame` at once.
trait Compositor {
    fn connect(&mut self, socket: OwnedFd);
    /// Reads and handles what waits, then writes the answers.
    fn round(&mut self);
    /// Tells the surface its scale, `wl_surface.preferred_buffer_scale`.
    fn tell_scale(&mut self);
    /// How many requests of the surface it handled.
    fn handled(&self) -> u32;
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_ne_bytes()).collect()
}

fn message(object: u32, opcode: u32, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(8 + body.len()).expect("short");
    let mut bytes = words(&[object, size << 16 | opcode]);
    bytes.extend(body);
    bytes
}

/// Reads and forgets every event that waits.
fn read_all(client: &mut UnixStream, buffer: &mut [u8]) {
    loop {
        match client.read(buffer) {
            Ok(0) => panic!("the client was ended"),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return,
            Err(error) => panic!("{error}"),
        }
    }
}

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let [wire, kind, count] = &arguments[..] else {
        panic!("cost <yuna|libwayland|wayland-rs> <damage|frame|scale> <count>");
    };
    let count: u32 = count.parse().expect("a count");
    let mut compositor: Box<dyn Compositor> = match wire.as_str() {
        "yuna" => Box::new(yuna_core::OnYuna::new()),
        "libwayland" => Box::new(libwayland::OnLibwayland::new()),
        "wayland-rs" => Box::new(wayland_rs::OnWaylandRs::new()),
        other => panic!("no wire {other}"),
    };

    let (mut client, socket) = UnixStream::pair().expect("a pair of sockets");
    client.set_nonblocking(true).expect("not blocking");
    compositor.connect(socket.into());
    let mut bind = words(&[1, 14]);
    bind.extend(b"wl_compositor\0\0\0");
    bind.extend(words(&[VERSION, COMPOSITOR]));
    let mut start = message(1, 1, &words(&[REGISTRY]));
    start.extend(message(REGISTRY, 0, &bind));
    start.extend(message(COMPOSITOR, 0, &words(&[SURFACE])));
    client.write_all(&start).expect("sent");
    compositor.round();

    let mut buffer = vec![0; 1 << 16];
    let burst: Option<Vec<u8>> = match kind.as_str() {
        // Four numbers.
        "damage" => Some(message(SURFACE, 2, &words(&[1, 2, 3, 4])).repeat(AT_ONCE as usize)),
        // An object made, told and ended. Its number is used again once the client is told that it is free.
        "frame" => Some(
            (FIRST_CALLBACK..FIRST_CALLBACK + AT_ONCE)
                .flat_map(|callback| message(SURFACE, 3, &words(&[callback])))
                .collect(),
        ),
        "scale" => None,
        other => panic!("no kind {other}"),
    };
    assert!(count.is_multiple_of(AT_ONCE), "a multiple of {AT_ONCE}");
    for _ in 0..count / AT_ONCE {
        match &burst {
            Some(burst) => client.write_all(burst).expect("sent"),
            None => (0..AT_ONCE).for_each(|_| compositor.tell_scale()),
        }
        compositor.round();
        read_all(&mut client, &mut buffer);
    }
    if burst.is_some() {
        assert_eq!(compositor.handled(), count);
    }
}
