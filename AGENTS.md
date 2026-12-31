# AGENTS.md

For the AI agents that work here. How anyone sets up, writes a change and sends it is in
[`CONTRIBUTING.md`](CONTRIBUTING.md), whose rules on [the code](CONTRIBUTING.md#the-code) and
[the documents](CONTRIBUTING.md#the-documents) bind agents too: read both before the first change.

## Project

Yuna is a Wayland compositor in Rust, for Linux, in two modes: headless, where agents and tests drive it, and the
desktop, its owner's daily compositor. It is built on Smithay, which it leaves step by step, headless first. It is
public, under GPL-3.0-or-later. Today it has its layout model, a headless compositor, its MCP server and its checks;
the desktop does not exist yet.

Agents write it; the owner sets its direction and validates its decisions. You remember nothing from earlier sessions:
what is not in the repository is lost.

## Where things are

- [`docs/PLAN.md`](docs/PLAN.md), its *Current* section first: what to do now. [`docs/plan/`](docs/plan/README.md): the
  milestones to come, their order, a file each. Where one changes what an ADR says, the file is right.
- [`docs/rules/`](docs/rules/README.md): the rules in force, a page for each topic. `scripts/rules.py <path>` names the
  pages that concern a file: read them before you change it.
- [`docs/adr/`](docs/adr/README.md): history, but for the topics that have no page yet. Its table names, for each, the
  ADRs that still rule: read them before you touch the topic. No ADR is added.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): the parts and the flows. [`docs/debt.md`](docs/debt.md): what is known
  to fall short; search it before you report a fault.
- To plan, or when the task touches a decision: [`docs/ROADMAP.md`](docs/ROADMAP.md), the direction, the stages, the
  quality bar; [`docs/survey.md`](docs/survey.md), the facts behind the decisions.

## Commands

Everything runs in the Nix development shell. [`CONTRIBUTING.md`](CONTRIBUTING.md#commands) gives the others: one test
alone, WLCS, the parity script, the measures.

```sh
nix develop -c scripts/check.sh --fast   # before each commit; says what it skipped
nix develop -c scripts/check.sh          # every check; what "done" needs
nix develop -c cargo run -- --help
scripts/desktop-tests.sh                 # the test machine, a virtual one: read its rules first
```

Only a state that passes every check is pushed to `main`, and its CI is followed to the end. A check that fails on
`main` is fixed before any new work ([the checks](docs/rules/checks.md), [CI](docs/rules/ci.md)).

## Never

- **Never run Yuna on the owner's display, nor take the owner's DRM devices or input**: agents run it headless only, but
  on the played screens of [the test machine](docs/rules/test-machine.md), a virtual machine.
  What needs the owner's screen is run by the owner, by hand, from steps written in the milestone or in
  [`owner-runs.md`](docs/owner-runs.md).
- **`--gpu` opens the GPU's render node, never a display device.** An agent runs it freely, never in tests or CI.
- **Never contribute to Smithay's own project.** A patch lives in Yuna's fork, listed with its reason in
  [`smithay-patches.md`](docs/smithay-patches.md); Smithay stays pinned to one revision
  ([ADR-0112](docs/adr/0112-smithay-pinned-patched-in-a-public-fork-left-at-stage-2.md)).
- **Never copy code from niri or jay.** Yuna writes its own code. Both are read; jay's is GPL-3.0-only and would change
  Yuna's licence ([ADR-0113](docs/adr/0113-our-own-code-niri-jay-and-smithay-as-references.md)).

## Rules everywhere

- **In Yuna, games and films come first**: no effect or animation may cost a game a frame or a film its cadence.
- **At rest, nothing runs, polls or draws.**
- **The layout model holds no Wayland or Smithay object**; it is tested alone
  ([ADR-0111](docs/adr/0111-the-layout-models-shape-plain-ids-a-branch-per-seat-asked-and-committed-sizes.md)).
- **The colour and HDR pipeline, the layout and the animations do not depend on the renderer**; only the final drawing is
  Vulkan ([ADR-0106](docs/adr/0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md)).
- **Everything runs headless**; the DRM backend is one backend among others.
- **An agent's seat never reaches the owner's seat**
  ([ADR-0138](docs/adr/0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md)).
- **One client's protocol error ends that client alone.** A panic of Yuna's state is fatal, and Yuna comes back by its
  keeper; a configuration error never stops it ([ADR-0080](docs/adr/0080-what-survives-a-failure-and-yunas-own-panics.md),
  [ADR-0129](docs/adr/0129-configuration-in-kdl-its-includes-and-variants.md)).
- **New code of Stage 2's core meets
  [ADR-0082](docs/adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md) from its first
  commit**: owned state, crates whose dependencies `scripts/check.sh` checks, bounded queues, tasks with an owner and a
  stop order, versioned public contracts. Nothing new is built on today's shared `State` that Stage 2 would have to
  undo.
- **A timed measure checks its conditions**: before and while it runs, the load that other programs put on the GPU and the
  processor. A run that a game, a build or another session disturbs is marked so and reported to the owner, who decides.
  Work is never held back for a game: the owner's activity sets the priority
  ([ADR-0115](docs/adr/0115-priorities-uwui-first-the-owners-activity-measures-that-check-their-load.md)).
- **Nothing of a later stage is started, nor prepared by an abstraction.**

## Definition of done

- `scripts/check.sh` passes. The program was run and behaved as expected.
- New behaviour is tested where a test is practical; a layout behaviour always is.
- The budgets the change touches are measured and met; the figures go to [`budgets.md`](docs/budgets.md), the runs to
  [`measurements.md`](docs/measurements.md). A budget missed is told to the owner, and becomes debt.
- The architecture contracts, and the stability scenarios of the [ROADMAP's bar](docs/ROADMAP.md#3-quality-bar), that the
  change touches are checked; their evidence, and what stays unverified, is recorded.
- `docs/PLAN.md` gives the new status. Every document the change makes wrong is corrected in it, and reread as a newcomer
  would.
- Every decision a newcomer would question is on its topic's page of rules, with what was refused.
- What was not verified is said, and why.

A milestone ends with a review by an agent that did not write it, against this file, the pages of rules, the ADRs that
still rule and the quality bar. Then the agent that built it reports what was done; the choices, why, and the
alternatives rejected; what to read first; the figures; shortcuts and debt; the next step. **The owner's go
covers the stage, or its part (2a, 2b, 2c), up to its gate**: that agent then launches in a new session, without asking,
the next milestone in [the order](docs/plan/README.md#the-order-to-the-end-of-stage-2a) that waits for nothing and that
no open branch nor session has, and marks it in `docs/PLAN.md`. It stops at the gate, when a milestone turns out larger
than its file says, or when all that is left waits for the owner; the section below still holds. A stage ends with an
audit, and one precedes each release: its findings go to the debt, the plan or a page of rules.

## Stop and ask

Before a decision that no page of rules, plan nor ADR covers; a new dependency; a request against the roadmap, or
against a rule [that is the owner's](docs/rules/README.md#changing-a-rule), on a page or in an ADR; a plan that turns
out wrong; deleting or rewriting a large part of the code. What the owner then decides that changes the plan is written
into the PLAN or the ROADMAP; an idea outside the current work, into the PLAN's *Ideas*. A document or code that drifts
from `docs/ARCHITECTURE.md` or a rule is reported, not worked around.

## Several agents

One milestone for each agent, as `docs/PLAN.md` assigns it. `docs/PLAN.md`, `docs/ARCHITECTURE.md` and the build
manifests are changed by one agent at a time. `.delegation/` holds delegated tasks' briefs and proofs; it stays local.
