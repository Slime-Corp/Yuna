# How the work is checked

Concerns: `scripts/check.sh`, `scripts/test-check.sh`, `.github/workflows`, `scripts/crate-map.py`, `crates/map.toml`,
`Cargo.toml`, `crates/*/Cargo.toml`, `crates/yuna-bench/src/parity`, `crates/yuna-bench/src/wlcs`,
`scripts/test_workflows.py`, `scripts/accessibility.sh`, `scripts/fuzz.sh`, `fuzz`, `deny.toml`, `clippy.toml`,
`flake.nix`, `crates/yuna-wlcs`, `crates/yuna-bench/parity-baseline.toml`, `crates/yuna-bench/parity-thresholds.toml`,
`crates/yuna/tests/applications.rs`, `crates/yuna/tests/opium.rs`

`(owner)`: the owner decided it, and alone changes it. Each step and every command is in
[`CONTRIBUTING.md`](../../CONTRIBUTING.md#commands). How CI runs them: [its own page](ci.md).

## One script

- **`scripts/check.sh` holds every check that a push needs, and CI runs its steps unchanged**, in a contributor's
  Nix shell. A new check is a step of it, never of a workflow alone: what fails in CI can then be reproduced.
  Apart, since they build or measure for long: the parity script, WLCS's whole suite, the Nix package, SlimeEngine,
  Opium, Chromium and egui, fuzzing, and [the test machine](test-machine.md), each with its command.
- **`--fast` is for each commit, never enough to push to `main` nor to say that the work is done.** It names what it left
  out. A check that it leaves out stays in the whole run.
- **Each step is proved to stop what it guards against.** A new check, or a new way for one to fail, has its case in
  `scripts/test-check.sh`, which breaks a copy and expects that step to fail for that reason. It runs after a change to
  `scripts/check.sh` or to a check, and before a release.
- **`main` stays green.** Only a state where `scripts/check.sh` passes is pushed there, and its CI is followed to the end. A
  check that fails there is fixed before any new work. Weakening one waits for the owner's go.
- **The tests are two steps of about the same length**, `first-tests` and `other-tests`, for CI to run them on two machines.
  One runs the tests whose path holds a word of `FIRST_TESTS`, the other all but those, so that a new test is in one of
  them without a list to edit. The words change only when one half has grown much longer. Refused: a list of tests for
  each half, which a new test would escape.
- **`played-tests` runs all the headless compositor's tests again, on [the played screens](outputs.md)**.
- **Every cargo command of the check passes `--locked`**: `Cargo.lock` changes only on purpose, and `fuzz/Cargo.lock`
  follows it.

## The crate map

- **`crates/map.toml` says which crate may depend on which, and which one owns each outside library (owner).** A crate
  depends on lower levels only, plus named edges, each used. A new library belongs to its level-2 crate, never `yuna-core`; while `yuna-core`
  migrates off one, `transitional = "yuna-core"` shares it ([protocol modules](protocol-modules.md)). Unmade crates are
  listed.
- **The lists of `yuna-core`'s `unsafe` code, globals, Smithay files, non-`yuna-wayland` wayland-rs files, and `State` fields
  only shrink (owner)** until Smithay and `State` leave. Adding an entry needs a reason and a rule page; a new field of
  `State` gives its reason in the map ([protocol modules](protocol-modules.md#the-guards-on-state-and-wayland-rs)).
- **rustc finds the `unsafe` code, never a search of the text (owner)**: each module that holds some says
  `#[expect(unsafe_code)]` with its reason, and the pure crates forbid it. Refused: a scan, which misses what a macro makes.

## Real programs

- **Every push runs real applications in Yuna**, without a screen: Alacritty, GTK 3 and 4, Qt, `vkcube`, mpv, Wine. mpv
  draws a picture that it makes itself, so that no video is fetched.
- **Rest is checked on the `yuna` program, as agents run it**: ten seconds without one context switch in any of its
  threads, nor a frame, a frame callback, a configure or a commit. Refused: in the test's own process, where Mesa's
  threads and the harness's mix in. What makes an application draw again (fonts, a blinking cursor, accessibility) is
  pinned.
- **SlimeEngine and Opium run in workflows of their own**, weekly, on demand, and on a push that may change what their tests
  build or read. Each names what it leaves out, so that a new file runs it until someone says that it cannot matter.
  `scripts/test_workflows.py` checks that nothing needed is left out. Their revision is pinned, and raised by hand.
- **Chromium and egui run in a shell and a job of their own (owner)**, on every push: one download of 171 MiB is spared to
  every other run. That job has no path filter: a change in Chromium shows there first. A Chromium missing from the binary
  cache fails it at once, and is never built.

## WLCS, the conformance suite

- **Every test's outcome is expected, in `crates/yuna-wlcs/expected.txt` (owner)**: a crash, a hang, a test that comes or
  goes, and a new pass confirmed alone all fail the check. Refused: a list of the passing tests alone, which a crash
  elsewhere would not fail.
- **A test leaves `pass` only by a commit that cites the owner's go or a decision (owner).** A crash is fixed, never
  recorded.
- **The module declares what an agent's seat offers, no more (owner)**: a protocol that Yuna lacks is skipped, not failed.
  A test compares it with the registry.

Why WLCS is taken from its main branch, with a patch, and how the module works:
[ADR-0149](../adr/0149-wlcs-nixpkgs-1-8-1-a-shim-on-the-interface-every-tests-outcome-expected.md),
[ADR-0229](../adr/0229-wlcs-its-main-branch-pinned-its-windows-patched-to-wait-for-their-first-configure.md).

## Parity

- **A push is compared with a pinned baseline, never judged against the push before it (owner)**: small losses would add up
  unseen. Nothing moves the baseline but a commit that names the figures moved, says why, and cites the decision or the
  owner's go. A figure *void* or *inconclusive* never passes.
- **`partial`'s instructions a frame are the median of nine counts a side, its threshold kept (owner)**: LLVM's work at
  Yuna's start made one count in 27 fail by chance. Refused: a wider threshold, which a small loss would pass; the
  job run again by hand, after which nobody believes a failure.
- **A step of Stage 2a that makes a figure, a trace, a held capture or a WLCS test worse is reverted**, not patched forward
  (owner). Their files are rewritten only for a change made on purpose.

The classes of figures, their tiers and controls:
[ADR-0142](../adr/0142-parity-a-pinned-baseline-figures-in-classes-three-verdicts.md).
