#!/usr/bin/env bash
# Runs the test machine (docs/rules/test-machine.md): a virtual machine with a played screen, without a
# window nor the GPU, on two processors. It needs Nix and /dev/kvm, no development shell:
#
#   scripts/desktop-tests.sh
#
# CI runs it unchanged (.github/workflows/desktop-tests.yml). The driver's log and the machine's journal go
# to target/desktop-tests, whether the story passes or fails; a machine that no longer answers leaves the log
# alone. `nix build .#checks.x86_64-linux.desktop-tests` runs the same story in Nix's sandbox, which keeps
# neither when it fails.
set -euo pipefail
cd "$(dirname "$0")/.."

# Without it, QEMU would play the processor too, many times slower, and the story would run out of time.
if [ ! -w /dev/kvm ]; then
    echo "/dev/kvm is missing, or closed to this user: the test machine needs it" >&2
    exit 2
fi

# One at a time for this user, whatever the checkout: the machine takes two processors.
exec 9>"${OWNER_RUNTIME_DIR:-/run/user/$(id -u)}/yuna-desktop-tests.lock"
if ! flock --nonblock 9; then
    echo "another test machine runs already" >&2
    exit 2
fi

out=$PWD/target/desktop-tests
rm -rf "$out"
mkdir -p "$out"
driver=$(nix build --no-update-lock-file --no-link --print-out-paths --max-jobs 1 --cores 2 \
    .#checks.x86_64-linux.desktop-tests.driver)
"$driver/bin/nixos-test-driver" --output_directory "$out" 2>&1 | tee "$out/driver.log"
