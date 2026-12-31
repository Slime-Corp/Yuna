# What an agent and its scripts can do on a seat

Concerns: `crates/yuna-mcp/src`, `crates/yuna-socket/src/socket.rs`, `crates/yuna/src/msg.rs`, `crates/yuna/src/msg/call.rs`,
`crates/yuna-core/src/drawing/changes.rs`, `crates/yuna-core/src/drawing/capture.rs`, `crates/yuna-process`, `crates/yuna/tests/contracts/tools-list.json`

`(owner)`: the owner decided it, and alone changes it.

## One contract, two ways in

- **A script calls MCP's own tools.** The socket's request `call` takes a tool's name and arguments, and gives its result,
  as MCP does; `yuna msg call` asks it. A tool added to one is in the other. Refused: verbs of the socket's own, a second
  contract to keep true. Checked by `the_same_story_passes_through_yuna_msg`, one story by both ways.
- **A socket reaches one agent's seat, never the owner's.** `seat create` tells it as `yuna_socket`; elsewhere every tool is
  refused, `agent_seat_only`. The calls stay out of `yuna-ipc`'s `Command`, which any program of the user may send on the
  desktop. A script neither makes nor closes a seat: that is its agent's. Checked by `every_tool_is_refused_on_the_owners_seat`.
- **One log of events, a cursor for each reader (owner).** MCP's client and every subscriber read the same record. Refused: a
  copy for each reader, whose memory grows with them; no events for the scripts of an agent's seat.
- **No tool runs a script inside Yuna.** An agent's own shell does it, bounded and stopped outside the compositor.

## Acting

- **An action says what it changed.** `pointer`, `touch` and `keyboard` answer once nothing was drawn again for 100 ms (`QUIET`), 1 s at
  most (`WATCH`): the windows opened and closed, the focus, the regions drawn. A program slower than 100 ms to answer is not
  seen: the agent waits for it with `windows` or `events`. `watch_ms` changes the bound, 0 answers at once. An action by
  place is never refused for want of room to wait, only not watched; one by name, which must wait, is. On a manual clock,
  nothing passes between two calls: it answers at once, and a `watch_ms` but 0 is refused.
- **A press aimed at a stale capture is refused.** What counts is whether the pixel was drawn again since, not whether it
  differs. Refused: comparing the pixels, which holds each capture's image and misses a button replaced by its like. The
  cost: a window that draws itself whole at each blink of a caret, as Qt Quick's do, and GTK 4's drawn by cairo, refused all 30
  clicks made 0.7 s after their captures or later. So the refusal gives the call that works there: the same place without `capture`, or the name. A
  move, a scroll and a release are not held to it: a release ends what its press began. What a program committed and Yuna has
  not drawn yet is not seen. Checked by `a_press_on_a_stale_capture_is_refused`.
- **An element is aimed at by its exact name.** Never by a part of it: while a window loads, `Delete all` may be there before
  `Delete`. Among several, those shown, then those that take the focus, since a button and its label bear one name; if several are
  left, nothing is done and they are listed. Nor is anything done while a program's tree was read in part, which may hide
  another, or while an element of that name did not say its states: `window` or `pid` leaves the others out.
- **It is pressed once shown, enabled, still and under no other window**, the same in two readings of the tree. What its own
  program draws over it is not known: no program tells it.
- **A text is committed whole when one of its characters has no key.** Toolkits apply a commit before the keys that came
  first: "Zoé" arrived as "éZo".

## Seeing

- **A capture can wait until its picture is still** (`still_ms`), and is taken anyway once its time is up, saying `still: false`:
  a clock that ticks must not hide a window. It does not count among the captures that the front bounds for every seat: it
  would have the others refused while it waits.
- **`max_size` makes a capture smaller, never a click wrong.** The scale is kept with the capture's id, so that a point read in the
  image is aimed as it is. Refused: leaving it to the clients, which scale without telling.

## The memory of a program

- **Each program has a bound**, 4 GiB or half the machine's memory if that is less, unless its start gives one; 0 lifts it, for
  a program that reserves far more than it uses. Such a program has no group of its own: a bound of Yuna's own stops it, if
  there is one, or the machine's memory.
- **A control group holds it where systemd gives one, a limit on each process elsewhere, and Yuna says which (owner).** The group
  counts all that the program started, and ends it whole and alone. Refused: the limit for each process everywhere, which several
  processes pass together; the group or nothing, which leaves containers without a bound; Yuna reading the memory now and then,
  which wakes it at rest and comes too late. Checked by `a_program_past_its_memory_bound_ends_whole_and_alone`, where a
  systemd answers.
- **The init and the guardians are in no program's group**, so that a program's end is told however it ends.
- **The group is made in Yuna's own slice, with the least bound of the groups Yuna is in**: a service or a scope that bounds
  Yuna no longer holds the programs, so its bound is written on each seat's, and told if it ends one, as is that of a slice above. Checked by
  `the_bound_of_yunas_own_group_holds_its_programs`, the slice by `a_bound_reached_around_the_seats_group_is_counted`.
- **Swap is not given.** With it, a leak would fill the disk's before it ends.

This page was written with M2.20. It holds over [ADR-0222](../adr/0222-yuna-mcp-a-small-front-that-starts-a-yuna-for-each-seat.md),
which gave no socket to the seats of `yuna mcp`, and [ADR-0183](../adr/0183-the-ipcs-reads-and-commands-minimise-a-floating-size-outputs.md),
which refused a wait on the socket: `call` waits as MCP does. What the older tools do is in
[ADR-0033](../adr/0033-the-mcp-server.md), [ADR-0120](../adr/0120-the-mcp-server-a-private-yuna-on-stdio.md) and those
that change them, not checked against the code here.
