# What a seat tells its clients

Concerns: `crates/yuna-seat`, `crates/yuna/src/seat_events.rs`, `crates/yuna/src/seat_protocol.rs`, `crates/yuna/src/congestion.rs`, `fuzz/targets/input.rs`

Where a seat's pointer and keyboard are, what they hold, and what each client is told, once an input
[is read](keyboards.md). `yuna-seat` holds these rules alone, with no Wayland object.

## Whose input it is

- **Each press names its device and on whose behalf it is made** (`Origin`): a person, an agent, or a client through a
  virtual device; Yuna remembers it. No right depends on it yet
  ([#36](https://github.com/Slime-Corp/Yuna/issues/36)).
- **Nothing assumes that a seat is alone**: `Seat` is a plain value, without a global nor a name. Checked by
  `two_seats_share_nothing`.
- **What is under the pointer is asked of the core, never given** (`Space`), and only when a rule needs it: a grab may not.
  The popups' tree and Xwayland stay outside.

## The pointer and its buttons

- **A held button keeps the pointer on the surface pressed**, or on nothing, until the last is released or a menu opens. The place
  is told from where that surface is now.
- **A button or a key that two devices hold is released by the last that lets it go.**
- **A release goes to the client that was sent the press, and to no other.** A drag that takes the button ends the press: its
  client is told that the pointer left, and no release.
- **Once nothing keeps the pointer, it looks again at once** at what is under it: windows may have moved. After an X11
  program's drag, the core answers nothing until its source has dropped or left, or for 5 s: it may still look for its target.
- **A button held on a surface that goes keeps the pointer no more, and a drag that started there is cancelled.**
- **A drag starts from the button that holds the pointer**, by the serial of its press, which its client was sent. The first of
  a press enters what is under it at once; the next wait for a motion or a change on screen, so that a client that starts one at
  each `enter` makes no loop.

## Popups

- **A popup's grab answers the user**: it names the last button pressed, if that was on its window or a menu of it; or, on the
  window that has the keyboard, the keyboard's `enter` or the last key pressed. A menu may name again what the one open named, as
  programs do. Refused: any press remembered, by which an old click on one window opens a menu on another.
- **The keyboard is on the topmost popup, the pointer on their client's surfaces alone.** A press elsewhere dismisses them all,
  then goes to what is there and holds the pointer as any press. A drag out of a menu leaves it open.
- **A popup on one that does not grab is its client's error**, as xdg-shell has it. One that asks for its grab again loses it.

## The keyboard

- **When another keyboard comes in use, a client is told its keymap, then its modifiers.** With keys held on either, its surface is
  left and entered again: it would never be told the release of a key of the old keymap
  ([ADR-0224](../adr/0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md)).
- **A release never puts a keyboard in use, nor do modifiers let go**: the surface was told that they were up as the other came.
- **The keyboard leaves a surface that is destroyed**, the pointer does not say so: a client repeats a held key by itself until it is told.

## A client that stops reading

- **It is owed a state, never a list of events**: the surface, the place in it, what was scrolled there by source, the drag over it.
  It is told before its next button or drop, and once it reads again; an axis's distance and its end in two frames, never one.
  Refused: motions merged into one event, which crossings and drags defeat.
- **It ends as if it had read everything**: the same presses at the same places, and the same drops from the rules (a target that
  answered nothing to a drag's offer takes none). What it scrolled on a surface that it never
  heard of is lost. Checked by `a_client_that_was_frozen_ends_as_one_that_read_everything`.
- **A button that it holds for pressed and that is its own no more** makes it told that the pointer left, even back at the same place,
  unless it was told so since the press, or destroyed the surface.

## In Yuna

- **Nothing is under a pointer that never moved**, nor under a drag that offers no type yet, or that is over an X11 window: the X11 side
  tells that window itself.
- **What is under the pointer is what is drawn there**: a window's parts beyond its rectangle, which the drawing cuts, take no input.
  Refused: looking past it, as WLCS wants, since an unseen shadow would take the clicks meant for the window beside.
- **The pointer looks again when what is under it changed**: a menu drawn, a window moved, a surface's input region or an output changed.
- **A client is known to be stuck when its socket takes no more**; what watches it goes once it reads again. It is written to within a
  round too, or a burst would end it. An X11 program's drag over it is owed as a Wayland one's. Past 1 MiB of other events, or 64
  keymaps, those of the keyboards that it makes counted, it is ended.
- **A drag's source is told what its target answers now, once a round and only if it changed**; a frozen one, once it reads again or at
  the drop. A target answers each motion, windows that the drag crosses answer by turns, and each answer told would end a frozen
  source. An X11 source, which waits for an answer to each place, has them all.

After a change of the rules, run some 100,000 sequences (`PROPTEST_CASES`) and the fuzz targets `input` and `input_whole` for a few
minutes: a few hundred let faults pass.
