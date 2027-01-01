#!/usr/bin/env bash
# Runs every automated check of Yuna's definition of done (AGENTS.md), in one command:
#
#   nix develop -c scripts/check.sh
#
# CI runs every step of it, in the same shell (.github/workflows/ci.yml); a change of Markdown files
# alone runs `scripts/check.sh docs` instead (.github/workflows/docs.yml). The shell (flake.nix) gives the
# pinned toolchain and every tool used here. `cargo deny` needs the network to read the advisories;
# every other step works offline once the dependencies are fetched.
#
# Each check is a step with a name; `scripts/check.sh only <step>` runs one, which
# scripts/test-check.sh uses to prove that each stops what it guards against, and
# `scripts/check.sh except <step>...` runs the others: CI runs `wlcs` and each step of the tests in
# a job of its own, beside the rest, and scripts/test_workflows.py checks that every step is in one.
#
# `scripts/check.sh --fast` runs, before each commit, what takes about a minute, and ends by naming
# what it left out: it is never enough to push to `main` nor to say that the work is done
# (docs/rules/checks.md).
set -euo pipefail
cd "$(dirname "$0")/.."

# What Yuna writes itself beside the library that judges it (docs/rules/independence.md).
REFERENCES=(references/cursor references/dbus references/kms references/loop references/wayland)

step() { printf '\n==> %s\n' "$*"; }

# `rust-version` in Cargo.toml names the toolchain of rust-toolchain.toml (ADR-0016); Cargo cannot
# read one from the other, so this compares them. The workspace's lints (the `// SAFETY:` comment,
# documentation) reach only the crates that take them; a crate without these lines would escape
# them silently.
check_rules() {
    step "The workspace's own rules"
    local channel rust_version manifest
    channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
    rust_version=$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml)
    if [ -z "$channel" ] || [ "$channel" != "$rust_version" ]; then
        echo "rust-toolchain.toml names \"$channel\" but Cargo.toml's rust-version is \"$rust_version\""
        return 1
    fi
    for manifest in crates/*/Cargo.toml; do
        if ! grep -Pzq '\n\[lints\]\nworkspace = true\n' "$manifest"; then
            echo "$manifest lacks the lines \"[lints]\" and \"workspace = true\""
            return 1
        fi
    done
    # The tests, the examples and WLCS's shim drive Yuna through its interface, which names no
    # type of Smithay's (ADR-0146, ADR-0149): one that names Smithay would tie them to what
    # Stage 2a replaces. `smithay` as a whole word, so that an alias (`use smithay as sm;`) counts.
    local named
    if named=$(grep -rnw --include='*.rs' 'smithay' crates/yuna/tests crates/yuna/examples \
        crates/yuna-wlcs); then
        echo "the tests, the examples or WLCS's shim name Smithay:"
        echo "$named"
        return 1
    fi
    # The core asks no screen what it is (docs/rules/outputs.md): one file chooses the backend, and
    # none else names it.
    if named=$(grep -rnw --include='*.rs' 'yuna_headless' crates/*/src |
        grep -Ev '^crates/(yuna-headless/|yuna-core/src/compositor\.rs:)'); then
        echo "crates/yuna-core/src/compositor.rs alone names the headless backend:"
        echo "$named"
        return 1
    fi
    # The projects apart read Yuna's code with the versions it ships: the fuzz targets, which bring
    # what the owner accepted alone, and the references that judge what Yuna writes itself.
    follows_the_lock fuzz '^(arbitrary|jobserver|libfuzzer-sys|yuna-fuzz) '
    local project
    for project in "${REFERENCES[@]}"; do
        follows_the_lock "$project" '^yuna-[a-z]+-reference '
    done
}

# `follows_the_lock <project> <its own packages>`: the project's Cargo.lock holds nothing else that
# Yuna's does not.
follows_the_lock() {
    local project=$1 its_own=$2 other
    other=$(LC_ALL=C comm -13 <(locked_versions Cargo.lock) <(locked_versions "$project/Cargo.lock") |
        grep -Ev "$its_own" || true)
    if [ -n "$other" ]; then
        echo "$project/Cargo.lock holds what Cargo.lock does not:"
        echo "$other"
        echo "take Yuna's versions: cp Cargo.lock $project/ && cargo metadata --manifest-path $project/Cargo.toml"
        return 1
    fi
}

# Each package of a Cargo.lock, `name version`, sorted.
locked_versions() {
    awk -F'"' '/^name = /{name=$2} /^version = /{if (name) print name, $2; name=""}' "$1" |
        LC_ALL=C sort
}

check_format() {
    step "Formatting"
    cargo fmt --all --check
    cargo fmt --manifest-path fuzz/Cargo.toml --check
    local project
    for project in "${REFERENCES[@]}"; do
        cargo fmt --manifest-path "$project/Cargo.toml" --check
    done
}

lint_workspace() {
    step "Lints, warnings as errors"
    cargo clippy --workspace --all-targets --locked -- -D warnings
}

# Twice: the second with the parity script's canaries, code that only their feature compiles
# (ADR-0142's controls), so that it is linted too.
check_lints() {
    lint_workspace
    cargo clippy --workspace --all-targets --locked \
        --features yuna/parity-canary,yuna-layout/parity-canary,yuna-motion/parity-canary \
        -- -D warnings
    # The fuzz targets built from the tests' files: only their weekly run would tell that a change to
    # them broke one. The others read a module of `uwui-dbus` that `--cfg fuzzing` alone compiles, a flag
    # that would build every dependency again.
    cargo clippy --manifest-path fuzz/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-target}" \
        --bin configuration --bin edid --bin input --bin input_whole --bin requests --bin wire --locked -- -D warnings
    local project
    for project in "${REFERENCES[@]}"; do
        cargo clippy --manifest-path "$project/Cargo.toml" --target-dir "${CARGO_TARGET_DIR:-target}" \
            --all-targets --locked -- -D warnings
    done
}

# The crate map (ADR-0151): scripts/crate-map.py compares crates/map.toml with the code. It guards
# the crates' levels and the edges between them, the outside libraries' owners and lowest levels,
# each module's `unsafe` code, as rustc counts it, against its entry, every global of the map's
# crates, and the files of `yuna-core` that name Smithay; its header says what it cannot see. It runs
# clippy once more, its own flag (`--force-warn unsafe_code`) reaching the workspace's crates
# alone, so that the dependencies' builds are reused.
check_map() {
    step "The crate map: levels, libraries, unsafe code, globals (crates/map.toml)"
    python3 -I -B scripts/crate-map.py
}

# The tests in two steps of about the same length, which CI runs on two machines. The first runs
# the tests whose path holds one of these words, the second those whose path holds none: every test
# is in one of them and one alone, a new one included, whatever its crate. A test without cargo's
# harness reads no word, and runs in both. The words are modules of crates/yuna/tests/headless,
# whose tests take the longest.
FIRST_TESTS=(x11_ random_requests motion late_drawing captures)

check_first_tests() {
    step "Build and tests, the first half: ${FIRST_TESTS[*]}"
    cargo test --workspace --locked -- "${FIRST_TESTS[@]}"
}

check_other_tests() {
    step "Build and tests, the other half"
    local word others=()
    for word in "${FIRST_TESTS[@]}"; do others+=(--skip "$word"); done
    cargo test --workspace --locked -- "${others[@]}"
}

# The tests of the headless compositor again, its outputs on screens that take a frame, are busy and
# tell as a real one does (docs/rules/outputs.md): the same tests pass on both.
check_played_tests() {
    step "Tests on the played screens"
    # The program and the seats' init, which some of these tests start.
    cargo build --locked -p yuna -p yuna-process
    YUNA_PLAYED_SCREENS=1 cargo test -p yuna --locked --test headless
}

# The tests inside the crates' own sources, for `--fast`: those that start Yuna, its clients or real
# applications are in `crates/*/tests`, and take minutes.
test_units() {
    step "The crates' unit tests"
    cargo test --workspace --lib --bins --locked
}

# What Yuna writes itself beside the library that judges it (docs/rules/independence.md): both are
# given the same input, and must do the same. Each is a project of its own, so that no lock nor
# program of Yuna's holds the library for it.
check_references() {
    local project
    for project in "${REFERENCES[@]}"; do
        step "Yuna's own part beside the library that judges it: $project"
        cargo test --manifest-path "$project/Cargo.toml" --target-dir "${CARGO_TARGET_DIR:-target}" --locked
    done
}

# WLCS's tests that crates/yuna-wlcs/expected.txt expects to pass, against the module built here
# (ADR-0149): one that no longer passes, or a crash, a hang or a fault of the module in any of
# them, stops the check. CI's `wlcs` job runs this step, then every test, a new pass included
# (ci.yml). WLCS's runner is in a shell of its own (flake.nix), entered here unless it is this one.
# The module must be linked NODELETE (crates/yuna-wlcs/build.rs): unmapped as WLCS exits, it
# crashed the process under a thread it had started.
check_wlcs() {
    step "WLCS: the tests expected to pass"
    cargo build --locked -p yuna-wlcs
    local module="${CARGO_TARGET_DIR:-target}/debug/libyuna_wlcs.so"
    if ! readelf --dynamic "$module" | grep -q 'FLAGS_1.*NODELETE'; then
        echo "WLCS's module is not linked NODELETE: $module"
        return 1
    fi
    local shell=()
    [ -n "${YUNA_WLCS_RUNNER:-}" ] || shell=(nix develop --no-update-lock-file .#wlcs --command)
    "${shell[@]}" cargo run --locked -p yuna-bench -- wlcs check --listed
}

check_rustdoc() {
    step "Documentation, warnings as errors"
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
}

check_dependencies() {
    step "Dependencies: licences compatible with GPL-3.0-or-later, advisories, sources (deny.toml)"
    cargo deny --locked check
    cargo deny --locked --manifest-path fuzz/Cargo.toml --config deny.toml check
    local project
    for project in "${REFERENCES[@]}"; do
        cargo deny --locked --manifest-path "$project/Cargo.toml" --config deny.toml check
    done
}

check_links() {
    step "Links between the Markdown files"
    git ls-files -z '*.md' | xargs -0 lychee --offline --include-fragments --no-progress
}

# Every agent reads these files at each session's start, so their length is paid every time. The
# limits are the owner's project method's.
check_lengths() {
    step "Lengths of the files read at every session"
    local too_long=0 limits file most_lines most_words lines words
    for limits in "AGENTS.md 120 1500" "docs/PLAN.md - 1500"; do
        read -r file most_lines most_words <<<"$limits"
        lines=$(wc -l <"$file")
        words=$(wc -w <"$file")
        echo "$file: $lines lines, limit $most_lines; $words words, limit $most_words"
        if [ "$words" -gt "$most_words" ] || { [ "$most_lines" != - ] && [ "$lines" -gt "$most_lines" ]; }; then
            echo "$file is too long: move what is not a rule or a status to its home"
            too_long=1
        fi
    done
    [ "$too_long" -eq 0 ]
}

# The ADRs are those of their index, no more: a decision goes on its topic's page of rules
# (docs/rules/README.md). Each changelog fragment has its form (changelog.d/README.md), and each page
# of rules its own, naming only what exists. The scripts and their tests run with python3, on
# its standard library alone, isolated from the environment (-I) and writing no bytecode into the
# tree (-B).
ADRS=237
check_indexes() {
    step "ADRs, changelog fragments and pages of rules"
    local indexed held
    indexed=$(sed -n 's/^| \[[0-9]\{4\}\](\([^)]*\)) |.*/\1/p' docs/adr/README.md | sort)
    held=$(find docs/adr -mindepth 1 ! -name README.md -printf '%P\n' | sort)
    if [ "$held" != "$indexed" ] || [ "$(wc -l <<<"$indexed")" -ne "$ADRS" ]; then
        echo "docs/adr holds other files than the $ADRS ADRs of its index: no ADR is added any more; write the decision"
        echo "on its topic's page, docs/rules/"
        diff <(echo "$indexed") <(echo "$held") || true
        return 1
    fi
    python3 -I scripts/changelog.py
    python3 -I scripts/rules.py
}

# The scripts' own tests: the documents' scripts', the crate map's (scripts/test_crate_map.py, on
# fixtures, with no cargo), and the workflows' (scripts/test_workflows.py): CI's jobs run every step of
# this script, and the path filters of SlimeEngine's and Opium's leave out nothing they need.
check_script_tests() {
    step "Tests of the scripts: the documents', the crate map's and the workflows'"
    python3 -I -B -m unittest discover --start-directory scripts --pattern 'test_*.py'
}

# The documents' steps, then the code's: some whole, the lints and the tests in part, the others not at
# all, which its last lines say.
fast_checks() {
    local name not_run=()
    for name in "${DOCUMENT_STEPS[@]}" "${FAST_CODE_STEPS[@]}"; do run_step "$name"; done
    lint_workspace
    test_units
    for name in "${CODE_STEPS[@]}"; do
        case " ${FAST_CODE_STEPS[*]} lints first-tests other-tests " in
        *" $name "*) ;;
        *) not_run+=("$name") ;;
        esac
    done
    step "The fast checks passed, which is not the whole check"
    echo "Not run: ${not_run[*]}."
    echo "Run in part: lints, without the canaries' code, the fuzz targets nor the references; first-tests and other-tests, the unit tests alone."
    say_what_is_apart
    echo "Before a push to main, and to say that the work is done: scripts/check.sh"
}

DOCUMENT_STEPS=(links lengths indexes script-tests)
CODE_STEPS=(rules format lints map first-tests other-tests played-tests references wlcs rustdoc dependencies)
# Those of the code's steps that `--fast` runs whole.
FAST_CODE_STEPS=(rules format)

run_step() {
    case "$1" in
    rules) check_rules ;;
    format) check_format ;;
    lints) check_lints ;;
    map) check_map ;;
    first-tests) check_first_tests ;;
    other-tests) check_other_tests ;;
    played-tests) check_played_tests ;;
    references) check_references ;;
    wlcs) check_wlcs ;;
    rustdoc) check_rustdoc ;;
    dependencies) check_dependencies ;;
    links) check_links ;;
    lengths) check_lengths ;;
    indexes) check_indexes ;;
    script-tests) check_script_tests ;;
    *)
        echo "no step $1: ${CODE_STEPS[*]} ${DOCUMENT_STEPS[*]}" >&2
        return 2
        ;;
    esac
}

# What no step runs, since it needs a virtual machine: the change that touches it runs it too
# (docs/rules/test-machine.md).
say_what_is_apart() {
    echo "Left out: the test machine with its played screens, scripts/desktop-tests.sh, a job of its own in CI."
}

require_shell() {
    # Outside the shell, a wrong toolchain or a missing tool would fail late, or pass for the
    # wrong reason.
    : "${YUNA_DEV_SHELL:?run this script inside the development shell: nix develop -c scripts/check.sh}"
}

case "${1:-}" in
# The documents' checks alone, for a change of Markdown files only: what the Docs workflow runs
# (.github/workflows/docs.yml), with lychee and git from Nix.
docs)
    for name in "${DOCUMENT_STEPS[@]}"; do run_step "$name"; done
    step "The documents' checks passed"
    ;;
--fast)
    [ $# -eq 1 ] || { echo "usage: scripts/check.sh --fast" >&2; exit 2; }
    require_shell
    fast_checks
    ;;
only)
    [ $# -eq 2 ] || { echo "usage: scripts/check.sh only <step>" >&2; exit 2; }
    case " ${DOCUMENT_STEPS[*]} " in
    *" $2 "*) ;;
    *) require_shell ;;
    esac
    run_step "$2"
    ;;
except)
    shift
    [ $# -ge 1 ] || { echo "usage: scripts/check.sh except <step>..." >&2; exit 2; }
    require_shell
    for name in "$@"; do
        case " ${CODE_STEPS[*]} ${DOCUMENT_STEPS[*]} " in
        *" $name "*) ;;
        *) run_step "$name" ;; # refuses it, naming the steps
        esac
    done
    for name in "${CODE_STEPS[@]}" "${DOCUMENT_STEPS[@]}"; do
        case " $* " in
        *" $name "*) ;;
        *) run_step "$name" ;;
        esac
    done
    step "All checks passed but $*, left out"
    ;;
"")
    require_shell
    for name in "${CODE_STEPS[@]}" "${DOCUMENT_STEPS[@]}"; do run_step "$name"; done
    step "All checks passed"
    say_what_is_apart
    ;;
*)
    echo "usage: scripts/check.sh [--fast | docs | only <step> | except <step>...]" >&2
    exit 2
    ;;
esac
