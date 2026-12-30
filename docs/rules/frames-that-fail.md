# What follows a frame that fails, or a GPU that is lost

Concerns: `crates/yuna-core/src/drawing/recovery.rs`, `crates/yuna-core/src/drawing/flights.rs`, `crates/yuna-core/src/drawing/frames.rs`,
`crates/yuna/tests/headless/gpu_loss.rs`, `crates/yuna-render/src/gpu.rs`

A GPU is *lost* when its driver resets it, or when it goes away: what it held is gone, and every call on it fails.

- **A loss keeps every window, with its picture.** The same device is opened again, and each output is drawn whole from
  the clients' last buffers, without asking any to draw. Refused: waiting for the clients, whose windows at rest would
  stay black. Checked by `every_window_keeps_its_picture`.
- **Yuna learns a loss from the call that fails**, whichever it is, never by asking: a question at rest wakes the machine,
  and one before each frame cost Hyprland a flush of the driver's queues. In `yuna-render`, the error of every call on
  the open device goes through `Gpu::at` or `Gpu::heard`, which keep a loss. Checked by `a_loss_told_by_an_allocation_is_learned`.
- **A frame that its screen refuses has failed too**, though it was drawn: [what follows is the same](outputs.md).
- **A capture lost with the GPU fails, and says that it may be asked again.** It is not taken again in secret: its client
  may have given it a buffer that the GPU held. Checked by `captures_fail_at_a_loss_and_may_be_asked_again`.
- **A capture asked before the windows are arranged is answered at the refresh that arranges them, even if its drawing fails**: a hidden
  window's says so, a shown one's fails with its output's frame. Refused: leaving it to the next frame drawn, which a hung GPU
  never gives. Checked by `a_shown_windows_capture_fails_with_the_frame_that_arranges_it`.
- **What fails is tried again within a second, ten times in a row at most.** Else a picture drawn halfway would stay until
  something changes, and a GPU that keeps failing would never rest. An output then waits for its next change; a motion whose
  time is over is no exception. Checked by `an_output_that_keeps_failing_is_drawn_again_ten_times` and
  `the_last_frame_of_a_motion_that_fails_is_drawn_again`.
- **A GPU that does not come back ends Yuna**, as a crash does: a compositor that draws nothing helps nobody, and its
  keeper starts another. Refused: going on through lavapipe, which could not read the buffers that lie in the GPU's own layouts.
  Checked by `a_gpu_that_does_not_come_back_ends_yuna`.
- **Only the same device is taken back.** Another could not read the buffers that the clients made for the first.
- **An agent loses its seat's GPU when it wants**, with `outputs`' `lose_gpu`. The agent's programs lose nothing: each
  has a device of its own.

## Not built yet

- **The keeper, and a real reset on the owner's screen**: Stage 2b. Until then a Yuna whose GPU stays lost ends, and an
  agent's seat with it.

This page was written with M2.10. The other failures' promises are in
[ADR-0080](../adr/0080-what-survives-a-failure-and-yunas-own-panics.md).
