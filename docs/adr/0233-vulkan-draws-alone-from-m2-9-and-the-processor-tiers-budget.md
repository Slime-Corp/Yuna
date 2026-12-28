# 0233. Vulkan draws alone, and the processor tier's budget

- Status: Accepted; supersedes in part
  [0208](0208-vulkan-in-yuna-behind-a-switch-one-copy-a-surface-the-loop-waiting-for-each-frame.md)
  (the switch, GLES the default, the stories run with each) and
  [0123](0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md) (what draws, and what the
  shell and the package give it)
- Date: 2026-12-28

## Context

[ADR-0106](0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md) decided that Yuna draws with
Vulkan and nothing else, Smithay's GLES renderer staying until Yuna's own could take its place.
ADR-0208 put Yuna's renderer behind a switch. Since then it has read clients' dmabufs, drawn off the
event loop and passed every test GLES passed. Kept, the second renderer costs each change twice, and
some of its faults are Smithay's, which Yuna will not mend.

[ADR-0082](0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) (items 26 and 27)
and [ADR-0139](0139-stage-2-in-three-gated-parts-2as-path-revised.md) ask for a budget of its own for
the *processor tier*, the machines that draw without a GPU: CI's, and an agent's Yuna by default.

## Decision

- **Vulkan alone draws.** `--renderer` is gone, and so are Smithay's GLES renderer, EGL and the global
  that kept its displays open. Yuna asks for a driver of Vulkan 1.3: without one it says so and stops,
  and nothing draws in its place. Without a GPU, that driver is Mesa's lavapipe.
- **Which driver.** Vulkan's loader is told by `VK_DRIVER_FILES`. The package names lavapipe alone,
  and all of Mesa's drivers when `--gpu` asks for a GPU; the development shell names lavapipe alone, so
  that no test opens a GPU. Both keep the machine's own Vulkan layers out.
- **EGL stays for others**: Xwayland, which draws X11's windows with it on a GPU, and the clients that
  the tests run. Yuna itself loads none.
- **The images held** (`crates/yuna/tests/captures/`) stay GLES's for twelve scenes of fourteen: an
  image that Yuna's own renderer did not draw is the better witness of it. The two others, whose
  windows are drawn smaller by the area filter, are Vulkan's.
- **The processor tier's budget**, on the high tier's desktop, its processor free: about twice what it
  measured. The parity script's timed tier holds the longest of the whole frames to it, and every
  frame to the pinned baseline, which for a small one, once the baseline draws with Vulkan, is tighter.

  | A frame | its drawing | the processor's time, every thread |
  |---|---:|---:|
  | 3840 × 2160, its windows whole, each at the output's scale | 8 ms | 9 ms |
  | 64 × 64 pixels of a window | 0.1 ms | 0.3 ms |

  A start keeps [ADR-0100](0100-the-budgets-of-yuna-mcp-at-their-conditions.md)'s, 100 ms to the reply
  and 150 to the first frame, its cache of shaders empty. CI, whose machines keep no time, holds the
  instructions of each kind of frame to the pinned baseline.
- **The parity baseline moves to a Yuna that draws with Vulkan**
  ([ADR-0142](0142-parity-a-pinned-baseline-figures-in-classes-three-verdicts.md)): against GLES, a
  frame that lost most of its gain would still pass. The owner's go, 2026-12-28.
- **Where Vulkan varies more, the script measures more, and its thresholds stay.** A frame's context
  switches are the mean of 36 short runs, not one; a small frame's times are judged over 100 to 200
  pairs, not 10 to 30.
- **Outside that budget**: a window whose client ignores the output's scale. Each of its pixels is
  resampled, 55 ms of the processor for a whole 4K frame, shared among the processor's threads.

## Alternatives considered

- **GLES kept as a fallback** where Vulkan 1.3 is missing: more old machines reached, but two
  renderers to keep, and colour and HDR on one alone. ADR-0106 rejected it. Lavapipe needs no GPU, so
  such a machine can still draw.
- **GLES kept for the tests alone, to compare with**: the scene has other witnesses since
  [ADR-0236](0236-the-scene-checked-in-the-tests-without-gles-by-places-and-by-a-copy-of-each-content.md),
  and the renderer a model of its own.
- **The loader linked by its path rather than found through `LD_LIBRARY_PATH`**: the variable would no
  longer reach the programs run in the shell. The clients the tests run need it for EGL and Vulkan all
  the same, and `yuna mcp` already gives its programs the caller's own.
- **Wider thresholds for what varies more**: 0.6 context switches a frame in place of 0.2, and 24 to
  54 % for a small frame's times in place of 4 to 6.5. Nothing more to run, but a frame half as slow
  again would pass.
- **A pipeline drawn with ahead of the first frame, or a cache of shaders kept by Yuna**: an empty
  cache costs 10 ms, once, in a start that keeps its budget.

## Consequences

- A machine with neither a driver of Vulkan 1.3 nor lavapipe runs no Yuna.
- `linux-dmabuf` takes less than it did. No YUV format on a GPU, nor a buffer whose planes lie in
  several files: a program that gives such images must convert them
  ([debt](../debt.md#the-vulkan-renderer)). On the processor, ten formats where there were twenty-three;
  and nothing where Yuna may not open `/dev/udmabuf`: a program that draws on a GPU and shares by
  dmabufs alone, as Mesa's Vulkan does, then shows no window there.
- Yuna's own code allocates nothing for a frame drawn; the lists it gives the renderer are taken
  back. A change of the layout and an answer to an agent still allocate ([debt](../debt.md)).
- `yuna` no longer names a renderer of Smithay's: its feature `renderer_gl` is off, and three crates
  that generated OpenGL's bindings are gone.

## Validation and reconsideration

Every test, and every WLCS test expected to pass, on lavapipe; the timed tier against the pinned
baseline, which draws with GLES; the figures, and those of an empty cache, in the
[measurements](../measurements.md). Not verified: a machine of the low tier, and any maker's GPU but
AMD's. The budget is looked at again when Yuna is measured on the laptop, at Stage 2b.
