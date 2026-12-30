//! The names under which a theme may hold a cursor.

/// The file names of a cursor.
pub(crate) struct Names<'a> {
    /// Its CSS name, then those that X11's programs gave to the same cursor, which are all that an older theme has.
    pub(crate) same: Vec<&'a str>,
    /// Those of cursors that only come near it, the nearest first: for a theme that lacks the cursor itself, as do those it
    /// inherits from. An arrow is none of them: it is what shows when nothing else does.
    pub(crate) near: &'static [&'static str],
}

/// The names of `shape`, a CSS name as `cursor-shape-v1` gives them.
pub(crate) fn names(shape: &str) -> Names<'_> {
    let (same, near): (&[&str], &[&str]) = match shape {
        "default" => (&["left_ptr"], &["arrow", "top_left_arrow"]),
        "help" => (&["question_arrow", "whats_this"], &["left_ptr_help"]),
        "pointer" => (&["pointing_hand", "hand2"], &["hand1", "hand"]),
        "progress" => (&["left_ptr_watch", "half-busy"], &[]),
        "wait" => (&["watch"], &[]),
        "cell" => (&["plus"], &[]),
        "crosshair" => (&["cross", "tcross"], &[]),
        "text" => (&["xterm", "ibeam"], &[]),
        "vertical-text" => (&[], &["text", "xterm", "ibeam"]),
        "alias" => (&["link"], &["dnd-link"]),
        "copy" => (&[], &["dnd-copy"]),
        "move" => (&[], &["fleur", "size_all"]),
        "no-drop" => (
            &[],
            &["dnd-no-drop", "dnd-none", "forbidden", "crossed_circle"],
        ),
        "not-allowed" => (&["crossed_circle"], &["forbidden", "circle"]),
        "grab" => (&["openhand"], &[]),
        "grabbing" => (&["closedhand"], &["dnd-move", "fleur"]),
        "e-resize" => (&["right_side"], &[]),
        "n-resize" => (&["top_side"], &[]),
        "ne-resize" => (&["top_right_corner"], &[]),
        "nw-resize" => (&["top_left_corner"], &[]),
        "s-resize" => (&["bottom_side"], &[]),
        "se-resize" => (&["bottom_right_corner"], &[]),
        "sw-resize" => (&["bottom_left_corner"], &[]),
        "w-resize" => (&["left_side"], &[]),
        "ew-resize" => (&["sb_h_double_arrow", "h_double_arrow", "size_hor"], &[]),
        "ns-resize" => (&["sb_v_double_arrow", "v_double_arrow", "size_ver"], &[]),
        "nesw-resize" => (&["fd_double_arrow", "size_bdiag"], &[]),
        "nwse-resize" => (&["bd_double_arrow", "size_fdiag"], &[]),
        "col-resize" => (&["split_h"], &["ew-resize", "sb_h_double_arrow"]),
        "row-resize" => (&["split_v"], &["ns-resize", "sb_v_double_arrow"]),
        "all-scroll" => (&[], &["size_all", "fleur"]),
        "dnd-ask" => (&[], &["context-menu", "copy", "dnd-copy"]),
        "all-resize" => (&[], &["size_all", "fleur", "move"]),
        _ => (&[], &[]),
    };
    Names {
        same: std::iter::once(shape).chain(same.iter().copied()).collect(),
        near,
    }
}
