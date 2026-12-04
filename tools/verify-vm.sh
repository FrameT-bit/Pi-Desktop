#!/usr/bin/env bash
# Run inside a disposable VM; never fall back to the operator's display.
set -euo pipefail
if ! systemd-detect-virt --vm --quiet; then
    echo "This suite must run inside a virtual machine." >&2
    exit 1
fi
cd "$(dirname "$0")/.."
out="${PI_DESKTOP_VM_ARTIFACTS:-/artifacts/pi-desktop}"
mkdir -p "$out"
trap 'test ! -f .tools/qa-headless.log || cp .tools/qa-headless.log "$out/compositor.log"' EXIT
{
    systemd-detect-virt
    uname -sr
    rustc --version
    cargo --version
    pkg-config --modversion gtk4 libadwaita-1
} > "$out/environment.log"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
export GSK_RENDERER=cairo
cargo test --locked -- --test-threads=1 2>&1 | tee "$out/unit-tests.log"
python3 tools/verify-ui-headless.py --output "$out/ui" "$@" 2>&1 | tee "$out/ui-tests.log"
