# What a seat tells its clients

Concerns: `crates/yuna-seat`, `crates/yuna/src/seat_check.rs`, `references/seat`, `fuzz/targets/input.rs`

Where a seat's pointer and keyboard are, what they hold, and what each client is told. `yuna-seat` holds these rules
alone, with no Wayland object; Yuna uses them [from M2.12e](#not-built-yet).

## Whose input it is

- **Each input names its device and on whose behalf it is made** (`Origin`): a person, an agent, or a client through a
  virtual device. Each press keeps it. No right depends on it yet
  ([#36](https://github.com/Slime-Corp/Yuna/issues/36)).
- **Nothing assumes that a seat is alone**: `Seat` is a plain value, without a global nor a name. Checked by
  `two_seats_share_nothing`.
- **What is under the pointer is asked of the core, never given** (`Space`), and only when a rule needs it: a grab may not.
  Hit tests, the popups' tree and Xwayland stay outside.

## The pointer and its buttons

- **A held button keeps the pointer on the surface pressed**, or on nothing, until the last is released. The place is told from
  where that surface is now.
- **A button or a key that two devices hold is released by the last that lets it go.**
- **A release goes to the client that was sent the press, and to no other.** A drag that takes the button ends the press: its
  client is told that the pointer left, and no release.
- **Once nothing keeps the pointer, it looks again at once** at what is under it: windows may have moved. After an X11
  program's drag, the core answers nothing until its source has dropped or left, or 5 s have passed, since that source may
  still look for its target.
- **A button held on a surface that goes keeps the pointer no more, and a drag that started there is cancelled.** As with Smithay.
- **A drag starts from a button still held, by the serial of its press, which its client was sent.** The first of a press enters
  what is under it at once; the next ones wait for a motion or a change on screen, so that a client that starts one at each
  `enter` does not make Yuna run in circles.

## Popups

- **A popup's grab answers the user**: its serial is the keyboard's `enter` on its window, a press that its client was sent,
  on the window that has the keyboard, or the last button pressed. A menu may name again what the one open named, as programs do.
- **The keyboard is on the topmost popup, the pointer on their client's surfaces alone.** A press elsewhere dismisses them all,
  then goes to what is there and holds the pointer as any press. A drag out of a menu leaves it open.
- **A popup on one that does not grab is its client's error**, as xdg-shell has it.

## The keyboard

- **When another keyboard comes in use, a client is told its keymap, then its modifiers.** With keys held on either, its surface is
  left and entered again: it would never be told the release of a key of the old keymap
  ([ADR-0224](../adr/0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md)).
- **A release never puts a keyboard in use, nor do modifiers let go**: the surface was told that they were up as the other came.
- **The keyboard leaves a surface that is destroyed**, the pointer does not say so: a client repeats a held key by itself until it is told.

## A client that stops reading

- **It is owed a state, never a list of events**: the surface, the place in it, what was scrolled there by source, the drag over it.
  It is told before its next button or drop, and once it reads again. An 8,000 Hz mouse adds nothing to what Yuna keeps for it.
  Refused: motions merged into one pending event, which crossings, drags and several sources defeat.
- **It ends as if it had read everything**: the same presses and drops at the same places. What it scrolled on a surface that it never
  heard of is lost. Checked by `a_client_that_was_frozen_ends_as_one_that_read_everything`.
- **A button that it holds for pressed and that is its own no more** makes it told that the pointer left, even back at the same place,
  unless it was told so since the press.

## Beside Smithay's seat

Two comparisons, until M2.12e: `references/seat` gives both the same devices over the same windows, and compares all that clients
are told; `Config::check_seat` has the rules follow Yuna's own seat in its tests, WLCS and the fuzz target `input_whole`: who holds
what, not each message. A difference outside these lists fails. Each has its test: the module `differences` for the first.

- **A button is released, or a drag ends**: Yuna looks at once at what is under the pointer, Smithay at the next motion.
- **A window moves under a held button**: Smithay gives places from where it was.
- **A scroll that says nothing**, a place repeated to the window that holds the pointer when others move: Yuna sends neither.

In Yuna itself, named by `SeatDifference`, whose documentation says why: `LooksAtTheRelease`, `ReleaseWithoutItsPress`,
`ButtonOfTwoDevices`, `DragFromAMenu`, `DragEndsWithItsSurface`, `PopupOverOneWithoutGrab`, `PressThatClosesMenus`,
`KeyNotSent`, `MenuOfItsMenusSerial`, `KeysOfAKeymap`. A headless story shows each.

After a change of the rules, run some 100,000 sequences (`PROPTEST_CASES`) and the fuzz target `input` for a few minutes: a
few hundred sequences have let faults pass.

## Not built yet

- **Yuna uses these rules for all of the seat at once**, the drag's grab included, at
  [M2.12e](../plan/m2.12-seats-and-input.md): two seats that each hold half of it would contradict each other.
- **The chain that every input goes through** is one function, its order written as code: accessibility filters; the device's state and
  bounds; the lock; the switch of virtual terminal; Yuna's shortcuts and gestures; inhibitors; the grab; pointer constraints; the
  input method; the client. A link is written when its feature is. Refused: a list of filter objects, an extension that nothing needs.
  `yuna-input` brings it, with the keymaps.
