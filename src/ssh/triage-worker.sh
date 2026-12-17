work=$1
readonly stream_kib=$2
ulimit -c 0 || exit 125

# uutils date 0.10 prints 037 ms as 370 with %3N. Trim the full nine digits.
now_ms() {
    stamp=$(date +%s%N) || return 1
    case "$stamp" in *[!0-9]*|'') return 1 ;; esac
    printf '%s\n' "${stamp%??????}"
}

# Keep the pair private until both reads have completed within one stream
# budget. An interrupted second read must never look like a normal sample.
read_pair() {
    local output=$1 previous=0 sample total last
    shift
    ulimit -f "$stream_kib" || return 1
    exec 2> "$output.err" || return 1
    for sample in 1 2; do
        if (( sample == 2 )); then sleep 2 || return 1; fi
        "$@" >> "$output" || return 1
        total=$(wc -c < "$output") || return 1
        (( total > previous && total < stream_kib * 1024 )) || return 1
        # procfs records end in LF, which command substitution strips.
        last=$(tail -c 1 "$output") || return 1
        [[ -z $last && ! -s $output.err ]] || return 1
        previous=$total
    done
}

run_check() {
    local id=$1 status=0 missing= source= end
    shift
    now_ms > "$work/$id.start" || return
    command -v "$1" >/dev/null || missing=1
    (
        # Bash's file limit is in 1024-byte blocks. Each stream has its own file.
        ulimit -f "$stream_kib" || exit 125
        "$@"
    ) > "$work/$id.out" 2> "$work/$id.err" || status=$?
    # A present utility may itself return 127. Only substitute for an
    # absent executable, keeping Bash's original error and exit status.
    if [[ $missing && $status == 127 && ! -s $work/$id.out ]]; then
        case "$id/$1" in
            mpstat/mpstat) source=/proc/stat; set -- grep '^cpu' ;;
            vmstat/vmstat) source=/proc/vmstat; set -- grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' ;;
            iostat/iostat) source=/proc/diskstats; set -- cat ;;
            sar-dev/sar) source=/proc/net/dev; set -- cat ;;
            sar-tcp/sar) source=/proc/net/snmp; set -- grep '^Tcp:' ;;
        esac
        if [[ $source ]] && ! (read_pair "$work/$id.pair" "$@" "$source") 2>/dev/null; then
            source=
        fi
    fi
    end=$(now_ms) || return
    printf '%s %s%s\n' "$status" "$end" "${source:+ $source}" > "$work/$id.done" &&
        printf 'w11term-triage-progress\t%s\n' "$id"
}
kernel_log() {
    set -o pipefail
    dmesg -T | tail -n 50
}

run_check uptime uptime &
run_check dmesg kernel_log &
run_check vmstat vmstat 1 5 &
run_check mpstat mpstat -P ALL 1 5 &
run_check pidstat pidstat 1 5 &
run_check iostat iostat -xz -y 1 5 &
run_check free free -m &
run_check sar-dev sar -n DEV 1 5 &
run_check sar-tcp sar -n TCP,ETCP 1 5 &
run_check top top -b -n 1 -w 120 &
wait
