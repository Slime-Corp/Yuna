# 0236. The scene checked in the tests without GLES: by places, and by a copy of each content

- Status: Accepted; supersedes in part
  [0205](0205-the-scene-fed-from-each-frame-and-checked-against-smithays.md) (what the check demands,
  and when it goes)
- Date: 2026-12-28

## Context

In the tests, each frame that the scene is fed is checked (ADR-0205). The check compared the scene's
list with the elements that Smithay made to draw through GLES, and its damage with the pixels that
changed on GLES's image. ADR-0205 had it go with GLES, at M2.9, leaving the captures held for parity
and `yuna-scene`'s own tests.

Those do not see what `read.rs` gets wrong: a subsurface out of place, a buffer's part mistaken, damage
too small in one case in a thousand. Each such fault put in by hand was caught by this check, most by it
alone. And `read.rs` goes on changing until Yuna's own store replaces it, at M2.16.

The pixels had limits too. They showed only what GLES drew right, and damage too small in a buffer
whose new pixels equal the old ones passed.

## Decision

- **The check stays until `read.rs` goes** (M2.16), and draws nothing: Smithay's elements are made on a
  renderer of the check's own that takes every buffer and draws none (`scene/check/elements.rs`). It
  so checks the frames that Vulkan draws, and those of any renderer.
- **The places, as before**: every element of Smithay's has its entry, in the same order, at the same
  pixels, with the same part of its buffer, turned and faded the same, opaque where Smithay has it so;
  no entry is left over.
- **What shows elsewhere than before is in the damage**: computed from the two frames' lists of
  elements, not from pixels, with no tolerance.
- **What a client changed is all told**: the check keeps a copy of each surface's shared memory,
  changed only where the scene is told that it changed, and compares it with the client's whole
  buffer. The random clients of the tests draw a new pattern each time, so that no two contents are
  alike.
- **Where Smithay finds nothing to draw, neither does the scene**, but where a node went, slid off the
  output or moved in the stack behind opaque ones, and for a line one pixel wide beside a surface that
  its viewport crops, drawn for nothing.
- **How damage in a buffer becomes damage on the output, and how a list is drawn**, are
  `yuna-scene`'s and `yuna-render`'s own tests' alone, against models of their own.
- **The tests of a surface's state look at pixels**: a turned, cropped or scaled buffer is compared
  with the colours it must show.

The rest of ADR-0205 stands: it runs in the tests alone (`Config::check_scene`), a difference panics,
and damage too large passes.

## Alternatives considered

- **The check gone with GLES**, ADR-0205's plan: `read.rs` left without an independent reading while
  four milestones change it.
- **Vulkan's pixels in place of GLES's**: the same list would be drawn and checked. A place read wrong
  is drawn wrong, and equal to itself.
- **Smithay's own renderer that draws nothing** (`DummyRenderer`): it stops the program on a
  `linux-dmabuf` buffer.
- **GLES kept for the tests alone**: EGL, its library and its globals would stay to be built, shipped to
  every developer and kept working, for a check that needs none of its pixels.

## Consequences

- The check costs a copy of each buffer shown, in the tests alone.
- It never sees a dmabuf's pixels, which nothing copies.
- The exceptions are named where they are made (`scene/check/mod.rs`): surfaces too far from their
  window, nodes past the scene's bounds, edges on an exact half pixel, buffers turned by a quarter and
  cut, which Smithay reads the wrong way.

## Validation and reconsideration

Fourteen faults put by hand in the feed and in the scene's latch, twelve and two, are each caught with
Vulkan drawing; the last two only once random clients told part of a turned buffer's damage, and the
check compared a list's opaque pieces. The headless tests and WLCS pass with it, whichever renderer
draws.

To be looked at again at M2.16, whose store replaces what it reads.
