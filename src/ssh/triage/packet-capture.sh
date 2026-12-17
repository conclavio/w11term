# w11term-packet-capture-v1
# w11term-tool-probe
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
unset CDPATH
mode=$1

fail() {
    printf '%s\n' "$*" >&2
    exit 2
}
[[ $(uname -s) == Linux ]] || fail 'Packet capture requires Linux.'
for tool in tcpdump timeout; do
    if ! command -v "$tool" >/dev/null; then
        if [[ $tool == tcpdump && ( $mode == interfaces || $mode == inspect ) ]]; then
            report_unavailable tcpdump
        fi
        fail "Packet capture requires $tool."
    fi
done
if [[ $mode == interfaces ]]; then
    timeout -k 1s 4s tcpdump -D
    # Optional hints, never a requirement for listing devices. No probe
    # packets are sent. The client intersects these with the tcpdump list.
    if command -v awk >/dev/null; then
        if command -v ip >/dev/null; then
            for family in -4 -6; do
                timeout 1s ip -o "$family" route show default 2>/dev/null |
                    awk '$1 == "default" && !/ linkdown/ {
                        for (i = 2; i < NF; i++) if ($i == "dev" && ++n <= 32)
                            print "route", $(i+1)
                    }' || :
            done
        fi
        awk -F '[: ]+' 'NR > 2 && NR <= 514 {
            sub(/^ +/, "")
            if (NF >= 10) print "traffic", $1, $2, $10
        }' /proc/net/dev 2>/dev/null || :
    fi
    exit 0
fi

interface=$2 snaplen=$3 count=$4 seconds=$5 budget_kib=$6
require_tmpfs=$7 root=$8 filter=$9
shift 9
expected_mount=$1 job=$2
shift 2
expected_ifindex=
if [[ ${1:-} == w11term-netns-v1 ]]; then
    namespace=$2
    shift 2
    [[ $namespace =~ ^[0-9]+$ && $(readlink /proc/self/ns/net) == "net:[$namespace]" ]] \
        || fail 'The socket network namespace changed. Select the socket again in SSH Health.'
elif [[ ${1:-} == w11term-ifindex-v1 ]]; then
    expected_ifindex=${2:-}
    # Health selects a literal Linux device. tcpdump interprets "any" and
    # all-digit names as selectors, and the name must be one sysfs component.
    [[ $interface =~ ^[a-zA-Z0-9][a-zA-Z0-9._:@-]{0,14}$ && $interface != any &&
       ! $interface =~ ^[0-9]+$ && $expected_ifindex =~ ^[1-9][0-9]*$ ]] \
        || fail 'Invalid interface selection. Select the interface again in SSH Health.'
    shift 2
fi
check_interface() {
    local actual
    [[ -n $expected_ifindex ]] || return 0
    if ! IFS= read -r actual 2>/dev/null < "/sys/class/net/$interface/ifindex" ||
       [[ $actual != "$expected_ifindex" ]]; then
        fail 'The network interface changed. Select the interface again in SSH Health.'
    fi
}
check_interface
slots=0
if [[ ${1:-} == w11term-ring-v1 && $# == 3 ]]; then
    slots=$2 ring_worker=$3
elif (( $# )); then
    fail 'Invalid packet capture scope or rolling options.'
fi
for tool in flock mkdir stat df tail getent sha256sum mkfifo head cat wc rm; do
    command -v "$tool" >/dev/null || fail "Packet capture requires $tool."
done
if [[ $slots != 0 ]]; then
    [[ $slots =~ ^[0-9]{1,2}$ ]] && (( slots >= 2 && slots <= 16 )) \
        || fail 'Rolling packet capture requires 2 to 16 files.'
    command -v python3 >/dev/null || fail 'Rolling packet capture requires Python 3.8 or later.'
    timeout -k 1s 2s python3 -I -S -c 'import sys; sys.exit(sys.version_info < (3, 8))' \
        || fail 'Rolling packet capture requires Python 3.8 or later.'
    slot_limit=$((budget_kib * 1024 / slots))
    (( slot_limit >= 24 + 16 + snaplen )) || fail 'A rolling capture file cannot fit one reviewed packet.'
    [[ -n $ring_worker ]] || fail 'Rolling packet capture worker is missing.'
fi
cd -P -- "$root" || fail 'The selected scratch directory is unavailable.'
root=$PWD
[[ -w $root ]] || fail 'The selected scratch directory is not writable.'
mount_kind=$(stat -f -c %T -- "$root")
mount_id=$(stat -c '%d:%i' -- "$root")
if [[ $require_tmpfs == yes && $mount_kind != tmpfs ]]; then
    fail 'The selected RAM scratch directory is not on tmpfs.'
fi
capacity() {
    local kib
    kib=$(df -k --output=avail -- "$root" | tail -n 1)
    kib=${kib//[[:space:]]/}
    [[ $kib =~ ^[0-9]+$ ]] || fail 'Could not read Linux scratch capacity.'
    (( kib >= budget_kib + 1024 )) || fail 'Scratch capacity cannot meet the capture budget and 1 MiB headroom.'
}
args=(-i "$interface" -nn -p -s "$snaplen")
expression=()
if [[ -n $filter ]]; then
    expression=("$filter")
fi
capacity
# Use the same account-owned location for every session, even if their
# SSH environments or scratch directories differ.
account=$(getent passwd "$EUID") || fail 'Cannot resolve the account home for the packet capture lock.'
IFS=: read -r _ _ uid _ _ home _ <<< "$account"
[[ $uid == "$EUID" && $home == /* && -d $home && -O $home && ! -L $home && -x $home ]] \
    || fail 'The account home is unavailable for the packet capture lock.'
home_mode=$(stat -c %a -- "$home")
(( (8#$home_mode & 022) == 0 )) || fail 'The packet capture lock requires a home not writable by other users.'
guard=${home%/}/.w11term-pcap-lock-$EUID
if [[ -e $guard || -L $guard ]]; then
    [[ -d $guard && ! -L $guard && -O $guard && $(stat -c %a -- "$guard") == 700 ]] \
        || fail 'The account packet capture lock directory is unavailable.'
else
    [[ -w $home ]] || fail 'The account home must be writable to create the packet capture lock.'
fi
if [[ $mode == inspect ]]; then
    check_interface
    timeout -k 1s 4s tcpdump "${args[@]}" -d -- "${expression[@]}" >/dev/null
    printf 'w11term-packet-plan-v1\t%s\t%s\t%s\n' "$mount_kind" "$mount_id" "$root"
    exit 0
fi
[[ $mount_id == "$expected_mount" ]] || fail 'The reviewed scratch directory changed.'
[[ $mode == capture && $job =~ ^[0-9a-f]{32}$ ]] || fail 'Invalid packet capture job identifier.'

# Hold one lease across this Linux account's disk and RAM captures.
umask 077
mkdir -m 700 -- "$guard" 2>/dev/null || :
[[ -d $guard && ! -L $guard && -O $guard && $(stat -c %a -- "$guard") == 700 ]] \
    || fail 'The account packet capture lock directory is unavailable.'
exec 9<"$guard"
flock -n 9 || fail 'Another packet capture is active for this Linux account.'
capacity
work=${root%/}/w11term-pcap-$job
mkdir -m 700 -- "$work" || fail 'Could not create private capture storage.'
capture= monitor= sink= writer=
cleanup() {
    trap '' PIPE TERM HUP
    if [[ -n $monitor ]]; then
        kill "$monitor" 2>/dev/null || :
        wait "$monitor" 2>/dev/null || :
    fi
    if [[ -n $capture ]]; then
        kill -TERM "$capture" 2>/dev/null || :
        wait "$capture" 2>/dev/null || :
    fi
    # Release every supervisor copy of a FIFO writer before waiting for EOF.
    exec 4>&- 5>&- 7>&-
    if [[ -n $sink ]]; then wait "$sink" 2>/dev/null || :; fi
    if [[ -n $writer ]]; then wait "$writer" 2>/dev/null || :; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' PIPE TERM HUP
exec 8<&0
mkfifo -- "$work/stderr"
exec 7<>"$work/stderr"
exec 6<"$work/stderr" 4>"$work/stderr"
exec 7>&-
(head -c 8192; cat >/dev/null) <&6 6<&- 4>&- 8<&- 9<&- > "$work/diagnostics" &
sink=$!
exec 6<&-
if [[ $slots != 0 ]]; then
    mkfifo -- "$work/packets"
    # Open both ends before spawning either process. An immediate Stop can
    # close the only writer even if tcpdump has never reached its first packet.
    exec 7<>"$work/packets"
    exec 6<"$work/packets" 5>"$work/packets"
    exec 7>&-
    (
        ulimit -f "$(((slot_limit + 1023) / 1024))"
        ulimit -c 0
        exec python3 -I -S -c "$ring_worker" "$work" "$slot_limit" "$slots" "$snaplen"
    ) <&6 6<&- 5>&- 4>&- 8<&- 9<&- >"$work/ring.manifest" 2>"$work/ring-error" &
    writer=$!
    exec 6<&-
else
    exec 5>"$work/capture.pcap"
fi
packet_limit=()
if [[ $count != 0 ]]; then packet_limit=(-c "$count"); fi
# Acquiring the lease and preparing storage can outlive the selected device.
check_interface
(
    ulimit -f "$budget_kib"
    ulimit -c 0
    exec timeout -k 2s "${seconds}s" tcpdump "${args[@]}" \
        "${packet_limit[@]}" -w - -- "${expression[@]}"
) </dev/null >&5 5>&- 2>&4 4>&- 8<&- 9<&- &
capture=$!
exec 5>&- 4>&-
(
    exec 9<&-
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
capture=
kill "$monitor" 2>/dev/null || :
wait "$monitor" 2>/dev/null || :
monitor=
wait "$sink"
sink=
[[ ! -e $work/disconnected ]] || exit 1
cat -- "$work/diagnostics" >&2
case "$status" in
    0)
        if [[ -e $work/stopped ]]; then stop=stopped; else stop=packets; fi
        ;;
    143)
        [[ -e $work/stopped ]] || fail 'tcpdump was terminated unexpectedly.'
        stop=stopped
        ;;
    124)
        # Some timeout versions also return 124 for our explicit TERM.
        if [[ -e $work/stopped ]]; then stop=stopped; else stop=time; fi
        ;;
    *) fail "tcpdump failed (status $status)." ;;
esac
if [[ $slots != 0 ]]; then
    if ! wait "$writer"; then
        writer=
        head -c 2048 -- "$work/ring-error" >&2
        fail 'Could not finalize the rolling packet capture.'
    fi
    writer=
    printf 'w11term-packet-ring-v1\t%s\t%s\n' "$stop" "$(cat -- "$work/ring.manifest")"
else
    size=$(wc -c < "$work/capture.pcap")
    if [[ $stop == stopped ]] && (( size < 24 )); then
        fail 'Packet capture stopped before tcpdump produced a capture.'
    fi
    (( size >= 24 && size <= budget_kib * 1024 )) || fail 'The capture is empty or exceeded its byte budget.'
    digest=$(sha256sum < "$work/capture.pcap")
    printf 'w11term-packet-ready-v1\t%s\t%s\t%s\n' "$stop" "$size" "${digest%% *}"
fi
# The SSH client verifies the SFTP artifact before acknowledging. EOF also
# releases the lease, and the deadline cleans abandoned files on a broken link.
read_acknowledgement() {
    local start=$SECONDS remaining acknowledgement
    IFS= read -r -t 60 acknowledgement <&8 || return 1
    # A Stop crossing the ready record must not discard the completed capture.
    if [[ $acknowledgement == stop ]]; then
        remaining=$((60 - (SECONDS - start)))
        (( remaining > 0 )) && IFS= read -r -t "$remaining" acknowledgement <&8 || return 1
    fi
    [[ $acknowledgement == verified ]]
}
if read_acknowledgement; then
    rm -rf -- "$work" || fail 'Could not clean up the remote capture.'
    trap - EXIT
    printf 'w11term-packet-complete-v1\n'
else
    fail 'The packet capture transfer lease ended.'
fi
