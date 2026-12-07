set -efu
export LC_ALL=C PATH=/usr/sbin:/usr/bin:/sbin:/bin${PATH:+:$PATH}
pid=$1
started=$2
process=/proc/$pid

fail() { printf '%s\n' "$1" >&2; exit 1; }
identity_lost() { printf '%s\n' "$2" >&2; exit "$1"; }

read_process_stat() {
    command -v cat >/dev/null 2>&1 || fail 'The host needs cat to read the selected process identity.'
    if ! entry=$(cat "$process/stat" 2>/dev/null); then
        if [ -x /proc ] && [ -r /proc/self/stat ] && [ ! -e "$process/stat" ] &&
            { [ ! -d "$process" ] || [ -x "$process" ]; }; then
            identity_lost 81 'The selected process is no longer visible.'
        fi
        fail 'The selected process identity is unavailable.'
    fi
    set -- ${entry##*) }
    [ "$#" -ge 20 ] || fail 'The selected process identity is unavailable.'
    parent_pid=$2
    process_start=${20}
    case "$process_start" in ''|*[!0-9]*) fail 'The selected process identity is unavailable.' ;; esac
}

check_process() {
    read_process_stat
    [ "$process_start" = "$started" ] ||
        identity_lost 82 'This PID now belongs to a different process. Select a current process in SSH Health.'
}
