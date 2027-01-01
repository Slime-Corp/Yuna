# Plan

What is being worked on now, in one page: under 1,500 words. Direction is in [`ROADMAP.md`](ROADMAP.md), the
rules in [`rules/`](rules/README.md) and the older [`adr/`](adr/README.md). A *stage* is a step of the
roadmap; a *milestone* is a small, verifiable step of a stage, with its file in [`plan/`](plan/README.md) until it
is done. Every milestone ends with the definition of done in [`AGENTS.md`](../AGENTS.md#definition-of-done).

## Current

- **Stage 2a, Yuna's own base, headless.** [`plan/`](plan/README.md) gives the order to its end, and what every
  milestone of it keeps.
- **M2.20, the agents' tools for scripts**: done on 2026-12-28 ([rules](rules/agents-tools.md)). SlimeEngine's tests write in a
  field through Yuna's tools on its socket, without a second Yuna. uwui's `measure.py` moves from sway to Yuna when its
  measures are taken again on the new machine, at its N1.
- **M2.10, captures off the loop, and the GPU's loss**: done on 2026-12-29 ([captures](rules/captures.md),
  [failures](rules/frames-that-fail.md)). An agent that captures without pause costs no frame at 4K on the GPU, nor at 1080p
  on the processor.
- **The trial of [Wayland's wire](plan/m2.25-waylands-wire.md)**, beside the other milestones, done on 2026-12-29: the
  [messages](rules/waylands-wire.md), then [their types](rules/wayland-protocols-code.md), written from the official
  descriptions, compared with libwayland, in no program yet. The rest follows M2.19, on the owner's go of the same day.
- **M2.21, layer-shell, and the shape of a protocol module**: done on 2026-12-29
  ([protocol modules](rules/protocol-modules.md), [layer shell](rules/layer-shell.md)). `yuna-wayland`
  wraps wayland-rs behind per-protocol traits and one adaptor; `layer-shell` v5 works headless with
  exclusive zones, z-order and keyboard interactivity without naming Smithay, wayland-rs or `State`;
  `crates/map.toml` guards every field of `State` and every file outside `yuna-wayland` naming
  wayland-rs.
- **M2.12e, the seat wired**: done on 2026-12-30. Yuna's own rules, `yuna-seat` ([the seat](rules/seat.md)) and `yuna-input`
  ([the keyboards](rules/keyboards.md)), hold the pointer, the keyboard, the menus, the drags and the virtual devices, in the place
  of Smithay's seat. A game frozen under a fast mouse keeps its connection, in a drag too; a client's keymap is read in a
  process of its own.
- **M2.12f, the seat's rest**: done on 2026-12-30, and M2.12 with it. The debts left by M2.12e are paid: why a client left and the
  connections refused are told, and a drag's icon and the cursor that a program draws
  show in the captures that ask them ([captures](rules/captures.md)).
- **M2.26, the cursor themes**: done on 2026-12-31, moved here from Stage 2b by the owner. `yuna-cursor` reads what libXcursor
  reads, and a cursor that a program only names shows in the captures that ask it, or Yuna's
  own arrow without a theme ([captures](rules/captures.md)).
- **M2.22, the outputs**: done on 2026-12-30 ([rules](rules/outputs.md)). Every output's frames go to a screen behind one
  contract, held by `yuna-clock`, `yuna-output` and `yuna-headless`; the headless tests run on the virtual screens, and again
  on played ones that are busy, late, refuse or go away. The drawing and the captures leave `State` with
  [M2.23](rules/core.md), as the owner chose.
- **M2.24, the event loop**: done on 2026-12-30 ([rules](rules/event-loop.md)). Yuna runs on `yuna-loop`; calloop stays in `Cargo.lock` for
  Smithay until M2.19, and in `references/loop`, which compares the two. **Its trial goes on beside, to 2027-01-06**: agents use the build of
  `1cd156a2`, whose store path begins with `yvvsp3yp`, since system generation 695, on 2026-12-30; a session begun before keeps the old one.
  That day, whoever leads says here whether each generation since holds that path or a fixed build's, whether agents called its tools on
  most days (the calls named `mcp__yuna__` in their transcripts), whether a signal ended one (`coredumpctl list`, looked at every few
  days: the journal keeps less than a week), and whether one was lost to a panic, waited for ever or kept a processor busy at rest, as
  agents reported. A fault found is fixed in `main` before other work, and the trial takes the fixed build at the
  system's next change of Yuna; the week starts again if the fix
  touches the loop or the order in which things run. A sandbox whose socket is shut
  down keeps a processor busy in the build of `1cd156a2`: known, fixed at the merge, and no reason to start again. One that would need calloop back goes to the owner, and what builds on the loop stops.
- **M2.23, the core**: done on 2026-12-30 ([rules](rules/core.md)). The compositor is `yuna-core`; the command socket,
  `yuna-socket`; the agents' server, `yuna-mcp`; and `yuna`, the program alone. They reach the core by its public interface, and a
  change in one of them no longer builds it. The drawing and the captures are a part apart in it. Each field left in
  `State` names the milestone that takes it out, in `crates/map.toml`.
- **M2.27, the session lock**: done on 2026-12-31 ([rules](rules/session-lock.md)). A locker locks a headless Yuna through
  `ext-session-lock-v1`: from its request on nothing of the session shows, in captures neither, and it alone has the input.
- **M2.17, the X11 manager**: under way since 2026-12-31, on the owner's go, in seven parts that [its file](plan/m2.17-the-x11-manager.md)
  lists, each merged alone. Six are done: the manager serves in Yuna's loop, waits for nobody, and speaks through `uwui-x11`
  ([rule](rules/core.md#threads-and-maps)). Left: the trial, to 2027-01-06, then the reviews.
- **M2.28, touch driven by a test**: done on 2026-12-31 ([rules](rules/touch.md)). An agent or a test puts fingers on a seat made with
  a touchscreen, by the tool `touch`, and the programs read them by `wl_touch`.
- **M2.15, the other protocols**: done on 2027-01-01, each protocol on [its page](rules/README.md). One client's share of what all use is
  [bounded](rules/a-clients-share.md).
- **What Yuna writes itself**, decided on 2026-12-29: [the rule](rules/independence.md), and
  [when each part comes](plan/README.md#what-yuna-writes-itself-and-when). M2.21 is the first milestone that it changes.
- **Stage 2b is framed**, on 2026-12-31: [its order](plan/README.md#the-order-of-stage-2b). Beside 2a go
  M2.30 and M2.34, done, [M2.29](plan/m2.29-the-agents-server-on-uwuis-d-bus.md) and, since 2027-01-01,
  [M2.31](plan/m2.31-the-kernels-display.md), built: the owner's [run on real monitors](owner-runs.md) is left. The others wait for 2a's gate.
- **M2.34, the configuration**: done on 2026-12-31 ([rules](rules/configuration.md)). `yuna --headless --config` starts on a file, which no
  damage keeps from starting; `yuna --check-config` says what is wrong in it.
- **Waiting for the owner**: M2.8b's frame on the laptop, and the GPU hung by another program
  ([owner runs](owner-runs.md)).
- **M2.13, xdg-shell and popups**: done on 2027-01-01 ([xdg-shell](rules/xdg-shell.md), [popups](rules/popups.md)).
- **The owner's pause**, since 2027-01-01: no milestone is launched until they say so; 2a's next is M2.16.
- **Field watch** every six weeks
  ([ADR-0171](adr/0171-the-field-watched-every-six-weeks-the-updates-with-it.md)): the last on 2026-12-28
  ([survey](survey.md#field-watch-of-2026-12-28)), the next due on 2027-02-08, Rust 1.102.0 being due on 2027-02-04.
  The design of 2c and Stage 5 starts with the survey's items that name it.

## Status

| Stage | Goal | Status |
|---|---|---|
| 1 | Agents and tests drive Yuna without a screen; every layout behaviour a test | Done, 0.1 |
| 2a | Yuna's own base, headless ([ROADMAP](ROADMAP.md)) | M2.1 to M2.10, M2.12 to M2.15, M2.18, M2.20 to M2.24, M2.26 to M2.28 done |
| 2b | A desktop to log in to | M2.30 and M2.34 done; after 2a's gate, but for M2.29 and M2.31 |
| 2c | The features | After 2b's gate |

## Ideas

- Chromium's wide pages, whose walks are cut at 3 s ([debt](debt.md#accessibility)): for the
  owner.
- Scripts inside Yuna, on events only, bounded in time; an effect governor that lightens the
  costliest effect near a frame's deadline; a replay capsule for agents, after M1.11
  ([ADR-0062](adr/0062-the-compositors-comfort-and-look.md)).
- A layout behaviour the owner uses in Umbriel and ADR-0005 does not list: maximize-to-edges
  (Mod+Alt+M).
- From Hyprland 0.57.2's documentation, read on 2026-12-31: a key's release or long press, settings for each device, a scroll
  factor, unfocused windows dimmed.
- The RemoteDesktop and InputCapture portals, for remote control, which the owner wants without
  hurry, or a mouse shared between machines, with an indicator and a shortcut that stops them;
  whether it connects with nobody there is open ([ADR-0057](adr/0057-what-yuna-does-and-what-the-shell-does.md)).
- A settings application, apart from Hollow, on uwui, opened from its control centre: it sets
  Yuna through Yuna's commands or an include of its own, and is the first client of an
  output-management protocol ([ADR-0064](adr/0064-what-the-best-desktops-taught-yuna.md)).
- A command that sets one configuration key until the next reload, as `hyprctl keyword` does,
  beside variants ([ADR-0057](adr/0057-what-yuna-does-and-what-the-shell-does.md)).
- Directional focus that goes on to the next output at a strip's end (niri's `-or-monitor`
  actions).
- From Claude Code's run of M1.11: a window moved to an output by one call; a removed output's
  windows shown, or said hidden. (A click's result telling what it pressed: `pointer`'s result
  names the window under the pointer already, the newcomer test found.)

- A second Xwayland at scale 1 for games, on its own display, so that a game on an output of a
  smaller scale always draws at its mode ([ADR-0069](adr/0069-fullscreen-x11-games-gamescope-and-xwaylands-emulated-modes-kept.md)).
- Each of `yuna`'s entries in `crates/map.toml` naming its ADR or its page of rules, which the map's script checks
  exists, so that the check refuses an entry added without one.
- Cargo's `profile.trim-paths`, since Rust 1.101, for the first program published outside Nix: it takes the builder's paths
  out of it ([survey](survey.md#field-watch-of-2026-12-28)).

## Known debt

In [`debt.md`](debt.md).
