check_process
# The sentinel preserves final newlines for an exact path comparison.
target=$(readlink -n "$process/exe" 2>/dev/null && printf '.') ||
    fail 'The executable path is no longer readable.'
target=${target%.}
case "$target" in
    /*) ;;
    *) fail 'The process has no absolute executable path.' ;;
esac
check_process
[ -f "$target" ] && [ "$process/exe" -ef "$target" ] ||
    fail 'The executable was removed, replaced or is in a different filesystem view.'
printf '%s' "$target"
