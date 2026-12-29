# Sourced by the laptop wrappers. The local file contains one SSH destination.
if [ -z "${KEPLER_HOST:-}" ]; then
    file=$(dirname "$0")/../config/jetson.local
    if ! [ -r "$file" ]; then
        echo 'Set KEPLER_HOST or copy config/jetson.example to config/jetson.local and edit it.' >&2
        exit 2
    fi
    KEPLER_HOST=$(cat "$file")
fi
case "$KEPLER_HOST" in
    ''|-*|*[!a-zA-Z0-9_@.:-]*) echo 'Invalid SSH destination' >&2; exit 2 ;;
esac
HOST=$KEPLER_HOST
