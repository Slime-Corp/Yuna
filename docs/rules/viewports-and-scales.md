# A surface's scale and its viewport

Concerns: `crates/yuna-core/src/scale.rs`, `crates/yuna-core/src/scale`, `crates/yuna-core/src/viewporter.rs`,
`crates/yuna-core/src/viewporter`, `crates/yuna-core/src/waits.rs`, `crates/yuna-wayland/src/fractional_scale.rs`,
`crates/yuna-wayland/src/viewporter.rs`

A client that follows a fractional scale draws its buffer at its window's size in physical pixels, and gives the size in logical units
by its viewport. How a place is rounded is
[ADR-0187](../adr/0187-coordinate-spaces-a-windows-corner-snapped-once-the-scale-in-120ths.md)'s.

- **A surface is told a scale only when it changes, and before the size that goes with it**: a window that changes output hears the new scale before its
  configure, so that the buffer that answers it is drawn at the right one. A new window hears the scale of the output where it is to open
  before its first buffer. A hidden window keeps what it was told. Checked by the tests of `crates/yuna/tests/headless/scale.rs`.
- **A new fractional scale object is told its scale at once**, whatever its surface was told before through `wl_surface`: a client that
  makes it late would else wait for a change that may never come.
- **A client that has once asked a surface's fractional scale is taken to draw at it until that surface goes**, even if it destroys the object: its buffers go
  on as it chose. Checked by `a_surface_follows_its_scale_until_it_goes`.
- **An error is told on the object that the protocol names, whenever that object was made**: a second viewport or fractional scale
  object, on the global that was asked for it, not on the surface. A source not whole without a destination is one as the commit is
  asked; a source out of the buffer, once the commit applied, since only then is the buffer known: [an exception](protocol-modules.md#the-shape-of-a-protocol-module) until M2.16. Checked by
  `a_viewport_made_late_is_checked_as_one_made_early`.
- **A viewport applies with the commit that follows its requests**, a synchronised subsurface's with its parent's, one whose image is
  not drawn once it is. Checked by `a_viewport_waits_with_its_image`.

## Not built yet

- **A buffer's scale and its transform apply with their commit, even without a new buffer**: with M2.16, the surfaces' store. Until
  then Smithay takes them with the buffer: the picture, and what a viewport's source is checked against, keep those that it came with.

This page was written with M2.15.
