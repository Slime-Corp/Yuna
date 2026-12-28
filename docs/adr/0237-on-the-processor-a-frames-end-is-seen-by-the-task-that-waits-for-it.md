# 0237. On the processor, a frame's end is seen by the task that waits for it, and may take a minute

- Status: Accepted; supersedes in part
  [0226](0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md) (how a drawing is timed, and
  when a frame is overdue)
- Date: 2026-12-28

## Context

ADR-0226 times a frame's drawing by the GPU's timestamps, and takes one not done after 5 seconds for a
GPU that hangs. Both are wrong for the processor, where agents and the tests draw, through Mesa's
lavapipe:

- **A timestamp there costs more than a small frame.** Lavapipe notes it in every tile of the image:
  0.33 of the 0.80 M instructions of a change of 64 by 64 pixels at 1080p, 0.93 of 1.48 M at 4K, all in
  the renderer. It tells the same clock as the thread that waits.
- **The processor does not hang, but it is slow.** Lavapipe turns a pipeline into machine code when it
  is first drawn with. Under valgrind, on a loaded machine, a first frame lasted 11 s: Yuna took it for
  a hang and drew none of the 76 that followed.

## Decision

- **On a GPU, a drawing is timed by the GPU's timestamps**, from its deadline to its end, bounded by
  when the loop gave the frame and when it learned its end.
- **On the processor, no timestamp is asked.** The frame ended when the task that waits for it
  (`yuna-gpu`) saw it end; where no task did, when the loop learned it. The renderer is told which when
  it opens (`FrameTimes`).
- **The lead, the refresh a frame is presented at and its record follow that time**, whichever it is.
- **A frame is overdue after 5 seconds on a GPU, 60 on the processor.** What follows is ADR-0226's: its
  refresh has failed, its captures fail, to be asked again, the refreshes that follow arrange the
  windows, call the clients back and draw nothing, and the output is drawn again once it is done.

## Alternatives considered

- **Timestamps everywhere**: exact to the microsecond, at the cost above on every frame of every agent.
- **The loop's own time alone**: a loop busy when the frame ends would find it late, and the lead would
  grow for it.
- **5 seconds on the processor too, the pipelines drawn with once at the start**: the start would pay
  for it, and a slow machine could still pass 5 seconds.
- **No limit on the processor**: a fault of lavapipe's would then be silent.

## Consequences

- A frame's time on the processor includes how long the task took to wake: some microseconds on a quiet
  machine, more on a loaded one, as the loop's own would.
- `Renderer::gpu_times` answers none there, and nothing tells the copies' time from the drawing's.
- With the manual clock, the call that draws may wait up to a minute on the processor.

## Validation and reconsideration

The frames' tests (`tests/headless/flights.rs`) pass with frames held and overdue; no test waits for
either limit itself. Looked at again if Mesa makes a timestamp cheap.
