#!/bin/bash
# Keep the token and forwarding lifetime scoped to this SSH session.
set -euo pipefail
[[ $# == 0 ]] || exit 2
. "$(dirname "$0")/jetson-host.sh"
exec ssh -T -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o ServerAliveCountMax=2 \
  -L 127.0.0.1:8765:127.0.0.1:8765 "$HOST" 'bash -s' <<'REMOTE'
set -eu
umask 077
read -r pid id inode <"$HOME/.kepler-full-test"
[[ $pid =~ ^[0-9]+$ && $id =~ ^[a-zA-Z0-9]{12}$ && /proc/$pid/fd/9 -ef $HOME/.kepler.lock ]] || exit 1
dir="$HOME/.kepler-runs/$id"
[[ -e $dir/ready ]] || { echo "Wait for Companion ready"; exit 1; }
exec 8>"$dir/view.lock"
flock -n 8 || { echo "Viewer already active"; exit 1; }
token=$(tr -d '-' </proc/sys/kernel/random/uuid)
trap 'rm -f -- "$dir/view"' EXIT
trap 'exit 1' INT TERM HUP
printf %s "$token" >"$dir/view"
sleep 0.5
echo "Open http://127.0.0.1:8765/$token in a private browser window. Ctrl-C here closes the tunnel."
while [[ /proc/$pid/fd/9 -ef $HOME/.kepler.lock && -f $dir/ready ]]; do sleep 1; printf '\r'; done
REMOTE
