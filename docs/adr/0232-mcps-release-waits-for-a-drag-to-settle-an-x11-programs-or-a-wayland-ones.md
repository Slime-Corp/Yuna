# 0232. MCP's `release` waits for a drag to settle, an X11 program's or a Wayland one's

- Status: Accepted; supersedes
  [0231](0231-mcps-release-waits-for-an-x11-programs-drag-to-settle.md), whole
- Date: 2026-12-27

## Context

Toolkits start a drag at the first motion of a press. An agent presses a window with one call of
MCP's `pointer`, then releases with the next, given a place: Yuna moved the pointer and released the
button in one round, so that the button was up before the program had started its drag.

- **An X11 program's** drag then dropped on an X11 window hidden under the Wayland one, 10 times in
  10: Yuna knew of no drag, and never showed the window that stands for Wayland's windows in X11
  ([ADR-0102](0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md)).
  ADR-0231 had the `release` wait, for X11 programs alone.
- **A Wayland program's** drag was refused, its button no longer held. ADR-0231 held that Wayland
  programs gained nothing from a wait: that was wrong.
- **A Wayland drag that started at the pointer's last motion** never dropped either, however late the
  release, a hand's too: Smithay's grab enters a window at a motion alone, and none came.

A hand gives a program the time: it stops before it lets go. The owner had refused, on 2026-11-18
and 2026-11-19, to hold every release until the X11 manager confirms: that would delay a hand's.

## Decision

The owner chose, on 2026-12-27, to leave a short time between the pointer's arrival and the release
an agent asks for, then to fix Wayland's drags in the same way:

- **A Wayland drag enters what is under the pointer as it starts**, on every seat: Yuna repeats the
  pointer's motion where it is. Only a press's first drag does: a program may ask for one after
  another without end, and each offer would fill the connection of the program under the pointer.
- **MCP's `release` waits** when its button is held on a window whose program may start a drag, its
  pointer moved since the press. An X11 program always may; a Wayland one with a data device on the
  seat (`wl_data_device`). Any other release goes at once: a click, a release without a motion, one
  in a menu that holds a grab, from which no drag starts.
- **With no drag that Yuna knows of, it goes 200 ms after the motion**, the program's time to start
  one. With one, it goes 100 ms after the waiting release finds it settled: accepted by the window
  under the pointer, if that window was offered it; and, for an X11 program's, the X11 window that
  stands for Wayland's there or gone as it should be. Those 100 ms let the source read its target's
  answer.
- **A drag not settled one second after the motion is released then**: a window that never accepts
  costs it.
- **On real time**, whatever the compositor's clock: the program runs on it.
- **The calls after it wait too**, unread, so that inputs keep their order. One release waits at
  most; its answer, as small as any `pointer` answer, reserves nothing
  ([ADR-0179](0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)).

## Alternatives considered

- **The tool's description alone**, which asks for a `move` between: an agent that forgets it drops
  in a hidden window, or nowhere, and is told nothing.
- **The drag entering at its start, without the wait for Wayland programs**: a `release` given a place
  still loses every drag, as nothing leaves the program a round to start it.
- **100 ms for the program to start its drag too**: built first; the tests' source took longer once in
  some 200 runs, on a machine with several runs for each core.
- **A fixed pause after every motion with a button held**: simpler, but it delays programs that can
  start no drag, and a drag slower than the pause still fails.
- **Holding every release, a hand's too**: the owner's desktop would pay a delay for a race a hand
  does not lose.
- **Running rounds inside the call**: no request to keep aside, but the loop would spin while the
  client's next request or a program's end waits to be read.

## Consequences

- A slider or a text selection dragged by an agent is released 200 ms after its last motion, or at
  once if the agent took longer to ask: in Wayland windows too, since most toolkits have a data
  device.
- The source of a drag that starts on its own window is told so at once, by an `enter`, where it was
  told at the next motion.
- A program that takes over 200 ms to start its drag, on a machine short of processor, still loses
  it. A hand's release, and that of a program that drives a virtual pointer, wait for nothing
  ([debt](../debt.md#xwayland)).

## Validation and reconsideration

Stories through MCP, in `x11_drags.rs` for the drags that touch X11, in `drags.rs` for those between
Wayland programs: dropped by a `release` at a place and by a `move` and a `release` sent at once; a
target that answers late or never; and the windows whose release waits or does not. The rule's parts,
taken out one by one, each made at least one fail.
WLCS's `data_offer_advertises_source_mime_type`, which failed, passes. Not run: GTK and Qt themselves.

Looked at again with Yuna's own seat, at M2.12e, which replaces Smithay's grab, and with its own X11
window manager, at M2.17, which may know what the manager's thread tells late today.
