# Layer shell (`wlr-layer-shell-unstable-v1`)

Concerns: `crates/yuna/src/layer_shell`, `crates/yuna-wayland/src/layer_shell.rs`,
`crates/yuna-layout/src/area.rs`, `crates/yuna/src/output.rs`, `crates/yuna/src/input.rs`,
`crates/yuna/src/frames.rs`, `crates/yuna/src/popups.rs`, `crates/yuna/src/waits.rs`,
`crates/yuna/src/scene/read.rs`, `crates/yuna/tests/headless/layer_shell.rs`

`(owner)`: the owner decided it, and alone changes it.

## Exposure and bounds

- **Offered at version 5 to every client outside a sandbox (owner).** A layer surface can draw above every window and
  take the keyboard, so a client under `wp-security-context-v1` never sees `zwlr_layer_shell_v1`
  ([ADR-0220](../adr/0220-sensitive-protocols-hidden-from-sandboxed-programs-data-control-on-every-seat.md)). Checked by
  `a_sandboxed_program_never_sees_the_sensitive_globals`.
- **A client has 64 layer surfaces at most, all clients together 256**: a background, a bar, a dock and an overlay on
  each of 16 outputs, and four such shells, since a change of one looks at all of them. One more is sent `closed`, and
  its client lives. Checked by `a_client_holds_its_bound_of_layer_surfaces_and_no_more` and
  `all_clients_hold_the_whole_bound_of_layer_surfaces_and_no_more`.
- **A layer surface that breaks the protocol ends its client alone**, before anything of its commit is applied: a buffer
  before a configure is acknowledged, a size of zero without the two opposite anchors, an exclusive edge that is not
  anchored. Checked by `protocol_errors_end_only_the_offending_client`.
- **`InvalidLayer` is posted on the object that asked**: the shell for `get_layer_surface`, the layer surface for
  `set_layer`, whose own interface names no such error. wlroots does the same.
- **An acknowledgement of a serial never sent counts for nothing, and is no error**: the protocol names none for it. The
  client that then attaches a buffer is ended for that. Checked by
  `a_buffer_before_the_configure_is_acknowledged_is_an_error`.
- **Whatever clients ask, in whatever order, Yuna stays up, the picture agrees with its check, and the space comes back
  once they are gone.** Checked by `random_layer_surfaces_keep_yuna_up`.

## Placement, exclusive zones and order

- **From the back: `Background`, `Bottom`, the windows, `Top`, the fullscreen windows, `Overlay` (owner).** One function
  says it, `VirtualOutput::stack`, for the picture, its check and the pointer. Checked by
  `visual_z_order_across_all_four_layers_and_fullscreen`.
- **An X11 menu over no window goes just under `Overlay`**: the menu of a tray's icon opens over its bar. No test holds
  it yet.
- **An exclusive zone shrinks the working area, never a fullscreen window**, which would leave bars over games and films.
  `Overlay` is served first, then `Top`, `Bottom` and `Background`. A negative zone places the surface against the whole
  output. Checked by `top_bar_reserves_working_area_and_fullscreen_covers_it`.
- **While nobody has a layer surface, a frame, a commit and a pointer's motion ask nothing of it**: agents' outputs have
  none. The parity script holds it: without that, each frame ran 1 % more of Yuna's instructions.
- **An explicit `set_exclusive_edge` is followed whatever the anchors**, even all four or two opposite ones, where a zone
  without it reserves nothing. Smithay and wlroots do the same.
- **A size that the client gives is kept, and centred between opposite anchors**, as the protocol asks. Refused:
  stretching it from one to the other.
- **A buffer of another size than the configured one is drawn from the corner of the place given**, not centred in it:
  the client was told its size, and its next image has it.
- **A configure is sent for the first commit, then only when the size changes.** On an output that changes, the scale is
  told before it, so that a bar draws once. Checked by `a_bar_is_told_its_scale_first_and_shows_its_subsurfaces`.
- **A surface taken off starts again from its creation**: it sets its anchors, size and zone again. A configure sent
  before may still be acknowledged after, since its client cannot tell them apart. Checked by
  `an_unmapped_surface_starts_again_from_its_creation` and `a_configure_on_its_way_across_an_unmap_ends_nobody`.
- **A surface enters its output when it is shown**, not at its first commit, and leaves it when it is taken off. Checked
  by `a_surface_enters_its_output_only_while_it_is_shown`.
- **An output removed sends `closed` to its layer surfaces**; one resized configures them again. Checked by
  `output_resize_output_removal_and_popup_dismissal`.

## Under a fullscreen window

- **While a fullscreen window covers its output, `Background`, `Bottom` and `Top` do not show**, not even around a window
  smaller than the output or through a transparent one: `xdg-shell` asks that nothing else be seen there. The pointer
  does not find them either. They show again as soon as the window moves off or fades. A window told that it is
  fullscreen but kept in its column covers nothing. Refused: hiding only what the window's own pixels cover, which shows
  a wallpaper beside a 4:3 game. Checked by `a_fullscreen_window_hides_what_is_around_it_too` and
  `the_pointer_follows_the_picture_beside_a_fullscreen_window_scrolled_away`.
- **What it hides costs the game nothing**: its commits start no frame, and its frame callbacks come once a second, as a
  hidden window's do. Under VRR, an animated wallpaper would otherwise set the screen's cadence in the game's place.
  Checked by `a_wallpaper_under_a_game_delays_none_of_its_frames`.
- **What it hides does not hold the keyboard.** An `exclusive` surface has it again once it shows. Refused: a launcher
  that nobody sees and that takes a game's keys. Checked by `a_surface_hidden_by_a_game_leaves_it_the_keyboard`.
- **Presentation feedback of an image that did not show is discarded.** Checked by
  `a_layer_surfaces_image_is_told_shown_or_not`.

## Keyboard and pointer

- **`exclusive` on `Top` or `Overlay` takes the keyboard when it shows and keeps it**: a click on a window does not take
  it. While a layer surface has the keyboard, a menu that asks for a grab is dismissed, as it would get no key. Checked by
  `keyboard_interactivity_and_pointer_hit_testing` and `a_menu_does_not_take_the_keyboard_from_an_exclusive_surface`.
- **`on_demand` has the keyboard once clicked**, until a click elsewhere (a window, a wallpaper, an empty place), a window
  that opens with the focus, or a command that changes the layout. On `Top` and `Overlay` it also has it when it shows and no window is focused:
  there is nobody to take it from. Refused: giving it the keyboard whenever no window has it, which returned it to a bar
  that had just been left. Checked by `a_clicked_bar_lets_the_keyboard_go` and
  `a_window_clicked_under_a_launcher_has_the_keyboard_after_it`.
- **`exclusive` on the two layers under the windows acts as `on_demand`**, as the protocol allows; **`none` never takes
  the keyboard.**
- **An empty input region lets the pointer through** to what is beneath. Checked by
  `keyboard_interactivity_and_pointer_hit_testing`.

## Not built yet

- **Popups of layer surfaces (`get_popup`)**: M2.13 ([plan](../plan/m2.13-xdg-shell-and-popups.md)), with xdg-shell
  written anew. Until then such a popup is dismissed at once, so that its client does not wait.

This page was written with M2.21.
