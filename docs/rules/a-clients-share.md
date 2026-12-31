# What one client may take of what all share

Concerns: `crates/yuna-core/src/dmabuf/protocol.rs`, `crates/yuna-core/src/selection/writes.rs`,
`crates/yuna-core/src/presentation/protocol.rs`, `crates/yuna-core/src/state.rs`

A client that asks too much, broken or hostile, must cost the others nothing: not their frame, not a descriptor, not their turn. This page has the rule, and
the shares that M2.15 set; the older bounds are still in [ADR-0131](../adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md) and
[ADR-0164](../adr/0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md).

- **Over a bound, Yuna refuses the one request, leaves the one thing undrawn or joins what waits; it never ends the client (owner)**: a window lost is better than
  the program and its user's work. Each bound is a named constant whose comment says why its figure. The one exception is a client that
  [does not read](waylands-wire.md) what it is sent.
- **What all share is bounded for each client, and for all together**: descriptors, turns, time in a frame. Refused: one bound for a seat alone, which one client can
  fill, so that the others are refused in its place.
- **A client's requests are read once a round, as much as one read gives, then the next client's**: a flood delays the others by a round. Checked by
  `a_hundred_thousand_damages_a_second_delay_no_other_client`, the ROADMAP's scenario.
- **A surface's damage is joined past 256 rectangles** (`MAX_DAMAGE_RECTS`), as its commit applies: each is compared with those that the frame gathered, and 100,000 of
  them would take the frame of every output. More is drawn again than changed, never less. Checked by
  `damage_is_joined_past_its_bound_and_loses_nothing`.
- **A client describes 256 planes of dmabufs at once, in buffers not made yet** (`MAX_PLANES_DESCRIBED_PER_CLIENT`): each keeps a descriptor of Yuna's open. A buffer past
  them fails, as any that Yuna cannot use. Checked by `a_client_describes_so_many_planes_at_once_and_no_more`.
- **A client has 8 reads of an agent's text at once, and a seat 32** (`MAX_CLIPBOARD_WRITES_PER_CLIENT`, `MAX_CLIPBOARD_WRITES`): one that starts reads and takes nothing
  keeps no other from pasting. Checked by `readers_that_never_read_are_bounded_and_closed_in_time`.
- **A surface has 128 presentation feedbacks that wait** (`MAX_FEEDBACK_PER_SURFACE`): one more is discarded at once, which the protocol allows of
  any content. Checked by `feedback_past_a_surfaces_bound_is_discarded_at_once`.

## Not built yet

- **The bounds of the surfaces, of shared-memory pools and of the buffers made** ([ADR-0164](../adr/0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md)), and
  of damage given without a commit that applies: with the store, [M2.16](../plan/m2.16-the-store.md).
- **What the frozen clients of a seat keep of Yuna's memory, together**: with [Yuna's own wire](../plan/m2.25-waylands-wire.md), which counts each client's bytes, where
  libwayland does not tell them. Until then each keeps 1 MiB, and a seat's 256 clients 256 MiB
  ([ADR-0147](../adr/0147-a-seat-connects-256-clients-at-most.md)).
- **The share of each X11 program** in the transfers and in the types made known to X11: with [the X11 manager](../plan/m2.17-the-x11-manager.md).

This page was written with M2.15; the older bounds were not checked again.
