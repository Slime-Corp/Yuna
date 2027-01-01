#!/usr/bin/env bash
# Proves that each check of scripts/check.sh stops what it guards against
# ([ADR-0058](../docs/adr/0058-what-yuna-takes-from-the-owners-other-projects.md)):
#
#   nix develop -c scripts/test-check.sh
#
# It clones the last commit into a scratch folder, breaks the clone in one way at a time, runs the
# step that guards against it (`scripts/check.sh only <step>`) and expects that step to fail; the
# clone is put back after each. A step that passes on a broken clone is a check that stops
# nothing: the script then fails, naming it. It builds the clone in target/test-check, so that
# its cases share their builds; the first case of the tests takes minutes, as check.sh does.
# Run it after changing check.sh or a check, and before a release.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
: "${YUNA_DEV_SHELL:?run this script inside the development shell: nix develop -c scripts/test-check.sh}"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
scratch="$work/yuna"
git clone --quiet --no-hardlinks "$root" "$scratch"
export CARGO_TARGET_DIR="$root/target/test-check"

failures=()

# Every step check.sh knows is in one of its lists: a step left out of them would no longer run
# with the whole check, in CI, though `only` still runs it.
known=$(sed -n 's/^    \([a-z-]*\)) check_.*/\1/p' "$root/scripts/check.sh" | sort)
listed=$(sed -n 's/^[A-Z]*_STEPS=(\(.*\))$/\1/p' "$root/scripts/check.sh" | tr ' ' '\n' | sort)
if [ -z "$known" ] || [ "$known" != "$listed" ]; then
    echo "NOT RUN: check.sh's steps and the lists its whole run takes differ"
    failures+=("a step outside check.sh's lists")
fi

# One step of check.sh, or its fast checks for `--fast`.
run_check() {
    if [ "$1" = --fast ]; then scripts/check.sh --fast; else scripts/check.sh only "$1"; fi
}

# expect_stopped <step> <what is broken> <a pattern its failure prints> <command that breaks the
# clone>: the step must fail, and for this reason, its output holding the pattern (grep -E), so
# that a step failing for another, a network down for instance, is not taken for a stop.
expect_stopped() {
    local step=$1 what=$2 reason=$3 breaking=$4
    if ! (cd "$scratch" && eval "$breaking"); then
        echo "NOT BROKEN: the command that breaks the clone for $what failed"
        failures+=("$what (not broken)")
    elif [ -z "$(git -C "$scratch" status --porcelain)" ]; then
        # A pattern that the code has moved on from.
        echo "NOT BROKEN: the command that breaks the clone for $what changed nothing"
        failures+=("$what (not broken)")
    elif (cd "$scratch" && run_check "$step") >"$work/log" 2>&1; then
        echo "NOT STOPPED: $what passes the step $step"
        failures+=("$what ($step)")
    elif ! grep -Eq -- "$reason" "$work/log"; then
        echo "STOPPED FOR ANOTHER REASON: $what, by $step; its output lacks /$reason/:"
        tail -n 20 "$work/log"
        failures+=("$what ($step, another reason)")
    else
        echo "stopped by $step: $what"
    fi
    git -C "$scratch" checkout --quiet -- .
    git -C "$scratch" clean -fdq
}

expect_stopped rules "a rust-version other than the toolchain's" "rust-version is" \
    "sed -i 's/^rust-version = .*/rust-version = \"1.0.0\"/' Cargo.toml"
expect_stopped rules "a crate without the workspace's lints" "lacks the lines" \
    "sed -i '/^\[lints\]/,+1d' crates/yuna-motion/Cargo.toml"
expect_stopped rules "a fuzz target on another version than Yuna's" "holds what Cargo.lock does not" \
    "sed -i '/^name = \"calloop\"/{n;s/.*/version = \"0.0.1\"/}' fuzz/Cargo.lock"
expect_stopped rules "a reference on another version than Yuna's" "references/wayland/Cargo.lock holds what Cargo.lock does not" \
    "sed -i '/^name = \"rustix\"/{n;s/.*/version = \"0.0.1\"/}' references/wayland/Cargo.lock"
expect_stopped rules "a second reference on another version than Yuna's" "references/loop/Cargo.lock holds what Cargo.lock does not" \
    "sed -i '/^name = \"rustix\"/{n;s/.*/version = \"0.0.1\"/}' references/loop/Cargo.lock"
expect_stopped rules "a test naming Smithay" "name Smithay" \
    "printf 'use smithay::utils::Rectangle;\\n' >> crates/yuna/tests/headless/commands.rs"
expect_stopped rules "a test naming Smithay through an alias" "name Smithay" \
    "printf 'use smithay as sm;\\n' >> crates/yuna/tests/headless/commands.rs"
expect_stopped rules "WLCS's shim naming Smithay" "name Smithay" \
    "printf 'use smithay::utils::Rectangle;\\n' >> crates/yuna-wlcs/src/lib.rs"
expect_stopped rules "the core naming the headless backend" "compositor.rs alone names the headless backend" \
    "printf 'use yuna_headless::VirtualScreens;\\n' >> crates/yuna-core/src/output.rs"
expect_stopped wlcs "a WLCS test expected to pass that fails" "\\[pass\\] PrimarySelection.sink_can_listen" \
    "sed -i 's/^fail PrimarySelection.sink_can_listen$/pass PrimarySelection.sink_can_listen/' crates/yuna-wlcs/expected.txt"
expect_stopped wlcs "WLCS's outcomes recorded for another version" "\\[version\\]" \
    "sed -i 's/^wlcs main-.*$/wlcs 1.8.0/' crates/yuna-wlcs/expected.txt"
expect_stopped wlcs "WLCS's module not linked NODELETE" "not linked NODELETE" \
    "sed -i 's/-z,nodelete/-z,now/' crates/yuna-wlcs/build.rs"
expect_stopped format "code not formatted" "Diff in" \
    "printf 'fn  badly_formatted( ){}\n' >> crates/yuna-layout/src/lib.rs"
expect_stopped lints "a warning" "unused variable" \
    "printf '\n/// Unused.\npub fn warns() { let unused = 1; }\n' >> crates/yuna-layout/src/lib.rs"
expect_stopped lints "a warning in code only the parity canaries' feature compiles" "unused variable" \
    "printf '\n#[cfg(feature = \"parity-canary\")]\n/// Unused.\npub fn warns() { let unused = 1; }\n' >> crates/yuna-layout/src/lib.rs"
# The function expects `unsafe_code`, so that the lint this case proves is the one that stops it.
expect_stopped lints "an unsafe block without its SAFETY comment" "undocumented_unsafe_blocks|SAFETY" \
    "printf '\n/// Unsafe.\n#[expect(unsafe_code, reason = \"a case of test-check.sh\")]\npub fn reads() -> u8 { unsafe { *(&1u8 as *const u8) } }\n' >> crates/yuna-core/src/lib.rs"
expect_stopped lints "a module expecting unsafe code it does not hold (ADR-0151)" "lint expectation is unfulfilled" \
    "sed -i '1i #![expect(unsafe_code, reason = \"a case of test-check.sh\")]' crates/yuna-core/src/drawing/frames.rs"
expect_stopped lints "an expect of a lint without its reason" "allow_attributes_without_reason|without a reason" \
    "printf '\\n/// Nothing.\\n#[expect(dead_code)]\\nfn unused() {}\\n' >> crates/yuna-core/src/lib.rs"
expect_stopped lints "a thread_local! under another name (ADR-0151)" "disallowed macro .std::thread_local." \
    "printf '\nuse std::thread_local as per_thread;\nper_thread! {\n    /// A mark.\n    pub static MARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };\n}\n' >> crates/yuna-core/src/lib.rs"
# Every thread of Yuna's starts through `tasks::spawn` (ADR-0152).
expect_stopped lints "a thread started outside the table of tasks (ADR-0152)" "disallowed method .std::thread::spawn." \
    "printf '\n/// Starts a thread.\npub fn starts() { let _ = std::thread::spawn(|| ()); }\n' >> crates/yuna-core/src/lib.rs"
expect_stopped lints "a thread started outside the table of tasks, its builder aliased (ADR-0152)" "disallowed method .std::thread::Builder::spawn." \
    "printf '\nuse std::thread::Builder as Starter;\n/// Starts a thread.\npub fn starts() { let _ = Starter::new().spawn(|| ()); }\n' >> crates/yuna-core/src/lib.rs"
# The crate map (ADR-0151). A manifest edited here leaves Cargo.lock behind: `cargo metadata
# --no-deps` reads the manifests alone, so the map's reason is found and printed, and clippy then
# refuses the stale lock, which the step reports too.
expect_stopped map "a pure crate depending on another without its edge" "yuna-layout \\(level 1\\) depends on yuna-ipc \\(level 1\\)" \
    "sed -i 's|^yuna-types = { path = \"../yuna-types\" }$|&\nyuna-ipc = { path = \"../yuna-ipc\" }|' crates/yuna-layout/Cargo.toml"
expect_stopped map "a second crate depending on a library yuna-mcp owns" "yuna-wlcs depends on uwui-dbus, which yuna-mcp owns" \
    "sed -i 's|^tracing.workspace = true$|&\nuwui-dbus.workspace = true|' crates/yuna-wlcs/Cargo.toml"
expect_stopped map "rustix in a pure crate" "yuna-motion \\(level 1\\) depends on rustix, allowed from level 2" \
    "sed -i 's|^yuna-types = { path = \"../yuna-types\" }$|&\nrustix.workspace = true|' crates/yuna-motion/Cargo.toml"
expect_stopped map "one more unsafe block in a module listed" "dmabuf.rs holds 3 .unsafe., its entry 2" \
    "printf '\n/// Reads a byte.\npub(crate) fn reads() -> u8 {\n    // SAFETY: the pointer comes from a reference, alive for the read.\n    unsafe { *(&1u8 as *const u8) }\n}\n' >> crates/yuna-core/src/dmabuf.rs"
expect_stopped map "an unsafe block in a module not listed, with its expect" "frames.rs holds 1 .unsafe. without an entry" \
    "printf '\n/// Reads a byte.\n#[expect(unsafe_code, reason = \"a case of test-check.sh\")]\npub(crate) fn reads() -> u8 {\n    // SAFETY: the pointer comes from a reference, alive for the read.\n    unsafe { *(&1u8 as *const u8) }\n}\n' >> crates/yuna-core/src/drawing/frames.rs"
expect_stopped map "an allow of unsafe code" ".allow. names .unsafe_code." \
    "printf '\n/// Nothing.\n#[allow(unsafe_code)]\npub fn nothing() {}\n' >> crates/yuna-core/src/lib.rs"
expect_stopped map "a static not listed" ".static NEXT_RUN. is a global" \
    "printf '\n/// A count.\npub static NEXT_RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);\n' >> crates/yuna-core/src/lib.rs"
expect_stopped map "a static mut not listed" ".static mut HITS. is a global" \
    "printf '\n/// A count.\npub static mut HITS: u32 = 0;\n' >> crates/yuna-core/src/lib.rs"
# The program's root expects clippy's lint for fatal.rs's `thread_local!` (crates/yuna/src/main.rs).
expect_stopped map "a second thread_local! in yuna's program" "fatal.rs:[0-9]+: .static SECOND_MARK. is a global" \
    "printf '\nthread_local! {\n    /// A second mark.\n    static SECOND_MARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };\n}\n' >> crates/yuna/src/fatal.rs"
expect_stopped map "a global's entry that matches nothing" "the global GONE .* matches nothing" \
    "sed -i 's|^\\[globals.\"crates/yuna-process/src/process.rs\"\\]$|&\nGONE = { kind = \"process\", reason = \"a case of test-check.sh\" }|' crates/map.toml"
expect_stopped map "a new file of yuna naming Smithay" "named.rs:1 names Smithay without its entry" \
    "printf 'use smithay::utils::Rectangle;\n' > crates/yuna-core/src/named.rs"
# The map's other failures, each on the real workspace (its unit tests prove them on fixtures).
expect_stopped map "a crate of the workspace left out of the map" "the crate yuna-surfaces is in the workspace but not in crates/map.toml" \
    "sed -i '/^yuna-surfaces = /d' crates/map.toml"
expect_stopped map "the bench depending on a crate of Yuna's" "yuna-bench, outside the map, depends on yuna-types" \
    "sed -i 's|^serde_json.workspace = true$|&\nyuna-types = { path = \"../yuna-types\" }|' crates/yuna-bench/Cargo.toml"
expect_stopped map "a crate of the map depending on the bench beyond its tests" "yuna-wlcs depends on yuna-bench, a crate outside the map" \
    "sed -i 's|^tracing.workspace = true$|&\nyuna-bench = { path = \"../yuna-bench\" }|' crates/yuna-wlcs/Cargo.toml"
expect_stopped map "an edge the map refuses, by a build dependency" "yuna-layout \\(level 1\\) depends on yuna-ipc \\(level 1\\) by a build dependency" \
    "printf '\n[build-dependencies]\nyuna-ipc = { path = \"../yuna-ipc\" }\n' >> crates/yuna-layout/Cargo.toml"
expect_stopped map "an outside library the map does not list" "yuna-ipc depends on proptest, an outside library" \
    "sed -i 's|^yuna-types = { path = \"../yuna-types\" }$|&\nproptest.workspace = true|' crates/yuna-ipc/Cargo.toml"
expect_stopped map "a pure crate's root without its forbid" "the root of yuna-motion, a pure crate, lacks" \
    "sed -i '/^#!\\[forbid(unsafe_code)\\]$/d' crates/yuna-motion/src/lib.rs"
expect_stopped map "a module with fewer unsafe than its entry" "dmabuf.rs holds 2 .unsafe., fewer than its entry's 3" \
    "sed -i 's|^\"crates/yuna-core/src/dmabuf.rs\" = { count = 2 }$|\"crates/yuna-core/src/dmabuf.rs\" = { count = 3 }|' crates/map.toml"
expect_stopped map "an unsafe entry that matches nothing" "\\[unsafe-code\\] .crates/yuna-core/src/drawing/frames.rs. matches nothing" \
    "sed -i 's|^\\[unsafe-code\\]$|&\n\"crates/yuna-core/src/drawing/frames.rs\" = { count = 1 }|' crates/map.toml"
expect_stopped map "an unsafe entry in a pure crate" "in the .src/. of yuna-layout, which may not" \
    "sed -i 's|^\\[unsafe-code\\]$|&\n\"crates/yuna-layout/src/area.rs\" = { count = 1 }|' crates/map.toml"
expect_stopped map "two statics of one name in a file" "two statics named STARTING_OPEN_FILES_LIMIT in crates/yuna-process/src/process.rs" \
    "printf '\n/// Nothing.\npub(crate) fn again() {\n    static STARTING_OPEN_FILES_LIMIT: u8 = 0;\n    let _ = STARTING_OPEN_FILES_LIMIT;\n}\n' >> crates/yuna-process/src/process.rs"
expect_stopped map "a static named by a macro's argument" "is named by a macro's argument" \
    "printf '\nmacro_rules! counted {\n    (\$name:ident) => {\n        static \$name: u8 = 0;\n    };\n}\n' >> crates/yuna-core/src/lib.rs"
expect_stopped map "a Smithay entry for a file that no longer names it" "command.rs is listed under \\[smithay\\] but no longer names Smithay" \
    "sed -i '/^\\[smithay\\]\$/{n;s|^files = \\[$|&\n    \"crates/yuna-core/src/command.rs\",|}' crates/map.toml"
expect_stopped map "a new file of yuna naming wayland-rs" "named_wl.rs:1 names wayland-rs without its entry under \\[wayland-rs\\]" \
    "printf 'use wayland_server::DisplayHandle;\n' > crates/yuna-core/src/named_wl.rs"
expect_stopped map "a wayland-rs entry for a file that no longer names it" "command.rs is listed under \\[wayland-rs\\] but no longer names wayland-rs" \
    "sed -i '/^\\[wayland-rs\\]\$/{n;s|^files = \\[$|&\n    \"crates/yuna-core/src/command.rs\",|}' crates/map.toml"
expect_stopped map "a field added to State without an entry" "field .extra_field. of .State. has no entry under \\[state-fields\\]" \
    "sed -i 's|^    pub layer_shell: crate::layer_shell::LayerShell,$|&\n    pub extra_field: bool,|' crates/yuna-core/src/state.rs"
expect_stopped map "a field added to State without its reason" "lack a .reason., [0-9]+ from before M2.21 alone may" \
    "sed -i 's/^pub(crate) struct State {$/&\n    pub extra_field: bool,/' crates/yuna-core/src/state.rs && printf 'extra_field = { crate = \"yuna-core\", until = \"M2.19\" }\n' >> crates/map.toml"
expect_stopped map "a protocol module naming State" "layer_shell/place.rs:[0-9]+ names .State.: a protocol module" \
    "printf 'use crate::state::State;\n' >> crates/yuna-core/src/layer_shell/place.rs"
expect_stopped map "a state-fields entry for a field no longer on State" "field .gone_field. under \\[state-fields\\] .* is no longer on .State." \
    "printf 'gone_field = { crate = \"yuna-core\", until = \"M2.19\" }\n' >> crates/map.toml"
expect_stopped first-tests "a test of the first half that fails" "motion_broken::fails \\.\\.\\. FAILED" \
    "printf '\n#[cfg(test)]\nmod motion_broken { #[test] fn fails() { panic!(\"broken\") } }\n' >> crates/yuna-core/src/lib.rs"
expect_stopped other-tests "a test of the other half that fails" "test broken::fails \\.\\.\\. FAILED" \
    "printf '\n#[cfg(test)]\nmod broken { #[test] fn fails() { panic!(\"broken\") } }\n' >> crates/yuna-core/src/lib.rs"
expect_stopped played-tests "a test that passes on the virtual screens alone" "on_virtual_screens \\.\\.\\. FAILED" \
    "printf '\n#[test]\nfn on_virtual_screens() { assert!(std::env::var_os(\"YUNA_PLAYED_SCREENS\").is_none()); }\n' >> crates/yuna/tests/headless/main.rs"
expect_stopped first-tests "an image Yuna draws otherwise than the one held" "differs from its held image" \
    "cp crates/yuna/tests/captures/opaque_columns_at_1.png crates/yuna/tests/captures/fullscreen_at_1.png"
expect_stopped other-tests "the help changed without its contract's file (ADR-0079)" "differs from the contract" \
    "sed -i 's/Yuna, a Wayland compositor for Linux\./Yuna, a compositor./' crates/yuna/src/main.rs"
expect_stopped other-tests "a protocol offered that docs/protocols.md does not say (ADR-0058)" "docs/protocols.md" \
    "sed -i 's/^| viewporter | \`wp_viewporter\` | Offered, every client |/| viewporter | — | Not decided |/' docs/protocols.md"
expect_stopped references "a faulty message answered otherwise than libwayland does" "each_faulty_message_has_libwaylands_answer \\.\\.\\. FAILED" \
    "sed -i 's/^const INVALID_METHOD: u32 = .*;$/const INVALID_METHOD: u32 = 2;/' crates/yuna-wayland/src/wire/server.rs"
expect_stopped references "a source run after another disabled it, otherwise than by calloop" "the_same_callbacks_run_in_the_same_order \\.\\.\\. FAILED" \
    "sed -i 's/.filter(|entry| entry.enabled) else/.filter(|_| true) else/' crates/yuna-loop/src/event_loop.rs"
expect_stopped references "a cursor taken from another size than by libXcursor" "the_same_file_gives_the_same_pictures \\.\\.\\. FAILED" \
    "sed -i 's/its_size.abs_diff(size) < nearest/its_size.abs_diff(size) <= nearest/' crates/yuna-cursor/src/pictures.rs"
expect_stopped references "a field of the kernel's written at another place" "every_structure_and_number_is_the_kernels \\.\\.\\. FAILED" \
    "sed -i 's/^        min_width: u32,$/        min_width: u64,/' crates/yuna-kms/src/uapi.rs"
expect_stopped rustdoc "a broken link in the code's documentation" "Nowhere" \
    "printf '\n/// See [Nowhere].\npub fn documented() {}\n' >> crates/yuna-layout/src/lib.rs"
expect_stopped dependencies "a crate under a licence GPL-3.0-or-later cannot take" "BUSL" \
    "sed -i 's/^license.workspace = true/license = \"BUSL-1.1\"/' crates/yuna-layout/Cargo.toml"
expect_stopped links "a broken link between Markdown files" "nowhere.md" \
    "printf '\n[Nowhere](docs/nowhere.md)\n' >> README.md"
expect_stopped lengths "AGENTS.md past its length" "too long" \
    "printf 'word %.0s' \$(seq 2000) >> AGENTS.md"
expect_stopped lengths "AGENTS.md past its lines" "too long" \
    "printf 'word\n%.0s' \$(seq 120) >> AGENTS.md"
expect_stopped indexes "an ADR added" "no ADR is added any more" \
    "printf '# 9999. A decision\n\n- Status: Accepted\n- Date: 2026-11-17\n' > docs/adr/9999-a-decision.md"
expect_stopped indexes "an ADR added under a number already taken, and to the index" "no ADR is added any more" \
    "printf '# 0237. A decision\n' > docs/adr/0237-a-decision.md
    printf '| [0237](0237-a-decision.md) | A decision | Accepted |\n' >> docs/adr/README.md"
expect_stopped indexes "a changelog fragment badly named" "something.md" \
    "printf -- '- Something.\n' > changelog.d/something.md"
# The name is made here: written whole in this file, it would exist.
expect_stopped indexes "a page of rules that names what is gone" "nothing is named .MAX_[A-Z]" \
    "printf -- '- **Gone.** \`MAX_%s\` holds it.\n' HELD_NOWHERE >> docs/rules/agents-tools.md"
expect_stopped script-tests "SlimeEngine's job leaving out the drawing path" "files the job needs" \
    "sed -i 's|      - \"docs/\*\*\"|      - \"docs/**\"\n      - \"crates/yuna-core/src/drawing/render.rs\"|' .github/workflows/slimeengine.yml"
expect_stopped script-tests "Opium's job leaving out the drawing path" "files the job needs" \
    "sed -i 's|      - \"docs/\*\*\"|      - \"docs/**\"\n      - \"crates/yuna-core/src/drawing/render.rs\"|' .github/workflows/opium.yml"

expect_stopped script-tests "the test machine's job left asleep by a change of the machine" "test_every_file_of_the_test_machine_runs_its_job" \
    "sed -i '/desktop-tests\/\*\*/d' .github/workflows/desktop-tests.yml"
expect_stopped script-tests "a step that no job of CI runs" "each step runs in one job of CI" \
    "sed -i 's/except first-tests other-tests played-tests wlcs/except first-tests other-tests played-tests wlcs rustdoc/' .github/workflows/ci.yml"
expect_stopped script-tests "a scenario of the parity script that no job of CI runs" "each scenario runs in one job of CI" \
    "sed -i 's/scaled,many,input/scaled,many/' .github/workflows/ci.yml"
expect_stopped script-tests "a half of the tests that leaves out more than the other runs" "test_the_two_steps_of_the_tests_leave_none_out" \
    "sed -i 's/local word others=()/local word others=(--skip input_net)/' scripts/check.sh"

# The two halves of the tests, on the tests themselves: together they list what the whole list
# holds, each once. A test without cargo's harness lists nothing and is in none of the three.
tests_listed() {
    if ! (cd "$scratch" && cargo test --quiet --workspace --locked -- "$@" --list --format terse) \
        >"$work/listed" 2>"$work/log"; then
        echo "NOT LISTED: the tests of: ${*:-the whole}" >&2
        tail -n 20 "$work/log" >&2
        return 1
    fi
    sed -n 's/: test$//p' "$work/listed" | LC_ALL=C sort
}
eval "$(sed -n '/^FIRST_TESTS=(.*)$/p' "$root/scripts/check.sh")"
others=()
for word in "${FIRST_TESTS[@]}"; do others+=(--skip "$word"); done
tests_listed >"$work/tests"
tests_listed "${FIRST_TESTS[@]}" >"$work/first"
tests_listed "${others[@]}" >"$work/other"
if [ ! -s "$work/first" ] || [ ! -s "$work/other" ] ||
    ! LC_ALL=C sort "$work/first" "$work/other" | cmp - "$work/tests"; then
    echo "NOT RUN: the two halves of the tests are not the whole"
    failures+=("the tests' two halves")
else
    echo "the tests' two halves: $(wc -l <"$work/first") and $(wc -l <"$work/other") tests, $(wc -l <"$work/tests") in all"
fi

# The fast checks run what they say, and name every step that they leave out, whole or in part. The
# code that breaks the clone is formatted, or they would stop at the format before the check meant.
expect_stopped --fast "a document too long, with the fast checks" "too long" \
    "printf 'word\n%.0s' \$(seq 120) >> AGENTS.md"
expect_stopped --fast "code not formatted, with the fast checks" "Diff in" \
    "printf 'fn  badly_formatted( ){}\n' >> crates/yuna-layout/src/lib.rs"
expect_stopped --fast "a warning, with the fast checks" "unused variable" \
    "printf '\n/// Unused.\npub fn warns() {\n    let unused = 1;\n}\n' >> crates/yuna-layout/src/lib.rs"
expect_stopped --fast "a unit test that fails, with the fast checks" "panicked.*broken|broken.*FAILED|fails \\.\\.\\. FAILED" \
    "printf '\n#[cfg(test)]\nmod broken {\n    #[test]\n    fn fails() {\n        panic!(\"broken\")\n    }\n}\n' >> crates/yuna-layout/src/lib.rs"
if ! (cd "$scratch" && scripts/check.sh --fast) >"$work/log" 2>&1; then
    echo "NOT PASSED: the fast checks fail on the clone as it is:"
    tail -n 20 "$work/log"
    failures+=("the fast checks (on the clone as it is)")
fi
for name in $(sed -n 's/^CODE_STEPS=(\(.*\))$/\1/p' "$root/scripts/check.sh"); do
    if ! grep -q "^FAST_CODE_STEPS=(.*\b$name\b.*)" "$root/scripts/check.sh" &&
        ! grep -Eq "^(Not run|Run in part): .*\b$name\b" "$work/log"; then
        echo "NOT SAID: the fast checks leave out the step $name without saying so"
        failures+=("$name (left out by the fast checks, unsaid)")
    fi
done

if [ ${#failures[@]} -gt 0 ]; then
    printf '\nChecks that stopped nothing:\n'
    printf -- '- %s\n' "${failures[@]}"
    exit 1
fi
printf '\nEvery check stopped what it guards against.\n'
