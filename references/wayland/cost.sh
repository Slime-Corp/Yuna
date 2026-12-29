#!/usr/bin/env bash
# What one message costs on Yuna's wire, on libwayland and on wayland-rs, in instructions of the processor and in
# allocations, read by valgrind: the machine's load does not change them. About half a minute:
#
#   nix develop .#parity -c references/wayland/cost.sh
#
# Each run is made twice, with 10,000 messages then 20,000: the difference leaves out the start.
set -euo pipefail
cd "$(dirname "$0")/../.."

target="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release --locked --manifest-path references/wayland/Cargo.toml --target-dir "$target" --example cost
folder="$(mktemp -d)"
trap 'rm -r "$folder"' EXIT

# The instructions, or the allocations and their bytes, of one run.
instructions() {
    valgrind --tool=callgrind --callgrind-out-file=/dev/null "$target/release/examples/cost" "$@" 2>&1 |
        sed -n 's/.*Collected : \([0-9]*\).*/\1/p'
}
allocations() {
    valgrind --leak-check=no "$target/release/examples/cost" "$@" 2>&1 |
        sed -n 's/.*total heap usage: \([0-9,]*\) allocs.* \([0-9,]*\) bytes allocated.*/\1 \2/p' | tr -d ,
}

runs=()
for kind in damage frame scale; do
    for wire in yuna libwayland wayland-rs; do
        "$target/release/examples/cost" "$wire" "$kind" 100
        for count in 10000 20000; do
            instructions "$wire" "$kind" "$count" >"$folder/$kind-$wire-$count-instructions" &
            runs+=($!)
            allocations "$wire" "$kind" "$count" >"$folder/$kind-$wire-$count-allocations" &
            runs+=($!)
        done
    done
    for run in "${runs[@]}"; do wait "$run"; done
    runs=()
done
printf '%-8s %-12s %14s %14s %8s\n' message wire instructions allocations bytes
for kind in damage frame scale; do
    for wire in yuna libwayland wayland-rs; do
        of() { cat "$folder/$kind-$wire-$1-$2"; }
        read -r few < <(of 10000 instructions)
        read -r many < <(of 20000 instructions)
        read -r few_made few_bytes < <(of 10000 allocations)
        read -r many_made many_bytes < <(of 20000 allocations)
        printf '%-8s %-12s %14d %14s %8d\n' "$kind" "$wire" $(((many - few) / 10000)) \
            "$(awk "BEGIN { print ($many_made - $few_made) / 10000 }")" $(((many_bytes - few_bytes) / 10000))
    done
done
