# What a sandboxed program sees

Concerns: `crates/yuna-core/src/security_context.rs`, `crates/yuna-core/src/security_context`,
`crates/yuna-wayland/src/security_context.rs`, `crates/yuna-core/src/state.rs`

A sandbox engine, Flatpak, gives Yuna a listening socket through `security-context-v1` for the programs that it isolates. Those that come
through it are clients of the seat as any other, but marked *sandboxed*.

- **A sandboxed program never sees the sensitive protocols**: those that read or act past its own windows, and
  `security-context-v1` itself, so that no sandbox widens itself (`is_trusted`). [`protocols.md`](../protocols.md) names them, and a protocol added later
  says there whether it is one. Checked by `a_sandboxed_program_never_sees_the_sensitive_globals`.
- **Every other program sees all that its seat offers.** Hiding a protocol from a program outside a sandbox protects nothing: it reads the user's files, and
  may start `wl-copy` itself. Refused: a list of programs allowed, which such a program gets round and which names each tool by hand;
  and Flatpak's programs known by their systemd unit, a second way to say one thing.
- **A sandbox outlives the client that made it.** It ends when its `close_fd` hangs up or when its socket is shut down, and the programs
  already connected stay; or with its seat, which ends them too. Checked by `a_sandbox_ends_with_its_seat_or_its_socket` and
  `programs_connected_as_their_sandbox_ends_are_served`.
- **A seat has 128 at once**, those being made included (`MAX_SANDBOXES_PER_SEAT`): each holds two of Yuna's descriptors. One more is
  inert, its socket closed, so that its programs are refused and its engine is not ended. Checked by `a_seats_sandboxes_are_bounded`.
- **The names that an engine gives go to the log alone.** No right follows from them: only the engine says them.
- **An X11 program let out of its sandbox is a client of the seat's Xwayland**, which isolates nothing: the sandbox's own choice.

## Not built yet

- **A capture or a new keyboard, asked and allowed for each program**: Stage 6. Until then a sandboxed program has neither.

This page was written with M2.15.
