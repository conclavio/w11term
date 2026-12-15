set -euo pipefail
# Bash defers this trap until the foreground perf process returns. Keep
# timeout's direct child alive for its shutdown grace and hard-kill deadline.
trap 'exit 143' TERM
work=$1
mode=$2
pid=$3
expected=$4
seconds=$5
frequency=$6
call_graph=$7
record_kib=$8
stacks_kib=$9

fail() {
    printf '%s\n' "$1" >&2
    exit 2
}

read_process() {
    local stat_line fields
    stat_line=$(< "/proc/$pid/stat") || fail 'The target process is no longer visible.'
    # The parenthesized comm can contain parentheses, spaces and newlines.
    local tail="${stat_line##*) }"
    read -r -a fields <<< "$tail"
    started=${fields[19]-}
    [[ $started =~ ^[0-9]+$ ]] || fail 'Could not read the process start time.'
    comm=${stat_line%") $tail"}
    comm=${comm#*\(}
}

emit_process() {
    printf 'w11term-cpu-profile-v1\t%s\t' "$started"
    printf '%s' "$comm" | base64 -w 0
    printf '\n'
}

ulimit -c 0
read_process
if [[ $mode == inspect ]]; then
    perf --version >/dev/null
    emit_process
    exit 0
fi
[[ $started == "$expected" ]] || fail 'The target PID was reused. Preview the process again.'

# Set a hard file-size limit for each phase. stdout and stderr are also bounded
# by the SSH client. Do not update the user's perf build-id cache.
record_status=0
(
    ulimit -f "$record_kib" || exit 2
    exec perf record --no-buildid-cache --no-inherit --all-user --user-callchains -e cpu-clock:u \
        -F "$frequency" --call-graph "$call_graph" -p "$pid" \
        -o "$work/perf.data" -- /bin/bash -c "$runner" w11term-cpu-window "$work" "$seconds" \
        "$record_kib" 0 sleep "$seconds"
) > /dev/null || record_status=$?
if [[ -f "$work/perf.data" && $(wc -c < "$work/perf.data") -ge $((record_kib * 1024)) ]]; then
    fail 'The perf recording reached its file size limit.'
fi
[[ $record_status -eq 0 && -s "$work/perf.data" ]] \
    || fail 'perf record failed to produce a profile. Check the perf diagnostics above.'
read_process
[[ $started == "$expected" ]] || fail 'The target PID changed during the profile.'

stack_error=
if ! (
    ulimit -f "$stacks_kib" || exit 2
    exec perf script -i "$work/perf.data" --pid "$pid" -F pid,time,event,ip,sym,dso
) > "$work/stacks"; then
    stack_error='perf script failed or reached the stack output limit.'
elif [[ $(wc -c < "$work/stacks") -ge $((stacks_kib * 1024)) ]]; then
    stack_error='The perf stacks reached their file size limit.'
fi
if [[ $mode == capture-raw ]]; then
    emit_perf_data "$work/perf.data"
elif [[ -n $stack_error ]]; then
    fail "$stack_error"
fi
emit_process
if [[ -f "$work/outcome" && $(< "$work/outcome") == stopped ]]; then
    printf 'w11term-cpu-profile-stopped-v1\n'
fi
if [[ -z $stack_error ]]; then
    cat -- "$work/stacks"
else
    printf '%s\n' "$stack_error" >&2
fi
printf '\nw11term-cpu-profile-end\n'
