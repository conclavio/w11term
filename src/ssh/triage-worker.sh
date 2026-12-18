work=$1
readonly stream_kib=$2
ulimit -c 0 || exit 125

# uutils date 0.10 prints 037 ms as 370 with %3N. Trim the full nine digits.
now_ms() {
    stamp=$(date +%s%N) || return 1
    case "$stamp" in *[!0-9]*|'') return 1 ;; esac
    printf '%s\n' "${stamp%??????}"
}

# Hold the first counters in memory, then emit only active processes. The
# path list is fixed before awk starts, so it cannot sample its own CPU.
process_pair() {
    local proc=/proc ticks
    ticks=$(getconf CLK_TCK) || return 1
    local -a paths=("$proc"/[0-9]*/stat)
    (( ${#paths[@]} <= 4096 )) || return 1
    awk -v proc="$proc" -v ticks="$ticks" '
        function uptime(    path, line, status, fields) {
            path = proc "/uptime"
            status = (getline line < path)
            close(path)
            if (status != 1 || split(line, fields, / +/) < 2 ||
                fields[1] !~ /^[0-9]+[.][0-9][0-9]$/) exit 1
            return fields[1]
        }
        function read_stat(path,    record, line, status) {
            if ((getline record < path) <= 0) { close(path); return "" }
            while ((status = (getline line < path)) > 0) record = record "\n" line
            close(path)
            return status < 0 ? "" : record
        }
        # Compare decimal strings without rounding large tick counters.
        function decreased(now, old) {
            if (length(now) != length(old)) return length(now) < length(old)
            return "t" now < "t" old
        }
        BEGIN {
            OFS = "\t"
            if (ticks !~ /^[1-9][0-9]*$/ || ticks + 0 > 1000000) exit 1
            for (pass = 1; pass <= 2; pass++) {
                if (pass == 2 && system("sleep 2") != 0) exit 1
                at[pass] = uptime()
                # A PID can be reused between enumeration and the first
                # read. Uptime is truncated to the current hundredth.
                if (pass == 1) start_limit = (int(at[1] * 100 + 0.5) + 1) * ticks
                for (i = 1; i < ARGC; i++) {
                    pid = substr(ARGV[i], length(proc) + 2)
                    sub(/\/stat$/, "", pid)
                    if (pid !~ /^[1-9][0-9]*$/ || pid + 0 > 4194304) continue
                    record = read_stat(ARGV[i])
                    if (index(record, pid " (") != 1) continue
                    # comm can contain closing parens, tabs and newlines.
                    fields = record
                    gsub(/[[:cntrl:]]/, "?", fields)
                    if (!sub(/^.*\) /, "", fields) || split(fields, f, / +/) < 22 ||
                        f[12] !~ /^[0-9]+$/ || f[13] !~ /^[0-9]+$/ || f[20] !~ /^[0-9]+$/) continue
                    name = substr(record, length(pid) + 3, length(record) - length(fields) - length(pid) - 4)
                    if (!length(name) || length(name) > 64) continue
                    if (pass == 1) {
                        if (f[20] * 100 >= start_limit) continue
                        started[i] = f[20]; comm[i] = name
                        user[i] = f[12]; kernel[i] = f[13]
                        continue
                    }
                    if (!(i in started) || "t" started[i] != "t" f[20] || "c" comm[i] != "c" name ||
                        decreased(f[12], user[i]) || decreased(f[13], kernel[i])) continue
                    matched++
                    if ("t" f[12] == "t" user[i] && "t" f[13] == "t" kernel[i]) continue
                    gsub(/[^[:print:]]/, "?", name)
                    rows[++active] = pid OFS f[20] OFS user[i] OFS kernel[i] OFS f[12] OFS f[13] OFS name
                }
            }
            if (!matched || at[2] - at[1] <= 0 || at[2] - at[1] > 50) exit 1
            print "proc-cpu-v1", ticks, at[1], at[2], matched
            for (i = 1; i <= active; i++) print rows[i]
            exit
        }' "${paths[@]}"
}

# Publish only complete snapshots. Both reads of an interval share one
# stream budget, while process_pair handles its own second read internally.
read_fallback() {
    local output=$1 reads=$2 previous=0 sample total last
    shift 2
    ulimit -f "$stream_kib" || return 1
    exec 2> "$output.err" || return 1
    for ((sample=1; sample<=reads; sample++)); do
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
    local id=$1 status=0 missing= source= reads=2 end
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
            uptime/uptime) source=/proc/loadavg; reads=1; set -- cat ;;
            free/free) source=/proc/meminfo; reads=1; set -- cat ;;
            mpstat/mpstat) source=/proc/stat; set -- grep '^cpu' ;;
            pidstat/pidstat) source=/proc/PID/stat; reads=1; set -- process_pair ;;
            vmstat/vmstat) source=/proc/vmstat; set -- grep -E '^(pswpin|pswpout|pgmajfault|pgpgin|pgpgout) ' ;;
            iostat/iostat) source=/proc/diskstats; set -- cat ;;
            sar-dev/sar) source=/proc/net/dev; set -- cat ;;
            sar-tcp/sar) source=/proc/net/snmp; set -- grep '^Tcp:' ;;
        esac
        if [[ $source ]] && ! (read_fallback "$work/$id.fallback" "$reads" "$@" "$source") 2>/dev/null; then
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
