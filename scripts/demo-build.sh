#!/bin/bash
# Jetson only. No configuration, device or cloud access.
set -euo pipefail
cd "$(dirname "$0")/.."
. ~/.cargo/env
export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
[[ $(uname -m) == aarch64 && -d $OB_SDK_ROOT/lib ]]
exec 9>"$HOME/.kepler.lock"
flock -n 9 || { echo "Busy"; exit 1; }
if systemctl --user is-active --quiet kepler.service; then echo busy; exit 1; fi
if ps -e -o comm= | grep -Ex "kepler|companion_test|laser-tool|neck-tool|video_test|arecord|aplay|cargo|rustc|laser_calibrate|live_test|camera_test|full-test.sh"; then echo busy; exit 1; fi
for exe in /proc/[0-9]*/exe; do p=$(readlink "$exe" || true); case "$p" in "$PWD"/target/*) echo busy; exit 1;; esac; done
commit=$(git rev-parse HEAD)
[[ -z $(git status --porcelain) ]]
targets=(--locked --offline --release -j2 -p kepler --features companion-video --bin kepler --example companion_test --example laser_calibrate -p laser --features laser/serial --bin laser-tool -p neck --features neck/provision --bin neck-tool)
cargo clippy "${targets[@]}" -- -D warnings
cargo build "${targets[@]}"
[[ $commit == "$(git rev-parse HEAD)" && -z $(git status --porcelain) ]]
for exe in kepler neck-tool laser-tool examples/laser_calibrate examples/companion_test; do
    binary="target/release/$exe"
    id=$("$binary" --build-id)
    [[ $id == "$commit" ]] || { echo "Wrong embedded build id for $exe"; exit 1; }
    echo "$id $(sha256sum "$binary" | cut -d' ' -f1)" >"$binary.build-id"
    echo "Verified $exe $id"
done
