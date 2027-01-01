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

tid=
version=w11term-cpu-profile-v1
record_scope=(-p "$pid")
script_scope=(--pid "$pid" -F pid,time,event,ip,sym,dso)
if [[ $# != 9 ]]; then
    [[ $# == 11 && ${10} =~ ^[1-9][0-9]*$ ]] || fail 'Invalid thread target.'
    tid=${10}
    expected_thread=${11}
    [[ $expected_thread =~ ^[0-9]+$ || ( $mode == inspect && $expected_thread == - ) ]] \
        || fail 'A thread profile requires the reviewed thread start time.'
    version=w11term-cpu-thread-v1
    record_scope=(-t "$tid")
    script_scope=(--tid "$tid" -F tid,time,event,ip,sym,dso)
fi

read_thread() {
    local task="/proc/$pid/task/$tid" status stat_line fields
    # /proc/<non-leader-tid>/task is also accessible. Verify the actual
    # thread group in one status snapshot, even for a group leader target.
    local group=$'\nTgid:[ \t]+'"$pid"$'\n'
    # A failed $(< file) redirection can exit older Bash under errexit
    # before the error handler runs. Check cat's exit status instead.
    status=$(cat -- "$task/status" 2>/dev/null) || fail 'The selected thread is no longer visible in this process.'
    [[ $status =~ $group ]] || fail 'The thread does not belong to the selected PID.'
    stat_line=$(cat -- "$task/stat" 2>/dev/null) || fail 'The selected thread is no longer visible in this process.'
    read -r -a fields <<< "${stat_line##*) }"
    thread_started=${fields[19]-}
    [[ $thread_started =~ ^[0-9]+$ ]] || fail 'Could not read the thread start time.'
    [[ $expected_thread == - || $thread_started == "$expected_thread" ]] \
        || fail 'The target TID was reused. Preview the thread again.'
}

read_process() {
    local stat_line fields
    stat_line=$(cat -- "/proc/$pid/stat" 2>/dev/null) || fail 'The target process is no longer visible.'
    # The parenthesized comm can contain parentheses, spaces and newlines.
    local tail="${stat_line##*) }"
    read -r -a fields <<< "$tail"
    started=${fields[19]-}
    [[ $started =~ ^[0-9]+$ ]] || fail 'Could not read the process start time.'
    comm=${stat_line%") $tail"}
    comm=${comm#*\(}
    if [[ -n $tid ]]; then read_thread; fi
}

emit_process() {
    printf '%s\t%s\t' "$version" "$started"
    printf '%s' "$comm" | base64 -w 0
    if [[ -n $tid ]]; then printf '\t%s\t%s' "$tid" "$thread_started"; fi
    printf '\n'
}

ulimit -c 0
read_process
if [[ $mode == inspect ]]; then
    review_perf --no-inherit
    if [[ -n $tid ]]; then
        # The probe can span seconds. Reject a stale selection after it too.
        expected=$started
        expected_thread=$thread_started
        read_process
        [[ $started == "$expected" ]] || fail 'The target PID changed during the review.'
    fi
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
        -F "$frequency" --call-graph "$call_graph" "${record_scope[@]}" \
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
    exec perf script -i "$work/perf.data" "${script_scope[@]}"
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
