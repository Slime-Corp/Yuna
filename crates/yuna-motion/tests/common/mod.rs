//! What the tests of the arrangement share.

use yuna_layout::Options;
use yuna_types::Tiling;

/// The options of the scenes told in columns: scrolling on every workspace, and the defaults for
/// the rest.
pub fn scrolling_options() -> Options {
    Options {
        default_tiling: Tiling::Scrolling,
        ..Options::default()
    }
}
