# What one client may take of what all share

Concerns: `crates/yuna-core/src/dmabuf/protocol.rs`, `crates/yuna-core/src/selection/writes.rs`,
`crates/yuna-core/src/presentation/protocol.rs`, `crates/yuna-core/src/state.rs`, `crates/yuna-xwm/src/bridge.rs`,
`crates/yuna-core/src/xwayland/selections.rs`, `crates/yuna-core/src/xwayland/drags.rs`

A client that asks too much, broken or hostile, must cost the others nothing: not their frame, not a descriptor, not their turn. This page has the rule, and
the shares that M2.15 set; the older bounds are still in [ADR-0131](../adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md) and
[ADR-0164](../adr/0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md).

- **Over a bound, Yuna refuses the one request, leaves the one thing undrawn or joins what waits; it never ends the client (owner)**: a window lost is better than
  the program and its user's work. Each bound is a named constant whose comment says why its figure. The one exception is a client that
  [does not read](waylands-wire.md) what it is sent.
- **What all share is bounded for each client**: descriptors, turns, time in a frame. Refused: one bound for a seat alone, which one client can fill, so that the
  others are refused in its place. A client is a connection: a hostile program may open several, up to [the seat's 256](../adr/0147-a-seat-connects-256-clients-at-most.md).
- **A client that damages its window 100,000 times a second delays no other's frame**, the ROADMAP's scenario: what it sent for a frame is read at once, then the
  next client's. Checked by `a_hundred_thousand_damages_a_second_delay_no_other_client`, by the frame that each commit makes on the manual clock; not timed.
- **A surface's damage is joined past 256 rectangles** (`MAX_DAMAGE_RECTS`), as its commit applies: the frame that shows it turns each into the output's
  pixels. More is drawn again than changed, never less. Checked by `damage_is_joined_past_its_bound_and_loses_nothing`.
- **What a client says is opaque counts for nothing past 256 rectangles** (`MAX_OPAQUE_RECTS`): Smithay compares each with all those before it at each new buffer, so
  that 100,000 would be billions of comparisons on the loop. The surface is drawn right, with what lies behind it. Checked by `an_opaque_region_past_its_bound_is_as_none`.
- **A client describes 256 planes of dmabufs at once, in buffers not made yet** (`MAX_PLANES_DESCRIBED_PER_CLIENT`): each keeps a descriptor of Yuna's open. A buffer past
  them fails, as any that Yuna cannot use. Checked by `a_client_describes_so_many_planes_at_once_and_no_more`.
- **A client has 8 reads of an agent's text at once, and a seat 32** (`MAX_CLIPBOARD_WRITES_PER_CLIENT`, `MAX_CLIPBOARD_WRITES`): one that starts reads and takes nothing
  keeps no other from pasting. Checked by `readers_that_never_read_are_bounded_and_closed_in_time`.
- **Between X11 and Wayland, a program has 8 transfers at once each way, and a seat 32** (`MAX_X11_TRANSFERS_PER_CLIENT`,
  `MAX_X11_TRANSFERS`), counted for the program that reads: a Wayland client, an X11 one, or the agents together; a drag's count with the
  clipboard's. An X11 program is the client of the window it names to receive, which X11 lets it choose. Its reads of an agent's text
  are its own too (`an_x11_program_has_its_own_share_of_the_reads_of_an_agents_text`). Checked by `a_program_with_all_its_reads_waiting_keeps_no_other_from_an_x11_copy` and
  `an_x11_program_that_takes_nothing_keeps_no_other_from_an_agents_text`.
- **A Wayland client makes 512 MIME types known to X11, and a seat's clients 4,096** (`MAX_X11_MIME_ATOMS_PER_CLIENT`, `MAX_X11_MIME_ATOMS`):
  Xwayland never forgets one, so that they stay counted once the client left. Past them a new type is not offered to X11; text, and every type X11 knows,
  still are. Checked by `ever_new_mime_types_make_a_bounded_number_of_atoms`.
- **A surface has 128 presentation feedbacks that wait** (`MAX_FEEDBACK_PER_SURFACE`): one more is discarded at once, which the protocol allows of
  any content. Checked by `feedback_past_a_surfaces_bound_is_discarded_at_once`.

## Not built yet

- **A client's requests are read once a round, as much as one read gives, then the next client's**, and the descriptors that it sends are counted, those that no request
  takes too: with [Yuna's own wire](../plan/m2.25-waylands-wire.md). Until then wayland-backend reads a client until its socket is empty: one that writes as fast as
  Yuna reads holds the loop, and one that attaches descriptors to requests that take none has them kept until it leaves.
- **The bounds of the surfaces, of shared-memory pools and of the buffers made** ([ADR-0164](../adr/0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md)), and
  of damage given without a commit that applies: with the store, [M2.16](../plan/m2.16-the-store.md).
- **What the frozen clients of a seat keep of Yuna's memory, together**: with [Yuna's own wire](../plan/m2.25-waylands-wire.md), which counts each client's bytes, where
  libwayland does not tell them. Until then each keeps 1 MiB, and a seat's 256 clients 256 MiB
  ([ADR-0147](../adr/0147-a-seat-connects-256-clients-at-most.md)).

This page was written with M2.15; the older bounds were not checked again.
