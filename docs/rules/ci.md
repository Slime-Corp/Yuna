# How CI runs the checks

Concerns: `.github/workflows`, `scripts/test_workflows.py`

`(owner)`: the owner decided it, and alone changes it. What the checks are: [their page](checks.md).

- **Every step of the check and every scenario of the parity script is in one job of CI**: `scripts/test_workflows.py` fails
  when one is in none. A new step needs no change of `ci.yml`: the `check` job runs all but those that have a job of
  their own.
- **CI spreads the parity script's scenarios over several machines, never the two sides of a figure**: each builds and runs
  its own base and head, and builds only the programs that its scenarios use. Refused: the programs built once and handed
  to the others, a job that all would wait for. `motion_operations` is
  alone: its counts at 10,000 windows, some minutes each, then start together.
- **A change of Markdown files alone runs `scripts/check.sh docs`**, in a minute or two, and skips the rest.
- **A pull request runs with read-only permissions, and no secret but the token that GitHub makes for the run**: its code
  may be a stranger's. Actions are pinned to a commit's hash.
- **[The test machine](test-machine.md) has a workflow of its own**, on a change of its own files, of the flake, of the
  workspace's `Cargo.toml` and `Cargo.lock`, or of the crate `yuna-kms`, whose calls to the display are all that it runs of Yuna yet, and weekly: it takes GitHub's machines from no other push. It takes some two minutes and a quarter (2027-01-01). The first milestone that runs Yuna in it starts it on Yuna's code too.
- **CI also runs each Monday**, so that a project at rest still learns of a new advisory against its dependencies.
- **Neither CI nor a test uses a GPU**: they draw with the shell's own lavapipe.
- **Fuzzing runs weekly, ten minutes a target, never on a push**: what it finds is no fault of that push. An input that broke
  a target joins its seeds, which the tests replay.
