# Known debt

What is known to fall short, why it stays for now, and when it is paid. Each item is short; the
[PLAN](PLAN.md) links here. Paid items are removed. An item kept on purpose says "Kept:" and why.

An item about Smithay's own behaviour goes with Smithay at Stage 2a's gate, where Yuna's own core
replaces it ([ADR-0139](adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md)). Each
of Smithay's own behaviours becomes a test in the milestone that replaces its module, so that the
replacement does not repeat it.
The owner placed every other item on 2026-11-19: in a milestone of Stage 2a
([ADR-0139](adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md)), in Stage 2b, 2c or a
later stage, or as "Kept" ([audit](https://github.com/Slime-Corp/Yuna/blob/34dfee806edd0babd1f5e92c0d1b50d52a90fd6d/docs/audits/2026-11-18-stage-1.md)). Each item, or its section's
head, names its place.

Smithay's facts here were read at upstream `8fd9fe0`, but where an item names `7ff0ede4`; the pin
moved to upstream `7ff0ede4` at M1.13 ([patches](smithay-patches.md)), and the others were not
read again.

## Smithay and the HDR prototype

- The HDR metadata's primaries are sent red, green, blue; that order is not checked against
  CTA-861-G (M1.3's prototype sent them so and the monitor showed HDR; Stage 5 checks the order).
- Smithay `8fd9fe0` stops reading a CRTC's properties at the first of `ACTIVE` and
  `VRR_ENABLED` (`State::current_state`), so one of the two is not read back. Yuna builds no
  Smithay DRM backend: its own comes at Stage 2b.
- Smithay's `DrmDevice`, dropped while active, commits back every property it read at opening,
  immutable ones and `DPMS` among them, which the kernel likely refuses: an exit may not give the
  previous state back.
- Smithay's connector property patch has debt to pay before main uses it
  ([patches](smithay-patches.md)).

## The layout model

- A dwindle tree deeper than its space gives its last windows empty slots: they are asked 1 × 1
  and not drawn ([ADR-0020](adr/0020-the-layout-models-shape.md) left it to M1.4).
  Paid at Stage 2c: such a window floats, as Hyprland's does
  ([ADR-0141](adr/0141-a-dwindle-window-that-does-not-fit-floats.md)).
- "Float, then tile" on a workspace of 100 windows sits close to
  [ADR-0111](adr/0111-the-layout-models-shape-plain-ids-a-branch-per-seat-asked-and-committed-sizes.md)'s
  25 µs at the 99th percentile: met on a quiet machine at M1.7, 19.1 and 23.9 µs, missed under
  load, up to 32 µs at M1.4 and 25.4 µs at M1.7, main's code before M1.7 too
  ([measurements](measurements.md)). Met again at M1.13, 24.13 µs; callgrind gives 22.8 % of its
  instructions to hashing `WindowId`s with SipHash. M2.5 hashed the layout's maps with FxHash,
  23.5 % fewer instructions ([ADR-0160](adr/0160-the-layouts-maps-hashed-by-rustc-hash.md)). On
  the high tier's new desktop, 16.5 µs at most, on 2026-12-24: met with room there, not measured on
  a slower machine since.

## The headless compositor

- At a fractional scale, a client that draws at an integer buffer scale, rather than at its
  output's physical size through fractional scale and a viewport, is scaled when drawn: where its
  window geometry starts inside its surface, its right and bottom edges may blend up to one pixel
  of its margin ([Scale](ARCHITECTURE.md#scale)). Kept: such a client's pixels are scaled anyway.
- A buffer scale or a transform committed without a new buffer changes nothing until the next one:
  Smithay takes them with the buffer. A viewport's source right at the new scale and out of the
  buffer at the old one ends its client. Paid at M2.16 ([rules](rules/viewports-and-scales.md)).
- Damage whose corner and size are both near 2^31, sent with a turned buffer, overflows in Smithay's
  `transform_rect_in`: a panic in a debug build, a wrong rectangle in a release. Read on 2026-12-31,
  not run. Paid at M2.16, which takes the damage off Smithay.
- The lead's floor and margin, 2 ms and 1 ms, are KWin's, kept at M2.8e: shorter ones missed more
  frames of those recorded, at 1080p and 240 Hz ([measurements](measurements.md)). No 4K frame was
  recorded so. On llvmpipe, the lead sits at its cap, one period.
  [ADR-0076](adr/0076-input-to-present-read-by-mode.md)'s budget, no frame missed, is missed:
  0.4 to 0.9 % on llvmpipe at 1080p, 0 or 1 frame in 2,400 on the GPU at 4K; the lead that
  comes from the GPU's timestamps, with Vulkan, still missed 2 in 1,800 on lavapipe at 1080p on a
  quiet machine, and none on the GPU, the first two frames of a run apart. Each late frame is named by its record, `late` in MCP's `frames`
  ([ADR-0155](adr/0155-a-frames-identity-an-opaque-id-numbered-rings-and-a-frames-tool.md)); Paid
  at Stage 2b, on KMS, where the budget counts.
- `Compositor::advance`, which the tests use, may run virtual time ahead of real time, while
  [ADR-0118](adr/0118-frames-presentation-times-and-the-clock.md) says never while real clients
  are connected. Kept: MCP's `clock` refuses it, and in the tests every client is the test's own.
- No test covers `--gpu`, its dmabuf feedback and a GPU's dmabufs: CI has no GPU, and the tests
  never use it ([ADR-0123](adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md)).
  Kept: an agent runs `scripts/compare-devices.py` when the renderer changes. On
  llvmpipe, a GPU client's dmabufs, Mesa's Vulkan's linear copies outside its video memory
  (`dmabuf.rs`), were checked once too, by hand: `gtk4-demo` on that GPU, through `yuna mcp`. How
  fast llvmpipe reads them is not measured: radv puts them in system memory the GPU writes
  combined, which the processor reads uncached. The stories check the feedback that leads such a
  client there, draw a client's dmabuf on llvmpipe from a sealed memfd, and refuse files llvmpipe
  cannot map and strides shorter than a row. No real application in CI uses `linux-dmabuf`: on
  llvmpipe, Mesa's clients on the processor draw through `wl_shm`.
- On llvmpipe, a GPU client that is not Mesa's may share a buffer in video memory the processor
  cannot map: the `dev_t` 0 of the feedback steers only clients that compare it with their GPU,
  as Mesa does, which the protocol tells them not to rely on
  ([ADR-0123](adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md)).
  Yuna refuses such a buffer, and its client lives; one that used `create_immed` and does not
  listen for `failed`, as Mesa does not, shows an empty window without knowing why. Chromium, by its
  source, binds version 4, logs an error for device 0, and uses
  `create_immed`; what Chromium, Firefox, VA-API's video decoders and NVIDIA's driver send is not
  verified. Kept: only where Yuna draws on the processor beside a GPU that programs use.
- On llvmpipe, Yuna's checks of each dmabuf cost, per plane, two maps and unmaps of its file and
  a few seeks, at its creation; not measured. Kept: lavapipe maps a buffer as llvmpipe does, and a
  client makes its buffers once.
- Mesa 26.2's llvmpipe never frees the buffer of a plane's size it allocates for a file it
  cannot map (`dri_sw_displaytarget_from_handle`). Yuna refuses such a file before the import;
  only a client that seals its file against writing while Mesa imports it reaches that path,
  and Yuna then refuses the buffer, but the size leaks each time. Not read for lavapipe, which shares
  that code in part. Kept: a client that does so harms the Yuna of its own seat alone, and slowly.
- On the processor, Yuna's default output, 3840 × 2160 at 240 Hz and scale 1.5, does not hold its rate
  when all of it changes at each frame. Windows at the output's scale take 4.2 ms a frame, the period
  4.17; clients that ignore the scale, as `vkcube` does, are resampled: 6 ms, 120 frames a second, 6.7
  of the desktop's 16 threads busy ([measurements](measurements.md)). The bar's budget for an agent's
  output, full rate while its programs draw, is missed there; `--gpu` holds it. Accepted: the
  processor tier has a budget of its own
  ([ADR-0233](adr/0233-vulkan-draws-alone-from-m2-9-and-the-processor-tiers-budget.md)), and an agent's
  output rarely changes whole.
- On the processor at 1080p and 240 Hz, motion misses 2.6 % of its frames, against none still: more
  than half with GLES, on the former desktop ([measurements](measurements.md)). Motion's budget is judged
  on a GPU, which misses none
  ([ADR-0144](adr/0144-motions-budget-its-clients-draw-on-the-gpu.md)); on the processor its clients draw
  beside Yuna, on the same threads. Looked at again with the frame's lead, at Stage 2b.
- The cost of a frame under a game, and memory beside the rivals, were last measured with GLES and the
  first Vulkan ([ADR-0209](adr/0209-the-budgets-of-a-frame-and-memory-on-the-new-high-tier-a-game-measured-with-the-gpu-kept-awake.md)),
  which asks for them again once Vulkan is the default. Moved to Stage 2a's exit, with the rivals: they
  need the GPU at its highest level and the machine alone, at the owner's go.
- Whether Wayland windows drawn smaller look right through the area filter, sharper than GLES's bilinear
  one, is the owner's to judge
  ([ADR-0208](adr/0208-vulkan-in-yuna-behind-a-switch-one-copy-a-surface-the-loop-waiting-for-each-frame.md)):
  not judged yet. If it is refused, the filter goes back to X11 windows alone.
- Every output draws one background frame when it is created, even with no client. So does
  Vulkan. Kept: a capture of an empty output needs the frame; it costs one drawing an output.
- A panic of Yuna's state stops it through `_exit`, no destructor run
  ([ADR-0080](adr/0080-what-survives-a-failure-and-yunas-own-panics.md)): `yuna --headless`
  leaves its socket and its lock in `XDG_RUNTIME_DIR`, and its Xauthority folder beside them;
  the hook removes the X displays' locks and file sockets in `/tmp`, which name its pid. The next
  server takes the Wayland socket as stale by its lock, but the Xauthority folder of a socket
  name no later Yuna takes stays. The fatal path of `yuna --headless` has no test, its trigger
  being an MCP tool's: it was run by hand, on a panic of Smithay's. Taken up
  with the keeper that restarts Yuna, at Stage 2b.
- The development shell's `LD_LIBRARY_PATH` (Vulkan's loader, and libglvnd for EGL) applies to every
  program run in it. Kept: the clients that the tests run need both.
- **A client ended for an error at a commit still has that commit applied**: Smithay's `wl_surface.commit` goes on after the check that
  posted it. A window may open for the instant that its client has left, and agents be told of it. Paid when Smithay's compositor
  handling goes, at Stage 2a, M2.16.
- **A window that opens and unmaps between two rounds of the loop is told to agents without its title nor its application id**: its
  client's commit forgets them before the window closes. Kept: such a window was never seen.
- A popup of a window shown on no output is placed without constraint, and stays so once the window shows, unless it is reactive or
  asks again. Kept: menus open on windows that are seen.
- A popup that only its subsurface reached the output beside with is told that it left that output at its next commit or its window's next move, not as the
  subsurface goes (`state.rs`, `subsurface_gone`): Smithay tells of it before the tree has changed. The picture is right at once. Paid at M2.16, with
  Yuna's own subsurfaces.
- A subsurface whose parent's surface is destroyed, and that lives on, is not told that it left its output, and counts as shown there:
  Smithay cuts it from its parent before Yuna hears of it. Shown again elsewhere, it is told the new output and still not that it left
  the old: its client may draw it for the finer of the two scales. Taken up with the surfaces' own store at Stage 2a, M2.16 (the store,
  wired).
- The owner's seat has no pointer headless, and takes no input: its clients' tokens and popup
  grabs carry a keyboard `enter` serial alone, and they start no drag. Its input comes with the
  desktop's libinput, at Stage 2b.
- A dialog of a pinned window shows under it, when it is not pinned itself: pinned windows are drawn over all the others, and only
  within each of the two groups does a window stay above its parent. Taken up with the rules per application, at Stage 2c.
- The modal hint of `xdg-dialog-v1` is read but not used: a modal dialog does not yet keep its
  parent from the focus. Paid at Stage 2c.
- A sandbox engine shares its listening socket with Yuna (`security_context.rs`), and could make it
  block again and take a connection in the moment between Yuna's `fcntl` and its `accept`: Yuna's
  loop would wait there until another program connects. Linux has no accept that never waits on a
  shared socket. Kept: an engine is no sandboxed program, and already acts as the user.
- A cursor whose colour description alone changes is no news to a recorder that waits for some (`scene::shown_in`). No program is
  known to do so. Paid with the scene's colours, which are not fed yet.
- An X11 drag's icon is a menu, drawn in its output's image, and so in every capture; a Wayland drag's shows
  only in those that ask it.
- A finger starts no drag and drop: a program that asks one by a finger's serial is answered nothing, so a file dragged on
  a touchscreen stays where it is ([rules](rules/touch.md)). Paid after M2.17, which rewrites the drags between X11 and Wayland.
- A sandbox that ends while Yuna is out of descriptors loses the programs that had connected and waited: its socket goes at once,
  where a living one tries again. That last round takes 256 connections: any more are closed, and no refusal is told. And many
  sandboxes that end together, each with a full queue, make one long round: 20 of 256 programs took about 25 ms. Kept: both are rare, and end nothing else.
- A `wl_region` takes any number of rectangles, kept, and copied at each commit of the surface that has it; those that say where a surface takes
  the pointer are read one by one at each motion. No bound is decided: a pointer's region cut short would take clicks from a program. To weigh at
  [M2.16](plan/m2.16-the-store.md), whose store holds them. A region of 256 crossed rectangles, within
  [its bound](rules/a-clients-share.md), is still cut into 16,512 pieces at each new buffer.
- The planes that clients describe are bounded for each connection, not together: 256 connections of one program hold 65,536 descriptors. Paid
  at [M2.25](plan/m2.25-waylands-wire.md), which counts descriptors.
- A client's shared-memory pools and the descriptors they hold, its buffers' memory, a window's
  subsurfaces and a client's windows not yet mapped are unbounded: their protocols refuse only by
  ending the client. The owner kept them so on 2026-11-18, until Stage 2's core and its queue of
  pending commits bound them
  ([ADR-0131](adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). Their bounds and the
  behaviour past them are decided
  ([ADR-0164](adr/0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md)):
  modelled at M2.6 (the queue and the store, alone), paid when wired, at M2.16 (the store, wired
  behind a switch), the buffers' memory a client set then.
- And what a client's windows not yet mapped cost grows as their square, in the loop, as it goes: each `xdg_toplevel` that goes looks for its children
  among those of every client. 2,000 took 157 ms of the processor and 8,000 some 2.2 s, in a debug build
  ([measurements](measurements.md#m213--the-windows-record-and-the-layout-read-without-a-search-2027-01-01)), a third of it
  that search; where the rest goes was not looked at. Others' windows open and close as fast beside them, but wait for that end. No program does it by
  accident. Paid with their bound, at M2.16.
- An arrangement looks for each window that has a menu open from the start of its output's windows: among 1,000 windows that all have one, 27 ms of the
  processor for the arrangement and its frame in place of 15, in a debug build. Kept: a program opens one menu at a time. To look at again
  if an arrangement's cost ever shows.
- A client that writes as fast as Yuna reads holds the loop: wayland-backend reads it until its socket is empty, before any other
  client, deadline or frame. And one that attaches descriptors to requests that take none has them kept until it leaves: 28 a request, without
  end. Neither ends by accident; a program of the seat's own user can do both. Kept: `wayland-server` offers no bound. Paid at
  [M2.25](plan/m2.25-waylands-wire.md), whose wire reads a client once a round and counts its descriptors.
- The flood of damage is tested on the manual clock: that each commit makes its frame, not what the flood costs the frame. Timed on a quiet
  machine, with the owner's leave.
- The queue's worst cases at its bounds take about a frame at 240 Hz: a client gone with 4,096
  surfaces each holding 32 updates, 4.1 ms at the median and 4.7 at the longest, and a window
  destroyed whose held updates reach 1,023 children's full queues, 3.8 ms
  ([measurements](measurements.md)). Only a client gone wrong fills its queues so. Once M2.16 runs
  the store on the state thread, such a client can cost the other clients a frame. To weigh at
  Stage 2a, M2.16 (the store, wired behind a switch), where it runs there.
- Yuna tells by its parent's commits what took a synchronised subsurface's image, where Smithay moves it from transaction to transaction, which it does not tell. So
  in a subsurface of a synchronised subsurface, an image that another replaces is given back, and waited for no more, with the window's commit alone: a client that waits for a free buffer
  before it commits its window would wait for good. And one moved from a window to another while its image waits has it taken for replaced: the image may show before it is
  drawn and, if it comes back to its first window before that one commits, its point is reached too.
  Three more, found by a review on 2026-12-31. A subsurface whose image its window took early, and which is desynchronised, or loses its role, before its own commit, has its client ended
  for points with no buffer (`explicit_sync/protocol.rs`, `taken_early`). A desynchronised subsurface in a synchronised one, itself desynchronised while an image waits, shows that image
  undrawn if it commits again with no buffer: the wait is the transaction's, not the image's, with fences as with points. And one that loses its role while an image waits has the point
  of the image before reached, which shows again if it is given a role before it commits. No program is known to do any of it. Refused: counting by the nearest surface above that is not synchronised, tried on 2026-12-31, which gave images back too early. Paid at
  [M2.16](plan/m2.16-the-store.md), whose store holds the queue.
- A synchronised subsurface's state set without its own commit, an image attached too, which then shows before its acquire point, applies with its desynchronised
  parent's commit: Smithay's behaviour (`compositor/tree.rs:257` at `4b54d2f`), which Yuna's
  protocol modules follow
  ([ADR-0159](adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md));
  wayland 1.26 applies only what the child committed
  ([ADR-0161](adr/0161-the-queue-of-commits-wayland-1-26s-content-update-graph.md)). A viewport's source so taken, out of the buffer that it
  meets, ends its client, which did nothing wrong, as Smithay did too: rare, since a client gives both before it commits the window;
  [the rule that a commit is judged before it applies](rules/protocol-modules.md) takes this exception until M2.16. And a
  synchronised subsurface whose parent is destroyed stays synchronised without a parent, so its
  commits never apply until it is attached again (`compositor/handlers.rs:549`), where Yuna's
  queue makes it a root
  ([ADR-0167](adr/0167-the-content-update-graph-where-the-text-is-silent-drops-and-merges.md)).
  Paid at Stage 2a, M2.16 (the store, wired behind a switch), on Yuna's side of the switch, and
  gone with Smithay at M2.19.
- A seat's 256 clients, all frozen, can make Yuna hold each one's outgoing buffer and the
  descriptors its events carry: up to 1 MiB each, some 256 MiB a seat
  ([ADR-0136](adr/0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md)). The owner
  accepted it until Stage 2a bounds it
  ([ADR-0147](adr/0147-a-seat-connects-256-clients-at-most.md)): Yuna knows
  which clients are congested, but libwayland tells no one how much each was sent and did not read.
  Paid at Stage 2a, M2.25 (Wayland's wire), which counts it. One
  program may still open 256 connections on each seat it reaches: a bound per process follows
  Stage 2's client identity
  ([ADR-0082](adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md)
  item 15).
- One commit of a window whose subsurfaces are synchronised in a deep chain costs Smithay a linear
  search of its transaction at each level (`transaction.rs:119`, `tree.rs:267` and `:277`, at
  `7ff0ede4`), about
  the cube of the chain's depth: such a commit took 0.14 to 0.30 s for a chain of 1,000 in
  release, 1.0 to 1.7 s for 2,000, on a disturbed machine, most of it Smithay's
  ([measurements](measurements.md)). Yuna's own share grows with the depth, and, while
  commits of its client wait for their drawing, with the depth times their number, 512 at most.
- A Yuna serves one seat, and parts of it still sort by seat what holds one entry
  ([ADR-0234](adr/0234-one-seat-per-yuna-as-built.md)). Each goes with the milestone that rewrites
  its part, all at Stage 2a: the layout's
  branch per seat, `yuna-motion`'s `Change::InstantFor`, the MCP server's maps and the rest
  auditor's at M2.19 (the switch).
- An offer of a selection stays readable after its client loses the focus, where
  `wl_data_device` ends it. Kept: a program that pastes while its window loses the focus pastes
  what it showed, and it reads only what it was offered (`selection/protocol.rs`).
- On the manual clock, removed outputs' globals wait until the clock is
  stepped 10 s. Kept: only a test that makes and removes many and never steps the clock keeps
  them all, disabled.
- A configuration file on a network mount that no longer answers holds Yuna's start, as the mount
  holds any program that opens it: a regular file has no read that gives up. By reading alone, not
  tried. Paid at M2.35, where a login depends on it: read on a thread that the start stops waiting
  for, then the copy.
- The copies of the configurations read, one for each file, are never removed: a profile used once
  leaves its own, 1 MiB at most. Kept: nothing says that a file gone will not come back.

## Colours

- A client may make any number of `color-management-v1` objects, and of explicit synchronisation's timelines, which the kernel keeps too: each is a map entry, made and
  dropped in constant time, and a feedback object is checked after every arrangement. The maps
  keep their greatest size until the seat closes, as those of the other protocols do. Kept: the
  protocol has no graceful refusal, wayland-server bounds no count of objects, and a cap per
  client would end the client ([ADR-0047](adr/0047-color-management-v1-kwins-list.md)).
- An HDR output's captures show its clients' values unconverted: nothing is drawn in its
  colours until Stage 5 ([ADR-0128](adr/0128-hdr-virtual-outputs-and-when-colour-is-chosen.md)).
- `wp_presentation` is version 2 in wayland-protocols 0.32.13: the `variable_rate` flag of
  version 3, which tells a client its output runs under VRR, cannot be sent yet. Paid at Stage 4,
  with games' VRR, once wayland-protocols has version 3.
- Presentation feedback of a commit that another replaced before a frame, without asking feedback itself, is told the refresh of
  that other's content, where the protocol says discarded. As Smithay did, kept when the protocol left it (M2.15).

## VRR

What the emulation does not reproduce of the owner's monitor, from its two traces
([ADR-0119](adr/0119-emulated-vrr-as-amdgpu-and-the-owners-monitor-do.md)); to take up at Stage
4, with games' VRR:

- After the panel's own refresh, when no frame came for 1/48 s, the monitor holds a new frame 7
  to 12 ms more; the emulation shows it a vertical blank later, or at the shortest refresh's end.
  About 6 % of the traces' frames.
- After a perturbation, BTR's count of refreshes may differ: at 25 fps, 41 % of the frames are
  counted wrong, 34 % with more refreshes than the monitor shows, the emulation keeping 4 where
  the monitor goes back to 3.
- A change that brings no buffer, a subsurface moved or restacked or a viewport changed alone,
  is paced as if nothing were new: it may show up to a shortest refresh later than the monitor
  would show it.
- `freesync.c`'s workaround that holds the top rate after flips close to a vertical update, and
  its writes of the refresh's range deferred to a worker, are not emulated.
- The kernel's commit path sometimes shows a frame 0.9 ms after its submission rather than 0.5;
  the emulation always takes the vertical blank, 461 µs.

## Text input

- What an enabled text field tells of itself, its surrounding text, its cursor's rectangle and its
  content type, is read off the wire and left: nothing in Yuna reads them. The input method of
  Stage 2c will.
- `keyboard type` of a text that holds a Return, a Tab or a BackSpace before a character the layout
  has no key for sends the first by its key and the rest as a commit, which Qt takes first: `a\né`
  arrives as `aé` and a Return. Kept: a Return committed as text would not submit a form; type the
  lines in calls of their own.
- The owner's seat has no input method: a real one, `input-method-v2`, comes at Stage 2c.

## Keyboard layouts

- A change of an agent's layout compiles XKB's files and reads the keymap's keys on the state
  thread, which answers no client meanwhile: 2.8 ms in the middle in release, 5.1 ms at most
  for four layouts with 14 group options, and 11.1 ms in a debug build
  ([measurements](measurements.md#m111--a-keyboard-layouts-change-2026-11-18)). Kept, and
  measured again at Stage 2b
  ([ADR-0224](adr/0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md)).
- `type` never holds a key that reaches a group only while held, such as `grp:switch`'s Right
  Alt: it locks groups alone. Every keymap of the evdev rules has the layout key `<I592>`,
  which locks the next group (`inet(evdev)` in xkeyboard-config 2.49). X11 never gets that key, but
  an X11 program that asked for XKB, as every toolkit does, reads the right group with each letter
  (`an_x11_window_reads_a_group_locked_by_a_key_x11_has_not`); one that did not is told none. Kept.

## Captures

- On lavapipe at 4K, where the processor draws one refresh in two, a few frames come a refresh late while an agent
  captures without pause: 2 in 30 s, over 415 captures, a few frames after a copy; up to 8 in 10 s
  ([measurements](measurements.md#m210--captures-while-two-programs-draw-2026-12-29)). Their cause is not known: the
  copies, the images' encoding and the drawing share the processor. Kept: 4K at 240 Hz is the GPU's.
- No test covers a dmabuf that its client's GPU uses again between Yuna's wait for it and the copy, which refuses it
  (`ClientDmabuf::copy_target`): the tests' dmabufs carry no fence of their own. Kept until a test can hold one busy.
- On a manual clock, a capture copied has no time limit until the clock reaches its frame's
  boundary. Kept: the agent advances it.
- An agent's capture of a 4K output takes 49 to 64 ms to encode in a release build, on its own
  thread, and about 1.2 s in a debug build, as the tests run; a logical image, its pixels
  averaged first, takes longer than a physical one. Kept: it runs on its own thread.
- Every client of `yuna --headless` may capture its seat's outputs without being asked; consent
  comes with the share picker at Stage 2c
  ([ADR-0121](adr/0121-captures-what-is-seen-at-the-logical-size.md)).
- A capture waiting on an output whose size or scale changes fails, an agent's with a reason, an
  `ext-image-copy-capture-v1` frame as `unknown` rather than `buffer_constraints`, after its
  session is told its new size. Kept: the client asks again either way.
- `png` and `flate2` build two versions of `miniz_oxide`, 0.8 and 0.9, until `png` moves to 0.9:
  looked at again when the crates are raised, at each field watch.
- Lighting a monitor, changing its mode or turning it off stops Yuna's loop until the kernel is done, a second or more
  (`yuna-kms`, `Commit::Settle`): every other output waits meanwhile. No program runs on it yet. Paid with the display's own
  thread ([M2.36](plan/m2.36-frames-on-a-real-screen.md)).
- Two things are tested nowhere when outputs move, a monitor having come or left: an X11 window on a monitor that its user put left of or above the others, at negative
  coordinates, and the pointer, which stays at its place in the layout and so may be on another monitor. Paid with the
  [first light](plan/m2.35-first-light.md).
- A card or a connector that gives an error when it is read, as a monitor is plugged in, leaves that monitor dark until the next event of the system's (`yuna-kms`,
  `plugged`). Kept: what would try again is a timer. Looked at with the [first light](plan/m2.35-first-light.md).
- A frame that never shows is noticed at once only if something asked when it shows; else by the next frame. So a monitor whose first frame is lost stays black, and one whose
  last is keeps the picture before, until something changes. Only a faulty driver loses one, and no program runs on a display yet. Paid with the display's own thread
  ([M2.36](plan/m2.36-frames-on-a-real-screen.md)), which hears of each flip.
- A monitor whose link fails is lit again at each event that says so, without a limit (`Held::look_again`): a driver that announced a failure for each try would hold
  the loop a second each time. Whether one does was not looked for; the played kernel's link is mended at once. Bounded with the display's own thread ([M2.36](plan/m2.36-frames-on-a-real-screen.md)).
- No test holds that buffers are made on the card's render node, that they are black from the start, nor that another card's events are passed over: the test machine has
  one card, without such a node, whose memory is black anyway. Seen by the owner's [run on real monitors](owner-runs.md).
- While the only monitors plugged in are all refused, a locker never hears `locked`: each output is waited for, and a dark one shows no frame. No program runs on a
  display yet. Paid with [the lock on the desktop](plan/m2.38-the-lock-on-the-desktop.md).
- While another program has the display, each change is still drawn, then lost (`showing.rs`, `frame_not_wanted`): a video on Yuna would take the GPU
  from what runs on another console. Paid with the session's pauses ([M2.32](plan/m2.32-the-session-and-the-keeper.md)), which stop all drawing.

## The rest auditor

- The rest auditor's command is the start option `--rest-audit` until Hollow's interface,
  `yuna-ipc`, at Stage 2c, as the owner chose ([the rule](rules/event-loop.md#at-rest)).
- An X11 program is named by its process, through XRes, only while it has a window Yuna knows:
  the X11 manager's events of no window, selections and drags, are its seat's alone, and a
  program whose process XRes cannot tell is named without one. Its draws are its seat's
  Xwayland's, the one Wayland client of every X11 program. Kept: what is shown of an X11 program
  is its windows'. XRes could name who took a selection or drags, at one more question for each: a wake that comes
  of its user's copy or drag, never of a program at rest, which is what the auditor looks for.
- Damage is not followed by client: a commit counts among a frame's causes when it brought a
  buffer, whatever part of the frame it damaged. Kept: the frame record names each commit's
  window, and damage is per output, in Smithay's tracker and in the scene's lists.
- Each client costs Yuna a second descriptor, so a seat's socket runs out of descriptors at about
  half the clients it did. A client whose second descriptor cannot be made is served unnamed,
  counted among the unnamed wakes. Kept: the limit is raised at start; the pidfd taken at accept
  is closed before the client is served
  ([ADR-0156](adr/0156-a-clients-pidfd-at-accept-its-life-read-by-poll.md)), so it adds none.
- `rest`'s programs are those remembered: one forgotten in a window, past 128 or with its seat,
  is not listed, its wakes counted in the sources. A client's program is found as a departure's
  is ([below](#the-mcp-server)), once, in the round that accepted it, and kept with the client
  ([ADR-0156](adr/0156-a-clients-pidfd-at-accept-its-life-read-by-poll.md)): a client still
  names its program once the program is forgotten. Kept: only a program that ended is forgotten,
  and its wakes stay counted in the sources.
- The log of each second runs on real time, a manual clock's too. A Yuna that stops within a
  second does not log it. Kept: it is a log for people; `rest` reads the counters.

## The MCP server

- Claude Code 2.1.318 ran the done-when's story through `yuna mcp` alone
  ([measurements](measurements.md)). Codex and OpenCode have not: Codex 0.174.0 needs an OpenAI
  account the owner does not have now, and OpenCode 2.5.0's free models refused every request on
  2026-12-14 ("Free usage limit reached"). What is checked instead
  ([survey](survey.md#the-clients-on-the-wire)): Codex's requests, as it was seen sending them,
  replayed by `tests/mcp.rs`; OpenCode connected to `yuna mcp` and listed its 14 tools. Not
  checked: how each client's model reads the results, a capture's image above all. Kept until a
  model is available, by the owner's choice of 2026-12-14: the story is then run as M1.11's,
  OpenCode with `codemode` off and every tool but `yuna_*` denied.
- A `yuna mcp` killed by SIGKILL leaves its seats' folders of sockets and logs, up to 45 MiB each,
  in `XDG_RUNTIME_DIR` until the next `yuna mcp` starts there and sweeps them; its seats' homes,
  bounded by the disk alone, stay in `TMPDIR` until a `yuna mcp` starts with the same `TMPDIR`. A
  seat's Yuna that is killed, aborts, overflows its stack or panics inside its panic hook leaves its
  own too, no hook running then, or none to its end: the front, which lives on, sweeps them. The
  programs, the Xwayland and the buses' daemons of a Yuna that ends so end with it, by their seats'
  inits and their parent-death signals
  ([ADR-0174](adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)); a panic of
  its state ends them and removes the folders
  ([ADR-0080](adr/0080-what-survives-a-failure-and-yunas-own-panics.md)). Kept: no process is left
  to remove a folder once Yuna is killed, and the next start sweeps every folder that no living Yuna
  holds, one a crash cut as it was made included (`yuna-mcp/src/programs/folder.rs`).
- A Yuna started with one of its standard streams closed (`2>&-`) may give that number to a
  socket: Xwayland and a seat's dbus-daemon, which take their descriptors above 2, are then
  refused their start with `InvalidInput`, where before they got the wrong descriptor silently.
  Kept: an MCP client gives its server all three; a program started without them fails loudly.
- The sweep removes a folder of a `yuna mcp`'s name that holds neither lock, its own nor its
  lock file's: a Yuna older than the lock files that still runs, from before M1.11, would lose
  its folder; so would a Yuna of the build before M2.18a, caught in the instant between its
  half-made folder's `mkdir` and its lock file's creation, which then fails to start. Kept: such
  builds are not run beside today's for long, and without it a folder that no lock holds would
  never be removed. On NFS, a directory's `flock` may be refused: the lock file alone decides
  there, so that a half-made folder whose lock file was never made is not swept.
- Stopping takes each seat's Yuna, all of them at once, up to 4 s: the programs' 2 s of grace, 1 s of
  SIGKILL, and 1 s for an init that does not end. An MCP client may kill Yuna sooner (Claude Code
  does after 0.5 s), which ends the programs all the same. Kept: a program that saves at SIGTERM
  has its time.
- While a `spawn` call waits for an init that does not answer, Yuna reads nothing more from its client:
  the end of its input, or a `seat close`, waits until the call has failed. That is 5 s, and 16 s for a seat's first
  program at the very worst; the front kills that Yuna meanwhile, 10 s after the input's end and 5 s
  after a `close`, which ends the seat whole. SIGTERM does not wait. Kept: an init that does not answer
  is stopped or its machine starved, and nothing is left behind.
- In tree mode, where the kernel refuses a seat's namespaces (Ubuntu's AppArmor, Docker's
  seccomp, Flatpak), a seat's init SIGKILLed, or ended by the OOM killer, at the same moment as
  Yuna leaves its programs running, unless their guardians live to end them; the programs see the
  machine's `/proc`, a setuid program elevates, and a program's `kill -9 -1` reaches every
  process of the user's, Yuna, its MCP client and the user's session included. Kept: ADR-0174
  states it; namespace mode closes it, and each program's `containment` says which applies.
- The front counts the captures in flight by the calls it waits for: a capture cancelled is no
  longer counted, though its seat's Yuna may still encode it. An agent that cancels again and again
  has each seat's own bound alone, its encoders. Kept: only a client that captures and
  cancels on many seats at once meets it, and a count that follows the encoders would need a message
  of its own between a Yuna and the front.
- `windows` pages by window id, 128 windows a page at most, but a call that gives neither
  `after` nor `limit` lists every window of its seat up to the 1 MiB its text takes at most,
  where it stops and gives `next`
  ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)): past a few
  hundred windows, its reply passes Claude Code's 25,000 tokens of tool output. Such a call has
  the compositor describe every window of the seat that matches, those past the cut included. Kept: the tool's description says that such a call passes
  an agent's limit past a few hundred windows, where a reply stops and how to read on, and an
  agent that expects many windows pages.
- `windows` with `colour` gives each window's colours whole, one entry for each of its surfaces
  that declared them, with no cap: the cut by bytes stops only between windows, so one window
  whose client made very many colour-managed surfaces, its subsurfaces having no bound, can pass
  the 7 MiB a reply may take alone
  ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)). The reply is
  then replaced by the backstop's failure, whose message names `colour` among the ways to ask
  less. A `windows` call that waited reserved 1 MiB for its answer: one such window past it makes
  the answer pass its reservation, which is replaced by a failure that names `colour` too, and
  logged as a warning (`tools/reservations.rs`, `reserved_line`). Kept: the client makes its own
  surfaces, and a call without `colour` lists its window.
- `workspaces` answers every action with the seat's workspaces, which stop before the one that
  would take the reply's text past 1 MiB: past some 560 workspaces named with 256 control
  characters, or some 17,000 of one-character names, those after the cut are counted in
  `left_out_workspaces`, and no argument lists them
  ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)). Kept: the number
  of workspaces has no bound yet ([the IPC socket](#the-ipc-socket)), and `windows` names each
  window's workspace.
- A seat whose agent forgets it keeps its programs until Yuna stops: there is no lease. Kept: each
  agent's `yuna mcp` ends with its MCP client.
- A closed seat's programs are forgotten with their logs: an agent reads a log, through
  `spawn log`, before it closes the seat. Kept: the contract is written.
- Once its program has written more than 1.25 MiB, a log's file holds its newest bytes in a
  ring: `spawn log` reads them in order, the file's path does not. `spawn log`'s text is lossy
  UTF-8 cut at byte offsets: a character split by `max_bytes` shows as replacement characters,
  its first bytes at the read's end and the rest at the next read's start. The cut by a reply's
  size falls on a character's edge, at the text's end, or at its start for a read of the newest
  bytes ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)). Kept: `from`
  and `to` are byte offsets, which a read from `to` follows without skipping or repeating a byte.
- Every reply is written once, as its line (`tools/bounds.rs`, `bounded_line`;
  `ToolResult::into_line`), then copied into the output queue (`yuna-socket/src/lines.rs`,
  `OutputQueue::push_line`, shared with the IPC socket): a capture's 5 MB once more. Kept: the
  queue is the IPC socket's too; one that took the line's own buffer when it is empty would save
  the copy.
- `spawn list` describes each program's log by its path, in Yuna's `XDG_RUNTIME_DIR`: a folder
  whose path nears Linux's 4 KiB of control characters, the user's own, would make 128
  programs of 4 KiB commands of control characters pass the 7 MiB a reply may take, and
  `spawn list` would fail, saying so. Kept: the folder is the user's own setting; under a test's
  folder, those 128 programs took 3.7 MB.
- `events` tells what the compositor builds from marks at its change points
  ([ADR-0153](adr/0153-one-event-stream-marks-at-the-change-mcps-log-per-seat-the-bound.md)),
  reading the windows marked alone. What stays:
  - A change point that does not mark tells its fact late, or never. The oracle test
    (`crates/yuna/tests/headless/event_stream.rs`) finds the marks its random steps reach; X11
    windows' are not among them, their texts and unresponsiveness tested by their own stories
    alone. Kept: each core that replaces today's state (M2.13 to M2.16) keeps the oracle.
  - A window that opens and closes before a build is read at its close: one whose client left
    first is told opened without its process id, and an X11 window destroyed before it was
    unmapped, or whose Xwayland ended, without its texts. A change of a window's process id
    after it opened is not told. Kept: the window is told, which it was not before.
  - The marks hold what changed since the last build, the windows opened and closed meanwhile
    with their texts among them: the MCP server builds at each round's end, so that they hold
    one round's; a library caller that watches the events and never takes them keeps them
    growing (`Compositor::watch_events`). Kept: the caller's choice.
  - Once a seat has no output, the last `window_placed` may name an output removed. The comparison before did the
    same. Kept: `windows` and `output_removed` say it.
- An event's title, application id or workspace's name is cut to 512 bytes, at a character's
  boundary, and the reads cut them alike (ADR-0182): a change past the cut is not told. Kept: an
  event holds 1 KiB of text at most (`yuna_ipc::MAX_EVENT_TEXT`), and once read its line, those
  texts escaped, 6.3 KB at the very worst; a seat's log some 7.7 MB at the very worst, about 0.4 MB
  in practice (`yuna-socket/src/log.rs`).
- An event read keeps its texts twice: as they came, from which its line was written, and escaped
  in its line, up to 1 KiB more an event than the line alone (`yuna-socket/src/log.rs`). Kept: the line is
  written when first read, so that an event no reader reads costs no JSON, and dropping the texts
  then would need the log's readers to hold it mutably.
- A client's program is the one whose tree its process is in, as its seat's init tells in the
  round that accepted it
  ([ADR-0174](adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)); a
  process in no seat is resolved, as before, from the processes above it when Yuna accepted it,
  or its process group. The peer's pidfd, taken at the accept and polled once the lineage is
  read, fixes the client's own process
  ([ADR-0156](adr/0156-a-clients-pidfd-at-accept-its-life-read-by-poll.md),
  [ADR-0082](adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) item
  15). What stays inexact: the init is asked once the round's dispatch has ended, so a client
  that exited meanwhile, its pid taken by another, would be named by that process's tree; each
  parent above a client in no seat may have been replaced while Yuna read; a client whose
  process exited before the accept has no program, whatever the kernel answers, one not yet
  reaped included; a kernel before Linux 6.5 refuses the pidfd, and the walk alone is kept,
  marked inexact, where a peer reaped before the accept whose pid another process took gives
  that process's lineage; and an X11 client keeps the pid XRes gives, which may be stale. Kept:
  ADR-0156 states these limits.
- A tool that sends a keymap, keys, then a `wl_display.sync` may be answered some milliseconds before the
  keys reach the window, while a process reads the keymap: a script that looks at the window at once may
  find nothing typed. wayland-rs answers `sync` itself, as it reads it. Paid at the switch of
  [M2.25](plan/m2.25-waylands-wire.md), where Yuna's own wire can have a client's requests wait.
- Yuna keeps no protocol trace of a client: wayland-rs has none, and a fork for it was not
  taken. `WAYLAND_DEBUG=client` is the client's own, in its log, for clients on libwayland or
  wayland-rs, set before the program starts. Kept: the client's own trace is enough; Stage 2a's parity
  checks compare clients' traces. Paid at the switch of [M2.25](plan/m2.25-waylands-wire.md): Yuna's own wire has
  [a trace](rules/waylands-wire.md#the-messages).
- `slow` paces a program on real time: a manual clock does not, so a slowed program makes a
  manual-clock run depend on the machine's timing. Kept (the owner's choice, 2026-12-13): no
  clock of Yuna's makes a program's own speed exact; `spawn slow`'s description says so.
- A frozen program that is sent events is cut off once the 1 MiB Yuna keeps for its connection
  and its socket's buffer are full (`CLIENT_BUFFER_BYTES`): within a few keyboard `type`s of
  4,096 characters; a pointer's motion never ends it, in a drag neither, its own or
  another's, unless a program under its drag asks for the data some 45,000 times. Its windows close,
  and MCP tells it `not_reading`. Kept
  ([ADR-0223](adr/0223-the-seats-rules-a-pure-crate-and-one-input-chain.md)).
- A program forgotten past the 128 remembered once its own process ended, while a process it
  left runs, keeps its tree's place among the 64 that run at once, and no call can name it: its
  tree ends when it ends, or when its seat closes. A process left by a guardian killed directly,
  by `kill -9` of its pid or by the OOM killer, stays in its seat under no program, counted
  nowhere, until it ends or its seat closes. Kept: a program is forgotten once its own process
  ends, so that a client keeps its forgotten program's name (`tests/mcp.rs`); a guardian is
  killed only from inside its seat.
- **A bound on memory that is not a group's holds less** (`yuna-mcp/src/programs/memory.rs`): without a
  systemd of the user's, a container or `agent-headless` say, the kernel's `RLIMIT_DATA` bounds each
  process apart, and neither counts memory shared between processes nor tells that it was reached.
  CI's machines have none for the tests: the group's own story, in `tests/mcp.rs`, is skipped there,
  saying so, and runs on a desktop. A program of the user's may also leave its group, which is a
  bound on accidents, not on malice. Kept: only systemd may make a group.
- A seat's init killed between its readiness and Yuna's reading of it leaves a seat that is taken for started until its next request, which fails. If its first
  program is bound in memory, systemd is asked meanwhile for a group around a pid that may name nothing, or another process of the user's
  (`crates/yuna-mcp/src/programs/asked.rs`). Found by reading, never seen. To weigh at Stage 2b, with the session's own start of programs.
- **An init reads its programs' trees by walks of `/proc`** (`yuna-process`'s `tree.rs`), a guardian's 2 s
  at most, during which the calls behind a `stop` or a `freeze` wait. They go through each process's
  `children` file, and a signal's last walk through the whole of `/proc`, the machine's in tree mode,
  since a `children` file may skip a process as its siblings end; a slowed program's steps read the
  `children` files alone. On a kernel built without them (`CONFIG_PROC_CHILDREN`), every walk reads the
  whole of `/proc`, and a slowed program's stops come late. Kept: Yuna itself waits for none.
- A client of a program whose start was given up after 5 s is told of no program, or of a number that
  `spawn list` never gave. Kept: its init must have been stuck for that long.
- A panic of Yuna's state waits `END_GRACE` before SIGKILL whenever a seat has an init, its
  programs ended or not: the inits and the guardians ignore SIGTERM, and the panic hook, given no
  state, cannot tell them from a program that ignores it. Kept: the fatal path stays within its
  bound, `END_GRACE` + `KILL_WAIT`, as ADR-0080 says.
- The programs' logs and runtime folders are deleted when Yuna stops: an agent reads them
  before it closes Yuna's input. Kept: they are throwaway by design.
- A call that may wait reserves its answer's worst line when it starts, 1 MiB for a `windows`,
  `events`, `rest` or `accessibility` wait whose answer most often takes a few KB, so that 31 of
  them fill the 32 MiB that may be reserved, and a 32nd is refused at once, its reason given, though
  64 calls may wait; 64 wait only when most reserve little, a `clipboard get` of a few bytes or a
  `spawn` waiting for its seat's bus
  ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)). Kept: the owner's
  choice; agents run a few waits at once, and a reservation that fits each answer exactly would
  make a call fail or succeed by its timing alone.
- A seat's closing reserves its answer, 65,876 bytes with an id of one digit, and is never
  refused, even past the 32 MiB that may be reserved. Those that wait for a program's tree are
  64 at most, the trees that run at once; those that wait only for their seat's accessibility
  daemon, or for processes no program holds, are bounded by time alone, each answered within 3 s
  (`END_GRACE` and `KILL_WAIT`) once its seat's init answers: an agent that closes seats faster
  holds 65,876 bytes more for each (`tools/reservations.rs`, `MAX_PROMISED`). Kept: a refusal
  would leave a closed seat's processes without their last SIGKILL
  ([ADR-0179](adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)).
- `clipboard set` takes 256 KiB of text, a quarter of a request's line (`MAX_LINE`, 1 MiB), so
  that any text but control characters fits it once escaped as JSON; a text of control
  characters, 6 bytes each once escaped, may still pass the line, which ends the connection
  rather than refusing the call. Kept: the 256 KiB is
  [ADR-0101](adr/0101-an-agents-clipboard-through-mcp.md)'s decision.
- `clipboard get` lists a client's first 64 MIME types of 255 bytes at most, those X11 is
  offered: a longer type is not listed, and cannot be named. Kept: these are
  [ADR-0091](adr/0091-the-clipboard-between-x11-and-wayland-who-reads-and-its-bounds.md)'s bounds.
- `clipboard get`'s data is held whole until it is answered: up to `max_bytes`, 1 MiB, and one
  byte more, in a buffer that never grows past them (`clipboard.rs`, `append_within`). Each read
  reserves four times `max_bytes` for its answer, so that the reads waiting hold 8 MiB of data at
  most beside the 32 MiB reserved. Kept: the answer gives the data whole, and is made once it has
  all come.
- A `clipboard get` of the agent's own text, answered at once, is refused all the same while 64
  calls wait, or while its reservation would pass the 32 MiB reserved: the bounds are checked
  before Yuna knows who holds the selection, so that no program is asked for data in vain. Kept:
  the bounds are checked before any program is asked.
- A `clipboard get` of a Wayland program that closes its pipe at once answers empty data, as a
  paste would: nothing tells a refusal from an empty copy. Kept: Wayland gives a source no way to
  refuse.
- An offer that a client keeps keeps the text it offered, an agent's, 256 KiB at most, until the client
  destroys it. Kept: a client's memory of its own is worth as much.
- A press aimed at a capture is let through when what it aims at changed and is not drawn yet: Yuna
  looks at what it drew, and a program's commit waits for the output's next refresh. It is the
  refresh in which a hand would miss it too. Kept: counting commits would refuse every press on an
  output where any window commits.
- A Yuna in a group bound to some memory writes the same bound on the group of each seat's programs:
  the group and its seats may take that much each, 17 times it for the 16 seats of a `yuna mcp`.
  Kept: only systemd may put the programs in Yuna's own group, and it starts a scope beside it.
- The captures that wait until their picture is still are not in the front's bound on those encoded at
  once: 16 seats whose pictures come to rest together may encode 16 images, on fewer cores. Seen with
  12 seats at 4K on 16 cores: 7 to 8 encoders at once, for the 4 that the bound means. Kept: counted
  while they wait, they had other seats' captures refused for up to 50 s. Paid when a Yuna tells the
  front that it encodes.

## The IPC socket

- No event tells where a workspace stands in its output's list, nor where a window stands in its
  workspace: the oracles compare both as sets (`events.rs`). Kept: telling a position would tell
  again every workspace after one removed; paid if a reader needs the order, with Hollow's
  interface (Stage 2c).
- A subscription's state and pages wait until no arrangement is pending (`yuna-socket/src/server.rs`): a
  client that changes the layout after every refresh holds them back as long. Kept: the wait keeps a page
  from mixing a window's new workspace with its old place. The scene, which alone draws since M2.9, changes neither reason.
- An idle connection keeps its place among the socket's 64 for as long as it stays open: a
  program that leaks 64 connections locks every other one out, told `too_many_connections`, until
  it closes them or ends. `yuna msg` has no time limit on a reply: a Yuna that stops answering
  holds it until it is killed. Kept: the socket is the user's own, and no consumer leaks or
  waits yet; taken up with Hollow's interface (Stage 2c), which keeps connections open.
- The socket's mode, 0600, is set by its path after `bind` (`yuna-socket/src/server.rs`, `bind`): a program
  of the same user that swaps the file in the runtime folder, mode 0700, between the two calls
  makes `chmod` change its file instead, and the socket keeps the mode the umask gave it. Kept:
  another user cannot reach the folder, and each connection's user is checked all the same;
  bound under a umask of its own when the socket moves to the keeper (M2.19).
- ADR-0180's "a command added cannot compile without its wire form" holds as a lint, not the
  compiler: `Command` is `#[non_exhaustive]` outside `yuna-ipc`, so `command_kind`'s exhaustive
  match is clippy's `wildcard_enum_match_arm`, and a new kind's example in `socket.json` is asked
  by the contract's test. Kept: Rust gives no stable lint for the missing variants of another
  crate's enum.
- A subscription naming an event kind an older Yuna does not know is answered `invalid_value`, and
  `yuna msg` compares no protocols then, as it does for `unknown_command`. A request giving `kind`
  twice runs the last. Kept: no consumer subscribes by kinds a Yuna may lack yet; paid with the
  next kind added.
- A subscriber of a seat with more than 1,024 windows, slower than its events, may fall off the
  log while its state's pages go out, and be sent `missed` and the state again, round after round,
  as long as the events come faster than it reads (`yuna-socket/src/server.rs`). Kept: inherent to ADR-0182's
  log; no such seat or reader yet.

## Accessibility

- Tested: GTK 4.24 on Wayland; Qt 6.12 on Wayland and on X11 at scale 1.5; GTK 3.24 on Wayland
  and X11, Chromium 159 on Wayland and X11 and egui 0.37 (accesskit_unix 0.24.1) on Wayland, each
  clicked right at scales 1 and 1.5, Chromium and egui in the accessibility job
  ([ADR-0195](adr/0195-accessibilitys-rectangles-units-found-from-the-window-node-none-without-its-extents.md),
  [ADR-0192](adr/0192-accessibilitys-real-programs-gtk-3-in-the-shell-chromium-and-egui-in-a-job-of-their-own.md)).
  Untested: Firefox, Electron, Java, and Brave and VS Code, the owner's. Kept: tested when an
  owner's program needs it.
- A node on a surface of its own, a GTK 4 popover or a menu in a window of its own, is placed as
  its toolkit counts it from its window: untested. Kept: tested when an owner's program needs it.
- Yuna registers no event listener, so that GTK, Qt and the ATK bridge send nothing (AccessKit
  sends its events all the same): a waiting call walks the trees
  again when a client commits, an application embeds, and every second, rather than when a tree
  changes. A walk makes three calls a node, and four to seven more for one that matches; the ATK bridge's `Collection.GetMatches`, which
  would search Firefox's and Chromium's large trees on their side, is not used. Kept: programs send
  nothing while none listens.
- Yuna's registry sets no application's `Id` and sends no `ChildrenChanged`: an assistive program
  other than Yuna on a seat's bus would not see applications come and go. Kept: no other assistive
  program runs on agents' buses.
- egui's AccessKit sends its tree's change signals with no listener asked: the accessibility
  daemon wakes when an egui tree changes, though not once it is still
  ([measurements](measurements.md#m218c--the-buses-at-rest-2026-12-14)). Kept: the rest budget
  holds with it, counted in the accessibility job beside Chromium and a stopped program.
- A program said not answering is asked nothing until a message comes from it, and nothing asks
  it to send one: a program that answered every call but one whose reply was lost (refused by a
  daemon whose queue to Yuna was full, say) would stay not answering until it leaves the bus. No
  such loss is seen: a Chromium page of 9,000 buttons, whose every walk is cut at its deadline,
  answers its stuck calls and is walked again (`a_wide_chromium_page_loses_no_reply`). Kept: a
  way back would change ADR-0190 and goes to the owner.
- A Chromium program whose wake could not be sent, Yuna's connection to its bus failing at that
  moment, is never asked again: its pages stay off for its life, and no note says so. Kept: a
  send fails only as the bus ends, which ends the program's bus too.
- A walk of a Chromium page of some 9,000 nodes is cut at its application's 3 s deadline, every
  time, on the Steam Deck: with its web content on from the page's load (ADR-0196), a walk read
  some 200 nodes, the page's own none, under a load average of 9 to 15
  (`a_wide_chromium_page_loses_no_reply`); one of some 3,000 nodes is read whole. A walk makes
  three calls a node and does not use `Collection.GetMatches`, which would search on Chromium's
  side. Not planned: the owner decides whether and when ([PLAN](PLAN.md#ideas)).
- The wakes of a seat's session bus are named as the accessibility bus's in the rest audit
  (`accessibility_bus`, `accessibility_daemon`, `accessibility_address`, `accessibility_start`,
  `accessibility_log`): the two buses share their sources' names (`crate::rest::Source`). Kept:
  both serve accessibility alone, and a wake names its seat.
- What covers an element inside its own window's picture, a dialog its program draws itself or the
  edge of a scrolled list, is not known when `pointer` aims at its name: the click goes to what is
  drawn there. Kept: no toolkit tells it; the answer's `changed` and the next read show it.
- A Flatpak program's connection is its D-Bus proxy's, whose process is not the program's: its
  nodes would get no window. Kept: no agent runs a Flatpak program.
- A program on the user's own session bus can hold Yuna's loop for as long as it likes, by sending it a TCP socket set to linger while a
  seat's control group is asked for, 1 s at most of waiting on that bus: `uwui-dbus` tells the bus that it takes file descriptors, which the
  system then closes as they are read. The seats' buses let none through to Yuna; the user's is not Yuna's to set. Such a program runs
  as the user, outside every seat. Paid in `uwui-dbus` ([its issue](https://github.com/Slime-Corp/uwui/issues/71)), before `yuna-portal` takes descriptors at Stage 2c.

## Motion

- Leaving an unnamed workspace whose last window closed shows the workspace focused without
  sliding: the layout removes the empty one left in the same operation, so no switch starts from
  it. Paid at Stage 2c, with motion's polish.
- A fade holds one special workspace: a second shown while the first fades out replaces it at
  once, the first vanishing rather than fading out, and the new one fades in from 0. Paid at Stage
  2c, with motion's polish.
- A motion wholly outside an output (a column off the view widening) keeps that output
  refreshing until it ends, about 80 refreshes at 240 Hz: each feeds the scene, which finds nothing to
  draw. Accepted: it ends with the motion, and to tell sooner that nothing will enter the output
  would mean solving each spring ahead.
- `Motion::set_settings` has no caller but tests: settings are changed live at Stage 2c.
- On a VRR output, a motion that starts after a pause shows its second frame about 12 ms after
  its first, amdgpu's insertion of refreshes after a pause, as `vrr.rs` emulates it; then every
  shortest refresh. Kept: it is what amdgpu does, and the desktop runs at a fixed rate
  ([ADR-0014](adr/0014-vrr-without-flicker.md)), so it matters for motion on agents' VRR outputs
  only.

## The owner's other projects

- `crates/yuna/tests/consumers.rs` loads uwui's `measure.py` with its check that no game runs
  answering none, and puts on the `PATH` a `sway` and a `swaymsg` that fail, which `--display`
  checks for and never runs. Kept: a later `measure.py` that runs either in `--display` fails the
  test, as it should, and needs the test changed.
- `scripts/test-check.sh` runs by hand, after a change of `check.sh` or before a release, not in
  CI. Kept: it takes about as long as the check twice.
- Opium's weekly job builds Opium from its Nix package uncached: 29 minutes on GitHub's runner
  at its first run, 2026-11-19, and the test's step 12 minutes, its build included. It turns off the AppArmor rule of the runner's
  Ubuntu that keeps an unprivileged user from a network namespace, on that throwaway machine
  alone. Opium, built from its own nixpkgs, loads the development shell's Mesa, which holds while
  that Mesa needs no newer glibc than Opium's nixpkgs gives (`tests/opium.rs`). Kept: it is weekly,
  off the push's path.
- SlimeEngine's windowed lifecycle test, which the SlimeEngine workflow runs in Yuna, judges by the
  clock and fails now and then: a frame that says 17 ms where 117 were measured, 100 too many each
  time, or frames slower than it allows. It did three times on GitHub on 2026-12-24, then passed
  on the same commit. On the owner's desktop, on two or four of its processors, it failed 4 runs of
  54 with the `yuna` from before M2.8c and none of 54 with M2.8c's. Where the 100 ms come from is
  not known. The repair is SlimeEngine's, put to the owner; until then such a failure is read before
  it is run again.

## WLCS

What WLCS's runs against Yuna found: 1.8.1 at M2.3
([ADR-0149](adr/0149-wlcs-nixpkgs-1-8-1-a-shim-on-the-interface-every-tests-outcome-expected.md)),
then its `main`, patched, at M2.12b
([ADR-0229](adr/0229-wlcs-its-main-branch-pinned-its-windows-patched-to-wait-for-their-first-configure.md)).
Each failing test is `fail` in [`expected.txt`](../crates/yuna-wlcs/expected.txt). Each item is
paid in the milestone that rewrites its module, which turns its tests to `pass`.

**WLCS's own limits.**

- **Touch.** Of WLCS's 207 tests that touch, 184 pass. 22 fail as the same test does with a pointer, for the reasons
  below: 10 of the subsurfaces, 10 of the parts outside a window's rectangle, 2 of the window placed by its corner. One fails
  alone, `TouchInputSubsurfaces/SubsurfaceTest.subsurface_moves_out_from_under_input_device`: it wants a finger at rest to pass to
  what is beneath once its subsurface moves away. Kept: a finger [stays with its surface](rules/touch.md#a-finger).
- **Buffers before the first configure.** WLCS attaches a buffer before the first configure, which
  xdg-shell forbids, and Yuna refuses it. Yuna's patch of WLCS repairs the two
  places that blinded the pointer's and the popups' tests, and since M2.13 those of the popups of layer surfaces; two
  others stay, by the owner's choice.
  They fail the tests that map a window again (`*_unmapped_and_remapped`, but two, below) and those
  of the interactive move and resize (`XdgToplevelStableTest`). Looked at again at Stage 2c, with
  Yuna's interactive move.
- **Layer surfaces: a buffer before the first configure.** `LayerSurfaceLayerTest`'s 27 tests attach
  one at once, which the protocol forbids; Yuna ends the client. The order of the layers is held by
  Yuna's own test, `visual_z_order_across_all_four_layers_and_fullscreen`. Kept.
- **Popups: a serial Yuna refuses.** Eight tests ask a grab with their last serial, a button's
  release. xdg-shell names the press of a button or of a key; Yuna takes the keyboard's `enter` too,
  and no release (`*popup_gets_done_event*`, `*popups_get_done_events*`,
  `grabbed_popup_gets_keyboard_focus`, `does_not_get_popup_done_event_before_button_press`). Kept.
- **Popups: two expectations.** `popup_can_be_repositioned` wants the popup moved before its client
  commits; `popup_gives_up_pointer_focus_when_gone` wants a `leave` for a surface its client
  destroyed. Kept: the protocols ask neither.
- **Drags and the clipboard.** `data_device_receives_drop_when_button_released_over_target_surface`
  wants a drop on a target that accepted nothing;
  `data_copied_into_clipboard_is_the_same_as_data_pasted_from_clipboard` wants a program that reads
  the clipboard through ext-data-control not to be told of the selection it sets itself. Kept:
  `wl_data_device` cancels the first, and ext-data-control tells each device every selection.
- **A window placed by its corner** (`input_seen_by_subsurface_after_parent_unmapped_and_remapped/8`
  and `/10`). It sets no geometry, then a subsurface goes beyond its left edge. Its corner is its
  whole tree's, and stays where it was put, as xdg-shell says; WLCS counts from the main surface.
  Kept.
- **`XdgToplevelStableTest.wm_capabilities_are_sent`** never commits its surface, and wants the
  capabilities at the toplevel's creation. Yuna sends them
  ([ADR-0173](adr/0173-the-window-managers-capabilities-fullscreen-and-maximise-not-yet-minimise.md))
  with the first configure, as xdg-shell allows. Kept.
- **`ShmTest.create_buffer_with_unknown_format_is_an_error`** sends a stride of 0 with its unknown
  format, and gets the stride's error, checked first. Kept: either error is true.
- **`XdgDecorationV1Test.destroying_toplevel_before_decoration_throws_orphaned`** expects the
  `orphaned` error on the decoration manager. It belongs to the decoration's own interface, where
  Yuna raises it. Kept: WLCS's expectation looks wrong.

**Yuna's behaviours it found.** These were read from WLCS's failures and sources; their causes in
Yuna's code were not traced, but where one is named.

- **Parts outside the window's rectangle take no pointer**: a subsurface that goes beyond its parent,
  and what is drawn outside the window geometry, such as a shadow's margin. These are
  `*_dragged_off_surface/6`, `input_hits_parent_after_falling_through_subsurface/6` and eight of
  `RegionSurfaceInputCombinations`. Kept: Yuna cuts a window to its rectangle as it draws it, and what is
  not seen takes no click ([the seat](rules/seat.md#in-yuna)).
- **Popups whose parent moves** (`XdgPopupTest.when_parent_surface_is_moved_*`): the tests move it by
  hand, which Yuna has not. Paid at Stage 2c, with the interactive move.
- **Subsurfaces.** These are the `*Subsurfaces/Subsurface*Test` tests.
  - A desynchronised subsurface's position is applied at its own commit, not its parent's
    (`subsurface_extends_parent_input_region` among others).
  - `place_above` and `place_below` do not change which surface the pointer hits. Their order is
    applied at once, not at the parent's commit (read in Smithay's code, not tested).
  - A surface that moves under a still pointer is not entered again; one that moves under a finger at rest tells it its place at
    its next motion alone, which `wl_touch` allows.
  - The buffer a synchronised subsurface's newer commit replaces before its parent's is not released
    then.
  - `wl_surface.set_buffer_transform` takes a value that is no transform (`SurfaceTest`).
  - Paid at M2.16 (the store, wired behind a switch), which moves the surfaces' own state: M2.5's
    boundary moved the protocol modules' state alone
    ([ADR-0159](adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md)).
- **xdg-shell.**
  - A buffer attached before the first configure is an error at the commit, not at once
    (`XdgSurfaceStableTest.attaching_buffer_to_unconfigured_xdg_surface_is_an_error`): Smithay keeps what a surface
    attaches. Paid at M2.16 (the store, wired behind a switch).
  - A window unmapped and mapped again opens as a new one, centred. Kept: xdg-shell has it start again.
- **The WLCS seat's windows cannot maximise**, since floating windows do not:
  the four tests of `XdgToplevelStableConfigurationTest` that maximise fail, and the 32 of
  `maximized_xdg_toplevel_is_shrunk_for_exclusive_zone`; that a bar shrinks the tiled windows is held
  by `top_bar_reserves_working_area_and_fullscreen_covers_it`. Kept: the seat opens its windows
  floating by the owner's choice (ADR-0149).
- **Selections.** A selection set with serial 0 by a client without the keyboard is not offered to
  the focused client (`CopyCutPaste`, `PrimarySelection`,
  `copy_from_primary_selection_client_reaches_clipboard`). WLCS says its test works only "while Mir
  fails to validate the serial". Kept: the owner's rule
  ([ADR-0219](adr/0219-who-sets-a-selection-the-keyboard-or-a-later-action.md)).
- **A viewport's source out of a buffer whose scale changed without a new one**
  (`source_rectangle_out_of_buffer_bounds_raises_protocol_error`) gets `bad_size`, not `out_of_buffer`:
  the test's source breaks both rules, and Smithay takes a scale with the next buffer. Paid at M2.16.
- **Captures** (`ExtImageCopyCaptureTest`). A cursor's session tells no place and no image: kept until the
  share picker of Stage 2c, whose programs may ask them. `second_capture_after_damage` gives its surface
  a buffer and tells no damage: Yuna, for which nothing changed then, keeps the frame waiting. Kept.

**The module and its runner.**

- **A test leaving `pass` is checked by review alone.** ADR-0149 makes it a commit of its own
  that cites the owner's go or a decision; `wlcs record --merge` names each one against the file it
  replaces, but no check compares `expected.txt` with the push before, as the parity script does
  its baseline's moves. Paid when a test first leaves `pass`, or at Stage 2a's gate review.
- **A second copy of a test helper.** `yuna-bench`'s `ends_with_its_thread`
  (`src/wlcs/running.rs`) copies `crates/yuna/tests/common/dies_with_test.rs`, because
  `yuna-bench` depends on nothing of Yuna's (ADR-0075). Kept while the two crates share no crate
  below them.

## Tests and examples

- `a_program_a_script_starts_ends_with_yuna` fails rarely on a loaded machine, seen since 2026-12-29: `yuna msg call spawn start`
  answers no JSON, and no program started. Cause unknown; not seen again in 840 runs side by side. The test now shows the exit code and the
  error: whoever sees it fail keeps that message, which says why.
- `yuna-bench`'s test `jobs_run_their_batches_at_once` tells that three batches run together by
  their time, under 2 s where one after another takes 3: on a machine whose processor or disk other
  builds fill it takes 3 to 11 s, and `scripts/check.sh` fails, as on 2026-12-24. So did, once, the
  same day, `a_process_that_never_stops_printing_meets_the_deadline_too`, its run ended before its
  tests were listed. Paid when the WLCS runner's code is next touched, by checking that the three
  batches overlap rather than their time, and by a deadline that starts once the tests are listed.
- A move of the parity baseline whose check fails, or is cancelled, has no repair path: a move is
  never changed or dropped, a second move to the same commit is refused, and a move to another
  commit is checked only against the failed one. Its repair, moving back to the old baseline first
  or rewriting history, is the owner's decision when it first happens. Kept: a move is tried first in
  a pull request, whose run checks it on the same runner without `main`
  ([CONTRIBUTING](../CONTRIBUTING.md)).
- The parity script's `full: heap growth a frame` was called worse six times by chance, on `main` on 2026-12-29, in M2.23's pull request on
  2026-12-30, in M2.15's on 2026-12-31 and in M2.29's on 2027-01-01, once after merging `9badfde0`: 5 bytes a frame for 2 allowed, and
  passed when run again, that first time on the next commit, a merge of `main`, and the second on the same commit. Its spread on CI's machines is not measured; until
  it is, a CI job that fails on it alone is run again.
- So was its `scaled: instructions a frame` twice. On `main` on 2026-12-29 at `a21ff682`: 229,782 for the baseline's
  226,404, 3,000 allowed, on an AMD EPYC 7763, of which 423 are Yuna's own; it passed when run again. The push before, `5a379c32`, was as bad in
  that run, though its job had passed twice and its program holds the same instructions as `7f431f96`'s, a few functions
  in another order. And on 2027-01-01 at `e69774a3`: 220,317 for 215,722, Yuna's own 65 more, when five other runs of the same
  code gave 215,311 to 218,513; it passed when run again. Not known: whether the machine or the count moves it, and whether it is LLVM's work at the start, as
  for `partial` ([the figures](measurements.md#the-chance-in-partial-instructions-a-frame-2026-12-29)). To measure as
  `partial` was, before its count is repeated.
- And its `partial: instructions a frame` twice in a row on 2027-01-01, on M2.13's closing request, which draws nothing otherwise: 218,373 and 218,061 for
  216,261 and 216,378, 1,600 allowed. The request against `main` alone, each on both sides in turn, on ten of CI's machines: 218,323 and
  218,128 on average, where one program goes from 217,499 to 219,223 by machine. It is the baseline `18c18d1` that moves, from 216,261 to 218,850 over
  six machines; why is not known, nor was it for [the one before](measurements.md#the-chance-in-partial-instructions-a-frame-2026-12-29). The median
  of nine counts does not hold that in: to measure before M2.16, whose gains are judged by this figure. Until then, such a failure is compared with `main`,
  then run again.
- A push that moves the parity baseline has each machine of the `parity` job build and run a third side,
  and a figure called worse the push before; neither has been timed since the scenarios are spread over
  several machines. The job's timeout stays at 60 minutes, the owner's choice of 2026-12-28.
- The parity script's GPU tier has no control for its memory, nor the timed tier for the soak; inside
  `agent-headless` the other programs' GPU load cannot be read, so a timed case on the GPU is void
  unless asked by hand. Kept: CI counts the instructions of the same frames.
- About one start in thirty of `yuna mcp` on llvmpipe at 4K takes 95 to 101 ms to `seat create`'s
  reply, against a median of 88, on a quiet machine with a full `TMPDIR`; why is not known. ADR-0100's
  budget is judged on an empty `TMPDIR` (the owner's choice, 2026-11-21), where the longest of 20
  was 82.6 to 96.0 ms. To look into by a timed run at the owner's go, now that each wake is
  named and each frame recorded (M2.4d); followed by Stage 2a, M2.18a (the programs contained).
- The parity script has no scenario for X11 windows or subsurfaces; the held
  captures (`captures_held/`) hold how they look, not what they cost. Paid before the milestones
  that rewrite them: subsurfaces at M2.16 (the store, wired). X11 windows had none as M2.17
  moved their manager into Yuna's loop: the script gives two builds the same work period by period,
  and Xwayland, a program of its own between the client and Yuna, commits when it comes to it, so that
  the two sides' counts would differ. Such a scenario needs Xwayland to be waited for at each period:
  paid before M2.19, which takes X11 windows' surfaces from Smithay.
- `yuna mcp`'s start is measured on the desktop alone: the laptop and the lowest machine are not,
  and no budget holds with programs open
  ([ADR-0100](adr/0100-the-budgets-of-yuna-mcp-at-their-conditions.md)). Paid at Stage 2b, with
  the owner's runs on the laptop.
- A frame of a client's makes Yuna's own code allocate nothing, once warm, nor does following a change of
  the layout: its arrangement, its motion and its drawing. The parity script's `motion`, whose windows are moved every few frames, still counts 2.4 blocks a frame, some 57 a change:
  what wayland-server makes to read the clients' answers and Smithay's buffer handler to take their buffers, and an agent's call with the
  events and the answer it reads, where the layout's operation itself was not told apart. The target is none on a moving frame too, but for an agent's
  call, whose text is its own, counted at each push
  ([ADR-0140](adr/0140-rust-1-100s-features-what-yuna-takes.md)). Smithay's part is paid when it leaves (M2.19), wayland-server's by M2.25
  (Wayland's wire).
- The parity script's "context switches at rest" is not free of the machine's load, though its
  threshold rests on a spread of 0: on 2026-12-24, beside other builds, 4 runs of 17 read 3 in
  place of 2, the pinned baseline's `idle` among them, and the verdict was "worse". Repeated 7
  times, 42 runs of 42 read 2, on both sides. The figure is the mean of 36 runs since M2.9, so that
  half of them must read 3 for that verdict. Kept: it is measured again before it is believed.
  So is `full`'s "heap growth a frame", read once a side: on 2026-12-28, the pinned baseline read -5.00
  bytes where it had read 0.00 or -0.25, and a head at 0.00 was called worse.
  And so is `Pss_Anon`, on lavapipe: Yuna took 0.2 to 0.45 MiB more at rest on 2026-12-31 than the baseline, which nobody has
  explained, the same commit moves by up to 240 KiB from a machine to another, and 512 KiB are allowed: `scaled`, `many` and
  `idle` were called worse on a branch that added nothing to it. The entry shader's parameters by value gave back about as much
  ([the measures](measurements.md#m217--yunas-memory-at-rest-on-lavapipe-2026-12-31)). Looked at again if it fails once more.

## XWayland

- X11 acknowledges no configure: the commit that answers a size asked of an X11 window is told by its size alone
  (`xwayland/windows.rs`, `answers`). When a window's frame extents change before it answers, its size changes with the
  frame it had already sent; the window is then placed by it until its next commit, and in
  scrolling columns the first of two may end out of view until the focus moves. Seen in the layout's model alone.
  `_NET_WM_SYNC_REQUEST` would name the answering commit, for the programs that take it alone: the
  size would still answer for the others. Kept at M2.17: no program was seen to do it.
- In scrolling columns, a column that leaves full width beside another is placed by the width it is about to leave until its
  client answers: the view follows it, and the other may end out of view until the focus moves. Leaving fullscreen no longer
  does it ([rules](rules/layouts.md)). To take up with the first change of full width.
- A hidden X11 window keeps the `_NET_WM_STATE_MAXIMIZED` it was told while shown, though its
  fullscreen state follows the layout while it is hidden (`xwayland/windows.rs`, `tell_x11`). The
  rule came from a lookup's cost, gone since M2.5. Kept: telling it live is a change of
  behaviour no story asks for yet; decided with the X11 manager's task at Stage 2a, M2.17.
- An X11 application that does not scale itself (xterm, xeyes, Motif) is small on outputs at
  XWayland's scale: drawing it at one X11 pixel per logical unit needs a per-application rule
  ([ADR-0124](adr/0124-x11-windows-across-outputs-of-different-scales.md)). Wine's programs are
  small the same way unless their prefix's DPI is 96 × S: Wine reads its registry's `LogPixels`,
  not `Xft.dpi` (`wine reg add "HKCU\Control Panel\Desktop" /v LogPixels /t REG_DWORD /d 144`
  at 1.5). Paid at Stage 2c, with the rules per application.
- Drags between X11 and Wayland programs
  ([ADR-0102](adr/0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md))
  were run with one real toolkit, Qt, on X11 and on Wayland. GTK 3 and 4, Chromium and Electron,
  Java and Wine were not: their sources are read, not run. Chromium's X11 source takes as its
  target only a window with a `WM_NAME` and `XdndAware` 5 or more (its `window_cache.cc` and
  `x11_drag_drop_client.cc`, read on 2026-11-18): the proxy window has both. Kept: checked when one
  of them is first needed.
- Four cases of an X11 drag go wrong when the pointer moves and its button changes at once, Yuna's
  loop never waiting for Xwayland
  ([drag_session.rs](../crates/yuna-core/src/xwayland/drag_session.rs)). MCP's `release` waits, and avoids
  the first three
  ([ADR-0232](adr/0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md)); they stay for a hand,
  which gives the manager the time, and for a program that drives a virtual pointer. The owner kept
  them on 2026-11-18 and 2026-11-19, against holding every release until the manager confirms:
  - a source that starts its drag at its first motion, as GTK and Qt do, released before Yuna learns
    of the drag: Yuna starts none, the proxy is never shown, and an X11 window hidden under the
    Wayland one takes the drop. An agent still meets it with a program that takes over 200 ms to
    start its drag. On a machine loaded several times over,
    `an_agents_release_at_a_place_drops_a_toolkits_x11_drag_there` fails, 120 at once, 1 run in 240, and
    6 in 720 before M2.20: the drop lost, for that it seems (not shown), or the answer late;
  - released onto a Wayland window in the round of its last motion, the source may look for its
    target before the manager has mapped the proxy, find the X11 window under the pointer,
    hidden or covered, and drop there: about 1 in 12 at rest with the tests' source, likely more
    with real toolkits. Such a drop is refused, never given to the Wayland window;
  - released onto an X11 window in the round it came over it, the source may still find the proxy,
    and the drop is lost: Yuna repeats the motion once the proxy is hidden, but the release
    reached the source first (1 drop in 20 lost before that repeat, none in 80 after, at M1.12's
    closing review);
  - a press that reaches Xwayland before the manager has unmapped the proxy, in the round of the
    motion over an X11 window that hid it, goes to the proxy: MCP's `click` given a place does
    that.

  A passive grab on the proxy that replays the press was tried and not finished. Kept: the owner's
  choice; looked at again at Stage 2a, M2.17, with Yuna's own X11 window manager.
- `finish` on an offer of a selection is ignored, where `wl_data_offer` makes it an error; a source's
  `target` may name a type it never offered, as its target said it. No toolkit is known to do
  either. Kept.
- No test holds four paths of the selections: a device of a seat that is gone told `finished`, a
  sandbox committed on a seat just removed, X11's `COMPOUND_TEXT` read as Latin-1, and a Wayland copy
  that crosses an X11 one, a race no test can order yet. To test when one of them is next changed.
- Between X11 and Wayland, the targets `MULTIPLE`, `SAVE_TARGETS` and `DELETE` are refused: an
  X11 clipboard manager cannot keep a Wayland selection after its source goes, and nothing asks
  several targets at once of Yuna yet. Kept: nothing asks them.
- X11's `COMPOUND_TEXT`, given for a text target, is read as Latin-1, as a title's is: the other
  character sets it may switch to come out wrong. Kept: every program that writes them offers
  `UTF8_STRING`, which Yuna reads first.
- An X11 owner that lost its selection, then exits mid-transfer, ends its transfers only at the
  time limit, 5 s: XFixes tells of a client gone only while it owns the selection. Kept: XFixes
  tells no more.
- An X11 program may name another's window as the one that receives a selection, and so spend that program's
  share of the transfers; with the windows of four programs, all 32 of the seat. Kept: X11 lets any program act on any window, and
  does not say who asked.
- An X11 requestor window the manager does not follow, given a Wayland selection through INCR,
  keeps the manager's `PropertyChange` mask for its life: its property changes wake the manager,
  which leaves them. Kept: the wakes are harmless.
- No X11 keyboard grab (`xwayland-keyboard-grab`): a virtual machine's viewer cannot take every
  key, until Stage 2c, with the keyboard shortcuts' inhibitor
  ([ADR-0066](adr/0066-yunas-own-x11-window-manager-on-x11rb.md), [ROADMAP](ROADMAP.md)).
- On llvmpipe, Xwayland runs without GLX: Mesa's GLX for Xwayland loads the machine's own drivers
  and opens a display node (`/dev/dri/card*`), which agents never take. X11 programs drawing
  through GLX (Wine's OpenGL among them) need `--gpu`, where Xwayland opened only the render
  node (checked on 2026-11-14 with the cards hidden, `glxinfo` on the GPU). Kept for headless
  agents on llvmpipe; the desktop at Stage 2b owns its display device and keeps GLX.
- An X11 menu drawn with a window keeps its offset from that window as it was when the menu was
  placed, so that it slides with the window. If the window moves while the menu stays open, X11
  still has the menu at its own place: a click on the window where X11 has the menu goes to the
  root, as Xwayland picks the window under the pointer through X11's stacking. Toolkits close
  their menus when their window moves. Paid at Stage 2c, with interactive moves.
- A menu over a fullscreen game in an emulated mode is placed by its offset in X11 pixels, not
  scaled by the viewport Xwayland gives the game's surface. Paid at Stage 4, with games.
- An X11 menu drawn with no window enters no output (`wl_surface.enter`), nor one that goes past an edge the output beside:
  Xwayland's surfaces have one scale, which outputs do not change. Kept: nothing reads it for X11.
- A menu past its own client's 64 waits for its next map or commit; one past its Xwayland's 256
  shows once another of that Xwayland goes, lowest in X11's stacking first: one program can delay
  another's menus, never for good
  ([ADR-0131](adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). Kept: it is ADR-0131's
  rule.
- No reparenting (`yuna-xwm`): Yuna draws no frames, so a window stays a child of
  the root. Java's AWT waits for a reparenting manager unless it runs with
  `_JAVA_AWT_WM_NONREPARENTING=1`, which Yuna sets for the programs that it starts; the windows of one started
  outside, on the display that `yuna --headless` prints, stay blank without it. Kept: Yuna cannot reach that program's environment.
- An X11 window's size hints give its limits alone: its increments and base size (a terminal's
  cells) and its aspect are read and not followed, as tiling managers do; its window type gives
  only whether it is managed: a dialog, a splash or a utility window opens tiled unless it names
  a parent through `WM_TRANSIENT_FOR`. Paid at Stage 2c, with the rules per application.
- `_NET_WM_SYNC_REQUEST` uses the basic counter alone: the extended one, which tells each frame
  drawn, is left. A window that never answers waits 100 ms at each resize, where KWin stops
  syncing it after a timeout. Paid at Stage 4, where games' frames are paced.
- A ping carries `CurrentTime`, not the time of the event that asked to close, and its answer is
  matched by its window alone, so that any X11 client of the seat can answer another's ping and
  clear its "unresponsive"; one ping waits at a time. Kept: X11 isolates nothing within a seat
  ([ADR-0067](adr/0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md)); the timestamp is
  paid with `WM_TAKE_FOCUS`'s below.
- `_NET_STARTUP_ID` is read when a window asks to be mapped, not when it changes later; X11's
  startup notification messages (`_NET_STARTUP_INFO`) are not read. X11 keeps its clients apart
  in nothing: another X11 client of the seat can read a window's startup id and use its token
  first. Startup messages are read at Stage 2c, with the launcher.
- `WM_TAKE_FOCUS` is sent with `CurrentTime`, not the time of the event that moved the focus, as
  ICCCM asks: a client that checks it may refuse the focus. Paid at Stage 2b, with real input
  timestamps from libinput.
- `_NET_WM_MOVERESIZE` is taken and does nothing: Yuna has no interactive move. Paid at Stage
  2c, with Super-drag.
- A minimised X11 window stays mapped in X11: ICCCM 4.1.4's way back, its client mapping it
  again, reaches no manager, since X ignores a map of a mapped window. Wine and Qt restore a
  window that way, so a game that minimises itself and restores itself stays minimised until
  `FocusWindow`. Unmapping it would close its surface in Yuna's pairing; the way to fix it is
  a decision, put to the owner when Yuna's X11 manager becomes a task (M2.17) or sooner if a
  program needs it. A window its client withdraws and maps again, ADR-0168's "new map", closed
  in the layout at the withdrawal: it opens again as a new window, where new windows go, not in
  its place.
- A minimised window is still told when its output's preferred colours change
  (color-management-v1's `preferred_changed`), rare as an output's mode or HDR changing is:
  ADR-0168's "nothing" holds for frames, configures and outputs. Paid with the colour
  pipeline's own rework, if a client ever wakes for it.
- An X11 window mapped with `WM_HINTS`' initial state `IconicState` opens shown; removing or
  toggling `_NET_WM_STATE_HIDDEN` does not minimise or bring back, only adding it minimises
  (ADR-0168, and EWMH's advice); and `_NET_ACTIVE_WINDOW` brings a window back only while a
  window of its own X11 client has the focus, the rule for every X11 activation, so a program
  whose one window it minimised cannot raise it itself. Paid when a program needs it.
- A managed window typed a menu, a notification or a tooltip, not override-redirect, is managed
  as any window: tiled, unless it names a parent. Paid at Stage 2c, with the rules per
  application.
- An X11 window's minimum size is bounded by its seat's largest output, and follows the outputs
  as they change; its own size, kept on an axis the layout leaves to it, is not bounded by them. Kept.
- An X11 client's windows are bounded per connection: the manager reads the properties of 1,000
  of one X11 client, each title and class kept to 4 KiB, about 35 KiB a window measured on Yuna's
  side, and Xwayland's own 194 KiB ([measurements](measurements.md)). A program that opens many
  connections multiplies it. A window past the 1,000 is never shown, even after its client's
  other windows go. Unmapped windows of a Wayland client are left unbounded
  until Stage 2a, M2.16, the owner chose on 2026-11-18 ([above](#the-headless-compositor)).
- An override-redirect window past the menus' caps, within its client's 1,000, is not lowered: it may lie above
  windows Yuna shows and take their clicks. Kept: it may show later, at its place in X11's stacking, which
  lowering it would lose: one past its client's 64 at its next map or commit, one past its Xwayland's 256 once
  another menu goes. Four programs with 64 menus open each, or one with as many connections, reach the second.
- An X11 client's `_NET_ACTIVE_WINDOW` is taken as xdg-activation without a token: the window
  takes the focus only when its client has it already; a pager's request (source 2) is no better.
  Revisited at Stage 2c, with Hollow's taskbar.
- An X11 window's place is cut to X11's 16-bit coordinates: with outputs past 32,767 X11 pixels
  from the root's origin, many outputs side by side at a large scale, a window there is told a
  place its pointer and Xwayland's emulated modes miss. An output whose logical position is not a
  whole unit is told to Xwayland rounded, so that its windows' X11 places may be a pixel off its
  own. An X11 window whose extent crosses X11's 32,767 never shows: Xwayland never commits its
  first frame (seen in M2.1's drag stories). Kept: no output layout so large is planned.
- Commands to a manager go at the end of the round that made them; the X11 focus and a window's
  place reach Xwayland on its manager's connection, the keyboard's `enter` on its Wayland one, in
  no set order between them. Kept: no client found that depends on the order.

## Architecture

Today's code against [ADR-0082](adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md); Stage 2's core
replaces it, and nothing new is built on it that Stage 2 would undo.

- One `State` of 43 fields implements 3 of Smithay's handler traits on
  2027-01-01 (`grep -E '^impl .*Handler for State' -r crates/yuna-core/src | wc -l` counts them): any
  handler can change any state but the drawing's and the captures', private to `drawing/`. Smithay's shape; Stage 2's core gives each protocol module its
  own objects. Paid at Stage 2a, M2.19's done-when (Smithay removed).
- Some thirty maps of the core are keyed by a client's object id and hash with rustc-hash, against [the rule](rules/core.md): in `colour`, `dmabuf`,
  `colour_representation`, `explicit_sync`, `output_objects`, `presentation`, `scale`, `screencopy`, `security_context`, `viewporter`, `virtual_input`, `wlr_screencopy` and
  `seat_events.rs`. A client that chooses its ids so that they collide makes its own requests slow, and the frames that read these maps. No program
  does; the windows', the popups' and `xdg_shell`'s have the standard hash since M2.13. Paid at M2.16, whose store of surfaces most of them join.
- That standard hash costs a frame 7 % of Yuna's own instructions, and 14.5 % with menus open
  ([measurements](measurements.md#m213--the-windows-record-and-the-layout-read-without-a-search-2027-01-01)): a frame looks for
  the same windows several times, which was read, not counted. Kept against a client that would choose ids that collide. Paid at M2.16: a surface found once holds what is asked of it.
- The X11 shell keeps its records of surfaces and returns its notices
  ([ADR-0159](adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md)),
  but its request handler still receives the whole `State`, as wayland-server's `Dispatch`
  gives it: that it reads the core alone and changes it only by what it returns is kept by
  review, not by a type. Paid with the entry above, at M2.19.
- wayland-rs grows a client's outgoing buffer, up to its 1 MiB, before it flushes it, and never
  shrinks it, where libwayland flushes at 4 KiB and gives the room back: a healthy client keeps the
  largest burst of events one round sent it, rounded up to a power of two. Yuna's own bursts, a
  `type`'s keys, flush as they go. Paid at Stage 2a, [M2.25](plan/m2.25-waylands-wire.md), whose
  buffers are Yuna's own.
- Every event Yuna sends stays under 4,096 bytes, which a client of wayland-rs cannot read past
  however large the server's buffer; one can pass it: a `wl_display.error` that wayland-rs writes
  for a `wl_registry.bind` of a long and malformed interface name, sent to that client alone as it
  is ended, and none else, since a client's requests are read 4 KiB at most and an event forwards
  one request's string at most.
- `yuna-core` is the transitional crate
  ([ADR-0151](adr/0151-the-crate-map-checked-by-rustc-and-a-script-yuna-transitional.md)): levels
  2 and 3 at once, it holds `unsafe` code, globals and files that name Smithay, each listed in
  [`crates/map.toml`](../crates/map.toml). The check keeps the lists exact; review keeps them
  shrinking, an entry added only by a page of rules that names it. Each milestone that empties a module
  removes its entries. Paid at Stage 2a, M2.19's done-when (Smithay removed).
- Clippy's refusal of `thread_local!` is expected at the root of `yuna`'s program
  (`crates/yuna/src/main.rs`), for `fatal.rs`'s mark of the state thread, since clippy honours
  that lint's `expect` at a crate's root alone: in the program's two files (`main.rs`,
  `fatal.rs`) no macro of `clippy.toml`'s `disallowed-macros` is refused. The
  map refuses a second `thread_local!`'s static there. Kept: tried again at each toolchain raise,
  and gone when the mark is, the `expect` then unfulfilled.
- The process's memory grows by 0.0119 MiB a window, measured on 2026-12-23, against the budget's
  0.0021, Hyprland's the same day
  ([ADR-0209](adr/0209-the-budgets-of-a-frame-and-memory-on-the-new-high-tier-a-game-measured-with-the-gpu-kept-awake.md)). It was
  0.0087 on 2026-11-16; neither its cause nor its rise is isolated
  ([measurements](measurements.md)). Paid at Stage 2a, M2.16 (the store, wired behind a switch): the new store is
  measured against the budget.
- Some tests of `mcp.rs` time Yuna on the wall clock, and miss their bound on a machine short of
  processor or of memory. `a_slowed_program_runs_half_the_time_and_its_stops_wake_nothing` read 0.39
  and 0.64 of the time for 0.4 to 0.6, load average 45 to 70, on 2026-12-25. On 2026-12-27, eight
  runs of the file at once, load average near 100: `closing_a_seat_ends_its_processes_and_no_other_yunas`
  and the two tests of a panic, up to 4 s: they wait for the X displays' files too, the first until 2026-12-31. One run at a time, load average 50, all pass. Near 120, on
  2026-12-25, three stories of `x11_selections.rs`, drawn with Vulkan, waited in vain for Xwayland:
  not seen since. Kept: a wider bound would hide a slow end.
- `wlcs::tests::the_breaker_stops_after_five_hangs_or_timeouts_in_a_row` (`yuna-bench`) failed once on 2026-12-28,
  while other sessions' builds filled the processor, and passed since. Kept until it is seen again: its cause is not known.
- `a_program_list_of_long_commands_stays_under_the_bound` (`crates/yuna/tests/mcp.rs`) failed once in the whole
  run on 2026-12-28: a start of 120 KiB was refused, "the machine is short of memory, try again" (`ENOBUFS`),
  while a large Nix build ran beside. It passed 15 times of 15 alone, then in a second whole run. Likely, not
  proved: the kernel takes a record in one piece, and found none within the 15 ms that Yuna waits. Paid by the
  next milestone that touches the agents' programs: the test asks again, as the answer says to.
- The refusal of a message the kernel has no memory for is tested on its tries alone: no test has the
  kernel refuse one. That the seat and its programs live through it, SIGTERM sent again, was checked
  on 2026-12-27 in a copy of Yuna whose sends fail on demand. Kept: to refuse one in a test asks for
  a seccomp filter, and a dependency to write it.
- `yuna mcp` makes and removes each program's folder and log, on the disk, on its state thread: a seat waits for a disk that
  is slow to answer at each start, and when an ended program is forgotten. Found on 2026-12-31, by reading; not measured. A few small files, where an X
  display's needed a task of their own. For the owner: its milestone.
- While a program's start waits for its seat's X display, on a `/tmp` that does not answer, up to 5 s, the front's limits do not know of it
  (`yuna-mcp/src/front/mod.rs`): a `seat list` sent behind it tells the seat as not answering after 2 s, and a `seat close` may have its
  Yuna killed. An accessibility bus that ends in those 5 s is not looked at again: the program starts with its address. Found on 2026-12-31, by
  reading. Kept: it takes a disk that slow, and a call sent while a start waits, the client's own or a script's, or a bus that ends in
  those seconds.
- The bench does not mark as failed a `game` run in which its client showed no frame: one of
  Mutter's three on 2026-12-23. Until it does, a run's frames are read before its figures. Before
  the rivals are next measured, at Stage 2a's exit.
- Two places say which output shows a window: `scale.rs` reads the last arrangement, `colour/`
  the layout as it is; between a change and the next arrangement they may differ. Stage 2's core
  gives each fact one owner, at Stage 2a, M2.19's done-when (Smithay removed). Found by the [audit
  of 2026-11-17](https://github.com/Slime-Corp/Yuna/blob/34dfee806edd0babd1f5e92c0d1b50d52a90fd6d/docs/audits/2026-11-17-architecture.md).

## The scene

`yuna-scene`, which the program draws, checked in the tests
([ADR-0236](adr/0236-the-scene-checked-in-the-tests-without-gles-by-places-and-by-a-copy-of-each-content.md)).

- The random requests with animations and images drawn late find now and then a frame whose scene draws
  again only what an opaque window hides, where Smithay draws nothing: the check of
  `crates/yuna-core/src/drawing/scene/check` stops, and the test fails
  ([#57](https://github.com/Slime-Corp/Yuna/issues/57), with the cases). Seen on 2026-12-29 and on 2026-12-31, and older than
  M2.10; its cause is not looked for. For the owner: its milestone. Until then, a CI job that
  fails on this message, compared with the ticket's, is run again.
- A latch walks every visible node and compares each entry with its record, so that a change of
  one window among 1,500 drawn costs about 3.5 million instructions, a moving camera 6.9 million
  ([measurements](measurements.md)): a cost in proportion to what is drawn, not to what changed
  ([ADR-0082](adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md)
  item 4). Skipping a subtree nothing changed needs marks recorded when a batch applies, which
  ADR-0133 rules out. The latch's timed run of 2026-12-23 met ADR-0133's 417 µs at 1,500 drawn
  windows, a moving camera closest, 405 µs at the 99th percentile ([measurements](measurements.md)):
  a layout that draws more, or a slower machine, passes it. Past it, a decision that revisits ADR-0133
  is put to the owner.
- A render list's entries do not yet carry their update rate nor whether an effect touches them,
  which ADR-0133 gives them so that planes need no rework: nothing reads them before planes.
  Paid at Stage 2b, with direct scanout
  ([ADR-0137](adr/0137-planes-yunas-own-allocator-scanout-and-the-cursor-plane-at-2b.md)).
- The scene's memory at every bound of ADR-0188 together is about four times its estimates:
  39 MB for its nodes against 11 MiB, 418 MB with 16 full views against 96 MiB
  ([measurements](measurements.md)), a tenth of the lowest tier's 4 GiB, a usual desktop a few
  hundred KB. Kept until a real client nears a bound (ADR-0188's reconsideration); an entry of a
  list, about 640 bytes with what the latch keeps for it, is where it would shrink first.
- The scene's node bounds know a client by its connection: every X11 program shares Xwayland's,
  so its windows share one client's bounds, where ADR-0131 counts per X11 client. Kept: only what
  an output shows has nodes, two for most X11 windows, so that 4,096 are far from any real use.
- The place Yuna gives a popup's group is a whole number of its output's pixels, so the output's
  scale is in it: a change of scale moves the group. Kept: each output has its own nodes, so that a popup on two of
  different scales is placed right on both.
- Windows are fed one by one, each at its place on the output: a workspace that scrolls moves
  every window, where the scene could move one group. Paid when the core feeds the scene from the
  layout, at Stage 2a, M2.16 (the store, wired).
- The scene draws the old place of a node that went, or left the view, even where opaque entries
  hide it: a hidden popup that closes redraws its box once. Kept: too much is drawn, never too
  little, and to know better the latch would compare the order of what was in front, then and now.
- A scene has 17 views, one for what shows at the pointer, and Yuna 16 outputs at most: with that many,
  none is left for a capture of one window. Captures copy their output's image, and take no view, until clients capture windows, at
  Stage 2c ([the rules](rules/captures.md#not-built-yet)): paid there.
- Reordering what an output shows sends the fewest moves, but the scene applies each by walking
  its siblings: a client that shuffles thousands of subsurfaces at each commit costs the square of
  their number. ADR-0164 bounds them at 4,096. Paid, if a measure shows a cost, at Stage 2a,
  M2.16 (the store), which sets that bound.
- The damage of a buffer its client turned is taken whole: Smithay reads the turn the other way round.
  No program is known to turn its buffers here, no output being turned. Paid at M2.16 (the store,
  wired), which reads the damage as given.
- Beside a surface its viewport crops, or hidden behind another window, the scene may damage one
  column of pixels too many: drawn for nothing, never wrong. Accepted.
- The scene is fed no colour description: every surface is taken as sRGB. Paid
  at Stage 5. A video's coding shares its place in the scene's table with the description: a batch that then changes both on one
  node passes through a pair that nobody asked, which a full table would refuse if other nodes share
  the old one, the node no longer drawn. To set at once by then.
- The scene trusts the core with the lock: a client's node the core puts under a group marked
  shown while locked shows while locked. The scene refuses only a client's node marked so itself
  ([ADR-0199](adr/0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md)).
  Kept: the locker's surfaces are a client's and must show; the core reads one tree for the lock, its
  surface's, and `crates/yuna/tests/headless/session_lock.rs` looks at every pixel it gives.
- A locker that is frozen, not dead, keeps its seat locked until its program is ended. Paid at Stage 2b, with the ping
  ([ADR-0108](adr/0108-the-lock-begun-by-yuna-a-dead-or-frozen-locker-relieved.md)).
- A view holds no rate or priority yet, which
  [ADR-0133](adr/0133-yunas-scene-retained-its-damage-found-at-each-latch.md) gives it: nothing
  reads them while captures copy their output's image. Paid at Stage 2c, with the captures of one
  window, the first latched at their consumer's rate and skipped when the renderer is behind.
- A fill's opaque region is trusted even when the fill's colour is translucent: the core gives a
  fill an opaque region only when it is opaque. Kept: the scene trusts every opaque region it is
  given, a surface's as its client sent it.
- A snapshot copies every node of its window, those outside the window's box included, and a
  preview walks its window again at each latch, whatever changed. Neither is bounded by what
  shows, only by the nodes a snapshot may freeze and the entries a list may hold. Kept while the
  core freezes and previews windows, whose nodes are few; measured again with Stage 6's overview
  ([ADR-0202](adr/0202-snapshots-and-previews-as-built-a-frozen-copy-walked-as-its-window-yunas-own-bounds.md)).
- One client can take the whole of the clients' bound of frozen nodes, 65,536, by many snapshots of
  windows of many nodes: until some end, the other clients' windows close without an effect.
  ADR-0198 bounds each client's snapshots and their bytes, not their nodes. Kept while no effect
  uses them; decided at Stage 6, with the effects.
- A window stretched by its snapshot or its preview may have an inner edge a pixel off its own box's
  where that edge falls half-way between two pixels: the two are rounded from products taken in
  another order. Reasoned, never seen; at the window's own size they are the same. Looked at with
  Stage 6's effects.
- The scene trusts the core with the snapshots: their buffers' bytes, their owner (a client's
  window frozen in Yuna's name would escape the client's quarter) and their end. It reports what
  they hold; the core's use of it, and the soak test that it returns to zero, come with the
  snapshots' first user, at Stage 6 (ADR-0198).

## The Vulkan renderer

`yuna-render`
([ADR-0206](adr/0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md)),
and Yuna drawing with it
([ADR-0208](adr/0208-vulkan-in-yuna-behind-a-switch-one-copy-a-surface-the-loop-waiting-for-each-frame.md)).

- The staging buffer of a large upload shrinks after a few frames that need less: a view that draws
  no more keeps it, 32 MiB for a whole 4K buffer, in each image of its canvas; so does a texture
  forgotten while its frame was drawn, until the next one. 15 MiB seen at rest at 4K, once a window has closed
  ([measurements](measurements.md)). Accepted: the budget at rest holds with it, and a buffer made for
  each upload would cost every large frame.
- Each image, buffer and imported dmabuf is an allocation of its own, and a device may allow no more
  than 4,096, as NVK does; Mesa's drivers for AMD, Intel and the processor set no such bound. Past
  them the renderer makes no more, and an entry without its texture is drawn black or not at all, a
  line in the log saying so. Accepted: it takes thousands of surfaces shown at once.
- A buffer that cannot be read is tried again at each frame, and each frame is drawn whole while it
  shows. Yuna checks a buffer when it is made, so only a device out of memory leaves one, or, on
  lavapipe, a client that seals its own file against writing afterwards. Accepted, and logged: trying
  again is what shows it once there is memory.
- **A program that draws in the image it shows** still holds Yuna's frames, or shows an image not
  finished where the driver waits for nothing: its commit is past, so nothing is left to hold
  ([ADR-0211](adr/0211-a-commit-waits-in-its-queue-until-its-buffer-is-drawn.md)). Each
  such frame is counted (`Counters::frames_with_unfinished_images`) and the program named in the
  log, once, and its total when it leaves. Kept: the owner's
  choice, on 2026-12-27, not to copy such images, which would cost the GPU's time and memory for a
  case no program of M2.8e's runs met; looked at again if the log names a real program.
- A driver that gives no fence has Yuna's frame wait, or show an image not finished, as before
  ADR-0211: by their sources, Intel's on Xe but through Mesa's Vulkan, and perhaps NVIDIA's own,
  not read. A client that gives points of its own, by `linux-drm-syncobj`, is waited for on any driver
  ([rules](rules/explicit-synchronisation.md)). A commit let go early, of a client with too many waiting, or of
  a window that a popup or a dialog needs, may show an image not finished, points or not. Kept: what follows
  needs that commit, and a frame that waited for it would hold every window.
- The commits that wait for their drawing are bounded in number, 512 a client, not in memory: 256
  that each carried an input region of 100,000 rectangles took 489 MiB. A client needs a drawing
  that lasts to do so. Paid at M2.16, which sets the bound on a client's memory (ADR-0164).
- An image not drawn shows when a synchronised subsurface removes its buffer, then commits another,
  while one under it waits: two stories of `crates/yuna/tests/headless/late_drawing.rs` that commit at
  random find it now and then, and fail
  ([#33](https://github.com/HoneySlatt/Yuna/issues/33)). They find too the image of a subsurface moved from a parent to another while it waits, told
  above. No program known does so. Paid at M2.16, which
  replaces Smithay's queue: the owner's choice, on 2026-12-27, rather than a fix before M2.9. Until
  then, a CI job that fails on this sequence, compared with the ticket's, is run again.
- Each plane counts as a fence: a client whose images have three planes has the 172nd that waits no
  longer held. Accepted: no program known waits for so many.
- A dmabuf is imported at each swap of a client's buffers
  ([ADR-0210](adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)):
  the state thread pays 20 to 35 µs at each frame of a game, of the 157 it has
  ([measurements](measurements.md)). Timed on a loaded machine alone. Timed again at Stage
  2b, and once uwui draws in Yuna, whose work an unmapping would wait for
  ([ADR-0230](adr/0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md)).
- Videos are not measured: neither what a frame that shows one costs, on a GPU or on the processor, where each pixel reads two textures and is computed; nor how long the
  first one waits for its pipelines. Measured on a quiet machine, with Stage 2b's first films.
- Videos' pipelines that fail to compile are tried three times in all, so in two frames after the first failure, or in one refresh if two outputs show a video; then videos
  are missing until the GPU is opened again. And a still video is not tried again until its output is drawn. Never seen: it takes a GPU short of memory for a few megabytes.
- A film in `P010` shows without its wide colours nor its HDR: Yuna applies its matrix alone, and reads its pixels as sRGB's. KWin takes such a film for BT.2020 in PQ,
  and converts it. Paid at Stage 5, with the conversions.
- On one GPU, Yuna's drawing starts after what clients gave the GPU before it: a frame comes as late as
  they are slow ([measurements](measurements.md)). Mesa refuses Yuna a higher priority without a
  privilege (ADR-0226). Agents' Yunas stay so, by ADR-0135; the session's is weighed at Stage 2b.
- One or two frames still hold the loop when windows open or close
  ([measurements](measurements.md)): 26 to 38 ms in the kernel's call that takes the GPU's work, when
  a program saturates the GPU; 7 to 14 ms once a Yuna, while RADV opens its shaders' cache on the disk.
  The owner accepted them on 2026-12-25, over giving the work from another thread now. Looked at
  again at Stage 2b, on a real screen ([ADR-0230](adr/0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md)).
- A client that commits a buffer again while a frame that shows it is in flight, another
  shown between the two, is told it may draw in it when that frame ends, though its surface shows it:
  Smithay tells so for each commit. No program known does. Paid at M2.16, which owns the buffers.
- No test sees two faults of Yuna's own: what a frame of the size or scale before says it holds
  (`Flight::superseded`), since another check stands beside it (`crates/yuna-core/src/drawing/flights.rs`); a dmabuf's
  memory allocated without saying which image it is for (`crates/yuna-render`), which lavapipe takes as
  well. Kept: the first is a second guard, and `scripts/compare-devices.py` meets the second on a GPU
  whose driver asks for it.
- A surface hidden keeps the buffer it showed last, one, its pool mapped, though its client
  destroyed it: the feed reads what shows alone. Paid at M2.16 (the store, wired), which owns the
  buffers.
- A snapshot would freeze the name of a surface's shared memory, whose pixels go on changing under it
  (ADR-0208): the feed must then name the surface's content afresh. Nothing takes snapshots yet. Paid
  at Stage 6, with the effects.
- A special workspace fades window by window: a window or a popup over another lets it through while
  it fades. One group of the scene around the workspace's windows would make it one picture; it needs
  nothing more of the renderer. The owner chose that on 2026-12-25. Paid at Stage 6 (effects and
  polish), with the animations.
- Many windows faded or rounded at once cost more than they need. Each drawn apart past the first
  breaks the output's pass in two, as when a special workspace of several such windows fades: on a
  GPU that draws by tiles, each break is a load and a store of the output. From about 25 rounded
  windows, the wallpaper is drawn behind some of them: a region is cut into 128 rectangles at most.
  And the latch of 1,500 rounded windows takes twice the instructions of 1,500 square ones
  ([measurements](measurements.md)), which would pass its 417 µs with a moving camera. None is timed.
  Paid at Stage 6 (effects and polish), the first to round windows.
- A window drawn below a quarter of its size averages the middle 4 texels of each pixel's footprint
  on an axis and skips the others: thin lines may vanish. Paid at Stage 6 (effects and polish), whose
  overview is the first to draw windows that small.
- No test sees a wait missing between two frames that use one image, or before one is read back, nor
  memory freed a frame early: the validation layer says nothing, and lavapipe draws right, but for a
  client's dmabuf, whose memory freed early crashes the `headless` tests two runs in five. Nor does
  one see a dmabuf not taken from its client, or not given back: the layer does not follow the
  layout of an imported image. Kept: no layer tells it, and a GPU alone would show it.
- lavapipe turns a pipeline into machine code when it is first drawn with, unless its cache on disk
  holds it: an agent's Yuna given an empty cache pays 10 ms at its first frame, and at 4K 15 more when
  its first window is resampled ([measurements](measurements.md)). Accepted: the start keeps its budget
  with an empty cache.
- A fill's shader keeps llvmpipe off a shortcut that reads the wrong colour (Mesa 26.3.2, and
  26.3.3's fixes do not name it; `shaders/entry.frag`). Not reported to Mesa. Removed when a fixed
  Mesa is the oldest Yuna runs on.
