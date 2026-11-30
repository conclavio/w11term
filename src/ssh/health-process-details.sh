check_process
parent=$parent_pid
uid=$(awk '/^Uid:/ { print $2; exit }' "$process/status" 2>/dev/null) || uid=

# The sentinel prevents command substitution from stripping a path's final newline.
read_target() { readlink -n "$1" 2>/dev/null && printf '.'; }
exe=$(read_target "$process/exe") || exe=
exe=${exe%.}
cwd=$(read_target "$process/cwd") || cwd=
cwd=${cwd%.}
reachable=0
case "$cwd" in
    /*) if [ "$process/cwd" -ef "$cwd" ]; then reachable=1; fi ;;
esac
printf '%s\0' 'w11term-health-process-details-v2' "$parent" "$uid" "$exe" "$cwd" "$reachable" "$started"
if [ -r "$process/cmdline" ]; then
    printf '1\0'
    head -c "$3" "$process/cmdline"
else
    printf '0\0'
fi
check_process
