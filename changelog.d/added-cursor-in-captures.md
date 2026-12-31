- A capture that asks the cursor shows it, and the icon of a Wayland program's drag: `paint_cursors` of
  `ext-image-copy-capture-v1`, `overlay_cursor` of `wlr-screencopy`, `cursor: true` of MCP's `capture`. The
  cursor is the one that the program under the pointer drew, or the one that it names (an arrow, a hand), as the
  machine's cursor theme draws it: the theme that `XCURSOR_THEME`, `XCURSOR_SIZE` and `XCURSOR_PATH` say, or
  an arrow of Yuna's own where there is none. A pointer that moves gives such a recorder its next frame, and draws
  none on the output.
