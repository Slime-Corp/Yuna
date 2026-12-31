# The core, and what is built around it

Concerns: `crates/yuna-core`, `crates/yuna-xwm`, `crates/yuna-socket`, `crates/yuna-mcp`, `crates/yuna/src`, `crates/yuna-ipc`,
`crates/yuna-types`, `clippy.toml`

`(owner)`: the owner decided it, and alone changes it. Which crate may depend on which is held by
[the crate map](checks.md#the-crate-map).

## Its crates

- **`yuna-core` is the whole compositor, and knows nothing of who drives it.** Its public interface is `Compositor` and what its
  methods name. The program, the socket, the agents' server, WLCS and the tests call that alone: the language refuses the
  rest, since each is another crate. What one of them lacks becomes a method of `Compositor`, never a field shown. Two lists alone name them, since they count or join what is
  theirs: the rest auditor's sources and the table of tasks. A new source or thread of a server is added there.
- **The command socket is a crate of its own, `yuna-socket` (owner)**: Hollow and the scripts depend on nothing made for
  agents. An agent's seat has that socket too, so `yuna-mcp` depends on it, never the reverse. Refused: the socket inside
  `yuna-mcp`, which would tie the desktop's shell to the agents' server; and inside the core, which would then know its callers.
- **`yuna` is the program alone**: its command line, its signals, its fatal path, and `yuna msg`.
- **A change in `yuna-mcp` or `yuna-socket` builds the core no second time**: neither is under it, and no crate is made a
  library and a program at once.
- **No crate re-exports another's types**: each names the crate that defines them, so that a type has one name and one place.
  `yuna-core` still does it for the keyboard's layouts, two limits of the seat and the renderer's `Fault`: no more are added.
- **Each crate's documentation says what it promises, its bounds, how it fails and what it never does.**

## Its state

- **The state belongs to one thread**, which waits on no client, program or X server, but where the debt says so. A source of the event loop only
  notes what came; what follows is done between two rounds. The servers around the core have their own sources in its
  loop, through `Sources`, whose callbacks are given nothing of the state. Refused: the loop's own handle, by which a callback
  could reach the state in the middle of a protocol's request.
- **The drawing and the captures are a part apart (owner)**, the folder `drawing/`. The fields of `Drawing` and `Captures` are
  private to it: a protocol module tells it what went or changed, and cannot reach the renderer nor a queue. Refused: a
  crate of its own, which would need the core it reads; and thirteen fields of `State` that any handler could change.
- **What is left of `State` names the milestone that takes it out**, in `crates/map.toml`
  ([the guards](protocol-modules.md#the-guards-on-state-and-wayland-rs)).

## Commands and events

- **One type of command, one dispatch, for whoever asks**: `Compositor::command` takes the caller and `yuna-ipc`'s `Command`. MCP,
  the socket and the tests go through it, and the desktop's key bindings will. A command that names another seat's window or output is refused
  there, and an agent's bounds are checked there, so that no way in escapes them. One refused changes nothing and draws nothing.
- **What a command made is in its answer**, `Done`: a caller never looks for it by comparing before and after.
- **Events are marked where the state changes and built once a round**, repeats merged: their cost follows what changed, not the
  number of windows. Nothing is marked while nobody watches. Refused: comparing whole descriptions at each round. Checked by
  `the_event_stream_tells_what_the_compositor_describes`.
- **The core keeps no queue for a subscriber.** The seat's log, in `yuna-socket`, holds its last 1,024 events, and a reader that
  falls behind is told how many it missed. A program's exit is not among the core's events, since the core starts no
  program but Xwayland and its keymaps' reader.

## Threads and maps

- **Every thread starts through `tasks::spawn` and has its line in the table of `crates/yuna-core/src/tasks.rs`**: its owner, its
  inbox and what happens when it is full, its stop, its failure. Threads exchange messages, never the state. Clippy refuses
  the other ways to start one. `yuna-mcp`'s encoders are in the same table.
- **An X display's files are made and removed off the state's thread while its seat is served on the real clock**: a loaded
  disk held it 2.5 s. A program's start alone waits for the display, not the seat nor its other calls. On the manual clock the loop does
  it itself, so that a story runs the same each time. Checked by `a_seat_does_not_wait_for_its_displays_files` and
  `a_programs_start_alone_waits_for_its_seats_x_display`.
- **The X11 manager moves in Yuna's loop, never waits, and shares no lock**: it is a future, polled in a slice of each round, that gives its
  turn back wherever it would wait on X11. It runs the same on both clocks, so that a story needs no second try. Its panic ends its Xwayland
  alone. Refused: a thread, whose order against the loop no clock fixes; a state machine written by hand, for some twenty waits.
  Checked by `a_surface_committed_after_its_windows_serial_is_paired_with_it` and `a_panic_of_the_manager_ends_its_xwayland_alone`.
- **The map's lists have no global that a state passed down could replace**: the kinds allowed are in `crates/map.toml`.
- **On a frame's path, a map keyed by an id that Yuna gives hashes with rustc-hash**; the others change when a measure asks it. **One keyed by
  what a client chooses keeps the standard hash**, or a client could choose keys that collide.

## Not built yet

- **No `State` shared by the protocols' handlers**: M2.19. Until then a handler can still reach what is not in `drawing/`, and
  review keeps a module to its own.
- **A key that runs its action of the configuration as a command**: M2.33; a gesture: Stage 2c.

This page was written with M2.23. What the core must meet in the parts not written yet is in
[ADR-0082](../adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md).
