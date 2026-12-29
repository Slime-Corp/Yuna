# Records of past decisions

**History.** The rules in force are on the [pages of rules](../rules/README.md), and what was decided for the milestones to
come is in [`plan/`](../plan/README.md). An *ADR*, an architecture decision record, tells why a decision was taken, what was
refused, and what was known then, from 2026-11-11 to 2026-12-28. None is added any more, which `scripts/check.sh` checks,
and none is corrected but for a link that breaks.

**An ADR still rules in one case: its topic is in the table below**, because its page is not written yet. There,
what counts is its *Decision*, the rules that its *Consequences* add, and what it says would have it proposed again, less
what its *Status* says a later one changed. Where a file of `plan/` or a page of rules says otherwise, that one is
right; where two ADRs disagree, the later one is, even if no *Status* says so; where the code does, follow the code and
say so.

**An ADR's rule carries no `(owner)`.** Those on what Yuna does, its look, its architecture, formats, platforms,
dependencies, security or privacy are the owner's: ask before changing one.

The milestone that touches a topic writes its page, and takes the row out in the same change.

## Topics without a page

An ADR that holds several topics is in several rows.

| Topic | ADRs that rule meanwhile |
|---|---|
| What Yuna is, its two modes, its repositories, the order of its stages ([`plan/`](../plan/README.md) comes first) | [0001](0001-what-yuna-is.md), [0002](0002-the-headless-mode-first.md), [0104](0104-stage-1s-exit-opium-in-aeriths-place-and-its-exceptions-written.md), [0115](0115-priorities-uwui-first-the-owners-activity-measures-that-check-their-load.md), [0139](0139-stage-2-in-three-gated-parts-2as-path-revised.md), [0212](0212-one-repository-for-yuna-a-part-for-each-role-a-repository-for-what-lives-without-it.md) |
| What Yuna does and what the shell does; the comfort and the uses it serves | [0061](0061-yunas-uses.md), [0062](0062-the-compositors-comfort-and-look.md), [0064](0064-what-the-best-desktops-taught-yuna.md), [0107](0107-what-yuna-does-itself-and-what-it-leaves-to-the-shell.md) |
| The lock | [0108](0108-the-lock-begun-by-yuna-a-dead-or-frozen-locker-relieved.md), [0199](0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md) |
| Decorations and what a window may ask of the window manager | [0024](0024-no-title-bars.md), [0168](0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md), [0173](0173-the-window-managers-capabilities-fullscreen-and-maximise-not-yet-minimise.md) |
| The core: its requirements, its crates, its tasks, its events and commands (M2.23 writes its page) | [0082](0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md), [0146](0146-the-compositors-interface-yuna-types-and-yuna-ipcs-commands.md), [0151](0151-the-crate-map-checked-by-rustc-and-a-script-yuna-transitional.md), [0152](0152-the-table-of-tasks-one-spawner-the-x11-manager-inline-at-m2-17.md), [0153](0153-one-event-stream-marks-at-the-change-mcps-log-per-seat-the-bound.md), [0157](0157-yuna-types-takes-the-logical-geometry-and-a-windows-shell.md), [0159](0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md), [0177](0177-a-seats-init-answered-on-the-state-thread-until-m2-17.md), [0185](0185-the-dispatch-answers-what-a-command-made.md), [0187](0187-coordinate-spaces-a-windows-corner-snapped-once-the-scale-in-120ths.md), [0228](0228-yunas-maps-keyed-by-its-own-ids-hashed-by-rustc-hash.md) |
| The queue of commits, the surfaces' store, transactions (M2.16) | [0159](0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md), [0161](0161-the-queue-of-commits-wayland-1-26s-content-update-graph.md), [0162](0162-yuna-surfaces-stores-the-cores-record-the-modules-keep-their-copies.md), [0163](0163-constraints-tokens-the-core-gives-the-transactions-time-the-crates.md), [0164](0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md), [0165](0165-transactions-across-windows-one-in-flight-200-ms-a-late-member-left-out.md), [0166](0166-yuna-surfaces-interface-effects-in-the-callers-buffer-three-classes-of-constraints.md), [0167](0167-the-content-update-graph-where-the-text-is-silent-drops-and-merges.md), [0211](0211-a-commit-waits-in-its-queue-until-its-buffer-is-drawn.md) |
| The layouts and their model | [0018](0018-workspaces.md), [0110](0110-the-layouts-and-their-behaviours.md), [0111](0111-the-layout-models-shape-plain-ids-a-branch-per-seat-asked-and-committed-sizes.md), [0141](0141-a-dwindle-window-that-does-not-fit-floats.md), [0160](0160-the-layouts-maps-hashed-by-rustc-hash.md), [0168](0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md), [0169](0169-floating-an-agents-seat-whose-windows-float-at-their-own-size.md), [0215](0215-a-floating-x11-window-opens-where-it-asks-and-stays-above-if-it-asks.md) |
| Motion, animations and effects | [0052](0052-motion-in-a-pure-crate.md), [0053](0053-springs-in-closed-form-keeping-their-velocity.md), [0109](0109-animations-and-effects-what-moves-reduced-motion-and-games.md), [0127](0127-motions-budget-no-frame-lost-to-motion.md), [0144](0144-motions-budget-its-clients-draw-on-the-gpu.md) |
| Frames, presentation times, the clock, VRR | [0014](0014-vrr-without-flicker.md), [0076](0076-input-to-present-read-by-mode.md), [0118](0118-frames-presentation-times-and-the-clock.md), [0119](0119-emulated-vrr-as-amdgpu-and-the-owners-monitor-do.md), [0155](0155-a-frames-identity-an-opaque-id-numbered-rings-and-a-frames-tool.md), [0172](0172-hidden-windows-get-no-frame-callbacks-hidden-games-keep-their-pace.md), [0226](0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md), [0237](0237-on-the-processor-a-frames-end-is-seen-by-the-task-that-waits-for-it.md) |
| Rest, and what wakes Yuna | [0096](0096-a-rest-auditor-naming-what-wakes-yuna-or-makes-it-draw.md) |
| The scene and its snapshots | [0133](0133-yunas-scene-retained-its-damage-found-at-each-latch.md), [0188](0188-the-scenes-contract-recycled-lists-two-releases-refusal-and-its-bounds.md), [0189](0189-the-latch-measured-ordered-groups-counts-at-each-push-timed-on-the-owners-go.md), [0193](0193-the-scene-as-built-a-groups-box-clips-ordered-groups-draw-by-place-lists-name-their-scene.md), [0194](0194-the-latchs-counts-the-whole-case-in-instructions-the-latch-alone-in-allocations.md), [0198](0198-snapshots-and-previews-previews-live-snapshots-bounded-in-screens.md), [0199](0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md), [0202](0202-snapshots-and-previews-as-built-a-frozen-copy-walked-as-its-window-yunas-own-bounds.md), [0205](0205-the-scene-fed-from-each-frame-and-checked-against-smithays.md), [0217](0217-a-group-faded-or-rounded-one-picture-an-image-only-where-its-layers-overlap.md), [0236](0236-the-scene-checked-in-the-tests-without-gles-by-places-and-by-a-copy-of-each-content.md) |
| The Vulkan renderer, uwui hosted | [0106](0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md), [0203](0203-the-vulkan-binding-ash.md), [0204](0204-the-shaders-in-glsl-compiled-by-glslang.md), [0206](0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md), [0208](0208-vulkan-in-yuna-behind-a-switch-one-copy-a-surface-the-loop-waiting-for-each-frame.md), [0217](0217-a-group-faded-or-rounded-one-picture-an-image-only-where-its-layers-overlap.md), [0226](0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md), [0230](0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md), [0233](0233-vulkan-draws-alone-from-m2-9-and-the-processor-tiers-budget.md), [0235](0235-on-the-processor-opaque-pixels-shown-as-they-are-are-copied-not-drawn.md) |
| Clients' buffers | [0083](0083-a-windows-last-wl-shm-buffer-kept-until-its-next.md), [0137](0137-planes-yunas-own-allocator-scanout-and-the-cursor-plane-at-2b.md), [0210](0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md) |
| Colour, HDR and the panel | [0047](0047-color-management-v1-kwins-list.md), [0128](0128-hdr-virtual-outputs-and-when-colour-is-chosen.md), [0186](0186-yuna-colour-made-at-m2-7a-descriptions-and-the-final-steps-shape.md), [0213](0213-colours-joined-as-applications-author-them-computed-in-light-the-panel-once-at-the-end.md), [0214](0214-yuna-never-alters-the-picture-to-protect-a-panel.md) |
| Machines and GPUs, priority against a game | [0135](0135-priority-against-a-game-amds-master-override-turned-on-at-2b-on-a-measure.md), [0200](0200-the-high-tier-moves-to-a-ryzen-7-7800x3d-and-an-rx-9070-xt.md), [0201](0201-the-gpu-that-gpu-draws-on-the-one-named-else-the-primary.md), [0207](0207-intel-and-nvidia-supported-by-design-said-unverified-until-they-run.md) |
| Outputs and the headless backend (M2.22) | [0090](0090-an-outputs-mode-and-scale-changed-whole-through-mcp.md), [0123](0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md), [0187](0187-coordinate-spaces-a-windows-corner-snapped-once-the-scale-in-120ths.md) |
| Captures, and what they hide (M2.10) | [0121](0121-captures-what-is-seen-at-the-logical-size.md), [0199](0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md), [0216](0216-a-window-never-captured-is-hidden-from-what-asks-yuna.md), [0218](0218-a-captured-window-shows-neither-its-fade-nor-its-rounded-corners.md) |
| Seats and input (M2.12d to M2.12f) | [0117](0117-an-agents-seat-through-mcp-tools-input-keyboard-text-and-closing.md), [0136](0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md), [0138](0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md), [0147](0147-a-seat-connects-256-clients-at-most.md), [0223](0223-the-seats-rules-a-pure-crate-and-one-input-chain.md), [0224](0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md), [0234](0234-one-seat-per-yuna-as-built.md) |
| Selections, the clipboard, drags | [0091](0091-the-clipboard-between-x11-and-wayland-who-reads-and-its-bounds.md), [0101](0101-an-agents-clipboard-through-mcp.md), [0102](0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md), [0132](0132-an-agents-clipboard-data-with-control-characters-in-base64.md), [0219](0219-who-sets-a-selection-the-keyboard-or-a-later-action.md), [0220](0220-sensitive-protocols-hidden-from-sandboxed-programs-data-control-on-every-seat.md), [0221](0221-between-x11-and-wayland-text-in-its-encoding-a-clear-for-both-a-refusal-told-atoms-bounded.md), [0232](0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md) |
| XWayland and its window manager (M2.17) | [0066](0066-yunas-own-x11-window-manager-on-x11rb.md), [0067](0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md), [0091](0091-the-clipboard-between-x11-and-wayland-who-reads-and-its-bounds.md), [0102](0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md), [0124](0124-x11-windows-across-outputs-of-different-scales.md), [0215](0215-a-floating-x11-window-opens-where-it-asks-and-stays-above-if-it-asks.md), [0221](0221-between-x11-and-wayland-text-in-its-encoding-a-clear-for-both-a-refusal-told-atoms-bounded.md) |
| The MCP server's older tools, its front and its bounds | [0092](0092-a-programs-protocol-trace-its-errors-and-its-log-through-mcp.md), [0093](0093-a-call-that-waits-for-the-seats-events.md), [0117](0117-an-agents-seat-through-mcp-tools-input-keyboard-text-and-closing.md), [0120](0120-the-mcp-server-a-private-yuna-on-stdio.md), [0158](0158-the-frames-tools-contract-numbers-per-output-a-page-bounded-in-records-no-wait.md), [0178](0178-a-tools-result-given-once-in-content.md), [0179](0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md), [0222](0222-yuna-mcp-a-small-front-that-starts-a-yuna-for-each-seat.md), [0227](0227-the-front-as-built-its-bounds-its-children-and-the-programs-logs.md), [0232](0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md) |
| An agent's programs: their home, their namespaces, their init | [0105](0105-an-agents-programs-on-a-throwaway-home.md), [0174](0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md), [0175](0175-yuna-process-and-its-second-executable-yuna-init.md), [0176](0176-a-gone-yunas-folders-swept-whole-a-seats-nested-namespaces-its-own.md), [0177](0177-a-seats-init-answered-on-the-state-thread-until-m2-17.md) |
| Accessibility | [0190](0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md), [0195](0195-accessibilitys-rectangles-units-found-from-the-window-node-none-without-its-extents.md), [0196](0196-accessibility-chromium-woken-once-at-its-embedding.md), [0197](0197-accessibilitys-waits-a-node-placed-or-never-placeable.md) |
| The IPC socket | [0170](0170-a-command-interface-for-programs-an-ipc-socket-and-yuna-msg.md), [0180](0180-the-ipcs-wire-json-lines-its-shapes-written-once-in-yuna-shared-with-mcp.md), [0181](0181-the-ipcs-contract-in-0-x-examples-checked-both-ways-a-protocol-revision.md), [0182](0182-the-ipcs-events-the-seats-log-read-by-a-cursor-the-state-first.md), [0183](0183-the-ipcs-reads-and-commands-minimise-a-floating-size-outputs.md), [0184](0184-the-ipcs-socket-one-per-seat-the-users-alone-its-bounds-mcps.md) |
| What a client or an agent may ask, what survives a failure | [0080](0080-what-survives-a-failure-and-yunas-own-panics.md), [0131](0131-bounds-on-what-a-client-or-an-agent-may-ask.md), [0136](0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md), [0147](0147-a-seat-connects-256-clients-at-most.md), [0156](0156-a-clients-pidfd-at-accept-its-life-read-by-poll.md), [0164](0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md), [0220](0220-sensitive-protocols-hidden-from-sandboxed-programs-data-control-on-every-seat.md) |
| The public contracts and their versions | [0079](0079-yunas-contracts-in-0-x-changes-announced-never-silent.md), [0181](0181-the-ipcs-contract-in-0-x-examples-checked-both-ways-a-protocol-revision.md) |
| The configuration | [0129](0129-configuration-in-kdl-its-includes-and-variants.md) |
| Smithay, the references Yuna's own code is written from (the parts it writes: [their page](../rules/independence.md)) | [0112](0112-smithay-pinned-patched-in-a-public-fork-left-at-stage-2.md), [0113](0113-our-own-code-niri-jay-and-smithay-as-references.md), [0139](0139-stage-2-in-three-gated-parts-2as-path-revised.md) |
| The toolchain, the crates, the updates and the field watch | [0103](0103-crates-updates-wait-three-days.md), [0125](0125-the-rust-toolchain-an-exact-stable-version-a-nightly-for-fuzzing.md), [0140](0140-rust-1-100s-features-what-yuna-takes.md), [0171](0171-the-field-watched-every-six-weeks-the-updates-with-it.md) |
| The licence and outside contributions | [0085](0085-outside-contributions-issues-now-pull-requests-from-0-1.md), [0114](0114-gpl-3-0-or-later-public-the-logo-apart.md) |
| The owner's other projects, the Nix package | [0126](0126-yuna-and-the-owners-other-projects.md) |
| The budgets, and the rivals measured | [0030](0030-a-frames-gpu-time-from-the-kernel.md), [0072](0072-budgets-set-against-the-peers-the-same-day.md), [0075](0075-the-rivals-measured-headless-now-on-a-real-display-at-stage-2s-exit.md), [0076](0076-input-to-present-read-by-mode.md), [0100](0100-the-budgets-of-yuna-mcp-at-their-conditions.md), [0127](0127-motions-budget-no-frame-lost-to-motion.md), [0144](0144-motions-budget-its-clients-draw-on-the-gpu.md), [0209](0209-the-budgets-of-a-frame-and-memory-on-the-new-high-tier-a-game-measured-with-the-gpu-kept-awake.md), [0233](0233-vulkan-draws-alone-from-m2-9-and-the-processor-tiers-budget.md) |
| The parity script's figures: what is counted, and how | [0142](0142-parity-a-pinned-baseline-figures-in-classes-three-verdicts.md), [0143](0143-allocations-a-frame-counted-by-dhat.md), [0148](0148-parity-builds-each-side-in-one-codegen-unit.md), [0189](0189-the-latch-measured-ordered-groups-counts-at-each-push-timed-on-the-owners-go.md), [0194](0194-the-latchs-counts-the-whole-case-in-instructions-the-latch-alone-in-allocations.md) |
| WLCS's module, its version and its patch | [0149](0149-wlcs-nixpkgs-1-8-1-a-shim-on-the-interface-every-tests-outcome-expected.md), [0229](0229-wlcs-its-main-branch-pinned-its-windows-patched-to-wait-for-their-first-configure.md) |
| Real applications in the tests: which, and what each proves | [0122](0122-real-applications-in-ci-and-rest-checked-on-the-program.md), [0192](0192-accessibilitys-real-programs-gtk-3-in-the-shell-chromium-and-egui-in-a-job-of-their-own.md) |

[ADR-0122](0122-real-applications-in-ci-and-rest-checked-on-the-program.md), [ADR-0149](0149-wlcs-nixpkgs-1-8-1-a-shim-on-the-interface-every-tests-outcome-expected.md) and [ADR-0192](0192-accessibilitys-real-programs-gtk-3-in-the-shell-chromium-and-egui-in-a-job-of-their-own.md) rule what those rows say, no more: what they decided of the checks and of
CI, and [ADR-0151](0151-the-crate-map-checked-by-rustc-and-a-script-yuna-transitional.md) of the crate map's check, is on [the checks' page](../rules/checks.md) and [CI's](../rules/ci.md).

## Index

A *Status* names the later ADRs that changed it: *superseded* whole, *in part* on the topic that it gives between
parentheses, or *amended*, an older word for the same. Those from ADR-0106 to ADR-0131 each gather a chain of older
ones, and state their topic whole.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-what-yuna-is.md) | What Yuna is: one compositor, two modes | Accepted |
| [0002](0002-the-headless-mode-first.md) | The headless mode first, then the desktop | Accepted |
| [0003](0003-a-parallel-project-uwui-first.md) | A parallel project, uwui first on any conflict | Superseded by 0115; amended by 0060 |
| [0004](0004-the-compositor-alone-under-a-shell.md) | The compositor alone, a shell on top | Superseded by 0107; amended by 0057 and 0063 |
| [0005](0005-the-layouts.md) | The layouts: scrolling columns, dwindle, floating, special workspaces | Superseded by 0110, and 0111; amended by 0062 |
| [0006](0006-machines-and-gpus.md) | Machines and GPUs | Superseded by 0200 |
| [0007](0007-surviving-a-crash.md) | Surviving a crash | Superseded by 0080; amended by 0058 and 0061 |
| [0008](0008-configuration-in-kdl.md) | Configuration in KDL | Superseded by 0129 |
| [0009](0009-gpl-private-until-ready.md) | GPL-3.0-or-later, private until ready; the logo apart | Superseded by 0114; amended by 0036 |
| [0010](0010-animations-and-effects.md) | Animations and effects | Superseded by 0109; amended by 0058, 0061 and 0062 |
| [0011](0011-built-on-smithay.md) | Built on Smithay, its patches kept in Yuna | Superseded by 0112; amended by 0022 and 0039 |
| [0012](0012-opengl-first.md) | OpenGL first, the pipeline independent of the renderer | Superseded by 0106; amended by 0041 and 0063 |
| [0013](0013-our-own-code-niri-and-jay-as-references.md) | Our own code; niri and jay as references | Superseded by 0113; amended by 0039 |
| [0014](0014-vrr-without-flicker.md) | VRR without flicker | Accepted |
| [0015](0015-agents-workspaces.md) | Agents' workspaces | Superseded by 0116; amended by 0060 |
| [0016](0016-the-rust-toolchain.md) | The Rust toolchain: an exact stable version, in one file | Superseded by 0125; amended by 0058 |
| [0017](0017-smithays-revision.md) | Smithay's revision: upstream, pinned, first at master of 2026-11-11 | Superseded by 0112; amended by 0021 |
| [0018](0018-workspaces.md) | Workspaces: named, with dynamic ones as an option | Accepted |
| [0019](0019-the-layouts-behaviours.md) | The layouts' behaviours: niri and Hyprland as references | Superseded by 0110; amended by 0064 |
| [0020](0020-the-layout-models-shape.md) | The layout model's shape | Superseded by 0111; amended by 0052 |
| [0021](0021-smithays-fork.md) | Smithay's fork: a private repository, generic patches | Superseded by 0112; amends 0017; amended by 0036, 0042 and 0045 |
| [0022](0022-the-headless-backend-in-yuna.md) | The headless backend: Yuna's own code, drawn on llvmpipe by default | Superseded by 0123; amends 0011; amended by 0029 |
| [0023](0023-frames-presentation-and-the-clock.md) | Frames, presentation times and the clock | Superseded by 0118; amended by 0031, 0046, 0054 and 0058 |
| [0024](0024-no-title-bars.md) | No title bars: decorations on the server's side | Accepted |
| [0025](0025-applications-in-ci.md) | Real applications in CI, and rest checked on the program | Superseded by 0122; amended by 0029, 0050 and 0104 |
| [0026](0026-real-clients-in-the-layout.md) | Real clients in the layout model | Superseded by 0110, and 0111 |
| [0027](0027-smithay-without-overflow-checks.md) | Smithay built without overflow checks in debug builds | Superseded by 0042 |
| [0028](0028-bounds-on-what-one-client-may-ask.md) | Bounds on what one client may ask | Superseded by 0131 |
| [0029](0029-the-rest-of-animated-applications.md) | The rest of animated applications, and the buffers CI's applications use | Superseded by 0122, and 0123; amends 0022 and 0025; amended by 0043 |
| [0030](0030-a-frames-gpu-time-from-the-kernel.md) | A frame's GPU time read from the kernel, the renderer's timers for effects | Accepted |
| [0031](0031-frames-drawn-ahead-of-their-boundary.md) | Frames drawn ahead of their boundary | Superseded by 0118; amends 0023; amended by 0046 |
| [0032](0032-input-to-present-read-by-mode.md) | Input to present, read by mode | Superseded by 0076 |
| [0033](0033-the-mcp-server.md) | The MCP server: a private Yuna on stdio, its own MCP layer | Superseded by 0120; amended by 0049, 0054 and 0055 |
| [0034](0034-captures.md) | Captures: PNG at the logical size | Superseded by 0121 |
| [0035](0035-agents-seats.md) | Agents' seats in one Yuna | Superseded by 0078; amended by 0042 |
| [0036](0036-yuna-is-public.md) | Yuna is public | Superseded by 0112, and 0114; amends 0009 and 0021 |
| [0037](0037-seats-tools-input-and-closing.md) | An agent's seat through MCP: its tools, its input, its keyboard, its closing | Superseded by 0095; amended by 0043 |
| [0038](0038-captures-coordinates-windows-and-wayland.md) | Captures: from a pixel to a click, a window's capture, and who captures through Wayland | Superseded by 0121; amended by 0054 |
| [0039](0039-leaving-smithay-step-by-step.md) | Leaving Smithay step by step | Superseded by 0112, and 0113; superseded in part by 0081; amends 0011 and 0013 |
| [0040](0040-the-wire-protocol-stays-wayland-rs.md) | The wire protocol stays wayland-rs's | Accepted |
| [0041](0041-vulkan-decided-on-a-measure.md) | Vulkan decided on a measure | Superseded by 0063; amends 0012 |
| [0042](0042-main-on-smithays-fork.md) | Main on Smithay's fork: seats and outputs filtered per client | Superseded by 0112; supersedes 0027; amends 0021 and 0035; amended by 0045 |
| [0043](0043-text-input-and-the-rest-of-slimeengines-examples.md) | Text input on an agent's seat, and the rest of SlimeEngine's examples | Superseded by 0117, and 0122; superseded in part by 0095; amends 0029 and 0037 |
| [0044](0044-xwayland-across-outputs-of-different-scales.md) | XWayland across outputs of different scales | Superseded by 0124 |
| [0045](0045-the-fork-over-https-a-branch-per-base.md) | The fork over HTTPS, a branch per base | Superseded by 0112; amends 0021 and 0042 |
| [0046](0046-emulated-vrr-amdgpus-rule-checked-on-the-monitor.md) | Emulated VRR: amdgpu's rule, checked against the owner's monitor | Superseded by 0119; amends 0023 and 0031; amended by 0051 and 0058 |
| [0047](0047-color-management-v1-kwins-list.md) | `color-management-v1`: Yuna's own handler, KWin's list | Accepted |
| [0048](0048-hdr-virtual-outputs-pq-announced-drawn-at-stage-5.md) | HDR virtual outputs: PQ announced, drawn at Stage 5 | Superseded by 0128 |
| [0049](0049-vrr-and-hdr-outputs-through-mcp.md) | VRR and HDR outputs through MCP, and surfaces' colours read | Superseded by 0120; amends 0033 |
| [0050](0050-mpv-in-the-applications-tests.md) | mpv in the applications' tests | Superseded by 0122; amends 0025 |
| [0051](0051-emulated-vrr-as-the-monitors-traces-showed.md) | Emulated VRR, as the monitor's traces showed | Superseded by 0119; amends 0046; amended by 0054 |
| [0052](0052-motion-in-a-pure-crate.md) | Motion in a pure crate, the layout's jumps turned into offsets | Accepted; superseded in part by 0111; amends 0020 |
| [0053](0053-springs-in-closed-form-keeping-their-velocity.md) | Springs in closed form, keeping their velocity; curves | Accepted |
| [0054](0054-motion-sampled-at-presentation-drawn-apart-from-told.md) | Motion sampled at its presentation; what is drawn apart from what a client is told | Superseded by 0118, and 0119, 0120 and 0121; amends 0023, 0033, 0038 and 0051 |
| [0055](0055-what-moves-first-and-animations-off-headless.md) | What moves first, and animations off headless | Superseded by 0109; amends 0033; amended by 0059 |
| [0056](0056-motions-budget-judged-on-the-gpu-against-a-still-baseline.md) | Motion's budget judged on the GPU, against a still baseline | Superseded by 0127 |
| [0057](0057-what-yuna-does-and-what-the-shell-does.md) | What Yuna does itself, and what it leaves to the shell | Superseded by 0107, and 0108 and 0129; amends 0004; amended by 0063 and 0064 |
| [0058](0058-what-yuna-takes-from-the-owners-other-projects.md) | What Yuna takes from the owner's other projects | Superseded by 0109, and 0116, 0118, 0125 and 0126; superseded in part by 0080; amends 0007, 0010, 0016, 0023 and 0046; amended by 0061 |
| [0059](0059-reduced-motion-nothing-slides-fades-stay.md) | Reduced motion: nothing slides, fades stay | Superseded by 0109; amends 0055 |
| [0060](0060-development-first-agents-in-their-own-yuna.md) | Development first: agents never hold back for a game, each in its own Yuna | Superseded by 0115, and 0116; amends 0003 and 0015 |
| [0061](0061-yunas-uses.md) | Yuna's uses: creation, capture, games, HDR per display, development | Accepted; superseded in part by 0109, 0110 and 0216; amends 0007, 0010 and 0058 |
| [0062](0062-the-compositors-comfort-and-look.md) | The compositor's comfort and look | Accepted; superseded in part by 0109, 0110, 0121 and 0130; amends 0005 and 0010 |
| [0063](0063-vulkan-alone-and-uwui-for-what-yuna-draws.md) | Vulkan alone, and uwui for what Yuna draws and for Hollow | Superseded by 0073; supersedes 0041; amends 0004, 0012 and 0057 |
| [0064](0064-what-the-best-desktops-taught-yuna.md) | What the best desktops taught Yuna | Accepted; superseded in part by 0107, 0108, 0110, 0129 and 0168; amends 0019 and 0057; amended by 0065 |
| [0065](0065-what-hollow-asks-of-yuna.md) | What Hollow asks of Yuna: a sharing event, a greeter mode, a locker's relief | Superseded by 0107; superseded in part by 0086; amends 0064 |
| [0066](0066-yunas-own-x11-window-manager-on-x11rb.md) | Yuna's own X11 window manager, on x11rb | Accepted |
| [0067](0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md) | One XWayland per seat, on demand, behind a cookie | Accepted |
| [0068](0068-x11-windows-drawn-by-yuna-through-an-area-filter.md) | X11 windows drawn by Yuna through an area filter, at a scale fixed for an XWayland's life | Superseded by 0124 |
| [0069](0069-fullscreen-x11-games-gamescope-and-xwaylands-emulated-modes-kept.md) | Fullscreen X11 games: gamescope, and Xwayland's emulated modes kept | Superseded by 0124 |
| [0070](0070-bounds-on-what-one-x11-client-may-ask.md) | Bounds on what one X11 client may ask | Superseded by 0131 |
| [0071](0071-the-rivals-measured-headless-by-agents-and-on-a-real-display-by-the-owner.md) | The rivals measured: costs headless by agents, frames, latency and watts on a real display by the owner | Superseded by 0075 |
| [0072](0072-budgets-set-against-the-peers-the-same-day.md) | Budgets set against the peers, the same day | Accepted |
| [0073](0073-vulkan-alone-uwui-for-what-yuna-draws-and-a-prototype-of-what-no-rival-measures.md) | Vulkan alone, uwui for what Yuna draws, and a prototype of what no rival measures | Superseded by 0106; supersedes 0063; superseded in part by 0080 and 0084 |
| [0074](0074-the-requirements-of-stage-2s-core.md) | The requirements of Stage 2's core | Superseded by 0082 |
| [0075](0075-the-rivals-measured-headless-now-on-a-real-display-at-stage-2s-exit.md) | The rivals measured: costs headless by agents now, frames, latency and watts on a real display at Stage 2's exit | Accepted; supersedes 0071 |
| [0076](0076-input-to-present-read-by-mode.md) | Input to present, read by mode | Accepted; supersedes 0032 |
| [0077](0077-the-budgets-of-a-frame-memory-and-rest-set-from-the-rivals.md) | The budgets of a frame, memory and rest, set from the rivals | Superseded by 0209; superseded in part by 0083 and 0127 |
| [0078](0078-agents-seats-in-one-yuna-frozen-until-stage-2s-core.md) | Agents' seats in one Yuna, frozen until Stage 2's core | Superseded by 0116; supersedes 0035 |
| [0079](0079-yunas-contracts-in-0-x-changes-announced-never-silent.md) | Yuna's contracts in 0.x: changes announced, never silent | Accepted |
| [0080](0080-what-survives-a-failure-and-yunas-own-panics.md) | What survives a failure, and Yuna's own panics | Accepted; supersedes 0007; supersedes in part 0058 and 0073 |
| [0081](0081-stage-2-in-three-gated-parts-and-the-path-off-smithay.md) | Stage 2 in three gated parts, and the path off Smithay | Superseded by 0139; supersedes in part 0039 |
| [0082](0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) | The requirements of Stage 2's core, its bets made rules or deferred | Accepted; supersedes 0074; superseded in part by 0135, 0137, 0145, 0151, 0153, 0159 and 0198 |
| [0083](0083-a-windows-last-wl-shm-buffer-kept-until-its-next.md) | A window's last `wl_shm` buffer kept until its next | Accepted; supersedes in part 0077 |
| [0084](0084-uwui-hosted-on-its-own-task-commands-and-images.md) | uwui hosted on its own task, commands and images | Superseded by 0106; supersedes in part 0073 |
| [0085](0085-outside-contributions-issues-now-pull-requests-from-0-1.md) | Outside contributions: issues now, pull requests from 0.1 | Accepted |
| [0086](0086-the-lock-begun-by-yuna-relieved-by-the-locker-and-loginds-unlock.md) | The lock begun by Yuna, relieved by the locker, and logind's `Unlock` | Superseded by 0108; supersedes in part 0065 |
| [0087](0087-a-locker-that-stops-answering-counts-as-dead.md) | A locker that stops answering counts as dead | Superseded by 0088 |
| [0088](0088-a-locker-that-stops-answering-counts-as-dead-its-answer-from-the-thread-that-draws-it.md) | A locker that stops answering counts as dead, its answer from the thread that draws it | Superseded by 0108; supersedes 0087 |
| [0089](0089-yuna-for-the-owners-other-projects.md) | Yuna for the owner's other projects: an agent's seat, wlr-screencopy, its own Mesa | Superseded by 0116, and 0121 and 0126 |
| [0090](0090-an-outputs-mode-and-scale-changed-whole-through-mcp.md) | An output's mode and scale changed whole, through MCP | Accepted |
| [0091](0091-the-clipboard-between-x11-and-wayland-who-reads-and-its-bounds.md) | The clipboard between X11 and Wayland: who reads it, and its bounds | Accepted |
| [0092](0092-a-programs-protocol-trace-its-errors-and-its-log-through-mcp.md) | A program's protocol trace, its errors and its log through MCP | Accepted |
| [0093](0093-a-call-that-waits-for-the-seats-events.md) | A call that waits for the seat's events, and programs made stuck or slow | Accepted; superseded in part by 0153, 0174 and 0176 |
| [0094](0094-the-accessibility-tree-yuna-as-the-registry-of-each-seats-bus.md) | The accessibility tree: Yuna as the registry of each seat's bus | Superseded by 0190 |
| [0095](0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md) | An agent's seat through MCP: its tools, its input, its keyboard and layouts, its closing | Superseded by 0117; supersedes 0037; supersedes in part 0043 |
| [0096](0096-a-rest-auditor-naming-what-wakes-yuna-or-makes-it-draw.md) | A rest auditor naming what wakes Yuna or makes it draw | Accepted |
| [0097](0097-the-budgets-of-yuna-mcp.md) | The budgets of `yuna mcp` | Superseded by 0100 |
| [0098](0098-on-llvmpipe-dmabufs-offered-for-no-device-and-checked-as-llvmpipe-maps-them.md) | On llvmpipe, dmabufs offered for no device and checked as llvmpipe maps them | Superseded by 0123 |
| [0099](0099-a-workspace-switch-keeps-each-workspace-on-its-row.md) | A workspace switch keeps each workspace on its row | Superseded by 0109 |
| [0100](0100-the-budgets-of-yuna-mcp-at-their-conditions.md) | The budgets of `yuna mcp`, at their conditions | Accepted; supersedes 0097 |
| [0101](0101-an-agents-clipboard-through-mcp.md) | An agent's clipboard through MCP | Accepted; superseded in part by 0132 and 0221 |
| [0102](0102-drag-and-drop-between-x11-and-wayland-a-drag-session-beside-smithays-grabs.md) | Drag and drop between X11 and Wayland: a drag session beside Smithay's grabs | Accepted |
| [0103](0103-crates-updates-wait-three-days.md) | Crates' updates wait three days | Accepted |
| [0104](0104-stage-1s-exit-opium-in-aeriths-place-and-its-exceptions-written.md) | Stage 1's exit: Opium in Aerith's place, and its exceptions written | Accepted; superseded in part by 0122; amends 0025 |
| [0105](0105-an-agents-programs-on-a-throwaway-home.md) | An agent's programs on a throwaway home | Accepted |
| [0106](0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md) | Vulkan alone, and uwui hosted for what Yuna draws | Accepted; supersedes 0012, 0073 and 0084; superseded in part by 0230 |
| [0107](0107-what-yuna-does-itself-and-what-it-leaves-to-the-shell.md) | What Yuna does itself, and what it leaves to the shell | Accepted; supersedes 0004, 0057 and 0065; supersedes in part 0064 |
| [0108](0108-the-lock-begun-by-yuna-a-dead-or-frozen-locker-relieved.md) | The lock: begun by Yuna, a dead or frozen locker relieved, logind's `Unlock` | Accepted; supersedes 0057, 0086 and 0088; supersedes in part 0064 |
| [0109](0109-animations-and-effects-what-moves-reduced-motion-and-games.md) | Animations and effects: what moves, reduced motion, games and headless | Accepted; supersedes 0010, 0055, 0058, 0059 and 0099; supersedes in part 0061 and 0062 |
| [0110](0110-the-layouts-and-their-behaviours.md) | The layouts and their behaviours: niri and Hyprland as references, games first | Accepted; supersedes 0005, 0019 and 0026; supersedes in part 0061, 0062 and 0064; superseded in part by 0215 |
| [0111](0111-the-layout-models-shape-plain-ids-a-branch-per-seat-asked-and-committed-sizes.md) | The layout model's shape: plain ids, a branch per seat, sizes asked and committed | Accepted; supersedes 0005, 0020 and 0026; supersedes in part 0052 |
| [0112](0112-smithay-pinned-patched-in-a-public-fork-left-at-stage-2.md) | Smithay: pinned, patched in Yuna's public fork, left at Stage 2 | Accepted; supersedes 0011, 0017, 0021, 0036, 0039, 0042 and 0045; superseded in part by 0139 |
| [0113](0113-our-own-code-niri-jay-and-smithay-as-references.md) | Our own code; niri, jay and Smithay as references | Accepted; supersedes 0013 and 0039 |
| [0114](0114-gpl-3-0-or-later-public-the-logo-apart.md) | GPL-3.0-or-later, public; the logo apart | Accepted; supersedes 0009 and 0036 |
| [0115](0115-priorities-uwui-first-the-owners-activity-measures-that-check-their-load.md) | Priorities: uwui first, the owner's activity, measures that check their load | Accepted; supersedes 0003 and 0060 |
| [0116](0116-agents-seats-each-agent-in-its-own-yuna.md) | Agents' seats: each agent in its own Yuna, apart from the owner's seat | Superseded by 0138; supersedes 0015, 0058, 0060, 0078 and 0089 |
| [0117](0117-an-agents-seat-through-mcp-tools-input-keyboard-text-and-closing.md) | An agent's seat through MCP: its tools, input, keyboard, text and closing | Accepted; supersedes 0043 and 0095; superseded in part by 0174 and 0222 |
| [0118](0118-frames-presentation-times-and-the-clock.md) | Frames, presentation times and the clock | Accepted; supersedes 0023, 0031, 0054 and 0058; superseded in part by 0172 and 0226 |
| [0119](0119-emulated-vrr-as-amdgpu-and-the-owners-monitor-do.md) | Emulated VRR, as amdgpu and the owner's monitor do | Accepted; supersedes 0046, 0051 and 0054 |
| [0120](0120-the-mcp-server-a-private-yuna-on-stdio.md) | The MCP server: a private Yuna on stdio, its own MCP layer | Accepted; supersedes 0033, 0049 and 0054; superseded in part by 0222 |
| [0121](0121-captures-what-is-seen-at-the-logical-size.md) | Captures: what is seen, at the logical size, for agents and clients | Accepted; supersedes 0034, 0038, 0054 and 0089; supersedes in part 0062 |
| [0122](0122-real-applications-in-ci-and-rest-checked-on-the-program.md) | Real applications in CI, and rest checked on the program | Accepted; supersedes 0025, 0029, 0043 and 0050; supersedes in part 0104 |
| [0123](0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md) | The headless backend: virtual outputs, llvmpipe by default, the dmabufs it can read | Accepted; supersedes 0022, 0029 and 0098; superseded in part by 0233 |
| [0124](0124-x11-windows-across-outputs-of-different-scales.md) | X11 windows across outputs of different scales | Accepted; supersedes 0044, 0068 and 0069 |
| [0125](0125-the-rust-toolchain-an-exact-stable-version-a-nightly-for-fuzzing.md) | The Rust toolchain: an exact stable version, a pinned nightly for fuzzing alone | Accepted; supersedes 0016 and 0058; superseded in part by 0171 |
| [0126](0126-yuna-and-the-owners-other-projects.md) | Yuna and the owner's other projects: their test compositor, its package, shared practices | Accepted; supersedes 0058 and 0089 |
| [0127](0127-motions-budget-no-frame-lost-to-motion.md) | Motion's budget: no frame lost to motion, judged against a still baseline | Accepted; supersedes 0056; supersedes in part 0077; superseded in part by 0144 |
| [0128](0128-hdr-virtual-outputs-and-when-colour-is-chosen.md) | HDR virtual outputs, and when Yuna's colour pipeline is chosen | Accepted; supersedes 0048; superseded in part by 0134 |
| [0129](0129-configuration-in-kdl-its-includes-and-variants.md) | Configuration in KDL, its includes and variants | Accepted; supersedes 0008 and 0057; supersedes in part 0064 |
| [0130](0130-oled-care-chosen-at-stage-5s-design.md) | OLED care chosen at Stage 5's design, from a survey | Superseded by 0214; supersedes in part 0062 |
| [0131](0131-bounds-on-what-a-client-or-an-agent-may-ask.md) | Bounds on what a client or an agent may ask | Accepted; supersedes 0028 and 0070; superseded in part by 0164 and 0183 |
| [0132](0132-an-agents-clipboard-data-with-control-characters-in-base64.md) | An agent's clipboard: data with control characters in base64 | Accepted; supersedes in part 0101 |
| [0133](0133-yunas-scene-retained-its-damage-found-at-each-latch.md) | Yuna's scene: retained, changed by batches, its damage found at each latch | Accepted; superseded in part by 0198 |
| [0134](0134-blending-gamma-2-2-everywhere-its-precision-set-by-the-content.md) | Blending: gamma 2.2 everywhere, its precision set by the content | Superseded by 0213; supersedes in part 0128 |
| [0135](0135-priority-against-a-game-amds-master-override-turned-on-at-2b-on-a-measure.md) | Priority against a game: the mechanism now, turned on at Stage 2b on a measure | Accepted; supersedes in part 0082 |
| [0136](0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md) | A client that stops reading: 1 MiB of buffer, its pointer motion merged, never ended by motion | Accepted; superseded in part by 0223 |
| [0137](0137-planes-yunas-own-allocator-scanout-and-the-cursor-plane-at-2b.md) | Planes: Yuna's own allocator; direct scanout and the cursor plane at Stage 2b | Accepted; supersedes in part 0082 |
| [0138](0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md) | Agents' seats: each agent in its own Yuna, one seat per Yuna from Stage 2's core | Accepted; supersedes 0116; superseded in part by 0234 |
| [0139](0139-stage-2-in-three-gated-parts-2as-path-revised.md) | Stage 2 in three gated parts; 2a's path off Smithay revised | Accepted; supersedes 0081; supersedes in part 0112; superseded in part by 0230 |
| [0140](0140-rust-1-100s-features-what-yuna-takes.md) | Rust 1.100's features: what Yuna takes | Accepted; superseded in part by 0143 |
| [0141](0141-a-dwindle-window-that-does-not-fit-floats.md) | A dwindle window that does not fit floats | Accepted |
| [0142](0142-parity-a-pinned-baseline-figures-in-classes-three-verdicts.md) | Parity: a pinned baseline, figures in classes, three verdicts | Accepted |
| [0143](0143-allocations-a-frame-counted-by-dhat.md) | Allocations a frame, counted by valgrind's DHAT | Accepted; supersedes in part 0140 |
| [0144](0144-motions-budget-its-clients-draw-on-the-gpu.md) | Motion's budget: its clients draw on the GPU | Accepted; supersedes in part 0127 |
| [0145](0145-the-crate-map-motion-on-the-layout-the-configuration-on-the-commands.md) | The crate map: motion on the layout, the configuration on the commands | Superseded by 0150; supersedes in part 0082 |
| [0146](0146-the-compositors-interface-yuna-types-and-yuna-ipcs-commands.md) | The compositor's interface: `yuna-types`, and `yuna-ipc`'s commands for a caller | Accepted; superseded in part by 0157 and 0185 |
| [0147](0147-a-seat-connects-256-clients-at-most.md) | A seat connects 256 clients at most | Accepted |
| [0148](0148-parity-builds-each-side-in-one-codegen-unit.md) | Parity builds each side in one codegen unit | Accepted |
| [0149](0149-wlcs-nixpkgs-1-8-1-a-shim-on-the-interface-every-tests-outcome-expected.md) | WLCS: nixpkgs' 1.8.1, a shim on the interface, every test's outcome expected | Accepted; superseded in part by 0225 and 0229 |
| [0150](0150-the-crate-map-yuna-wlcs-owns-wlcss-interface.md) | The crate map: `yuna-wlcs` owns WLCS's interface | Superseded by 0151; supersedes 0145 |
| [0151](0151-the-crate-map-checked-by-rustc-and-a-script-yuna-transitional.md) | The crate map, checked by rustc and a script; `yuna` transitional until M2.19 | Accepted; supersedes 0150; supersedes in part 0082; superseded in part by 0159 |
| [0152](0152-the-table-of-tasks-one-spawner-the-x11-manager-inline-at-m2-17.md) | The table of tasks: one spawner, one class, the X11 manager inline at M2.17 | Accepted |
| [0153](0153-one-event-stream-marks-at-the-change-mcps-log-per-seat-the-bound.md) | One event stream: marks where state changes, MCP's log per seat its bound | Accepted; supersedes in part 0082 and 0093 |
| [0154](0154-a-clients-pidfd-at-accept-through-so-peerpidfd.md) | A client's pidfd at accept, through `SO_PEERPIDFD` | Superseded by 0156 |
| [0155](0155-a-frames-identity-an-opaque-id-numbered-rings-and-a-frames-tool.md) | A frame's identity: an opaque id, numbered rings, and a `frames` tool | Accepted |
| [0156](0156-a-clients-pidfd-at-accept-its-life-read-by-poll.md) | A client's pidfd at accept, its life read by `poll` | Accepted; supersedes 0154 |
| [0157](0157-yuna-types-takes-the-logical-geometry-and-a-windows-shell.md) | `yuna-types` takes the logical geometry and a window's shell | Accepted; supersedes in part 0146; superseded in part by 0187 |
| [0158](0158-the-frames-tools-contract-numbers-per-output-a-page-bounded-in-records-no-wait.md) | The `frames` tool's contract: numbers per output, a page bounded in records, no wait | Accepted |
| [0159](0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md) | The boundary: each module's surface state, applied as Smithay applies it | Accepted; supersedes in part 0082 and 0151; superseded in part by 0162 and 0223 |
| [0160](0160-the-layouts-maps-hashed-by-rustc-hash.md) | The layout's maps hashed by rustc-hash | Accepted |
| [0161](0161-the-queue-of-commits-wayland-1-26s-content-update-graph.md) | The queue of commits: wayland 1.26's content-update graph | Accepted |
| [0162](0162-yuna-surfaces-stores-the-cores-record-the-modules-keep-their-copies.md) | `yuna-surfaces` stores the core's record; the modules keep their copies | Accepted; supersedes in part 0159; superseded in part by 0211 |
| [0163](0163-constraints-tokens-the-core-gives-the-transactions-time-the-crates.md) | Constraints: tokens the core gives; the transactions' time, the crate's | Accepted |
| [0164](0164-the-bounds-of-the-queue-and-the-surfaces-a-merge-at-32-inert-objects.md) | The bounds of the queue and the surfaces: a merge at 32, inert objects | Accepted; supersedes in part 0131; superseded in part by 0166 |
| [0165](0165-transactions-across-windows-one-in-flight-200-ms-a-late-member-left-out.md) | Transactions across windows: one in flight, 200 ms, a late member left out | Accepted |
| [0166](0166-yuna-surfaces-interface-effects-in-the-callers-buffer-three-classes-of-constraints.md) | `yuna-surfaces`' interface: effects in the caller's buffer, three classes of constraints | Accepted; supersedes in part 0164; superseded in part by 0167 |
| [0167](0167-the-content-update-graph-where-the-text-is-silent-drops-and-merges.md) | The content-update graph where the text is silent: drops and merges | Accepted; supersedes in part 0166 |
| [0168](0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md) | Yuna minimises: a window out of the layout, silent, back in its place | Accepted; supersedes in part 0064 |
| [0169](0169-floating-an-agents-seat-whose-windows-float-at-their-own-size.md) | `--floating`: an agent's seat whose windows float at their own size | Accepted |
| [0170](0170-a-command-interface-for-programs-an-ipc-socket-and-yuna-msg.md) | A command interface for programs: an IPC socket and `yuna msg` | Accepted |
| [0171](0171-the-field-watched-every-six-weeks-the-updates-with-it.md) | The field watched every six weeks, the updates with it | Accepted; supersedes in part 0125 |
| [0172](0172-hidden-windows-get-no-frame-callbacks-hidden-games-keep-their-pace.md) | Hidden windows get no frame callbacks; hidden games keep their pace | Accepted; supersedes in part 0118 |
| [0173](0173-the-window-managers-capabilities-fullscreen-and-maximise-not-yet-minimise.md) | The window manager's capabilities: fullscreen and maximise, not yet minimise | Accepted |
| [0174](0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md) | An agent's programs in a namespace per seat, its init `yuna-init` | Accepted; supersedes in part 0093 and 0117; superseded in part by 0176 |
| [0175](0175-yuna-process-and-its-second-executable-yuna-init.md) | `yuna-process`, and its second executable `yuna-init` | Accepted |
| [0176](0176-a-gone-yunas-folders-swept-whole-a-seats-nested-namespaces-its-own.md) | A gone Yuna's folders swept whole; a seat's nested namespaces its own | Accepted; supersedes in part 0093 and 0174 |
| [0177](0177-a-seats-init-answered-on-the-state-thread-until-m2-17.md) | A seat's init answered on the state thread, within bounds, until M2.17 | Accepted |
| [0178](0178-a-tools-result-given-once-in-content.md) | A tool's result given once, in `content` | Accepted |
| [0179](0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md) | Replies bounded in bytes, reserved at a call's start | Accepted |
| [0180](0180-the-ipcs-wire-json-lines-its-shapes-written-once-in-yuna-shared-with-mcp.md) | The IPC's wire: JSON lines, its shapes written once in `yuna`, shared with MCP | Accepted |
| [0181](0181-the-ipcs-contract-in-0-x-examples-checked-both-ways-a-protocol-revision.md) | The IPC's contract in 0.x: examples checked both ways, a protocol revision | Accepted |
| [0182](0182-the-ipcs-events-the-seats-log-read-by-a-cursor-the-state-first.md) | The IPC's events: the seat's log read by a cursor, the state first | Accepted |
| [0183](0183-the-ipcs-reads-and-commands-minimise-a-floating-size-outputs.md) | The IPC's reads and commands: minimise, a floating window's size, outputs, `yuna msg` | Accepted; supersedes in part 0131 |
| [0184](0184-the-ipcs-socket-one-per-seat-the-users-alone-its-bounds-mcps.md) | The IPC's socket: one per seat, the user's alone, its bounds MCP's | Accepted; superseded in part by 0222 |
| [0185](0185-the-dispatch-answers-what-a-command-made.md) | The dispatch answers what a command made | Accepted; supersedes in part 0146 |
| [0186](0186-yuna-colour-made-at-m2-7a-descriptions-and-the-final-steps-shape.md) | `yuna-colour` made at M2.7a: image descriptions and the final steps' shape | Accepted |
| [0187](0187-coordinate-spaces-a-windows-corner-snapped-once-the-scale-in-120ths.md) | Coordinate spaces: a window's corner snapped once, the scale in 120ths | Accepted; supersedes in part 0157 |
| [0188](0188-the-scenes-contract-recycled-lists-two-releases-refusal-and-its-bounds.md) | The scene's contract: recycled lists, two releases, refusal, and its bounds | Accepted; superseded in part by 0205 and 0217 |
| [0189](0189-the-latch-measured-ordered-groups-counts-at-each-push-timed-on-the-owners-go.md) | The latch measured: ordered groups, counts at each push, timed on the owner's go | Accepted; superseded in part by 0194 |
| [0190](0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md) | Accessibility: a session bus beside each seat's, Chromium woken, nothing awake at rest | Accepted; supersedes 0094; superseded in part by 0196 |
| [0191](0191-accessibilitys-rectangles-units-found-from-the-window-node-right-or-null.md) | Accessibility's rectangles: units found from the window node, right or null | Superseded by 0195 |
| [0192](0192-accessibilitys-real-programs-gtk-3-in-the-shell-chromium-and-egui-in-a-job-of-their-own.md) | Accessibility's real programs: GTK 3 in the shell, Chromium and egui in a job of their own | Accepted |
| [0193](0193-the-scene-as-built-a-groups-box-clips-ordered-groups-draw-by-place-lists-name-their-scene.md) | The scene as built: a group's box clips, ordered groups draw by place, lists name their scene | Accepted; superseded in part by 0205 |
| [0194](0194-the-latchs-counts-the-whole-case-in-instructions-the-latch-alone-in-allocations.md) | The latch's counts: the whole case in instructions, the latch alone in allocations | Accepted; supersedes in part 0189 |
| [0195](0195-accessibilitys-rectangles-units-found-from-the-window-node-none-without-its-extents.md) | Accessibility's rectangles: units found from the window node, none without its extents | Accepted; supersedes 0191 |
| [0196](0196-accessibility-chromium-woken-once-at-its-embedding.md) | Accessibility: Chromium woken once, at its embedding, its root asked | Accepted; supersedes in part 0190 |
| [0197](0197-accessibilitys-waits-a-node-placed-or-never-placeable.md) | Accessibility's waits: a node placed, or one never placeable | Accepted |
| [0198](0198-snapshots-and-previews-previews-live-snapshots-bounded-in-screens.md) | Snapshots and previews: previews live, snapshots bounded in screens, images the renderer's | Accepted; supersedes in part 0082 and 0133 |
| [0199](0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md) | Captures and the lock in the scene: marks, a filter, a copy and the root's own space | Accepted; superseded in part by 0217 and 0218 |
| [0200](0200-the-high-tier-moves-to-a-ryzen-7-7800x3d-and-an-rx-9070-xt.md) | The high tier moves to a Ryzen 7 7800X3D and an RX 9070 XT | Accepted; supersedes 0006; superseded in part by 0207 |
| [0201](0201-the-gpu-that-gpu-draws-on-the-one-named-else-the-primary.md) | The GPU `--gpu` draws on: the one named, else the primary one | Accepted |
| [0202](0202-snapshots-and-previews-as-built-a-frozen-copy-walked-as-its-window-yunas-own-bounds.md) | Snapshots and previews as built: a frozen copy walked as its window, Yuna's own bounds | Accepted |
| [0203](0203-the-vulkan-binding-ash.md) | The Vulkan binding: `ash` | Accepted |
| [0204](0204-the-shaders-in-glsl-compiled-by-glslang.md) | The shaders in GLSL, compiled by glslang | Accepted |
| [0205](0205-the-scene-fed-from-each-frame-and-checked-against-smithays.md) | The scene fed from each frame, and checked against Smithay's | Accepted; supersedes in part 0188 and 0193; superseded in part by 0208 and 0236 |
| [0206](0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md) | The Vulkan renderer as built: opaque pieces, an area filter and a closed set of pipelines | Accepted; superseded in part by 0208, 0213 and 0217 |
| [0207](0207-intel-and-nvidia-supported-by-design-said-unverified-until-they-run.md) | Intel and NVIDIA supported by design, said unverified until they run | Accepted; supersedes in part 0200 |
| [0208](0208-vulkan-in-yuna-behind-a-switch-one-copy-a-surface-the-loop-waiting-for-each-frame.md) | Vulkan in Yuna behind a switch: one copy a surface, the loop waiting for each frame | Accepted; supersedes in part 0205 and 0206; superseded in part by 0210, 0226 and 0233 |
| [0209](0209-the-budgets-of-a-frame-and-memory-on-the-new-high-tier-a-game-measured-with-the-gpu-kept-awake.md) | The budgets of a frame and memory on the new high tier, a game measured with the GPU kept awake | Accepted; supersedes 0077 |
| [0210](0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md) | Clients' dmabufs with Vulkan: imported while shown, let go before the frame that no longer shows them | Accepted; supersedes in part 0208 |
| [0211](0211-a-commit-waits-in-its-queue-until-its-buffer-is-drawn.md) | A commit waits in its queue until its buffer is drawn | Accepted; supersedes in part 0162 |
| [0212](0212-one-repository-for-yuna-a-part-for-each-role-a-repository-for-what-lives-without-it.md) | One repository for Yuna, a part for each role; a repository for what lives without it | Accepted |
| [0213](0213-colours-joined-as-applications-author-them-computed-in-light-the-panel-once-at-the-end.md) | Colours joined as applications author them, computed in light, the panel once at the end | Accepted; supersedes 0134; supersedes in part 0206; superseded in part by 0217 |
| [0214](0214-yuna-never-alters-the-picture-to-protect-a-panel.md) | Yuna never alters the picture to protect a panel | Accepted; supersedes 0130 |
| [0215](0215-a-floating-x11-window-opens-where-it-asks-and-stays-above-if-it-asks.md) | A floating X11 window opens where it asks, and stays above if it asks | Accepted; supersedes in part 0110 |
| [0216](0216-a-window-never-captured-is-hidden-from-what-asks-yuna.md) | A window never captured is hidden from what asks Yuna | Accepted; supersedes in part 0061 |
| [0217](0217-a-group-faded-or-rounded-one-picture-an-image-only-where-its-layers-overlap.md) | A group faded or rounded: one picture, an image only where its layers overlap | Accepted; supersedes in part 0188, 0199, 0206 and 0213 |
| [0218](0218-a-captured-window-shows-neither-its-fade-nor-its-rounded-corners.md) | A captured window shows neither its fade nor its rounded corners | Accepted; supersedes in part 0199 |
| [0219](0219-who-sets-a-selection-the-keyboard-or-a-later-action.md) | Who sets a selection: the client with the keyboard, or one answering a later action | Accepted |
| [0220](0220-sensitive-protocols-hidden-from-sandboxed-programs-data-control-on-every-seat.md) | Sensitive protocols are hidden from sandboxed programs; data control is on every seat | Accepted |
| [0221](0221-between-x11-and-wayland-text-in-its-encoding-a-clear-for-both-a-refusal-told-atoms-bounded.md) | Between X11 and Wayland: text in its encoding, a clear for both sides, a refusal told, atoms bounded | Accepted; supersedes in part 0101 |
| [0222](0222-yuna-mcp-a-small-front-that-starts-a-yuna-for-each-seat.md) | `yuna mcp`: a small front that starts a Yuna for each seat | Accepted; supersedes in part 0117, 0120 and 0184; superseded in part by 0227 and 0234 |
| [0223](0223-the-seats-rules-a-pure-crate-and-one-input-chain.md) | The seat's rules: a pure crate, and one input chain | Accepted; supersedes in part 0136 and 0159 |
| [0224](0224-keyboards-that-share-a-keymap-share-a-state-compiled-on-the-state-thread.md) | Keyboards that share a keymap share a state, compiled on the state thread | Accepted |
| [0225](0225-wlcs-its-main-branch-pinned-and-patched.md) | WLCS: its main branch, pinned and patched | Superseded by 0229; supersedes in part 0149 |
| [0226](0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md) | A frame is given to the GPU, and ended when it is done | Accepted; supersedes in part 0118 and 0208; superseded in part by 0230 and 0237 |
| [0227](0227-the-front-as-built-its-bounds-its-children-and-the-programs-logs.md) | The front as built: its bounds, its children and the programs' logs | Accepted; supersedes in part 0222; superseded in part by 0234 |
| [0228](0228-yunas-maps-keyed-by-its-own-ids-hashed-by-rustc-hash.md) | Yuna's maps keyed by its own ids hashed by rustc-hash | Accepted |
| [0229](0229-wlcs-its-main-branch-pinned-its-windows-patched-to-wait-for-their-first-configure.md) | WLCS: its main branch, pinned, its windows patched to wait for their first configure | Accepted; supersedes 0225; supersedes in part 0149 |
| [0230](0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md) | uwui hosted in Yuna once Pluto runs on it | Accepted; supersedes in part 0106, 0139 and 0226 |
| [0231](0231-mcps-release-waits-for-an-x11-programs-drag-to-settle.md) | MCP's `release` waits for an X11 program's drag to settle | Superseded by 0232 |
| [0232](0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md) | MCP's `release` waits for a drag to settle, an X11 program's or a Wayland one's | Accepted; supersedes 0231 |
| [0233](0233-vulkan-draws-alone-from-m2-9-and-the-processor-tiers-budget.md) | Vulkan draws alone, and the processor tier's budget | Accepted; supersedes in part 0123 and 0208 |
| [0234](0234-one-seat-per-yuna-as-built.md) | One seat per Yuna as built: chosen at the start, closed once, and what still names a seat | Accepted; supersedes in part 0138, 0222 and 0227 |
| [0235](0235-on-the-processor-opaque-pixels-shown-as-they-are-are-copied-not-drawn.md) | On the processor, opaque pixels shown as they are are copied, not drawn | Accepted |
| [0236](0236-the-scene-checked-in-the-tests-without-gles-by-places-and-by-a-copy-of-each-content.md) | The scene checked in the tests without GLES: by places, and by a copy of each content | Accepted; supersedes in part 0205 |
| [0237](0237-on-the-processor-a-frames-end-is-seen-by-the-task-that-waits-for-it.md) | On the processor, a frame's end is seen by the task that waits for it, and may take a minute | Accepted; supersedes in part 0226 |
