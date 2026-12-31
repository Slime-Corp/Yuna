//! The machine's cursor themes: the pictures of a cursor that a program only names, an arrow or a hand.
//!
//! [`Theme::of_the_environment`] says which theme the machine uses, and [`Theme::cursor`] reads one of its cursors at one
//! size. Both follow libXcursor, by which most programs find theirs: `references/cursor` gives both the same files and
//! compares what they read. Where they differ on purpose, the function's documentation says so. [`arrow`] is Yuna's own, for
//! where they find nothing.
//!
//! The crate knows neither Wayland nor the renderer. **[`Theme::cursor`] reads files, and so waits for the disk**: call it
//! from a task, never from the event loop. It keeps nothing between two calls.

mod arrow;
mod names;
mod pictures;
mod theme;

pub use arrow::arrow;
pub use pictures::{LARGEST_SIDE, Picture, Refused, read_pictures};
pub use theme::{Found, RefusedFile, Theme};
