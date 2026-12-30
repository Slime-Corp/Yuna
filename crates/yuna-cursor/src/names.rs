//! The names under which a theme may hold a cursor.

/// The file names of `shape`, a CSS name as `cursor-shape-v1` gives them, the best first: its own, then those that X11's
/// programs gave to the same cursor, which are all that an older theme has.
///
/// The last ones may be another cursor, where no older name means the same: `dnd-ask`, a choice offered where one drops,
/// is a menu's.
pub(crate) fn file_names(shape: &str) -> impl Iterator<Item = &str> {
    let older: &'static [&'static str] = match shape {
        "default" => &["left_ptr", "arrow", "top_left_arrow"],
        "context-menu" => &["left_ptr"],
        "help" => &["question_arrow", "whats_this", "left_ptr_help"],
        "pointer" => &["pointing_hand", "hand2", "hand1", "hand"],
        "progress" => &["left_ptr_watch", "half-busy"],
        "wait" => &["watch"],
        "cell" => &["plus"],
        "crosshair" => &["cross", "tcross"],
        "text" => &["xterm", "ibeam"],
        "vertical-text" => &["xterm", "ibeam"],
        "alias" => &["link", "dnd-link"],
        "copy" => &["dnd-copy"],
        "move" => &["dnd-move", "fleur", "size_all"],
        "no-drop" => &["dnd-no-drop", "dnd-none", "forbidden", "crossed_circle"],
        "not-allowed" => &["crossed_circle", "forbidden", "circle"],
        "grab" => &["openhand", "hand1"],
        "grabbing" => &["closedhand", "dnd-move", "fleur"],
        "e-resize" => &["right_side"],
        "n-resize" => &["top_side"],
        "ne-resize" => &["top_right_corner"],
        "nw-resize" => &["top_left_corner"],
        "s-resize" => &["bottom_side"],
        "se-resize" => &["bottom_right_corner"],
        "sw-resize" => &["bottom_left_corner"],
        "w-resize" => &["left_side"],
        "ew-resize" => &["sb_h_double_arrow", "h_double_arrow", "size_hor"],
        "ns-resize" => &["sb_v_double_arrow", "v_double_arrow", "size_ver"],
        "nesw-resize" => &["fd_double_arrow", "size_bdiag"],
        "nwse-resize" => &["bd_double_arrow", "size_fdiag"],
        "col-resize" => &["split_h", "sb_h_double_arrow"],
        "row-resize" => &["split_v", "sb_v_double_arrow"],
        "all-scroll" => &["size_all", "fleur"],
        "zoom-in" => &["zoom_in"],
        "zoom-out" => &["zoom_out"],
        "dnd-ask" => &["dnd-copy", "context-menu", "copy"],
        "all-resize" => &["move", "size_all", "fleur"],
        _ => &[],
    };
    std::iter::once(shape).chain(older.iter().copied())
}
