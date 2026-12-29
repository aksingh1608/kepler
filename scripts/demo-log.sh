#!/bin/sh
# Follow the companion demo's log on the Jetson (Ctrl-C stops watching only).
set -eu
. "$(dirname "$0")/jetson-host.sh"
exec ssh "$HOST" 'tail -n 40 -F ~/companion.log'
