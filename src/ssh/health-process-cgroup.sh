read_process_cgroup() {
    awk '
        $0 !~ /^[0-9]+:[^:]*:\// { malformed = 1 }
        /^0::\// { count++; group = substr($0, 4) }
        END {
            if (malformed || count != 1 || length(group) > 4096) exit 1
            printf "%s", group
        }
    ' "$process/cgroup" 2>/dev/null
}

resolve_cgroup_mount() {
    W11TERM_CGROUP_PATH="$1" awk -v preference="$2" '
        function decode(text, decoded, code) {
            while (match(text, /\\(040|011|012|134)/)) {
                decoded = decoded substr(text, 1, RSTART - 1)
                code = substr(text, RSTART + 1, 3)
                if (code == "040") decoded = decoded " "
                if (code == "011") decoded = decoded "\t"
                if (code == "012") decoded = decoded "\n"
                if (code == "134") decoded = decoded "\\"
                text = substr(text, RSTART + RLENGTH)
            }
            return decoded text
        }
        BEGIN { group = ENVIRON["W11TERM_CGROUP_PATH"] }
        {
            for (i = 7; i < NF && $i != "-"; i++) {}
            if ($i != "-" || $(i + 1) != "cgroup2") next
            root = decode($4)
            if (!(root == "/" || group == root || index(group, root "/") == 1)) next
            length_root = length(root)
            if (mount_id && (preference == "wide" ? length_root >= root_length : length_root <= root_length)) next
            root_length = length_root
            mount_id = $1
            mount = decode($5)
            suffix = root == "/" ? group : substr(group, root_length + 1)
            path = (mount == "/" && suffix != "" ? "" : mount) suffix
        }
        END {
            if (path !~ /^\//) exit 1
            printf "%s:%d:%s.", mount_id, root_length, path
        }
    ' /proc/self/mountinfo 2>/dev/null
}

cgroup_mount_id() (
    exec 3< . || exit 1
    awk '$1 == "mnt_id:" && $2 ~ /^[0-9]+$/ { print $2; exit }' /proc/self/fdinfo/3
)

in_cgroup() {
    awk -v pid="$pid" '
        $0 == pid { found = 1; exit }
        NR == 65536 { exit }
        END { exit !found }
    ' cgroup.procs 2>/dev/null
}

read_cgroup_sizes() {
    prefix=$1
    shift
    for size do
        file="memory.$size"
        [ -f "$file" ] && IFS= read -r value 2>/dev/null < "$file" || continue
        case "$value" in
            max)
                case "$size" in high|max|swap.max) ;; *) continue ;; esac ;;
            ''|*[!0-9]*) continue ;;
        esac
        printf '%s.%s\t%s\n' "$prefix" "$file" "$value"
    done
}

read_cgroup_events() {
    [ -f memory.events.local ] || return 0
    awk '
        NR > 64 { exit }
        NF == 2 && $1 ~ /^(high|max|oom|oom_kill|oom_group_kill)$/ && $2 ~ /^[0-9]+$/ && !seen[$1]++ {
            printf "cgroup.event.%s\t%s\n", $1, $2
        }
    ' memory.events.local 2>/dev/null
}

read_cgroup_pressure() {
    [ -f memory.pressure ] || return 0
    awk '
        NR > 8 { exit }
        NF >= 2 && $1 ~ /^(some|full)$/ {
            scope = $1
            sub(/^[[:blank:]]*[^[:blank:]]+[[:blank:]]+/, "", $0)
            printf "cgroup.pressure.%s\t%s\n", scope, $0
        }
    ' memory.pressure 2>/dev/null
}

read_cgroup_memory_stat() {
    [ -f memory.stat ] || return 0
    awk '
        NR > 128 { exit }
        NF == 2 && $1 ~ /^[a-z][a-z0-9_]*$/ && length($1) <= 48 &&
            $2 ~ /^[0-9]+$/ && length($2) <= 20 && !seen[$1]++ {
            printf "cgroup.stat.%s\t%s\n", $1, $2
        }
    ' memory.stat 2>/dev/null
}

read_cgroup_parents() (
    parent=$group
    depth=0
    while [ "${#parent}" -gt "$root_length" ]; do
        if [ "$depth" -eq 32 ] || ! cd -P .. || [ "$(cgroup_mount_id)" != "$mount_id" ]; then
            printf 'cgroup.parents\tpartial\n'
            exit 0
        fi
        depth=$((depth + 1))
        parent=${parent%/*}
        parent=${parent:-/}
        printf 'cgroup.parent\t%s\n' "$depth"
        read_cgroup_sizes cgroup.parent current high max swap.current swap.max
    done
    printf 'cgroup.parents\tmount-root\n'
)

read_cgroup_on_mount() (
    mount_id=${1%%:*}
    mount_fields=${1#*:}
    root_length=${mount_fields%%:*}
    marked_path=${mount_fields#*:}
    # Keep the directory pinned and verify it is on cgroup v2 and contains this PID.
    cd -P "${marked_path%.}" 2>/dev/null || exit 1
    [ "$(stat -f -c %t . 2>/dev/null)" = 63677270 ] && in_cgroup || exit 1
    actual_mount=$(cgroup_mount_id 2>/dev/null) || actual_mount=
    if [ -n "$actual_mount" ] && [ "$actual_mount" != "$mount_id" ]; then
        exit 1
    fi
    sizes=$(read_cgroup_sizes cgroup current peak high max swap.current swap.max)
    events=$(read_cgroup_events) || events=
    pressure=$(read_cgroup_pressure) || pressure=
    memory_stat=$(read_cgroup_memory_stat) || memory_stat=
    parents=$(printf 'cgroup.parents\tpartial')
    if [ "$actual_mount" = "$mount_id" ]; then
        parents=$(read_cgroup_parents 2>/dev/null)
    fi
    # Drop the optional reading if the process moved during the sample.
    current_group=$(read_process_cgroup) || exit 1
    [ "$current_group" = "$group" ] && in_cgroup || exit 1
    encoded=$(printf '%s' "$group" | base64 2>/dev/null | tr -d '\n') || exit 1
    [ -n "$encoded" ] || exit 1
    printf 'cgroup.path\t%s\n%s\n%s\n%s\n%s\n%s\n' "$encoded" "$sizes" "$events" "$pressure" "$memory_stat" "$parents"
)

collect_cgroup_memory() (
    group=$(read_process_cgroup) || exit 1
    # An outside-namespace path can contain a parent component.
    case "$group/" in */../*|*/./*) exit 1 ;; esac
    wide=$(resolve_cgroup_mount "$group" wide) || exit 1
    if read_cgroup_on_mount "$wide"; then
        exit 0
    fi
    nearest=$(resolve_cgroup_mount "$group" nearest) || exit 1
    [ "$nearest" != "$wide" ] && read_cgroup_on_mount "$nearest"
)
