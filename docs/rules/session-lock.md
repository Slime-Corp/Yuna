# The session lock (`ext-session-lock-v1`)

Concerns: `crates/yuna-core/src/session_lock`, `crates/yuna-core/src/locking.rs`,
`crates/yuna-wayland/src/session_lock.rs`, `crates/yuna-core/src/input.rs`,
`crates/yuna-core/src/drawing/frames.rs`, `crates/yuna-core/src/drawing/capture.rs`,
`crates/yuna-core/src/drawing/scene/read.rs`, `crates/yuna-mcp/src/accessibility`,
`crates/yuna/tests/headless/session_lock.rs`

`(owner)`: the owner decided it, and alone changes it. What a scene's lock is, and what a capture filters, are
[the captures'](captures.md#what-the-scene-hides-from-a-capture).

## Who locks, and who unlocks

- **Offered to every client outside a sandbox**, on every seat: whoever locks takes all of the seat's input. Checked by
  `a_sandboxed_program_never_sees_the_sensitive_globals`.
- **A session stays locked when its locker dies**, whatever ended it, its own protocol error included. It then shows black,
  and nothing has the input. Checked by `a_dead_locker_leaves_the_session_locked_and_another_takes_over`.
- **Headless, any new locker outside a sandbox takes over from a dead one (owner).** No configuration names one there, and a
  test must be able to start again the one it killed. Refused: nobody, which leaves a seat locked until it closes; a locker
  named as Yuna starts, which needs what proves a program's identity. **This rule never reaches the desktop**: see
  *Not built yet*.
- **While a locker lives, another is told `finished`**, and what it then asks changes nothing. Checked by
  `a_second_locker_is_refused_while_the_first_lives`.
- **The protocol's errors end the locker alone**, before anything of its commit is applied. Checked by
  `a_protocol_error_ends_its_locker_alone_and_the_session_stays_locked`.
- **A lock given up before `locked` was sent unlocks**: its client was never told that the session is hidden. One that took
  over from a dead locker unlocks nothing so: the session was locked before it. Checked by
  `a_lock_given_up_before_it_is_told_unlocks`.

## What shows

- **The session is locked from the request on**, not from the locker's first image: until then, and on an output without a
  lock surface, black shows. An output added or resized meanwhile is no exception, nor one drawn by a GPU opened again.
  Checked by `no_output_shows_the_session_whatever_becomes_of_it` and `a_gpu_lost_while_locked_shows_nothing_of_the_session`.
- **`locked` is sent once every output's screen showed a frame drawn since the lock**, not once it is drawn: the locker may
  put the machine to sleep on that word. Each output keeps which lock it showed, though its locker died, or the next would wait
  for ever. Checked by `locked_is_told_once_every_output_shows_the_lock`.
- **An output's image from before the lock counts as holding nothing**, its frame in flight too: else a capture at rest, or one
  that waited, would copy it. So does the lock's image once the session is unlocked. Checked by
  `no_capture_of_an_agent_shows_the_session`, `no_capture_of_a_program_shows_the_session` and
  `a_capture_of_a_frame_in_flight_as_the_session_locks_waits_for_the_next`; for a cursor behind, by
  `the_cursor_of_a_program_behind_shows_nowhere`.
- **A frame drawn before the lock, or before the unlock, and not given to its screen yet never is**: a busy screen would show it
  up to a second later. Its programs are told that it did not show. One that the screen was given already shows until the next
  refresh. Checked by `a_frame_a_busy_screen_did_not_take_before_the_lock_never_shows`.
- **A copy already given to the GPU as the lock comes is delivered**: it shows what its asker could see then. Accepted.
- **Windows, bars and X11 menus are hidden, not closed**: they get their frame callbacks once a second, as any hidden window,
  and their feedback says that they did not show. So the session costs next to nothing, and comes back as it was. Nothing moves at the
  lock nor at the unlock: an animation would show what is behind. Checked by `a_locked_seat_at_rest_does_not_wake` and
  `a_bar_is_behind_the_sessions_lock`.
- **A lock surface that no output shows any more is called back as they are**, a second after it asks: a locker may wait for that
  before it hears that its output went. Checked by `a_lock_surface_without_an_output_is_still_called_back`.

## The input

- **The seat lets go of everything as the session locks**: menus are dismissed, a drag is cancelled without a drop, a button is let
  go to nobody, fingers down are [cancelled](touch.md#when-what-is-under-a-finger-goes). Refused: letting them end by themselves:
  a program behind keeps the pointer until then. Checked by `the_lock_takes_the_input_from_what_held_it` and
  `the_lock_cancels_a_drag`.
- **Then the lock surfaces alone are found under the pointer, and one has the keyboard**: the one pressed last, else the first
  shown. No menu's grab, bar, window that opens nor command takes it. Text and virtual devices follow it.
  Checked by `text_and_virtual_devices_reach_the_locker_alone` and `a_menu_behind_does_not_take_the_keyboard_from_the_lock`.
- **An X11 drag ends on Yuna's side alone**: its program keeps its grab, the locker has the pointer. X11's
  windows and menus are behind too. Checked by `an_x11_drag_ends_as_the_session_locks` and
  `an_x11_program_is_behind_the_lock`.
- **The clipboard is offered to the locker** as to any client that has the keyboard. A password manager's text can then be pasted.

## Agents' tools

- **A window of a locked seat is neither captured, read nor pressed**: `capture` and `accessibility` fail, those that wait
  included, and say that the seat is locked. A locker cannot be read by `accessibility` either. Checked by
  `an_agent_is_told_that_its_seat_is_locked` and `a_locked_session_is_not_read`.
- **`windows` still lists the windows**: their titles are the agent's own programs'. Refused for now: a `locked` state in
  the tools' answers, which nothing asked for.

## Not built yet

Stage 2b's, with [M2.38](../plan/m2.38-the-lock-on-the-desktop.md), by
[ADR-0108](../adr/0108-the-lock-begun-by-yuna-a-dead-or-frozen-locker-relieved.md) but for logind's `Unlock` and the ping. Until then a frozen
locker keeps its seat locked.

- **On the desktop, only the locker that the configuration names takes over from a dead one (owner)**: Yuna does not ship there without it.
  To ask in `SessionLock::handle_manager_request`.
- **It is the program that Yuna itself starts**, known by its private connection, and [read at login](session.md#what-the-keeper-holds).
  Refused: a name or a path, which any program can take.
- **A key brings a dead locker back; `yuna unlock` is the last way, typed on a text console (owner)**. Yuna takes it only while no locker
  lives, from a process whose logind session is the same user's, local, and on a console. Refused: logind's `Unlock`, which any
  program of the user may ask without a password, unnamed; and no way at all.
- **A frozen locker counts as dead**: asked by `xdg_wm_base`'s ping where it binds it, else by a new `configure` of its surface, which
  it may answer late: one that never answered yet has longer. It is asked at a key, never by a timer at rest.

This page was written with M2.27.
