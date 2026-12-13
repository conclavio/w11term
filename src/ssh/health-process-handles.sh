limit=$3
scan_limit=$4
check_process
[ -r "$process/fd" ] && [ -x "$process/fd" ] || {
    check_process
    fail 'Open files are unavailable to this SSH account.'
}
command -v find >/dev/null || fail 'The host needs find to list open files.'

# The trailing marker proves find reached the end. Keep only the first detail rows.
scan=$(
    { if find "$process/fd" -mindepth 1 -maxdepth 1 -name '[0-9]*' -print 2>/dev/null; then printf 'end\n'; fi; } |
    head -n "$((scan_limit + 1))" |
    awk -v limit="$limit" '
        $0 == "end" { complete = 1; next }
        /\/[0-9]+$/ { if (++count <= limit) paths[count] = $0 }
        END {
            print count + 0
            print complete ? "complete" : "partial"
            for (i = 1; i <= count && i <= limit; i++) print paths[i]
        }
    '
)
# The only paths in the scan are fixed procfs prefixes and decimal descriptor numbers.
set -- $scan
count=$1
coverage=$2
shift 2
limits=$(awk '$1 == "Max" && $2 == "open" && $3 == "files" { print $4 ":" $5; exit }' "$process/limits" 2>/dev/null) || limits=
read_target() { readlink -n "$1" 2>/dev/null && printf '.'; }
boot_id=$(head -c 37 /proc/sys/kernel/random/boot_id 2>/dev/null) || boot_id=
printf '%s\0' 'w11term-health-process-handles-v5' "$boot_id" "$count" "$coverage" "${limits%%:*}" "${limits#*:}"
scope=complete
if [ "$count" -gt "$limit" ] || [ "$coverage" = partial ]; then scope=limited; fi
sockets=
for link do
    number=${link##*/}
    case "$number" in ''|*[!0-9]*) continue ;; esac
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
    target=${target%.}
    reported_inode=${metadata##*:}
    case "$target" in
        socket:\[*\])
            inode=${target#socket:[}
            inode=${inode%]}
            case "$inode" in
                ''|*[!0-9]*) ;;
                *)
                    if [ -z "$reported_inode" ] || [ "$reported_inode" = "$inode" ]; then
                        sockets="$sockets $number:$inode"
                    fi ;;
            esac ;;
    esac
    printf '%s\0' "$number" "$target" "$metadata"
done
check_process
printf '%s\0' end "$scope"

write_socket_endpoints() {
    [ -n "$sockets" ] || return 1
    namespace=$(readlink "$process/ns/net" 2>/dev/null) || return 1
    # The addresses in procfs are printed as native-endian 32-bit words.
    encoding=$(printf '\001\000\000\000' | od -An -tu4 2>/dev/null) || return 1
    case "$encoding" in
        1|*' 1') endian=little ;;
        16777216|*' 16777216') endian=big ;;
        *) return 1 ;;
    esac
    network=$(awk -v root="$process/net" -v sockets="$sockets" '
        BEGIN {
            count = split(sockets, pairs, " ")
            for (i = 1; i <= count; i++) {
                split(pairs[i], pair, ":")
                key = "i" pair[2]
                if (!(key in wanted)) {
                    wanted[key] = 1
                    remaining++
                }
            }
            count = split("tcp tcp6 udp udp6", families, " ")
            for (i = 1; i <= count && remaining; i++) {
                path = root "/" families[i]
                rows = 0
                while (remaining && (getline < path) > 0) {
                    # Allow the header and at most 32,768 socket rows per table.
                    if (++rows > 32769) { limited = 1; break }
                    key = "i" $10
                    if (key in wanted) {
                        print families[i] "|" $10 "|" $2 "|" $3 "|" $4
                        delete wanted[key]
                        remaining--
                    }
                }
                close(path)
            }
            print ((limited && remaining) ? "limited" : "complete")
        }
    ' 2>/dev/null) || return 1
    [ "$(readlink "$process/ns/net" 2>/dev/null)" = "$namespace" ] || return 1
    # Match only sockets that still have an observed descriptor after the table reads.
    live=' '
    for pair in $sockets; do
        number=${pair%%:*}
        inode=${pair#*:}
        case "$network" in
            *"|$inode|"*)
                if [ "$(read_target "$process/fd/$number")" = "socket:[$inode]." ]; then
                    live="$live$inode "
                fi ;;
        esac
    done
    capture_namespace=
    if [ "$(readlink /proc/self/ns/net 2>/dev/null)" = "$namespace" ]; then
        capture_namespace=${namespace#net:[}
        capture_namespace=${capture_namespace%]}
    fi
    printf '%s\0' "$endian" "$capture_namespace"
    for row in $network; do
        case "$row" in
            complete|limited) socket_scope=$row ;;
            *)
                inode=${row#*|}
                inode=${inode%%|*}
                case "$live" in *" $inode "*) printf '%s\0' "$row" ;; esac ;;
        esac
    done
}
socket_scope=complete
write_socket_endpoints || printf '%s\0' none ''
check_process
printf '%s\0' end "$socket_scope"
