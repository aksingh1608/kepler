#!/bin/bash
# Without arguments: everything, with the laser, the live preview and 90 degrees.
set -euo pipefail
cd "$(dirname "$0")/.."
usage(){ echo "Usage: scripts/companion-demo.sh [--check | --calibrate | --run [minutes] [pan-deg] | --test [list] | --stop]" >&2; exit 2; }
case "${1:---run}" in
  --stop) [[ $# == 1 ]] || usage; exec scripts/demo-stop.sh --full-only ;;
  --check) [[ $# == 1 ]] || usage; exec scripts/full-test.sh --check ;;
  --calibrate) [[ $# == 1 ]] || usage; exec scripts/full-test.sh --calibrate 8 90 ;;
  --test) [[ $# -le 2 ]] || usage
    list=${2:-research/challenges/robot.json}
    [[ $list =~ ^research/challenges/[a-z0-9_-]+\.json$ && -f $list ]] || { echo "No such list $list" >&2; exit 2; }
    export KEPLER_CHALLENGES=$list; set -- 60 90 ;;
  --run) shift || true; [[ $# -le 2 ]] || usage ;;
  *) usage ;;
esac
# The preview needs a running companion. Try until it is ready.
preview(){
    local line url
    for ((i=0; i<100; i++)); do
        sleep 3
        while IFS= read -r line; do
            url=$(grep -o 'http://127.0.0.1:8765/[0-9a-f]*' <<<"$line") || continue
            echo "Live preview: $url"
            if command -v xdg-open >/dev/null; then xdg-open "$url" >/dev/null 2>&1 || true; fi
        done < <(scripts/demo-view.sh 2>/dev/null)
        if [[ -n ${url:-} ]]; then return; fi
    done
}
preview &
viewer=$!
trap 'pkill -P "$viewer" 2>/dev/null || true; kill "$viewer" 2>/dev/null || true' EXIT
rc=0
scripts/full-test.sh --supervised "${1-60}" "${2-90}" || rc=$?
exit "$rc"
