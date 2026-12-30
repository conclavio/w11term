# w11term-linux-triage-v1
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C TZ=UTC
unset BASH_ENV ENV POSIXLY_CORRECT
stream_kib=${2-16}
case "$stream_kib" in
    16|64|256) ;;
    *) printf '%s\n' 'Invalid triage stream limit.' >&2; exit 2 ;;
esac
if [ "$(uname -s)" != Linux ]; then
    printf '%s\n' 'Performance triage requires Linux.' >&2
    exit 2
fi
for tool in bash timeout mktemp rm date base64; do
    if ! command -v "$tool" >/dev/null; then
        printf 'Performance triage requires %s.\n' "$tool" >&2
        exit 2
    fi
done
umask 077
work=$(mktemp -d /tmp/w11term-triage.XXXXXXXX)
worker= monitor=
cleanup() {
    trap '' PIPE HUP TERM
    if [ -n "$monitor" ]; then
        kill -s TERM "$monitor" 2>/dev/null || :
        wait "$monitor" 2>/dev/null || :
    fi
    if [ -n "$worker" ]; then
        kill -s TERM "$worker" 2>/dev/null || :
        wait "$worker" 2>/dev/null || :
        bash -c 'kill -KILL -- "-$1"' w11term-triage "$worker" 2>/dev/null || :
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' PIPE HUP TERM
# uutils date 0.10 prints 037 ms as 370 with %3N. Trim the full nine digits.
now_ms() {
    stamp=$(date +%s%N) || return 1
    case "$stamp" in *[!0-9]*|'') return 1 ;; esac
    printf '%s\n' "${stamp%??????}"
}
started=$(now_ms)
exec 8<&0
timeout -k 2s 50s bash -c "$1" w11term-triage "$work" "$stream_kib" </dev/null 8<&- &
worker=$!
(
    if IFS= read -r request <&8; then
        [ "$request" = stop ] || exit 0
        : > "$work/stopped"
    elif [ /proc/self/fd/8 -ef /dev/null ]; then
        # An explicit noninteractive run has no control channel.
        exit 0
    else
        : > "$work/disconnected"
    fi
    kill -s TERM "$worker" 2>/dev/null || :
) &
monitor=$!
exec 8<&-
code=0
wait "$worker" || code=$?
kill -s TERM "$monitor" 2>/dev/null || :
wait "$monitor" 2>/dev/null || :
monitor=
if [ "$code" -ne 0 ]; then
    # The timeout leader can exit before a descendant that ignores TERM.
    bash -c 'kill -KILL -- "-$1"' w11term-triage "$worker" 2>/dev/null || :
fi
worker=
[ ! -e "$work/disconnected" ] || exit 1
finished=$(now_ms)
printf 'w11term-linux-triage-v1\t%s\t%s\t%s' "$started" "$finished" "$code"
if [ "$code" -ne 0 ] && [ -f "$work/stopped" ]; then printf '\tstopped'; fi
printf '\n'
for probe in uptime dmesg vmstat mpstat pidstat iostat free sar-dev sar-tcp top; do
    begin=- end=- status=- source=
    if [ -s "$work/$probe.start" ]; then
        read -r begin < "$work/$probe.start" || :
    fi
    if [ -s "$work/$probe.done" ]; then
        read -r status end source < "$work/$probe.done" || source=
    fi
    output="$work/$probe.out"
    if [ "$status" = 127 ] && [ -n "$source" ] && [ -s "$work/$probe.fallback" ]; then
        output="$work/$probe.fallback"
    else
        source=
    fi
    printf '%s\t%s\t%s\t%s\t' "$probe" "$begin" "$end" "$status"
    if [ -f "$output" ]; then base64 -w 0 "$output"; fi
    printf '\t'
    if [ -f "$work/$probe.err" ]; then base64 -w 0 "$work/$probe.err"; fi
    if [ -n "$source" ]; then printf '\t%s' "$source"; fi
    printf '\n'
done
printf 'end\n'
