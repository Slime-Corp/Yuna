# How an input is read, and with which keymap

Concerns: `crates/yuna-input`, `crates/yuna-core/src/input.rs`, `crates/yuna-core/src/virtual_input`, `crates/yuna/src/bin/yuna-keymap.rs`

What a device does goes through one chain, `Input::handle`, which reads its keys with its keymap, then gives them to
[the seat's rules](seat.md). `yuna-input` owns libxkbcommon, by the few functions that it declares itself, and holds the keyboards' states.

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
- **The seat's keymap is compiled where the seat is, once (owner)**: a click sent after a change must not pass before it. A client's is
  [read elsewhere first](#a-clients-keymap).
- **A character that no key types has a keymap made for it**, a keyboard's of its own: what the agent holds waits for its keyboard to come back.

## Modifiers that a device asks

- **They replace all that was in effect**, what keys held do and what others asked included: the protocol has it so. The last who asked decides.
- **A key ends what it changes**: releasing Shift ends a Shift that a device asked, a key that chooses the group ends every group asked. As
  with Smithay.

## A device that goes

- **It releases its keys, the last pressed first, its buttons, and the modifiers that it asked**, its group too.
- **What others hold stays**: what another device asked too, and the group of the last who asked. Once the last who asked is gone, what the
  keys held do comes back; a lock that it undid does not. Checked by `a_device_that_goes_takes_what_is_its_own_and_nothing_else`.
- **None of this puts its keyboard in use.** If it had brought it, the seat's own comes back.

## A client's keymap

- **A process of its own reads it, `yuna-keymap`, which ends at once (owner)**: it compiles the text, and writes it out again for Yuna, which
  compiles that alone. Yuna never opens the client's file, and no client waits for another's keymap. Refused: a grammar of ours in
  front of libxkbcommon, which would refuse keymaps that programs send, or follow each of its versions.
- **It is bounded**: 1 MiB read, 256 KiB written out, one second of processor, 256 MiB of memory, 5 s in all. One that fails, takes too long
  or writes too much has its keymap refused, as one that XKB does not compile: the keyboard is as before it. Past the 5 s nothing
  waits for it, even if a file that never answers holds it in the kernel.
- **It is read, never mapped**: a file cut while a map of it is read ends its reader.
- **It includes XKB's own files alone, by plain names**: `wtype` sends such keymaps.
- **While it is read, all that its client's virtual devices do waits, in order**, so that a click made after a key comes after it. Past 4,096 steps,
  the ends of its devices counted, or 16 keymaps waiting, the client is ended: what it did cannot be dropped in silence. Its `wl_display.sync` does not wait: it may be answered some
  milliseconds before its keys reach the window ([debt](../debt.md)).
- **Nothing watches when no keymap is read**: the process and its time limit are the two sources, gone with it.

## A virtual device

- **What a client did before it left is still done**, once its keymap is read: tools type, then exit. With nothing left to do, the reading
  ends with it, and what its devices hold is let go at once.
- **A virtual pointer's requests wait for its `frame`**, as `wlr-virtual-pointer` says: motions are merged, 32 acts at most are kept, then done.
- **A client has 8 virtual devices at most**: those past it do nothing. Each is a keyboard's state, and what it holds.
