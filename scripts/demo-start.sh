#!/bin/sh
# Start the companion demo on the Jetson. See scripts/demo-log.sh.
set -eu
. "$(dirname "$0")/jetson-host.sh"
ssh "$HOST" 'sh -s' <<'REMOTE'
set -eu
. ~/.cargo/env
export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
cd ~/Kepler
exec 9>"$HOME/.kepler.lock"
flock -n 9 || { echo "Another Kepler process holds the lock."; exit 1; }
if pgrep -x companion_test >/dev/null; then
    echo "companion_test is already running" >&2
    exit 1
fi

log=$HOME/companion.log
LD_LIBRARY_PATH=$OB_SDK_ROOT/lib setsid env --default-signal=INT ./target/release/examples/companion_test run >"$log" 2>&1 </dev/null &
pid=$!
for _ in $(seq 60); do
    sleep 1
    if ! kill -0 "$pid" 2>/dev/null; then
        echo "companion_test died during startup" >&2
        tail -n 25 "$log" >&2
        exit 1
    fi
    if grep -Eq '^(VOICE STOPPED|SAFETY STOP|Parking:|NECK:)' "$log"; then
        break
    fi
    if grep -Fxq 'Live voice ready.' "$log" &&
       grep -Eq '^\[head .* [1-9][0-9]*\.[0-9]+ fps,' "$log" &&
       kill -0 "$pid" 2>/dev/null; then
        echo "companion_test running; log: ~/companion.log"
        exit 0
    fi
done
echo "Startup unconfirmed; requesting stop. Check ~/companion.log for torque off." >&2
kill -INT "$pid" 2>/dev/null || true
tail -n 25 "$log" >&2
exit 1
REMOTE
