#!/bin/bash
# The operator runs this from the laptop. The SSH session stays attached.
set -euo pipefail
# Pure local replay. Never forward this mode or operator arguments to SSH.
if [[ ${1:-} == --simulate-laser ]]; then
    [[ $# == 1 ]] || { echo 'Usage: scripts/full-test.sh --simulate-laser' >&2; exit 2; }
    cd "$(dirname "$0")/.."
    echo 'SIM ONLY. Synthetic camera, feedback, serial link and firmware gate. Faults are injected deliberately.'
    cargo test --offline --locked --no-default-features -p kepler --lib \
        agent::pointing::tests::simulated_pointing_demo -- --exact --nocapture 2>&1 |
        awk '/^SIM ONLY:/{print; next} /^test result: ok\. 1 passed;/{passed=1}
             {detail=detail $0 ORS}
             END{if (!passed) {print detail; exit 1} print "SIM ONLY: replay passed. No optical output verified."}'
    exit
fi
if [[ ${1:-} != --on-jetson ]]; then . "$(dirname "$0")/jetson-host.sh"; fi
if [[ ${1:-} == --check-view && $# == 1 ]]; then
    exec ssh -tt "$HOST" 'set -eu; . ~/.cargo/env; export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6; export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"; cd ~/Kepler; if [ -f "$HOME/.kepler.lock" ]; then exec 9<"$HOME/.kepler.lock"; flock -n 9 || { echo "Kepler busy"; exit 1; }; fi; exec target/release/examples/laser_calibrate --check-view'
fi
robot=0
if [[ ${1:-} == --on-jetson ]]; then robot=1; shift; fi
if [[ ${1:-} == --vision-local || ${1:-} == --vision-live ]]; then
    vision=$1
    seconds=${2:-420}
    if [[ $# -gt 2 || ! $seconds =~ ^[1-9][0-9]{0,2}$ ]]; then echo "Use a duration of 1 through 999 seconds"; exit 2; fi
    if (( ! robot )); then
        echo 'Keep motor power OFF. No serial ports. Label each action by typing its name and pressing Enter at onset. Type end to stop.'
        if [[ $vision == --vision-live ]]; then
            echo 'Live mode sends wake clips for transcription and shares audio, video and requested picture details with OpenAI during conversation.'
        else
            echo 'Local mode uses the camera and local models only.'
        fi
        exec ssh -tt "$HOST" "cd ~/Kepler && exec scripts/full-test.sh --on-jetson $vision $seconds"
    fi
    . ~/.cargo/env
    export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
    export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    cd "$HOME/Kepler"
    exec 9>"$HOME/.kepler.lock"
    flock -n 9 || { echo "Kepler busy"; exit 1; }
    for exe in /proc/[0-9]*/exe; do
        path=$(readlink "$exe" 2>/dev/null) || continue
        case "$path" in "$PWD"/target/*) echo "Kepler busy"; exit 1 ;; esac
    done
    exec target/release/kepler --companion run "$seconds" "$vision"
fi
if [[ ${1:-} == --check-look ]]; then
    if (( ! robot )); then
        if [[ $# != 2 || -z ${2:-} ]]; then echo 'Usage: scripts/full-test.sh --check-look "Question"' >&2; exit 2; fi
        # Treat the question as data, never part of a remote shell command.
        printf '%s' "$2" | ssh -T "$HOST" 'cd ~/Kepler && exec scripts/full-test.sh --on-jetson --check-look'
        exit
    fi
    . ~/.cargo/env
    export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
    export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    cd "$HOME/Kepler"
    exec 9>"$HOME/.kepler.lock"
    flock -n 9 || { echo "Kepler busy"; exit 1; }
    for exe in /proc/[0-9]*/exe; do
        path=$(readlink "$exe" 2>/dev/null) || continue
        case "$path" in "$PWD"/target/*) echo "Kepler busy"; exit 1 ;; esac
    done
    exec target/release/kepler --check-look
fi
mode=${1:-}
case "$mode" in
    --check|--calibrate|--supervised|--no-laser) shift ;;
    *) echo "Use scripts/companion-demo.sh [--check | --calibrate | --run [minutes] [pan-deg]]" >&2; exit 2 ;;
esac
if ((robot)); then laptop=${1:-}; shift || exit 2; fi
minutes=${1-8}
pan=${2-90}
if ! [[ $# -le 2 && $minutes =~ ^[1-9][0-9]?$ && $pan =~ ^[1-9][0-9]$ && $pan -le 90 ]]; then
    echo "Expected 1..99 minutes and 10..90 degrees" >&2; exit 2
fi
cd "$(dirname "$0")/.."
if [[ -n ${KEPLER_CHALLENGES:-} ]]; then
    [[ $KEPLER_CHALLENGES =~ ^research/challenges/[a-z0-9_-]+\.json$ && -f $KEPLER_CHALLENGES ]] || { echo "Missing or invalid challenge list" >&2; exit 2; }
fi
commit=$(git rev-parse HEAD)
[[ $commit =~ ^[a-f0-9]{40}$ && -z $(git status --porcelain --untracked-files=no) ]] || { echo "Uncommitted source. Refusing."; exit 1; }
if (( ! robot )); then
    echo "Laptop commit $commit"
    if [[ $mode != --check ]]; then
        echo "The head turns up to $pan degrees each side. Watch the cables and keep both power switches in reach."
        if [[ $mode != --no-laser ]]; then
            echo "The laser may point at people and what they hold, never at the eyes, and never on animals. Never look into it."
        fi
        if [[ $mode != --calibrate ]]; then
            cat <<'ACTIONS'
Get everyone's consent. Speech, and in a conversation audio, video and pictures, go to OpenAI.
Say "Hey Kepler", then for example:
  "Can you see me?"  "Scan the area."  "Where is the lamp?"  "Look at the kitchen."  "Point at me."  "Laser aus."
  "Look left forty degrees."  "What am I holding?"  "Follow my left hand."  "Remind me in five minutes."
Stop with Ctrl-C here, or scripts/companion-demo.sh --stop in another terminal.
ACTIONS
        fi
    fi
    tty=-tt
    [[ $mode != --check ]] || tty=-T
    exec ssh "$tty" -o BatchMode=yes -o ConnectTimeout=8 "$HOST" "cd ~/Kepler && ${KEPLER_CHALLENGES:+KEPLER_CHALLENGES=$KEPLER_CHALLENGES }exec scripts/full-test.sh --on-jetson $mode $commit $minutes $pan"
fi
. ~/.cargo/env
export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
export LD_LIBRARY_PATH="$OB_SDK_ROOT/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cd "$HOME/Kepler"
umask 077
if [[ $mode != --check ]]; then
    exec 9>"$HOME/.kepler.lock"
elif [[ -e $HOME/.kepler.lock ]]; then
    exec 9<"$HOME/.kepler.lock"
fi
if [[ -e $HOME/.kepler.lock ]]; then flock -n 9 || { echo "Busy. Another Kepler process holds the lock."; exit 1; }; fi
if systemctl --user is-active --quiet kepler.service; then echo "Kepler service active"; exit 1; fi
echo "Jetson commit $commit"
mismatch=0
for file in kepler neck-tool laser-tool examples/laser_calibrate examples/companion_test; do
    binary="target/release/$file"
    [[ -x $binary ]] || { echo "Missing $file"; exit 1; }
    # Never run an old, unidentified program with an unfamiliar argument.
    build=$(cat "$binary.build-id" 2>/dev/null || true)
    hash=$(sha256sum "$binary" | cut -d' ' -f1)
    echo "$file build $build observed sha256=$hash"
    # A later commit may only have changed documents or scripts.
    built=${build%% *}
    if ! [[ $built =~ ^[a-f0-9]{40}$ && $build == "$built $hash" && $commit == "$laptop" ]] ||
       ! git diff --quiet "$built" "$commit" -- crates Cargo.toml Cargo.lock .cargo; then mismatch=1; fi
done
if ((mismatch)); then echo "Build or commit mismatch. No devices opened."; exit 1; fi
for cmd in arecord aplay; do command -v "$cmd" >/dev/null || { echo "Missing $cmd"; exit 1; }; done
for app in kepler companion_test live_test video_test laser_calibrate laser-tool neck-tool follow_test owner_stress camera_test detect_test person_test owner_check servo_status assign_tilt_id voice_test vad_check arecord aplay; do
    if pgrep -x "$app" >/dev/null; then echo "Busy. $app is running."; exit 1; fi
done
# Linux truncates process names. Also match binaries by their executable paths.
for exe in /proc/[0-9]*/exe; do
    path=$(readlink "$exe" 2>/dev/null) || continue
    case "$path" in
        "$PWD"/target/*) echo "Busy. Another Kepler executable is running."; exit 1 ;;
    esac
done
if [[ $mode == --check ]]; then
    echo "Software check only. No devices opened."
    if [[ -r $HOME/companion.log ]] && grep -q '^FEATURE neck_scan failed ' "$HOME/companion.log"; then
        echo "Previous neck preflight failed. Device response is still unverified."
    fi
    exec target/release/kepler --check-companion
fi
if command -v fuser >/dev/null; then
    while IFS= read -r port; do
        if [[ -e $port ]] && fuser -s "$port"; then echo "Busy. Serial device already open."; exit 1; fi
    done < <(awk -F'"' '/^\[/ {check=($0 ~ /^\[(neck|laser)\]/)} check && /^device *=/ && $2 ~ /^\/dev\/serial\/by-id\// {print $2}' config/kepler.toml)
fi
mkdir -p "$HOME/.kepler-runs"
dir=$(mktemp -d "$HOME/.kepler-runs/XXXXXXXXXXXX")
export KEPLER_RUN_DIR=$dir
id=${dir##*/}
log=$dir/run.log
echo "Run $id log $log"
echo "RUN $id BEGIN" >"$log"
inode=$(stat -Lc '%d:%i' "$log")
if [[ -f $HOME/companion.log && ! -L $HOME/companion.log ]]; then
    mv "$HOME/companion.log" "$HOME/companion.previous.$(date +%s%N).log"
fi
ln -sfn "$log" "$HOME/companion.log"
marker=$HOME/.kepler-full-test
printf '%s %s %s\n' "$$" "$id" "$inode" >"$dir/marker"
mv "$dir/marker" "$marker"
echo "FEATURE idle ok 0" >>"$log"
child=
cancel=0
current=
# Bash interrupts wait for each trapped signal, even while the child is
# still parking. Never inspect torque evidence until the child is reaped.
wait_for_phase(){
    local result
    while :; do
        result=0
        wait "$child" || result=$?
        if ! kill -0 "$child" 2>/dev/null; then break; fi
    done
    child=
    return "$result"
}
interrupt(){
    cancel=1
    if [[ -n $child ]]; then kill -INT "$child" 2>/dev/null || true; fi
}
finish(){
    local code=$?
    trap - EXIT
    trap '' HUP INT TERM
    if [[ -n $child ]]; then
        interrupt
        wait_for_phase || true
    fi
    if [[ -n $current ]]; then
        echo "FEATURE $current failed $(( $(date +%s%3N)-since )) exit=$code" >>"$log"
        tail -n 10 "$log" | grep -Ev '^(Parked:|Torque off confirmed|NECK:)' >&2 || true
    fi
    rm -f -- "$dir/ready" "$dir/view"
    if [[ -L $log || $(stat -Lc '%d:%i' "$log" || :) != "$inode" ]]; then
        echo "Missing or replaced run log. Switch off 12 V and pointer USB NOW." >&2; exit 1
    fi
    echo "RUN $id END" >>"$log"
    sha256sum "$log" >"$dir/complete"
    target/release/kepler --summary "$log" || code=1
    target/release/kepler --run-status "$log" "$id" >/dev/null || code=1
    : >"$marker"
    exit "$code"
}
trap interrupt HUP INT TERM
trap finish EXIT
begin(){
    if ((cancel)); then exit 130; fi
    current=$1
    since=$(date +%s%3N)
    echo "FEATURE $current start 0" >>"$log"
    echo "Checking $current"
}
passed(){
    echo "FEATURE $current ok $(( $(date +%s%3N)-since ))" >>"$log"
    current=
    if ((cancel)); then exit 130; fi
}
begin readiness
target/release/kepler --check-companion 2>&1 | tee -a "$log"
passed
begin neck_scan
scan_rc=0
target/release/neck-tool scan --first 1 --last 2 >>"$log" 2>&1 || scan_rc=$?
if ((scan_rc)) || ! grep -Fxq 'scanned IDs 1..=2: 2 answered' "$log"; then
    if grep -Fxq 'scanned IDs 1..=2: 0 answered' "$log"; then
        reason="Neither servo replied. Check the separate 12 V supply, adapter and bus wiring with power isolated."
    elif grep -Fxq 'scanned IDs 1..=2: 1 answered' "$log"; then
        reason="Only one servo replied. Review the missing ID and its cable with power isolated."
    else
        reason="Neck scan failed or reply incomplete. Verify the configured adapter and both servo IDs."
    fi
    echo "$reason No arming requested." | tee -a "$log" >&2
    exit 1
fi
passed
begin devices
target/release/kepler --check-devices >>"$log" 2>&1
passed
launch(){
    set +m
    setsid env --default-signal=INT,HUP,TERM "$@" </dev/null >>"$log" 2>&1 &
    child=$!
    if ((cancel)); then interrupt; fi
}
flag=--full-test-no-laser
if [[ $mode == --supervised ]] && grep -Fqx 'Laser calibration saved.' "$log"; then
    echo "Using the saved laser calibration."
    flag=--supervised
elif [[ $mode != --no-laser ]]; then
    begin calibration
    echo "PHASE calibration" >>"$log"
    echo "Laser calibration, up to two minutes. Stay out of the camera view, behind Kepler is fine."
    launch target/release/examples/laser_calibrate --watch-wires --pan-deg "$pan"
    rc=0
    wait_for_phase || rc=$?
    grep -E '^(CALIBRATION|DOT|VIEW|Fit|Not enough|Config backup|Error:| +[0-9]+: )' "$log" || :
    if ((cancel)); then exit 130; fi
    target/release/kepler --torque-status "$log" >/dev/null
    if ((rc==0)) && [[ -s $dir/calibrated ]] && grep -qx 'LASER controller verified OFF' "$log"; then
        passed
        flag=--supervised
    elif [[ $mode == --supervised ]] && grep -q '^CALIBRATION safe fallback:' "$log" && grep -qx 'LASER controller verified OFF' "$log"; then
        echo "FEATURE calibration failed $(( $(date +%s%3N)-since )) unusable" >>"$log"
        echo "LASER skipped: no calibration" | tee -a "$log"
        current=
    else
        echo "Calibration or shutdown fault. See $log." >&2
        exit 1
    fi
    if [[ $mode == --calibrate ]]; then exit 0; fi
else
    echo "LASER skipped: disabled" >>"$log"
fi
echo "Starting. $minutes minutes, $pan degrees each side."
begin companion
echo "PHASE companion" >>"$log"
extra=()
if [[ ${KEPLER_CHALLENGES:-} =~ ^research/challenges/[a-z0-9_-]+\.json$ ]]; then extra=(--challenges "$KEPLER_CHALLENGES"); echo "Test mode with $KEPLER_CHALLENGES. Results in $dir/challenges.jsonl"; fi
launch target/release/kepler --companion run "$((minutes*60))" --pan-deg "$pan" "$flag" "${extra[@]}"
# A head left turned by a safety stop is centred first, up to 20 s.
deadline=$((SECONDS+90))
ready=0
failed=0
failure='^(VOICE STOPPED|SAFETY STOP|NECK:|FEATURE perception failed|LASER OFF unconfirmed)'
while kill -0 "$child" 2>/dev/null && (( ! cancel )); do
    if grep -Eq "$failure" "$log" || (( ! ready && SECONDS >= deadline )); then
        failed=1
        echo "Companion health failure or startup timeout. See $log."
        interrupt
        break
    fi
    if (( ! ready )) && grep -Fqx 'Live voice ready.' "$log" && grep -q '^Head: waiting' "$log" &&
       grep -q '^FEATURE perception ok ' "$log" && grep -q '^FEATURE preview ok ' "$log" &&
       ! grep -Eq "$failure" "$log"; then
        echo "Companion ready. The head is powered."
        : >"$dir/ready"
        ready=1
    fi
    sleep 0.2 || true
done
rc=0
wait_for_phase || rc=$?
if grep -Eq "$failure" "$log" || ((rc || failed || (! ready && ! cancel))); then exit 1; fi
# A stop the user asked for is a normal end.
cancel=0
passed
