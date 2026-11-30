set -efu
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin
pid=$1
started=$2
process=/proc/$pid

fail() { printf '%s\n' "$1" >&2; exit 1; }

check_process() {
    entry=$(cat "$process/stat" 2>/dev/null) ||
        fail 'The selected process is no longer visible.'
    set -- ${entry##*) }
    [ "$#" -ge 20 ] && [ "${20}" = "$started" ] ||
        fail 'This PID now belongs to a different process. Select a current process in SSH Health.'
    parent_pid=$2
}
