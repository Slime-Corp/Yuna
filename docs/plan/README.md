# The milestones to come, a file each

[`PLAN.md`](../PLAN.md) says what is being worked on. This folder holds one file for each milestone that is
designed and not started: its goal, what is out of scope, and *done when*. A milestone's file is removed in the
change that marks it done: what stays true goes to the code's documentation and the pages of rules.

The owner chose what follows on 2026-12-28, at a design session that built nothing. Where a file here changes
what an ADR says, the file is right, and names the ADR.

## The order, to the end of Stage 2a

What agents lack comes first, unless a part about to be replaced would have to be built twice.

1. M2.9, M2.12c and M2.20, done on 2026-12-28; M2.10 and M2.21, on 2026-12-29; M2.12d to M2.12f, on 2026-12-30; M2.26 to M2.28, on 2026-12-31; M2.15, the other protocols, on 2027-01-01.
2. [M2.13](m2.13-xdg-shell-and-popups.md), with the popups of layer surfaces: a headless shell then needs no other compositor.
3. M2.22, the outputs, M2.23, [the core](../rules/core.md), and M2.24, the event loop, done on 2026-12-30.
4. [M2.16, the store](m2.16-the-store.md); [M2.17](m2.17-the-x11-manager.md), which makes `yuna-xwm`;
   [M2.19](m2.19-smithay-removed.md), which then removes Smithay alone.
5. [M2.25, Wayland's wire](m2.25-waylands-wire.md), and 2a's gate review.

M2.11, uwui hosted, is at Stage 2c ([ADR-0230](../adr/0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md)).

Refused: every need of agents before the rest of the base, since the lock and touch would have been written on
Smithay's seat; and the order as it was, which left agents working round Yuna until 2a's end.

## What Yuna writes itself, and when

Decided by the owner on 2026-12-29: [what Yuna writes, and what proves it](../rules/independence.md). The order above holds; each
part is written beside, in a crate that shares no file with the milestones under way, and wired where a milestone already
opens that code. The sizes are rough estimates in milestones, added to those planned; Stage 2a made some 30 in 40 days.

| When | Part | Size |
|---|---|---|
| M2.21 | modules name Yuna's own types alone, so that the wire changes under them | 0 to 1 |
| M2.17 | X11's wire, in the place of x11rb: written in uwui, the manager moved onto it, the trial left | 2 to 3 in all |
| M2.24, done | the event loop, in the place of calloop | 1 |
| M2.25, after Smithay, which names the library too | Wayland's wire, in the place of wayland-rs | 4 to 6 |
| M2.12e, done | the binding of libxkbcommon, in the place of the crate `xkbcommon` | under 1 |
| M2.26, done | cursor themes | under 1 |
| When their file is next opened | the hash of ids, the pixel formats' codes | under 1 |
| Stage 2b, from its first line | the display's calls, without drm-rs; the session, without libseat; D-Bus's wire, in the place of zbus's; the bindings of libinput and libgbm; a monitor's EDID | 3 to 6 |
| Once uwui has them | JSON and the log, before its 1.0; PNG and Vulkan's names, after | 2 to 4 |

That is 12 to 22 milestones, of which some 10 to 18 before the owner first logs in. Refused by the owner: Wayland's wire between
2b and 2c: the first login 4 to 6 milestones sooner, but on wayland-rs, whose place Yuna's wire would then have taken under
the owner's own desktop.

uwui has made D-Bus's module, `uwui-dbus`, and the reader of KDL, `uwui-kdl`: 2b takes each by an exact commit, and asks nothing more of uwui. X11's wire went the same way.
`yuna-portal`, at 2c, needs `uwui-dbus` to send descriptors: asked of uwui before 2c opens.

## What every milestone of Stage 2a keeps

It follows [ADR-0139](../adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md)'s path. Parity: the tests unchanged in what
they assert, WLCS's passing tests kept, traces and captures compared, the baselines' figures no worse; a step that regresses is
reverted. New code meets [ADR-0082](../adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) from its
first commit. Each Smithay behaviour that the [debt](../debt.md) lists becomes a test in the milestone that replaces its module. A
new dependency is put to the owner at its milestone's start.

## The real screen, but for M2.31, waits for 2a's gate

[ADR-0139](../adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md) stands. A second track, writing `yuna-kms`
beside 2a, was weighed and refused: what it plugs into does not exist before M2.22, it shares files with the
milestones under way, and it would serve nothing before the core and the seat. M2.22 has made that contract; the two other reasons stand until the core
and the seat are done. Both are since 2026-12-30: on 2027-01-01 the owner let M2.31, whose code is nearly all in a crate of its own, begin beside 2a.
Three other milestones of 2b do so too ([below](#the-order-of-stage-2b)).

## The order of Stage 2b

Chosen by the owner on 2026-12-31, at a framing session that built nothing. Rules: [the session](../rules/session.md), [the lock](../rules/session-lock.md#not-built-yet),
[the configuration](../rules/configuration.md). They change [ADR-0139](../adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md) (two monitors, not one) and
[ADR-0107](../adr/0107-what-yuna-does-itself-and-what-it-leaves-to-the-shell.md) (a shell without a patch: from 2c). A rough size: 14 to 18 milestones, some of these being cut as they begin.

| When | Milestones |
|---|---|
| Beside 2a, one at a time, but for M2.31, as a session of 2a ends (owner) | M2.30, [the test machine](../rules/test-machine.md), done on 2026-12-31; M2.34, [the configuration](../rules/configuration.md), done on 2026-12-31; [M2.29, the agents' server on uwui's D-Bus](m2.29-the-agents-server-on-uwuis-d-bus.md), whose week of trial starts once the event loop's is over; [M2.31, the kernel's display](m2.31-the-kernels-display.md), beside M2.29 (owner, 2027-01-01) |
| After 2a's gate, two tracks | once M2.31 is done, [M2.36, the frames](m2.36-frames-on-a-real-screen.md) on the played kernel; beside them [M2.32, the session and the keeper](m2.32-the-session-and-the-keeper.md), then [M2.33, the input](m2.33-the-owners-input.md) |
| When M2.31 to M2.34 are done | [M2.35, first light](m2.35-first-light.md): the owner's first ten minutes |
| Then | [M2.38, the lock](m2.38-the-lock-on-the-desktop.md); [M2.40, the package](m2.40-the-package-and-its-modules.md); [M2.39, the owner's shell](m2.39-the-owners-shell.md), which waits for nothing and fits any gap; [M2.37, direct scanout](m2.37-direct-scanout.md); [M2.42, sizes and splits](m2.42-sizes-and-splits.md), in the layout model first, before the evening |
| Last | [M2.41, the evening](m2.41-the-evening.md), which waits for all but M2.37; the stage's gate waits for it too |

What two sessions at once would both change: the cursor's path (M2.33 and M2.36), who starts programs (M2.32 and M2.40), the commands of `yuna-ipc`
(M2.32, M2.33 and M2.36, then M2.38 and M2.42), the build manifests and
`crates/map.toml` at each new crate. The second waits, or they agree first.

## What serves the move off Smithay leaves with it

The scene's check leaves with `read.rs`, at M2.16
([ADR-0236](../adr/0236-the-scene-checked-in-the-tests-without-gles-by-places-and-by-a-copy-of-each-content.md)); each switch leaves
with the side it no longer needs. The parity script keeps what guards a budget in CI, and drops what compares two stores.

## The documents

They take the shape of the owner's other projects, step by step:

- **Pages of rules**: [`docs/rules/`](../rules/README.md) says what one is and lists them. The milestone that touches a
  topic writes its page, and takes its row out of the [table of the ADRs that still rule](../adr/README.md#topics-without-a-page).
  The core comes next.
- **No new ADR.** Those there stay as they are, an archive. A decision is written on its topic's page, with what was
  refused.
- **`ARCHITECTURE.md`** comes down to some 3,000 words, a crate at a time, as each crate is made.
- **`debt.md`**, read on 2026-12-28: every item says, itself or by its section, what pays it or why it is kept. The milestone that pays one removes it.
- **The budgets** are in [`budgets.md`](../budgets.md), each with its latest figure. `measurements.md` comes down to its
  calibrations and to what the code cites at Stage 2a's exit, when the rivals and the timed runs are measured again: until
  then the milestones compare with it. Git keeps the rest.
- An ADR's link to a heading that leaves names a commit first, so that none breaks.

Refused: everything written again at once, since the milestones to come change the core; and nothing changed.
