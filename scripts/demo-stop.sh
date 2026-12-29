#!/bin/sh
# A stopped process alone is not evidence that the motors released.
set -eu
. "$(dirname "$0")/jetson-host.sh"
scope=any
if [ "${1:-}" = --full-only ]; then scope=full; fi
if result=$(ssh -o BatchMode=yes -o ConnectTimeout=5 "$HOST" "sh -s -- $scope" <<'REMOTE'
set -eu
. ~/.cargo/env
export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
log=$HOME/companion.log
release_status(){
    LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$HOME/Kepler/target/release/kepler" --torque-status "$log"
}
marker=$HOME/.kepler-full-test
if [ -s "$marker" ]; then
    read -r wrapper id inode <"$marker" || exit 1
    case "$wrapper" in ''|*[!0-9]*) exit 1;; esac
    if test -r "/proc/$wrapper/cmdline" &&
       tr '\000' '\n' <"/proc/$wrapper/cmdline" | grep -Fxq -- '--on-jetson' &&
       test "/proc/$wrapper/fd/9" -ef "$HOME/.kepler.lock"; then
        # Always request stop first, even if the run log has disappeared.
        kill -TERM "$wrapper"
        case "$id" in ''|*[!0-9a-zA-Z]*) exit 1;; esac
        test "${#id}" = 12 || exit 1
        dir=$HOME/.kepler-runs/$id
        log=$dir/run.log
        [ ! -L "$log" ] && [ -f "$log" ] || exit 1
        exec 8<"$log"
        test "$(stat -Lc '%d:%i' /proc/self/fd/8)" = "$inode" || exit 1
        for _ in $(seq 60); do
            if ! kill -0 "$wrapper" 2>/dev/null; then
                test -f "$dir/complete" && test ! -L "$log" && test "$log" -ef /proc/self/fd/8 || exit 1
                expected=$(cut -d' ' -f1 "$dir/complete")
                test "$(sha256sum /proc/self/fd/8 | cut -d' ' -f1)" = "$expected" || exit 1
                LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$HOME/Kepler/target/release/kepler" --run-status /proc/self/fd/8 "$id"
                exit
            fi
            sleep 1
        done
        exit 1
    fi
fi
[ "${1:-}" != full ] || exit 1
pid=$(pgrep -x companion_test) || exit 1
# Refuse to use an old log or stop multiple instances.
case "$pid" in *[!0-9]*) exit 1;; esac
test "/proc/$pid/fd/1" -ef "$log" || exit 1
kill -INT "$pid" || exit 1
for _ in $(seq 30); do
    if ! kill -0 "$pid" 2>/dev/null; then
        tail -n 25 "$log" | grep -Ev '^(Parked:|Torque off confirmed|NECK:)' >&2 || :
        release_status
        exit
    fi
    sleep 1
done
exit 1
REMOTE
); then
    case "$result" in
        *'
Laser controller OFF confirmed. Optical output unmeasured.'|*'
Laser not opened. Physical state unverified.')
            beam=$(printf '%s\n' "$result" | tail -n 1)
            result=$(printf '%s\n' "$result" | sed '$d')
            printf '%s\n' "$beam";;
        *) if [ "$scope" = full ]; then echo "Missing shutdown evidence. Cut 12 V and pointer USB NOW." >&2; exit 1; fi;;
    esac
    case "$result" in
        "Head was never armed in this run") printf '%s\n' "$result";;
        "Torque off confirmed on both servos."|"Parked: pan "*" tilt "*", torque off on both servos.")
            printf 'Torque off CONFIRMED — %s\n' "$result";;
        *) echo "Torque off NOT CONFIRMED. Switch the 12 V off by hand NOW. Disconnect pointer USB too." >&2; exit 1;;
    esac
else
    echo "Torque off NOT CONFIRMED. Switch the 12 V off by hand NOW. Disconnect pointer USB too." >&2
    exit 1
fi
