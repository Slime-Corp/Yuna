# The menus and tooltips of a window

Concerns: `crates/yuna-core/src/popups.rs`, `crates/yuna-core/src/popups`, `crates/yuna/tests/headless/popups.rs`

What a menu's grab gives and takes is [the seat's](seat.md#popups); what its client says of it,
[xdg-shell's](xdg-shell.md).

- **A popup belongs to its window**: drawn just above it, moved, hidden and called back with it, closed with it. It is no window of the
  layout, which never hears of it. Refused: a record of its own among the windows, which each walk over them would have to leave out.
- **A new popup is over all those of its window before it**, as xdg-shell says, wherever it hangs. Refused: each menu's branch kept
  together, as Smithay did: a menu opened last could show under an older one. Checked by `a_new_popup_shows_over_all_those_before_it`.
- **A popup opens only on a mapped window or on an open popup, and closes with it**, the topmost first. So a parent always comes
  before what hangs from it in its window's list, which has no cycle: nothing walks a chain of parents.
- **Its place is worked out when it commits, never when it is drawn.** A frame reads a list, without a search nor an allocation. The
  place is the one that its client last acknowledged: moved sooner, a menu would show its old picture at its new place.
- **A popup destroyed while another on it is open is its client's error**, `not_the_topmost_popup`, at once. One told that it is done is open no
  more: a client may destroy those in any order. Checked by `popups_misused_take_nothing_down`.
- **A popup unmapped closes untold, and may show again**, as xdg-shell has it: only those on it are dismissed. Checked by
  `a_popup_that_commits_without_a_buffer_is_drawn_away_and_may_show_again` and `a_popup_shown_again_takes_its_grab`.
- **What a client asks for is bounded**, in popups on a window, in depth and in distances; past a bound the popup is dismissed, not its
  client ended: a wrong menu is no reason to lose a window. Checked by `a_window_has_at_most_64_popups`,
  `a_popup_nested_past_the_limit_is_dismissed` and `a_positioner_past_i32_max_is_dismissed_not_a_panic`.
- **A closed popup's surface leaves its output**, though it lives on: else its client would go on drawing for that output's scale.
  Checked by `a_surface_that_loses_its_role_leaves_its_output`.
- **The positioner's rules know no Wayland object**, and take the two axes one at a time, in the protocol's order: flip, slide, resize. A
  flip that does not fit is undone. One longer than its output slides no further than until it is about to pass the other edge too, so that what
  is beside its anchor shows. Refused: always its start, as Smithay did, which hides the end of a menu that opens upwards.

## Not built yet

- **The popups of layer surfaces, those that follow their window, and those across two outputs**: M2.13
  ([plan](../plan/m2.13-xdg-shell-and-popups.md)). Until then the first are dismissed at once; the others are placed once, and cut at
  their output's edge.
