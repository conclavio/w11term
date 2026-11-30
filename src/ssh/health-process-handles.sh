limit=$3
check_process
[ -r "$process/fd" ] && [ -x "$process/fd" ] ||
    fail 'Open files are unavailable to this SSH account.'
command -v find >/dev/null || fail 'The host needs find to list open files.'

# These paths come from procfs and contain only the fixed prefix and descriptor number.
links=$(find "$process/fd" -mindepth 1 -maxdepth 1 -name '[0-9]*' -print 2>/dev/null |
    head -n "$((limit + 1))")
read_target() { readlink -n "$1" 2>/dev/null && printf '.'; }
printf '%s\0' 'w11term-health-process-handles-v1'
seen=0
scope=complete
for link in $links; do
    number=${link##*/}
    case "$number" in ''|*[!0-9]*) continue ;; esac
    if [ "$seen" -ge "$limit" ]; then scope=limited; break; fi
    seen=$((seen + 1))
    target=$(read_target "$link") || target=
    metadata=:::
    if [ -n "$target" ]; then
        metadata=$(awk '
            $1 == "pos:" { position = $2 }
            $1 == "flags:" { flags = $2 }
            $1 == "mnt_id:" { mount = $2 }
            $1 == "ino:" { inode = $2 }
            NR == 8 { exit }
            END { printf "%s:%s:%s:%s", position, flags, mount, inode }
        ' "$process/fdinfo/$number" 2>/dev/null) || metadata=:::
        observed=$(read_target "$link") || observed=
        if [ "$observed" != "$target" ]; then target=; metadata=:::; fi
    fi
    printf '%s\0' "$number" "${target%.}" "$metadata"
done
check_process
printf '%s\0' end "$scope"
