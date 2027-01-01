# Protocol modules and `yuna-wayland`

Concerns: `crates/yuna-wayland`, `crates/yuna-core/src/layer_shell`, `crates/yuna-core/src/state.rs`,
`crates/map.toml`, `scripts/crate-map.py`

`(owner)`: the owner decided it, and alone changes it. This page replaces item 2 of
[ADR-0082](../adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md),
the deferred-apply rule of
[ADR-0159](../adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md),
and the single-owner library rule of
[ADR-0151](../adr/0151-the-crate-map-checked-by-rustc-and-a-script-yuna-transitional.md) where
`yuna-core` migrates off a library step by step.

## The shape of a protocol module

- **Each protocol module names `yuna-wayland`'s types alone (owner)**: an object handle (client,
  object id, serial), a new object, a protocol error, and its protocol's own requests and events.
  It names neither Smithay, nor wayland-rs, nor `State`, so Wayland's wire can change under it at
  M2.25 without touching the module. `[protocol-modules]` in `crates/map.toml` lists these modules, and
  `scripts/crate-map.py` holds each to it. Refused: exposing wayland-rs resources to modules, which would
  require rewriting every protocol module when wayland-rs leaves.
- **`yuna-wayland` defines one small dispatch trait per protocol (owner)**, implemented by the
  core. One adaptor in `yuna-wayland`, a macro that every protocol shares, is the only place that
  names `Dispatch`, `New`, `DataInit` and `Resource`. Refused: one shared trait for all protocols,
  which would recreate `State`; and hiding `Dispatch` alone, which would still leave each module to be
  rewritten at M2.25.
- **Module state lives in Yuna's own stores, keyed by handle (owner)**, never inside wayland-rs's
  user-data objects. Wayland objects carry `()` user data so ownership, lifetimes and bounds stay
  explicit in Yuna. One exception, until M2.16 holds the surfaces: a `wl_buffer` made by `linux-dmabuf` carries Smithay's
  `Dmabuf`, which Smithay's surfaces read there ([the page](clients-dmabufs.md)).
- **A module checks a request and returns its changes; the core applies them before the request
  returns (owner).** `wl_display.sync` is answered as it is read, so any change put off until
  after the dispatch would arrive after the `done` it must precede. Only what the library forbids
  running inside dispatch waits, and what a virtual device does behind
  [a keymap being read](keyboards.md#a-clients-keymap).
- **Pre-commit validation runs before surface state is applied (owner).** A protocol violation
  checked on commit posts its protocol error, ends that client alone, and leaves the invalid
  pending state unapplied. One exception, until M2.16 holds the surfaces (owner, 2027-01-01): a viewport's source that reaches
  out of its buffer is judged once the commit applied, since only then is the buffer known; its client is ended all the same
  ([the page](viewports-and-scales.md)). Refused: a check made for the meantime, which M2.16 would throw away.
- **A limit on panics (updating
  [ADR-0080](../adr/0080-what-survives-a-failure-and-yunas-own-panics.md))**: catching a client's
  panic without corrupting compositor state holds for a module's pure checks alone, not across
  changes already applied immediately to the core.

## The guards on `State` and wayland-rs

- **Every field of `struct State` is listed under `[state-fields]` in `crates/map.toml` (owner)**,
  naming the crate it moves to and the milestone that removes it. `scripts/crate-map.py` refuses an
  unlisted field or a stale entry. A new field carries a `reason`: `state-fields-from-before` counts the
  entries that have none, all older than M2.21, and only goes down.
- **Every file in the `src/` of the map's other crates that names wayland-rs is listed under
  `[wayland-rs]` in `crates/map.toml` (owner).** The list only shrinks as modules move onto
  `yuna-wayland`. Tests, which are clients too, are not listed.
- **A library moving into its level-2 crate may name `transitional = "yuna-core"` under `[libraries]`**
  until `yuna-core`'s remaining callers leave. No third crate may depend on it.

## Not built yet

- **Yuna's own Wayland wire**, replacing wayland-rs under `yuna-wayland`: M2.25
  ([plan](../plan/m2.25-waylands-wire.md)).
- **Moving the remaining protocol modules off Smithay and `State`**: M2.16 (the store), M2.17 (X11), and M2.19,
  which takes what the core still keeps in `State`.

This page was written with M2.21.
