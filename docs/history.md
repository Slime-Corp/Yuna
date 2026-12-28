# History

The finished stages of the roadmap, and what is done of the one in progress, newest first: what each delivered, its release and its
decisions. [`PLAN.md`](PLAN.md) holds the work in progress, and
[`plan/`](plan/README.md) the milestones to come.

- What each release changed for users: [`CHANGELOG.md`](../CHANGELOG.md).
- A stage's milestones in full, how each was checked and what it measured: the plan as it stood
  before it moved here, for Stage 1 `git show 20f0b7e:docs/PLAN.md`, and the commits that made
  them.
- The measurements behind a decision: its ADR, and [`measurements.md`](measurements.md).

## Stage 2a — Yuna's own base, headless, in progress

What is done, in order; each milestone in full, with how it was checked: `git show b360ef7:docs/PLAN.md`.
What comes next: [`plan/`](plan/README.md).

- **The opening design**, 2026-11-19: ADR-0133 to ADR-0141.
- **M2.1 to M2.5**, 2026-11-21 to 2026-12-12: the baselines and the parity script; `yuna-types` and the compositor's
  interface; WLCS in CI; the crate map, the table of tasks and one stream of events (ADR-0142 to ADR-0157); the
  boundary, each module's state of a surface applied as Smithay applies it
  ([ADR-0159](adr/0159-the-boundary-each-modules-surface-state-applied-as-smithay-applies-it.md)).
- **M2.6 to M2.6c**, 2026-12-13: the commits' queue and the store, alone (ADR-0161 to ADR-0167); minimising and a
  floating agent's seat (ADR-0168, ADR-0169); the IPC socket and `yuna msg` (ADR-0180 to ADR-0185).
- **M2.18a to M2.18d**, 2026-12-13 and 14: the programs contained, the replies bounded, the buses, the coordinates
  (ADR-0174 to ADR-0179, ADR-0186 to ADR-0190, ADR-0195 to ADR-0197). Codex's and OpenCode's stories wait
  ([debt](debt.md#the-mcp-server)).
- **M2.7a to M2.7c**, 2026-12-14 to 24: the scene, its captures, lock and cursors, its snapshots (ADR-0193, ADR-0194,
  ADR-0198, ADR-0199, ADR-0202).
- **A new high tier**, 2026-12-18: a Ryzen 7 7800X3D and an RX 9070 XT, the rivals measured again there and the
  budgets set anew
  ([ADR-0200](adr/0200-the-high-tier-moves-to-a-ryzen-7-7800x3d-and-an-rx-9070-xt.md),
  [ADR-0209](adr/0209-the-budgets-of-a-frame-and-memory-on-the-new-high-tier-a-game-measured-with-the-gpu-kept-awake.md)).
- **M2.8a to M2.8g**, 2026-12-24 to 27: Yuna's Vulkan renderer, alone then in Yuna; the GPU's buffers; a frame that
  the loop does not wait for; what colour asks of the core; steady tests (ADR-0201, ADR-0203 to ADR-0208, ADR-0210,
  ADR-0211, ADR-0217, ADR-0226).
- **A design session on Yuna's uses**, 2026-12-25: ADR-0212 to ADR-0215, its facts in the
  [survey](survey.md#the-uses-of-a-desktop-read-on-2026-12-25).
- **M2.14**, 2026-12-25: selections and text input, Yuna's own (ADR-0219 to ADR-0221).
- **M2.12a to M2.12c**, 2026-12-25 to 28: `yuna mcp`, a front that starts a Yuna for each seat; WLCS patched and today's
  input as tests; one seat per Yuna (ADR-0222, ADR-0227, ADR-0229, ADR-0234).
- **M2.9**, 2026-12-28: Vulkan draws alone (ADR-0233, ADR-0236).
- **M2.20**, 2026-12-28: the agents' tools for scripts ([rules](rules/agents-tools.md)): the tools through a seat's
  socket, what an action changed, a stale capture refused, an element aimed at by its name, a bound on a program's
  memory.

## Stage 1 — The headless core → 0.1

- Released as 0.1 on 2026-11-19, tag `v0.1.0` at `09b96f5`; M1.13's closing review followed the
  tag, at the owner's choice.
- Decisions: [ADR-0001](adr/0001-what-yuna-is.md) to
  [ADR-0132](adr/0132-an-agents-clipboard-data-with-control-characters-in-base64.md), the
  chains among them consolidated by ADR-0106 to ADR-0131 at the stage's audit.
- Delivered: a pure layout model, every behaviour of the layouts a test; motion on springs and
  curves, checked frame by frame; a headless compositor on Smithay with virtual outputs, emulated
  VRR and HDR descriptions, `color-management-v1`, captures and the protocols applications need;
  XWayland with Yuna's own X11 window manager, sharp at 1.5 and the right size on every output,
  the clipboard and drag and drop between X11 and Wayland; an MCP server that gives each agent a
  seat of its own, its programs on a throwaway home, their traces, logs and accessibility trees,
  the situations it tests, a call that waits for events and a rest auditor; `yuna --headless
  --agent-seat` and a Nix package for the owner's other projects; the rivals measured headless and
  the frame's, memory's and rest's budgets set from them; a Vulkan prototype measured on every
  tier; HDR through Smithay's DRM on the owner's monitor. SlimeEngine's examples and Opium's window
  run in Yuna in CI, driven by an agent through MCP.
- Milestones: M1.1 the workspace and its checks; M1.2 the layout model; M1.3 HDR through Smithay,
  a prototype; M1.4 the headless compositor; M1.5 agents' control; M1.6 emulated VRR and HDR;
  M1.7 animations; M1.8 XWayland; M1.9 the rivals measured; M1.10 Yuna for the owner's other
  projects; M1.11 the agents' toolbox; M1.12 drag and drop between X11 and Wayland; M1.13 the
  stage's audit ([audit](audits/2026-11-18-stage-1.md)): Rust 1.100, the audit's fixes, the X11
  manager and the MCP server split, `ARCHITECTURE.md` brought down, the ADRs consolidated,
  `SECURITY.md`, the issue and pull request templates.
- An audit of the architecture on 2026-11-17 ([audit](audits/2026-11-17-architecture.md)) set
  Stage 2's path: three gated parts, the way off Smithay, outside pull requests from 0.1.
