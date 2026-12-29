//! Wayland's messages, the server's side: what each client sends, read and checked, and what it is
//! told, written.
//!
//! # How it is used
//!
//! The compositor owns a [`Server`] and an event loop, and implements [`Handler`]:
//!
//! 1. it gives each connected socket to [`Server::connect`], and watches [`Server::descriptor`];
//! 2. as long as the socket has something to read, or its other side closed, it calls [`Server::readable`], each time
//!    that its loop turns: one round for that client. A watch that tells of new bytes alone, by edge, would leave the
//!    rest of a long burst unread. Each request goes to [`Handler::request`], whole and checked, before
//!    the next is read;
//! 3. it tells clients of what happens with [`Server::tell`], and of their faults with
//!    [`Server::error`];
//! 4. before it sleeps, it calls [`Server::flush`]. A client whose socket is full is given to
//!    [`Handler::full`]: the compositor watches that socket until it drains, once, then calls
//!    [`Server::writable`]. Nothing is watched for a client that keeps up.
//!
//! What a protocol's messages carry is data, an [`Interface`] for each kind of object, which the wire follows; the
//! [protocols](crate::protocol) that Yuna speaks give each message a type too, for [`Request::read`] and
//! [`Server::tell`]. The wire handles `wl_display`, `wl_registry` and `wl_fixes` itself, and gives the compositor
//! every other object.
//!
//! # What it promises
//!
//! - **A client's fault ends that client alone**, whatever its bytes, and it is told of it as
//!   libwayland would tell it: the same code on the same object, in words of Yuna's own.
//! - **A round is bounded**: [`MAX_MESSAGE_BYTES`] read, so 512 requests, for each time a client's socket is
//!   ready. The others are served between two rounds of one that floods.
//! - **Memory is bounded** but for the objects: for each client, one message's length of requests, the
//!   events that the server's limit allows, whose memory is given back once they are taken, and 1,024
//!   descriptors on each side. A client may have as many objects as libwayland lets it, 15.7 million:
//!   a compositor that wants fewer counts its own.
//! - **An identifier never names another thing**: that of a client or an object that ended is refused,
//!   even once its number is used again.
//!
//! # What it never does
//!
//! It never waits, opens a socket, watches one, starts a thread nor reads a clock.

mod client;
mod fixed;
mod incoming;
mod interface;
mod message;
mod objects;
mod outgoing;
mod server;
mod trace;
mod typed;

pub use client::{ClientId, Ended, NotSent, ProtocolError};
pub use fixed::Fixed;
pub use interface::{Interface, Kind, Message};
pub use message::{Argument, MAX_MESSAGE_BYTES, Received, Sent};
pub use objects::ObjectId;
pub use server::{GlobalId, Handler, Request, Server};
pub use trace::Trace;
pub(crate) use typed::is_known;
pub use typed::{TypedEvent, TypedRequest, Values};
