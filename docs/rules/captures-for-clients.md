# What a Wayland client gets of a capture

Concerns: `crates/yuna-core/src/screencopy.rs`, `crates/yuna-core/src/screencopy`, `crates/yuna-core/src/wlr_screencopy.rs`,
`crates/yuna-core/src/wlr_screencopy`, `crates/yuna-wayland/src/image_capture.rs`, `crates/yuna-wayland/src/wlr_screencopy.rs`

A client copies an output by `ext-image-copy-capture-v1` or by `wlr-screencopy-unstable-v1`. When a copy is made, and what it hides, is
[the captures'](captures.md).

- **Both protocols, for every client outside a sandbox, on its own seat's outputs.** `wlr-screencopy` stays while a tool of the
  owner's speaks it alone. Refused: agents' seats alone, where other projects' tests, which run `yuna --headless`, would
  lose them.
- **What a protocol calls an error ends its client alone**, with the error it names: a second frame or capture, damage of no size, no buffer.
  Refused: letting it go, as Smithay did, which hides the client's fault until another compositor ends it. Checked by
  `what_a_frame_does_not_allow_ends_its_client_alone` and `a_wrong_buffer_and_a_second_copy_are_protocol_errors`.
- **Every frame asked is answered**: a client may wait for that answer alone. Asked once its session or its output is gone, it fails as
  `stopped`; asked before its session is destroyed, it is still copied, and counts among its client's. Checked by
  `a_frame_captured_once_its_session_is_over_fails` and `a_frame_that_cannot_be_had_fails_and_says_why`.
- **A frame's buffer has the size its session was told**, or it fails as `buffer_constraints`. Refused: a larger one, whose edges would
  keep what they held. Checked by `a_buffer_of_another_size_fails`.
- **A client keeps 4 captures at once, all clients 16**, both protocols together (`MAX_CAPTURE_SESSIONS_PER_CLIENT`, `MAX_CAPTURE_SESSIONS`).
  One more is stopped or fails at once, and its client goes on. Checked by `the_capture_bounds_count_both_protocols_together`.
- **A failed or abandoned copy consumes no damage**: the next request has the same picture, even at rest. Checked by
  `only_a_delivered_picture_makes_the_next_copy_wait` and `a_frame_refused_leaves_its_picture_to_the_next`.
- **Each region has its own damage history**, for each manager of `wlr-screencopy`, forgotten once the manager and its frames are gone.
  Checked by `only_the_same_region_asked_again_waits`, `a_region_has_its_own_history_across_submissions` and
  `nothing_is_kept_of_a_client_that_captured`.
- **The images of a cursor alone are not given**: their session is stopped as it is made. A session that asks cursors painted has them.
  Checked by `a_cursors_session_is_stopped_and_a_second_ends_its_client`.

## Not built yet

- **A client's capture of one window, and consent before any**: Stage 2c ([captures](captures.md#not-built-yet)).

This page was written with M2.15.
