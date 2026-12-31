# The fingers on a seat's touchscreen

Concerns: `crates/yuna-seat/src/touch.rs`, `crates/yuna-core/src/touch.rs`, `crates/yuna-core/src/seat_protocol/touch.rs`,
`crates/yuna-mcp/src/touch.rs`, `crates/yuna/tests/headless/touch.rs`

`(owner)`: the owner decided it, and alone changes it. What a finger shares with a button, the menus and what a client that stops
reading is owed, is [the seat's](seat.md). No real touchscreen is read yet: fingers come from an agent or a test.

## Who has one

- **A seat has a touchscreen only when its maker asks (owner)**: `touch: true` at `seat create`, `--touch` beside
  `--headless --agent-seat`. Refused: always, since a program that sees a touchscreen may show something else, as browsers do, and
  most computers have none. Without one, the `touch` tool is refused and says how to have it. Checked by
  `a_seat_has_a_touchscreen_only_if_asked`.
- **It is asked before the seat's first program**, and stays: a program told of a seat without one would not look again.
- **`touch` is a tool of its own (owner)**, which scripts call by `yuna msg call`. Refused: more actions of `pointer`, whose
  answers tell of one place and one set of buttons; `ext-virtual-touch-v1`, a draft that may still change, which can be added once it
  is accepted.

## A finger

- **It stays with the surface that it was put on until it is lifted**, wherever it goes, and one put on nothing touches nothing
  until then. Checked by `a_finger_stays_with_the_surface_it_was_put_on`.
- **It never moves the pointer**, nor makes a program believe that it did. A program that does not read `wl_touch` is told nothing, and
  the tool says so (`heard`): an agent then uses `pointer`. One that began to read it only since hears the next finger. Refused: a pointer imitated for it, which hides from a test
  that the program knows no touch.
- **Put down, it counts as a button pressed**: it focuses the window under it, its serial opens a
  menu or activates a window, and, put outside the menus open, it dismisses them, then touches what is there. Its lift opens
  and activates nothing: a menu opened as a tap ends names the tap's `down`. Checked by `a_menu_opens_by_a_finger_and_closes_by_another`.
- **It starts no drag and drop yet** ([debt](../debt.md)): a request that names a finger does nothing. Checked by
  `a_finger_starts_no_drag`.

## Several at once

- **What fingers do at once is one call, done whole or not at all, and one `frame` for each program**: a pinch read a finger at a
  time is a turn, then a move. In a call, each finger is put down after the one before is told: a menu that the first dismisses is
  gone for the second. Checked by `a_pinch_is_read_one_frame_a_step`, `a_call_is_done_whole_or_not_at_all` and
  `a_finger_that_closes_a_menu_bares_what_the_next_is_put_on`.
- **At most 16 are down** (`MAX_FINGERS`), and one more is refused, as one named twice, down already or not down.
- **A program knows a finger by the lowest number free**, never by its caller's, which may be any.
- **A `wl_touch` hears only of the fingers whose `down` it heard**: one made while a finger is down would be told the end of a
  touch that never began. Checked by `a_wl_touch_is_told_of_the_fingers_whose_touch_it_heard_begin`.

## When what is under a finger goes

- **A surface destroyed lifts the fingers on it**: its program is told `up`, as WLCS asks, or it would keep the finger's
  name for ever. Down still, they touch nothing. Checked by `a_surface_that_goes_lifts_the_fingers_on_it`.
- **A touch taken away is cancelled, not lifted**: a lift would press what is under it. The session's lock cancels
  every finger of the programs behind. `wl_touch.cancel` ends all of a program's fingers at once, so those of another device on
  it touch nothing either. Checked by `the_lock_takes_the_fingers_down` and
  `a_touch_cancelled_takes_every_finger_from_its_client_alone`.
- **A program that stopped reading is owed the last place of each finger**, before its next `down` or `up` or once it reads again, not
  each motion. Checked by `a_frozen_client_is_owed_where_its_fingers_are`.
- **A finger that stays down wakes nothing.** Checked by `a_seat_at_rest_under_a_finger_does_not_wake`.

This page was written with M2.28.
