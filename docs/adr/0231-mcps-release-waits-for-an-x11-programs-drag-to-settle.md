# 0231. MCP's `release` waits for an X11 program's drag to settle

- Status: Superseded by
  [0232](0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md)
- Date: 2026-12-27

## Context

GTK and Qt start a drag at the first motion of a press, and look for its target at each motion. An
agent presses a window with one call of MCP's `pointer`, then releases with the next, given a place:
Yuna moved the pointer and released the button in one round, so that the button was up before an X11
program had started its drag. Yuna then knew of none, never showed the window that stands for
Wayland's windows in X11 ([ADR-0102](0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md)),
and an X11 window hidden under the Wayland one took the drop: 10 times in 10 with a source that
copies those toolkits. A `move` then a `release` sent at once raced in the same way, more rarely.

A hand gives a program the time: it stops before it lets go. The owner had refused, on 2026-11-18
and 2026-11-19, to hold every release until the X11 manager confirms: that would delay a hand's.

## Decision

The owner chose, on 2026-12-27, to leave a short time between the pointer's arrival and the release
an agent asks for:

- **Only MCP's `release`, of a button held on an X11 window, its pointer moved since the press.** Any
  other goes at once: a Wayland window's, a click, a release without a motion.
- **With no drag that Yuna knows of, it goes 200 ms after the motion**, the program's time to start
  one. With one, it goes 100 ms after the waiting release finds it settled: accepted by the Wayland
  window under the pointer, and the X11 window that stands for Wayland's there or gone as it should
  be. Those 100 ms let the source read its target's answer.
- **A drag not settled one second after the motion is released then**: a Wayland window that never
  accepts costs it.
- **On real time**, whatever the compositor's clock: the X11 program runs on it.
- **The calls after it wait too**, unread, so that inputs keep their order. One release waits at
  most; its answer, as small as any `pointer` answer, reserves nothing
  ([ADR-0179](0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)).

## Alternatives considered

- **The tool's description alone**, which asks for a `move` between: an agent that forgets it drops
  in a hidden window and is told nothing.
- **100 ms for the program to start its drag too**: built first; the tests' source took longer once in
  some 200 runs, on a machine with several runs for each core.
- **A fixed pause after every motion with a button held**: simpler, but it delays Wayland's
  programs, which gain nothing, and a drag slower than the pause still fails.
- **Holding every release, a hand's too**: the owner's desktop would pay a delay for a race a hand
  does not lose.
- **Running rounds inside the call**: no request to keep aside, but the loop would spin while the
  client's next request or a program's end waits to be read.

## Consequences

- A slider or a text selection in an X11 window, dragged by an agent, is released 200 ms after its
  last motion, or at once if the agent took longer to ask.
- A program that takes over 200 ms to start its drag, on a machine short of processor, still loses
  it. A hand's release, and that of a program that drives a virtual pointer, are as before
  ([debt](../debt.md#xwayland)).

## Validation and reconsideration

Three stories of `x11_drags.rs`, through MCP: a toolkit's drag dropped on the Wayland window, by a
`release` at a place and by a `move` and a `release` sent at once; a window that refuses; a press that
starts no drag, the calls sent with it kept in order. Without the wait all three failed 6 times in 6;
with it none in 385 runs, 359 of them with several runs for each core. Not run: GTK and Qt
themselves.

Looked at again with Yuna's own X11 window manager, at M2.17, which may know what the manager's
thread tells late today.
