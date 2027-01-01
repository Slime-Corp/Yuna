#!/usr/bin/env bash
# What one message of a walk costs on Yuna's former client of D-Bus and on uwui-dbus, in instructions of the processor
# and in allocations, read by valgrind: the machine's load does not change them. Under a minute once built:
#
#   nix develop .#parity -c references/dbus/cost.sh
#
# `ask` writes a call; the others read an application's reply, `children` one of 100 children. Each run is made twice,
# with 1,000 messages then 2,000: the difference leaves out the start.
set -euo pipefail
cd "$(dirname "$0")/../.."

target="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --release --locked --manifest-path references/dbus/Cargo.toml --target-dir "$target" --example dbus_cost
cost="$target/release/examples/dbus_cost"
folder="$(mktemp -d)"
trap 'rm -r "$folder"' EXIT

# The instructions, or the allocations, of one run.
instructions() {
    valgrind --tool=callgrind --callgrind-out-file=/dev/null "$cost" "$@" 2>&1 |
        sed -n 's/.*Collected : \([0-9]*\).*/\1/p'
}
allocations() {
    valgrind --leak-check=no "$cost" "$@" 2>&1 |
        sed -n 's/.*total heap usage: \([0-9,]*\) allocs.*/\1/p' | tr -d ,
}

printf '%-9s %-7s %13s %12s\n' message client instructions allocations
for kind in ask role state name children; do
    for client in former uwui; do
        runs=()
        for count in 1000 2000; do
            instructions "$client" "$kind" "$count" >"$folder/instructions-$count" &
            runs+=($!)
            allocations "$client" "$kind" "$count" >"$folder/allocations-$count" &
            runs+=($!)
        done
        for run in "${runs[@]}"; do wait "$run"; done
        one() { echo $((($(<"$folder/$1-2000") - $(<"$folder/$1-1000")) / 1000)); }
        printf '%-9s %-7s %13d %12d\n' "$kind" "$client" "$(one instructions)" "$(one allocations)"
    done
done
