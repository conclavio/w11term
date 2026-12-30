# w11term-cpu-profile-v1
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
export PERF_CONFIG=/dev/null DEBUGINFOD_URLS=
unset BASH_ENV ENV POSIXLY_CORRECT
if [ "$(uname -s)" != Linux ]; then
    printf '%s\n' 'CPU profiling requires Linux.' >&2
    exit 2
fi
for tool in bash timeout perf base64 mktemp mkfifo rm cat wc sleep; do
    # The review worker checks both missing perf and unusable kernel wrappers.
    if [ "$tool" = perf ] && [ "$3" = inspect ]; then
        continue
    fi
    if ! command -v "$tool" >/dev/null; then
        printf 'CPU profiling requires %s.\n' "$tool" >&2
        exit 2
    fi
done
worker=$1
deadline=$2
shift 2
umask 077
if [ "$1" = inspect ]; then
    exec timeout -k 2s "${deadline}s" bash -c "$worker" w11term-cpu-profile "" "$@" </dev/null
fi
work=$(mktemp -d /tmp/w11term-cpu-profile.XXXXXXXX)
capture= monitor=
finish_group() {
    # Some timeout implementations escalate only against their direct child.
    # The leader has exited after its grace period. Reap any remaining perf
    # work in its private group before deleting scratch or closing SSH.
    bash -c 'kill -KILL -- "-$1"' w11term-cpu-profile "$capture" 2>/dev/null || :
}
cleanup() {
    trap '' PIPE HUP TERM
    if [ -n "$monitor" ]; then
        kill -s TERM "$monitor" 2>/dev/null || :
        wait "$monitor" 2>/dev/null || :
    fi
    if [ -n "$capture" ]; then
        kill -s TERM "$capture" 2>/dev/null || :
        wait "$capture" 2>/dev/null || :
        finish_group
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' PIPE HUP TERM
# Only this supervisor reads SSH stdin. Forward Stop to the workload so
# perf can finish the recording. EOF must also stop a stuck perf process
# before the workload starts or while stacks are being generated.
mkfifo "$work/control"
exec 7<>"$work/control" 8<&0
timeout -k 2s "${deadline}s" bash -c "$worker" w11term-cpu-profile "$work" "$@" <&7 7>&- 8<&- &
capture=$!
(
    if IFS= read -r request <&8; then
        if [ "$request" = stop ]; then printf 'stop\n' >&7; fi
    elif [ ! /proc/self/fd/8 -ef /dev/null ]; then
        : > "$work/disconnected"
        kill -s TERM "$capture" 2>/dev/null || :
    fi
) &
monitor=$!
exec 7>&- 8<&-
code=0
wait "$capture" || code=$?
if [ "$code" -ne 0 ]; then finish_group; fi
capture=
kill -s TERM "$monitor" 2>/dev/null || :
wait "$monitor" 2>/dev/null || :
monitor=
[ ! -e "$work/disconnected" ] || exit 1
case "$code" in
    124|137) printf '%s\n' 'The remote CPU profile worker exceeded its deadline.' >&2 ;;
esac
exit "$code"
