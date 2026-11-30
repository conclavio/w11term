# w11term-health-process-service-v1
set -efu
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
pid=$1
started=$2

fail() { printf '%s\n' "$1" >&2; exit 1; }

check_process() {
    entry=$(cat "/proc/$pid/stat" 2>/dev/null) ||
        fail 'The selected process is no longer visible.'
    set -- ${entry##*) }
    [ "$#" -ge 20 ] && [ "${20}" = "$started" ] ||
        fail 'This PID now belongs to a different process. Select a current process in SSH Health.'
}

query() { busctl --system --no-pager --timeout=3 "$@"; }

check_process
manager=org.freedesktop.systemd1
reply=$(query call "$manager" /org/freedesktop/systemd1 "$manager.Manager" GetUnitByPID u "$pid")
case "$reply" in
    'o "/org/freedesktop/systemd1/unit/'*'"') ;;
    *) fail 'Systemd returned an invalid unit path.' ;;
esac
object=${reply#'o "'}
object=${object%'"'}
case "$object" in
    *[!a-zA-Z0-9_/]*) fail 'Systemd returned an invalid unit path.' ;;
esac
unit=$(query get-property "$manager" "$object" "$manager.Unit" Id)
check_process
printf '%s\n' "$unit"
