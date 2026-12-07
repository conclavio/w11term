set -eu

since=$1
last=$2
now=$(date +%s)
case "$now" in
    ''|*[!0-9]*)
        printf '%s\n' 'Could not read the current Unix time' >&2
        exit 1
        ;;
esac

# Do not follow future events. Allow the current second to finish so a
# fresh sample can include events that occurred during the same second.
[ "$since" -le "$now" ] || exit 0
[ "$last" -le "$now" ] || last=$now
exec env LC_ALL=C docker events \
    --since="$since" --until="${last}.999999999" \
    --filter=type=container --filter="container=$3" --format "$4"
