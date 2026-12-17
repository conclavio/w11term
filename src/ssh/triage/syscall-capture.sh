# w11term-syscall-capture-v1
# w11term-tool-probe
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
unset CDPATH
mode=$1 seconds=$2 bytes=$3 string_size=$4 filter=$5 directory=$6
program=$7 expected_dir=$8 expected_program=$9
shift 9
identity=$1 job=$2
shift 2

fail() { printf '%s\n' "$*" >&2; exit 2; }
[[ $(uname -s) == Linux ]] || fail 'Syscall capture requires Linux.'
if [[ $mode == inspect || $mode == inspect-pid || $mode == inspect-thread ]] && ! command -v strace >/dev/null; then
    report_unavailable strace
fi
for tool in strace timeout flock mkdir sha256sum stat mkfifo wc head cat df tail getent rm; do
    command -v "$tool" >/dev/null || fail "Syscall capture requires $tool."
done
# PID mode uses a separate argument vector. EXITKILL belongs exclusively
# to programs we launch. An attached process stays in its own process group.
pid= tid=
flags=(-f -I 1)
start_ticks() {
    local line
    local -a fields
    line=$(<"$1/stat") || return 1
    # comm can contain spaces and closing parentheses. Field 3 is index 0.
    read -ra fields <<< "${line##*) }"
    [[ ${fields[19]:-} =~ ^[0-9]+$ ]] || return 1
    printf '%s' "${fields[19]}"
}
is_process_leader() {
    local status field value
    # A line-by-line read directly from procfs can seek back into a newly
    # generated status. The preceding State line changes length as the task
    # runs or sleeps, moving Tgid across that offset. Parse one snapshot.
    status=$(<"/proc/$1/status") || return 1
    while read -r field value; do
        if [[ $field == Tgid: ]]; then
            [[ $value == "$1" ]]
            return
        fi
    done <<< "$status"
    return 1
}
process_identity() {
    local process thread
    process=$(start_ticks "/proc/$pid") || return 1
    if [[ -n $tid ]]; then
        # Linux also exposes /proc/<non-leader-tid>/task. Require the
        # selected process to be the thread-group leader.
        is_process_leader "$pid" || return 1
        thread=$(start_ticks "$task") || return 1
        printf '%s:thread:%s:%s:' "$process" "$tid" "$thread"
    else
        printf '%s:' "$process"
    fi
    stat -Lc '%d:%i:%s:%y:%z:%f' -- "$task/exe"
}
case $mode in
    inspect-pid|capture-pid|inspect-thread|capture-thread)
        pid=$program
        task=/proc/$pid
        if [[ $mode == *-thread ]]; then
            [[ $# == 1 && $1 =~ ^[1-9][0-9]{0,8}$ ]] || fail 'Invalid thread ID.'
            tid=$1
            # A worker can have a different working directory from its leader.
            task=/proc/$pid/task/$tid
            shift
            # Following forks would also attach to every sibling thread.
            flags=(-I 1)
        fi
        [[ $pid =~ ^[1-9][0-9]{0,8}$ && $# == 0 && -z $directory ]] || fail 'Invalid attach target.'
        current_id=$(process_identity) || {
            [[ -z $tid ]] || fail 'Cannot inspect that thread. Check the PID, TID and tracing permissions.'
            fail 'Cannot inspect that process. Check the PID and tracing permissions.'
        }
        program=$(readlink -- "$task/exe") || fail 'Cannot resolve the process executable.'
        directory=$(readlink -- "$task/cwd") || fail 'Cannot resolve the process directory.'
        [[ $(process_identity) == "$current_id" ]] || fail 'Process changed during review.'
        target=(-p "${tid:-$pid}")
        ;;
    inspect|capture)
        cd -P -- "${directory:-$HOME}" || fail 'The working directory is unavailable.'
        directory=$PWD
        case $program in
            /*) ;;
            */*) program=${directory%/}/${program#./} ;;
            *) program=$(type -P -- "$program") || fail 'The executable is not on the SSH diagnostic PATH.' ;;
        esac
        [[ -f $program && -x $program ]] || fail 'The reviewed program is not executable.'
        current_id=$(stat -Lc '%d:%i:%s:%y:%z:%f' -- "$program")
        flags+=(--kill-on-exit)
        target=(-- "$program" "$@")
        ;;
    *) fail 'Invalid syscall capture mode.' ;;
esac
flags+=(-ttt -T -yy -s "$string_size" -e "trace=$filter")
# All sessions for this UID must lock the same directory, independent of
# their environment, current directory and chosen scratch storage.
account=$(getent passwd "$EUID") || fail 'Cannot resolve the account home for the syscall capture lock.'
IFS=: read -r _ _ uid _ _ home _ <<< "$account"
[[ $uid == "$EUID" && $home == /* && -d $home && -O $home && ! -L $home && -x $home ]] \
    || fail 'The account home is unavailable for the syscall capture lock.'
home_mode=$(stat -c %a -- "$home")
(( (8#$home_mode & 022) == 0 )) || fail 'The syscall capture lock requires a home not writable by other users.'
guard=${home%/}/.w11term-strace-lock-$EUID
if [[ -e $guard || -L $guard ]]; then
    [[ -d $guard && ! -L $guard && -O $guard && $(stat -c %a -- "$guard") == 700 ]] \
        || fail 'The account syscall capture lock directory is unavailable.'
else
    [[ -w $home ]] || fail 'The account home must be writable to create the syscall capture lock.'
fi
if [[ $mode == inspect || $mode == inspect-pid || $mode == inspect-thread ]]; then
    # Never attach to a user process during preview.
    timeout -k 1s 3s strace "${flags[@]}" -o /dev/null -- /bin/true \
        || fail 'The requested strace options or Linux tracing permissions are unavailable.'
    printf 'w11term-syscall-plan-v1\t%s\t%s\t%s\n' "$directory" "$program" "$current_id"
    exit 0
fi
[[ $directory == "$expected_dir" && $program == "$expected_program" && $current_id == "$identity" ]] \
    || fail 'The reviewed executable or working directory changed.'
[[ $job =~ ^[0-9a-f]{32}$ ]] || fail 'Invalid syscall capture job identifier.'
kib=$(df -k --output=avail -- /tmp | tail -n 1)
kib=${kib//[[:space:]]/}
[[ $kib =~ ^[0-9]+$ ]] && (( kib >= bytes / 1024 + 1024 )) \
    || fail 'Linux scratch storage cannot meet the syscall capture budget and 1 MiB headroom.'

workload_umask=$(umask)
umask 077
mkdir -m 700 -- "$guard" 2>/dev/null || :
[[ -d $guard && ! -L $guard && -O $guard && $(stat -c %a -- "$guard") == 700 ]] \
    || fail 'The account syscall capture lock directory is unavailable.'
exec 9<"$guard"
flock -n 9 || fail 'Another syscall capture is active for this Linux account.'
work=/tmp/w11term-strace-$job
mkdir -m 700 -- "$work" || fail 'Could not create private syscall capture storage.'
capture= monitor= sink=
cleanup() {
    trap '' PIPE HUP TERM
    if [[ -n $monitor ]]; then
        kill "$monitor" 2>/dev/null || :
        wait "$monitor" 2>/dev/null || :
    fi
    if [[ -n $capture ]]; then
        kill -TERM "$capture" 2>/dev/null || :
        wait "$capture" 2>/dev/null || :
        kill -KILL -- "-$capture" 2>/dev/null || :
    fi
    exec 5>&- 7>&-
    if [[ -n $sink ]]; then wait "$sink" 2>/dev/null || :; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' PIPE HUP TERM
exec 8<&0
mkfifo -- "$work/trace.fifo"
# The supervisor holds the writer until strace exits. An early stop or
# startup failure reaches EOF without passing extra FDs to the workload.
exec 5<>"$work/trace.fifo"
exec 6<"$work/trace.fifo" 7>"$work/trace.fifo"
exec 5>&-
(
    exec 6<&- 7>&- 8<&- 9<&-
    umask "$workload_umask"
    ulimit -c 0
    if [[ -n $pid ]]; then
        if ! observed=$(process_identity); then
            : > "$work/unavailable"
            exit 2
        elif [[ $observed != "$identity" ]]; then
            : > "$work/changed"
            exit 2
        fi
    fi
    exec timeout -k 2s "${seconds}s" /bin/bash -c '
        work=$1; shift
        # Bash defers the trap while the foreground tracer detaches and
        # flushes. Keep timeout watching this group for the full grace period.
        trap "exit 143" TERM
        status=0
        strace "$@" || status=$?
        printf "%s\n" "$status" > "$work/exit"
    ' w11term-tracer "$work" "${flags[@]}" -o "$work/trace.fifo" "${target[@]}"
) </dev/null >/dev/null 2>/dev/null &
capture=$!
(
    exec 7>&- 6<&- 8<&- 9<&-
    head -c "$bytes" > "$work/trace.strace"
    if [[ $(wc -c < "$work/trace.strace") == "$bytes" ]]; then
        head -c 1 > "$work/excess"
        if [[ -s $work/excess ]]; then
            kill -TERM "$capture" 2>/dev/null || :
            # Drain the bounded shutdown tail without retaining extra bytes.
            cat >/dev/null
        fi
    fi
) <&6 &
sink=$!
exec 6<&-
(
    exec 7>&- 9<&-
    if IFS= read -r request <&8; then
        if [[ $request == stop ]]; then
            : > "$work/stopped"
            kill -TERM "$capture" 2>/dev/null || :
        fi
    else
        : > "$work/disconnected"
        kill -TERM "$capture" 2>/dev/null || :
    fi
) &
monitor=$!
status=0
wait "$capture" || status=$?
exec 7>&-
# GNU timeout puts its child in its own group. Clean up any tracer still
# unwinding after the timeout wrapper exited. Only launched workloads
# have EXITKILL. Never send a signal to the reviewed PID.
if [[ $status != 0 ]]; then kill -KILL -- "-$capture" 2>/dev/null || :; fi
capture=
kill "$monitor" 2>/dev/null || :
wait "$monitor" 2>/dev/null || :
monitor=
wait "$sink"
sink=
[[ ! -e $work/disconnected ]] || exit 1
exit_code=-
if [[ -e $work/unavailable ]]; then
    fail 'Could not recheck the reviewed process or thread before attach.'
elif [[ -e $work/changed ]]; then
    [[ -z $tid ]] || fail 'The reviewed process or thread changed before attach.'
    fail 'The reviewed process changed before attach.'
elif [[ -s $work/excess ]]; then
    reason=bytes
elif [[ -e $work/stopped ]]; then
    reason=stopped
elif [[ $status == 124 || $status == 137 ]]; then
    reason=time
elif [[ $status == 0 && -s $work/exit ]]; then
    if [[ -n $pid ]]; then
        [[ $(<"$work/exit") == 0 ]] || fail 'Could not trace the process. Check the PID, ptrace permissions and whether it is already being traced.'
        reason=detached
    else
        reason=exit
        exit_code=$(<"$work/exit")
    fi
else
    fail "strace failed (status $status)."
fi
size=$(wc -c < "$work/trace.strace")
(( size > 0 && size <= bytes )) || fail 'strace produced no syscall records. Check the target, syscall filter and Linux tracing permissions.'
digest=$(sha256sum < "$work/trace.strace")
printf 'w11term-syscall-ready-v1\t%s\t%s\t%s\t%s\n' "$reason" "$exit_code" "$size" "${digest%% *}"
lease_end=$((SECONDS + 60))
if IFS= read -r -t 60 acknowledgement <&8; then
    # A Stop sent after completion may have missed the monitor.
    if [[ $acknowledgement == stop ]]; then
        remaining=$((lease_end - SECONDS))
        if (( remaining <= 0 )) || ! IFS= read -r -t "$remaining" acknowledgement <&8; then acknowledgement=; fi
    fi
    if [[ $acknowledgement == verified ]]; then
        rm -rf -- "$work"
        trap - EXIT
        printf 'w11term-syscall-complete-v1\n'
        exit 0
    fi
fi
fail 'The syscall capture transfer lease ended.'
