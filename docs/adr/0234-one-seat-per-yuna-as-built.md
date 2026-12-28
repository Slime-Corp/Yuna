# 0234. One seat per Yuna as built: chosen at the start, closed once, and what still names a seat

- Status: Accepted; supersedes in part
  [0138](0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md) (the owner's idle seat in an
  agent's Yuna; the seat filter of Yuna's fork of Smithay),
  [0222](0222-yuna-mcp-a-small-front-that-starts-a-yuna-for-each-seat.md) (a test of two `wl_seat`s
  in one compositor) and
  [0227](0227-the-front-as-built-its-bounds-its-children-and-the-programs-logs.md) (several seats in
  a server alone)
- Date: 2026-12-28

## Context

[ADR-0138](0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md) decides that a Yuna serves one
seat, the owner's or an agent's. Since M2.12a, `yuna mcp` starts a Yuna for each seat, but each
still held two: the agent's, and the owner's, idle, without an output or a global. The core kept a
list of seats, and at each request looked for the seat a client, a surface or a `wl_seat` belonged
to. Only tests put several live seats in one compositor.

M2.12d and M2.12e build Yuna's own seat
([ADR-0223](0223-the-seats-rules-a-pure-crate-and-one-input-chain.md)). It should not have to
reproduce a separation between seats that no program meets.

## Decision

- **A compositor serves one seat for its whole life**, named by its `Config` as a `ServedSeat`: the
  owner's, or an agent's with its id. Nothing adds a seat later. The seat exists from the start; the
  MCP server's `seat create` gives it its output, socket and X display, once.
- **An agent's seat closes once** (`Compositor::close_seat`), and its Yuna then serves none: a call
  that names it is refused, and no client is taken. The front stops that Yuna next. The seat's
  `wl_seat` global stays until then: no client is left to see it.
- **Every client is the seat's.** What asked "is this client, surface or `wl_seat` of this seat?" is
  gone. Where that question also refused a surface whose client had left, the code now asks whether
  the surface is alive.
- **What depends on the kind of seat is decided at the start**: the virtual keyboard's and pointer's
  globals exist only in an agent's Yuna. Sandboxed clients still do not see them.
- **The captures' queue is gone.** A seat has one capture at a time, so no frame waits for an
  encoder. Captures cancelled while encoding still count against the limit of encoders. The front
  holds the bound across seats
  ([ADR-0179](0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)).
- **Seat ids stay in every public contract**, unchanged: the command line, the IPC socket, MCP's
  tools, `yuna-ipc`. A wrong id is refused as before.

### What still names a seat

Left on purpose, each until the milestone that rewrites it ([debt](../debt.md#the-headless-compositor)):
the layout model's branch per seat, `yuna-motion`'s change of some seats alone, the MCP server's maps
by seat, and the maps by seat of the selections, text fields, X11 drags, Xwaylands and rest auditor.
Each holds one entry.

### The tests removed

Eight, each about two seats in one compositor. Every other test that had several seats keeps its
assertions with one, but for what it said of the other seat. All were in
`crates/yuna/tests/headless/`.

| Test | Why it goes |
|---|---|
| `seats::a_closed_seats_global_is_destroyed_after_its_lifetime_on_yunas_clock` | No client is left to see a closed seat's global. The rule stays tested for outputs, in `outputs.rs`. |
| `seats::each_seats_commits_are_counted_apart` | One seat to count. |
| `motion::an_agents_seat_removed_does_not_snap_the_owners_motion` | No other seat's motion. An output's removal stays tested. |
| `x11_pairing::an_x11_windows_startup_id_never_uses_another_seats_token` | No other seat's token. |
| `x11_pairing::a_wayland_activation_never_uses_another_seats_token` | The same; a token's validity stays tested in `activation.rs`. |
| `keyboard_layouts::a_change_is_the_seats_own` | One keyboard. |
| `x11_windows::x11_windows_of_two_seats_stay_apart` | Each Xwayland is in a Yuna of its own. |
| `captures::captures_in_flight_are_one_more_than_the_encoders` | One capture at a time. The bound is the front's, tested in `mcp/front/model/tests.rs`. |

## Alternatives considered

- **Remove the seat's id everywhere**, layout, IPC and MCP included: less code, but it changes public
  contracts for no user, and rewrites modules that later milestones replace.
- **Keep the list, and refuse a second seat**: a small change, but every lookup and its dead branches
  stay, and M2.12e would carry them over.
- **Make the seat at `seat create`**: closer to MCP's words, but the core would have a state "no seat
  yet" beside "closed", and Smithay's globals would come after clients could connect.
- **Keep the owner's idle seat in an agent's Yuna**: nothing to change in the tests, but its output
  hid a rule from them, below.

## Consequences

- Isolation between agents rests on processes alone: a program that reaches another Yuna's socket is
  that Yuna's client, as before.
- **A layout change waits for the next refresh of the seat's own outputs.** That was always the rule,
  but an arrangement runs at any output's refresh, and in the tests the owner's idle output often gave
  one at once. The stories that relied on it now wait for the refresh; Yuna's code did not change.
- **Three things a program or a user may see change**, all on an agent's seat but the last:
  - an `XKB_DEFAULT_LAYOUT` that libxkbcommon cannot load no longer stops its Yuna from starting: it
    stopped the owner's idle seat;
  - `wl_seat` comes first among the globals, rather than nearly last;
  - an activation token whose surface is destroyed before its commit is refused on the owner's seat
    too, as on an agent's.
- No test has two `wl_seat`s in one compositor any more: none can.
- Patch 2 of Yuna's fork of Smithay has no user left for its `wl_seat` half; it goes at the next base
  ([patches](../smithay-patches.md)).

## Validation and reconsideration

The headless stories, `tests/mcp.rs`, `tests/mcp_front.rs`, WLCS, the traces and the input's fuzz
target run on one seat. Looked at again if one Yuna must serve several people at once, which no use
in the [ROADMAP](../ROADMAP.md) asks.
