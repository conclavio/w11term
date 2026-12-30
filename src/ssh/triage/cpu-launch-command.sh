set -eu
work=$1
seconds=$2
file_limit=$3
core_limit=$4
shift 4
ulimit -Sf "$file_limit"
ulimit -Sc "$core_limit"

# timeout starts its own process group. Remove lingering children in that
# group even if the foreground workload returned before its deadline.
job= monitor=
cleanup() {
    trap '' HUP TERM PIPE
    if [[ -n $monitor ]]; then
        kill -TERM "$monitor" 2>/dev/null || :
        wait "$monitor" 2>/dev/null || :
    fi
    if [[ -n $job ]]; then
        kill -TERM "$job" 2>/dev/null || :
        wait "$job" 2>/dev/null || :
        kill -KILL -- "-$job" 2>/dev/null || :
    fi
}
trap cleanup EXIT
trap 'exit 1' HUP TERM PIPE
exec 8<&0
timeout -k 2s -- "${seconds}s" /bin/bash -c '
    work=$1
    shift
    # A trapped TERM is deferred while Bash waits for a foreground process.
    # Let timeout enforce its grace period, even if the command handles TERM.
    trap "exit 143" TERM
    status=0
    "$@" </dev/null >/dev/null 2>&1 || status=$?
    printf "exit\t%s\n" "$status" > "$work/exited"
' w11term-workload "$work" "$@" </dev/null 8<&- &
job=$!
(
    if IFS= read -r request <&8; then
        [[ $request == stop ]] || exit 0
        : > "$work/stop-requested"
    elif [[ /proc/self/fd/8 -ef /dev/null ]]; then
        exit 0
    else
        : > "$work/disconnected"
    fi
    kill -TERM "$job" 2>/dev/null || :
) &
monitor=$!
exec 8<&-
status=0
wait "$job" || status=$?
kill -KILL -- "-$job" 2>/dev/null || :
job=
kill -TERM "$monitor" 2>/dev/null || :
wait "$monitor" 2>/dev/null || :
monitor=
[[ ! -e $work/disconnected ]] || exit 1
# The wrapper reports success for every ordinary return. Its separate
# status record can therefore distinguish exit 124 or 137 from timeout.
if [[ $status == 0 && -s $work/exited ]]; then
    mv -- "$work/exited" "$work/outcome"
elif [[ -f $work/stop-requested && ( $status == 124 || $status == 143 || $status == 137 ) ]]; then
    # GNU timeout can also return 124 after receiving our explicit TERM.
    printf 'stopped\n' > "$work/outcome"
elif [[ $status == 124 || $status == 137 ]]; then
    printf 'timeout\n' > "$work/outcome"
else
    printf 'Could not launch the reviewed command (status %s).\n' "$status" >&2
    exit 2
fi
