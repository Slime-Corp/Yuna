# The menus and tooltips of a window

Concerns: `crates/yuna-core/src/popups.rs`, `crates/yuna-core/src/popups`, `crates/yuna/tests/headless/popups.rs`,
`crates/yuna/tests/headless/popups`, `crates/yuna/tests/headless/layer_shell/popups.rs`

What a menu's grab gives and takes is [the seat's](seat.md#popups); what its client says of it,
[xdg-shell's](xdg-shell.md).

- **A popup belongs to its window**: drawn just above it, moved, hidden and called back with it, closed with it. It is no window of the
  layout, which never hears of it. Refused: a record of its own among the windows, which each walk over them would have to leave out.
- **A new popup is over all those of its window before it**, as xdg-shell says, wherever it hangs. Refused: each menu's branch kept
  together, as Smithay did: a menu opened last could show under an older one. Checked by `a_new_popup_shows_over_all_those_before_it`.
- **A popup opens only on a mapped window or on an open popup, and closes with it**, the topmost first. So a parent always comes
  before what hangs from it in its window's list, which has no cycle: nothing walks a chain of parents.
- **Its place is worked out when it commits, never when it is drawn.** A frame reads its window's list, without a search nor an allocation; where
  there are several outputs, it also looks among the open popups for those it shows from beside. The
  place is the one that its client last acknowledged: moved sooner, a menu would show its old picture at its new place.
- **A reactive popup is told its new place once, where its window goes**, as it or its output moves, or as the menu it is on does; not each
  step of the way: its client would answer places already left. Hidden with its window, it is told nothing. One that is not reactive stays
  where it was placed on its window. Checked by `a_reactive_popup_is_placed_again_as_its_window_moves`,
  `a_reactive_popup_follows_the_popup_it_is_on` and `a_bars_reactive_menu_is_placed_again_as_the_bar_moves`.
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

## Those of a layer surface

A bar, a dock or a wallpaper opens menus too (`get_popup`). The rules above hold for them, the layer surface in the window's place.

- **They are drawn over all the surfaces of its layer**, and those of `Background` and `Bottom` over the windows, just under `Top`. Refused:
  leaving these right above their surface, where the windows would hide the menu that a click on the wallpaper opens. Checked by
  `a_wallpapers_menu_shows_over_the_windows`.
- **They are kept within the layer surface's output**: a bar at the bottom opens its menus upwards, if the menu allows it. Checked by
  `a_bars_menu_is_kept_within_its_output`.
- **A menu that asks for a grab has the keyboard, even from a bar that takes none**: it borrows it from where it is, and gives it back as it
  closes. It closes if the keyboard is asked elsewhere meanwhile. Only a press that no key followed gives it so: a bar cannot name an old click to take
  the keys of who types. Refused: leaving the keyboard to the window, which would type what is meant
  for the menu. Checked by `a_bars_menu_has_the_keyboard_until_a_click_elsewhere` and `a_menu_of_a_bar_borrows_the_keyboard`.
- **They are dismissed once a fullscreen window hides their layer surface**: nobody sees them, and one may have the keyboard. Checked by
  `a_menu_goes_with_the_layer_surface_it_is_on`.
- **A popup made without a parent waits for the protocol that gives it one**, and is its client's error if it commits before. Checked by
  `a_popup_that_nothing_gives_a_parent_is_an_error`.

## Past an edge of the output

- **A menu belongs to the output that shows its window**, and is kept within it as its client allows; what goes past an edge all the same
  shows on the output beside, at that one's own scale, and takes the pointer there (owner). An X11 menu too. Refused: cutting it at the edge, which
  hides the end of a menu that asks no adjustment. Which output holds the menu of a window seen on two is decided with the interactive move,
  at Stage 2c: until then a window shows on one alone. Checked by `a_popup_past_the_edge_shows_on_the_output_beside`,
  `a_bars_menu_past_the_edge_takes_the_pointer_on_the_output_beside` and
  `an_x11_menu_past_the_edge_shows_on_the_output_beside`.
- **Nothing comes so over a fullscreen window**: a menu of the other screen may not cost a game its frames.
- **What scrolls out of view leaves the output beside at once**: its window's place is then over that one. Checked by
  `a_popup_leaves_the_output_beside_as_its_window_scrolls_out`.
- **Its own output alone calls it back**, whose frames it follows. Refused: both, which would have a client draw at two rates. Checked
  by `a_popup_is_called_back_by_its_own_output_alone`.
