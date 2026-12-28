# The milestones to come, a file each

[`PLAN.md`](../PLAN.md) says what is being worked on. This folder holds one file for each milestone that is
designed and not started: its goal, what is out of scope, and *done when*. A milestone's file is removed in the
change that marks it done: what stays true goes to the code's documentation and the pages of rules.

The owner chose what follows on 2026-12-28, at a design session that built nothing. Where a file here changes
what an ADR says, the file is right, and names the ADR.

## The order, to the end of Stage 2a

What agents lack comes first, unless a part about to be replaced would have to be built twice.

1. M2.9, M2.12c and M2.20, done on 2026-12-28.
2. [M2.10, captures off the loop](m2.10-captures-and-the-gpus-loss.md): today a capturing agent loses frames.
3. [M2.21, layer-shell, and the shape of a protocol module](m2.21-layer-shell-and-the-shape-of-a-module.md).
4. [M2.12d, M2.12e and M2.12f, the seat](m2.12-seats-and-input.md). Then `ext-session-lock-v1`, then touch driven by a test.
5. [M2.13](m2.13-xdg-shell-and-popups.md), with the popups of layer surfaces: a headless shell then needs no other compositor.
6. [M2.15, the other protocols](m2.15-the-other-protocols.md).
7. [M2.22, the outputs](m2.22-the-outputs.md), then [M2.23, the core](m2.23-the-core.md), both before M2.16.
8. [M2.16, the store](m2.16-the-store.md); [M2.17](m2.17-the-x11-manager.md), which makes `yuna-xwm`;
   [M2.19](m2.19-smithay-removed.md), which then removes Smithay alone.

M2.11, uwui hosted, is at Stage 2c ([ADR-0230](../adr/0230-uwui-hosted-in-yuna-once-pluto-runs-on-it.md)).

Refused: every need of agents before the rest of the base, since the lock and touch would be written on a seat that
M2.12e replaces; and the order as it was, which left agents working round Yuna until 2a's end.

## What every milestone of Stage 2a keeps

It follows [ADR-0139](../adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md)'s path. Parity: the tests unchanged in what
they assert, WLCS's passing tests kept, traces and captures compared, the baselines' figures no worse; a step that regresses is
reverted. New code meets [ADR-0082](../adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) from its
first commit. Each Smithay behaviour that the [debt](../debt.md) lists becomes a test in the milestone that replaces its module. A
new dependency is put to the owner at its milestone's start.

## The real screen waits for 2a's gate

[ADR-0139](../adr/0139-stage-2-in-three-gated-parts-2as-path-revised.md) stands. A second track, writing `yuna-kms`
beside 2a, was weighed and refused: what it plugs into does not exist before M2.22, it shares files with the
milestones under way, and it would serve nothing before the core and the seat. Looked at again once M2.22 is done.

## The configuration's reader

`uwui-kdl` is taken by an exact commit once uwui has its own repository, without waiting for it to be published
([ADR-0129](../adr/0129-configuration-in-kdl-its-includes-and-variants.md) waited). Yuna's Vulkan renderer and
uwui's stay apart.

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
