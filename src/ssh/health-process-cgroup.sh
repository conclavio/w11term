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
    W11TERM_CGROUP_PATH="$1" awk '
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
            if (length(root) <= longest) next
            longest = length(root)
            mount = decode($5)
            suffix = root == "/" ? group : substr(group, longest + 1)
            path = (mount == "/" && suffix != "" ? "" : mount) suffix
        }
        END {
            if (path !~ /^\//) exit 1
            printf "%s.", path
        }
    ' /proc/self/mountinfo 2>/dev/null
}

in_cgroup() {
    awk -v pid="$pid" '
        $0 == pid { found = 1; exit }
        NR == 65536 { exit }
        END { exit !found }
    ' cgroup.procs 2>/dev/null
}

read_cgroup_sizes() {
    for size in current peak high max swap.current swap.max; do
        file="memory.$size"
        [ -f "$file" ] && IFS= read -r value 2>/dev/null < "$file" || continue
        case "$value" in
            max)
                case "$size" in high|max|swap.max) ;; *) continue ;; esac ;;
            ''|*[!0-9]*) continue ;;
        esac
        printf 'cgroup.%s\t%s\n' "$file" "$value"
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

collect_cgroup_memory() (
    group=$(read_process_cgroup) || exit 1
    # An outside-namespace path can contain a parent component.
    case "$group/" in */../*|*/./*) exit 1 ;; esac
    marked_path=$(resolve_cgroup_mount "$group") || exit 1
    # Keep the directory pinned and verify it is on cgroup v2 and contains this PID.
    cd -P "${marked_path%.}" 2>/dev/null || exit 1
    [ "$(stat -f -c %t . 2>/dev/null)" = 63677270 ] && in_cgroup || exit 1
    sizes=$(read_cgroup_sizes)
    events=$(read_cgroup_events) || events=
    # Drop the optional reading if the process moved during the sample.
    current_group=$(read_process_cgroup) || exit 1
    [ "$current_group" = "$group" ] && in_cgroup || exit 1
    encoded=$(printf '%s' "$group" | base64 2>/dev/null | tr -d '\n') || exit 1
    [ -n "$encoded" ] || exit 1
    printf 'cgroup.path\t%s\n%s\n%s\n' "$encoded" "$sizes" "$events"
)
