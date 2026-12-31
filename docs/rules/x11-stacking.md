# Where X11 windows stack

Concerns: `crates/yuna-xwm/src/commands.rs`, `crates/yuna-xwm/src/x11_events.rs`

Xwayland finds the X11 window under the pointer by X11's own stacking, whatever Yuna draws: a window wrongly on top takes the clicks of
those shown under it.

- **Every window that Yuna stacks lies above the floor, and those that it does not show, or has not placed yet, below it**: the floor is a
  window of the manager's own, never mapped (`Manager::floor`). So a window past its client's limit goes back below when its client raises it.
  Refused: to lower such a window to the bottom at each restack, a request for each of them each time; to leave a window that opens on top
  until Yuna places it. Checked by `an_x11_window_opens_below_those_shown_until_it_is_placed` and
  `a_window_past_its_clients_thousand_takes_no_click_from_a_window_shown`.
- **An order sent to X11 is not one that X11 carried out**: it refuses to stack a window above one that its client destroyed meanwhile. What that
  left out of place is stacked again, once the events at hand are handled. Refused: to do so at any request that fails, which would never end
  once a client destroys the floor. Checked by `a_dialog_that_goes_as_yuna_stacks_two_leaves_the_other_over_the_window_shown`.
- **An override-redirect window keeps the place that its client gives it**, and Yuna draws it there; only one past its client's limit goes below the
  floor.

This page was written with M2.17.
