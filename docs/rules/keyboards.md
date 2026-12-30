# How an input is read, and with which keymap

Concerns: `crates/yuna-input`, `crates/yuna/src/seat_check.rs`, `references/seat`

What a device does goes through one chain, `Input::handle`, which reads its keys with its keymap, then gives them to
[the seat's rules](seat.md). `yuna-input` owns libxkbcommon and holds the keyboards' states; Yuna compiles its keymaps with it, and
uses the rest [from M2.12e](#not-built-yet).

## The chain

- **Every input goes through one function, whose order is its body's**: accessibility's filters; the device's state and bounds; the
  lock; the switch of virtual terminal; Yuna's shortcuts and gestures; their inhibitors; the grab; pointer constraints; the input
  method; the client. A link is written when its feature is, at its place. Refused: a list of filter objects, an extension
  that nothing needs.
- **Each input names its device**, motions and scrolls too: a later link may treat a person's and an agent's apart.
- **A press of a key that the keymap does not name is refused**: it would type nothing, and fill what a seat may hold.

## A state for each keymap in use

- **The devices without a keymap of their own share the seat's state (owner)**: Shift on one makes a capital of another's letter. A
  virtual keyboard that brings a keymap has a state of its own: its Caps Lock, its group and its Ctrl stay with its keys, and
  wait for it when another keyboard is used. Refused: a state for each device, with which two keyboards do not work together, and one
  for the seat ([ADR-0224](../adr/0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md)).
- **Two keymaps of the same text are one for the clients**, who are not told it again.
- **A keyboard that changes its keymap keeps its keys held**, read by the new one as if they were pressed there: a Caps Lock held locks there,
  one locked before does not stay. The seat's own does not change while keys are held on it.
- **Keymaps are compiled where the seat is, once (owner)**: a click sent after a change must not pass before it.

## Modifiers that a device asks

- **They replace all that was in effect**, what keys held do and what others asked included: the protocol has it so. The last who asked decides.
- **A key ends what it changes**: releasing Shift ends a Shift that a device asked, a key that chooses the group ends every group asked. As
  with Smithay.

## A device that goes

- **It releases its keys, the last pressed first, its buttons, and the modifiers that it asked**, its group too.
- **What others hold stays**: what another device asked too, and the group of the last who asked. Once the last who asked is gone, what the
  keys held do comes back; a lock that it undid does not. A mask alone, as Yuna takes back today, undoes theirs. Checked by `a_device_that_goes_takes_what_is_its_own_and_nothing_else`.
- **None of this puts its keyboard in use.** If it had brought it, the seat's own comes back.

## A client's keymap

- **It is read, never mapped, and refused past 1 MiB**: a file cut while a map of it is read would end Yuna.

## Beside Smithay's keyboard

- **Smithay has one keyboard, which starts anew at each change of keymap.** `references/seat` gives it one for each keymap in use, so that it
  judges the modifiers and the groups of each; what a device leaves when it goes is foreseen there by the test, then judged.
- In Yuna itself, `SeatDifference` names four: `KeysOfAKeymap`, `ModifiersOfAKeymap`, `LayoutUnderAKeymap` and
  `ModifiersOfADeviceGone`. A headless story shows each.

## Not built yet

- **Yuna's own keys and its clients' go through the chain** at [M2.12e](../plan/m2.12-seats-and-input.md), with the characters that no key
  types, on a keymap made for them. Until then Smithay's keyboard types them, one state for all.
