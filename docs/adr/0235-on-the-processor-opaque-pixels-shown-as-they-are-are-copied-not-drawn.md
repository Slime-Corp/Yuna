# 0235. On the processor, opaque pixels shown as they are are copied, not drawn

- Status: Accepted
- Date: 2026-12-28

## Context

An agent's Yuna draws on the processor, through Mesa's lavapipe, where a pixel drawn runs a shader:
decoding its texel, blending, storing it, tile by tile. Most of what an agent's output shows needs
none of it: an opaque window at the output's own scale, each texel on one pixel. Of the 122.6 M
instructions that the renderer alone takes for a frame whose two windows change whole at 1080p, 108 M
are that shader. GLES on the processor, which Vulkan replaces, took fewer for the same frame.

The renderer already draws opaque pieces apart, with nothing behind them
([ADR-0206](0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md)).

## Decision

- **On the processor alone, a frame first copies** (`vkCmdCopyImage`) each opaque piece whose texels
  fall one on each pixel, neither turned nor scaled, from the buffer's texture into the output's
  image. It then draws the rest over, or nothing if nothing is left: no pass begins then.
- **Only where a copy is what a draw would give**: the buffer's texels are in the image's own format,
  the view has no final step to go through, the piece belongs to no group that fades or rounds it, and
  nothing is drawn behind what hides it. A region cut into its most rectangles
  (`REGION_RECTS`) may have something drawn behind: that whole frame is drawn, back to front.
- **The images drawn into are blue first in memory**, B, G, R, A, on every device: the order of the
  two formats of `wl_shm` that every client may use, so that their buffers are copied as they are.
- **A drawn image's alpha means nothing.** A copy keeps what the client left there; every pixel is
  opaque, and what reads the image says so.
- **The textures copied from stay in Vulkan's `GENERAL` layout**, which both a shader and a copy read,
  so that no change of layout surrounds each copy.

## Alternatives considered

- **Drawing everything**, as on a GPU: one path, but fifty times the instructions for the frames an
  agent's Yuna draws most.
- **Copying on a GPU too**: a GPU's shaders read a texel for next to nothing, its images are often
  compressed, which a copy may undo, and a client's dmabuf may refuse to be copied from. Nothing was
  measured that asks for it.
- **Yuna's own copy, from the client's memory to the image, without Vulkan**: one copy fewer, but a
  second way to draw, with the clients' memory read while the frame is drawn.
- **Reading the image back as red first, as before**: the clients' buffers would then never match it.

## Consequences

- One more `unsafe` call in `crates/yuna-render/src/renderer.rs`, the copy, counted in
  `crates/map.toml`: its regions lie within both images, checked when the frame is planned.
- A buffer whose client is red first (`ABGR8888`), of 10 bits, scaled, turned or translucent is drawn
  as before, at its former cost.
- In the renderer alone, on lavapipe: a frame whose two windows change whole goes from 122.3 to 2.6 M
  instructions at 1080p, and from 501.8 to 9.7 M at 4K; one of 64 by 64 pixels, from 0.47 to 0.12 M.

## Validation and reconsideration

The renderer's tests draw the same scenes told opaque or not, against a model and drawn whole; ten
faults put in the copies' conditions, one by one, each made at least one fail. Vulkan's validation
layer checks each call.

Looked at again if an agent's outputs are drawn in 10 bits, or if a GPU's copies are measured cheaper
than its draws.
