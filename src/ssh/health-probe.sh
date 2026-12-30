set -eu
LC_ALL=C
export LC_ALL

printf 'w11term-health-v1\n'
if [ -r /proc/sys/kernel/random/boot_id ] && IFS= read -r boot_id < /proc/sys/kernel/random/boot_id; then
    printf 'boot-id\t%s\n' "$boot_id"
fi
filesystem_bytes=49152
filesystem_rows=2048
# Save room for the coverage marker in each section.
filesystem_data_bytes=$((filesystem_bytes - 32))
awk -v max_mount_bytes="$filesystem_data_bytes" -v max_mount_rows="$filesystem_rows" '
     function mounts(    path, line, scan, row, fields, count, i, entry, size, bytes, rows, status) {
         path = "/proc/self/mountinfo"
         status = "complete"
         for (row = 0; (scan = getline line < path) > 0; row++) {
             if (row >= 8192 || rows >= max_mount_rows) { status = "partial"; break }
             count = split(line, fields, /[[:blank:]]+/)
             for (i = 7; i < count && fields[i] != "-"; i++) {}
             if (i + 3 > count || fields[1] !~ /^[0-9]+$/ || fields[5] !~ /^\// ||
                 fields[3] !~ /^[0-9]+:[0-9]+$/) {
                 status = "partial"
                 continue
             }
             entry = "mount\t" fields[1] "\t" fields[5] "\t" fields[i + 1] "\t" fields[3]
             size = length(entry) + 1
             if (bytes + size > max_mount_bytes) {
                 status = "partial"
                 continue
             }
             print entry
             bytes += size
             rows++
         }
         close(path)
         if (scan < 0) status = row == 0 ? "unavailable" : "partial"
         printf "mount-end\t%s\n", status
     }
     function network(    path, line, scan, row, separator, name, counters, index_path, ifindex, status) {
         path = "/proc/net/dev"
         for (row = 0; row < 2; row++) {
             if ((getline line < path) <= 0) { close(path); return }
         }
         status = "complete"
         for (row = 0; (scan = getline line < path) > 0; row++) {
             if (row >= 512) { status = "partial"; break }
             separator = index(line, ":")
             name = substr(line, 1, separator - 1)
             sub(/^[[:blank:]]+/, "", name)
             line = substr(line, separator + 1)
             sub(/^[[:blank:]]+/, "", line)
             if (separator == 0 || name == "" || name ~ /[\/[:space:]]/ || length(name) > 15 ||
                 split(line, counters, /[[:blank:]]+/) < 16 ||
                 counters[1] !~ /^[0-9]+$/ || counters[9] !~ /^[0-9]+$/ ||
                 counters[3] !~ /^[0-9]+$/ || counters[4] !~ /^[0-9]+$/ ||
                 counters[11] !~ /^[0-9]+$/ || counters[12] !~ /^[0-9]+$/) {
                 status = "partial"
                 continue
             }
             index_path = "/sys/class/net/" name "/ifindex"
             if ((getline ifindex < index_path) <= 0 || ifindex !~ /^[0-9]+$/) ifindex = 0
             close(index_path)
             printf "network\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n",
                 name, ifindex, counters[1], counters[9], counters[3], counters[4], counters[11], counters[12]
         }
         close(path)
         printf "network-end\t%s\t%s\n", uptime, scan < 0 ? "partial" : status
     }
     function block_io(    path, line, scan, row, fields, device, seq_path, seq, status) {
         path = "/proc/diskstats"
         status = "complete"
         for (row = 0; (scan = getline line < path) > 0; row++) {
             if (row >= 512) { status = "partial"; break }
             sub(/^[[:blank:]]+/, "", line)
             if (split(line, fields, /[[:blank:]]+/) < 14 ||
                 fields[1] !~ /^[0-9]+$/ || fields[2] !~ /^[0-9]+$/ ||
                 fields[3] == "" || length(fields[3]) > 63 ||
                 fields[6] !~ /^[0-9]+$/ || fields[10] !~ /^[0-9]+$/ ||
                 fields[12] !~ /^[0-9]+$/ || fields[13] !~ /^[0-9]+$/) {
                 status = "partial"
                 continue
             }
             device = "/sys/dev/block/" fields[1] ":" fields[2]
             seq_path = device "/diskseq"
             if ((getline seq < seq_path) <= 0 || seq !~ /^[0-9]+$/) {
                 close(seq_path)
                 seq_path = device "/../diskseq"
                 if ((getline seq < seq_path) <= 0 || seq !~ /^[0-9]+$/) seq = 0
             }
             close(seq_path)
             printf "block-io\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s",
                 fields[1], fields[2], fields[3], seq, fields[6], fields[10], fields[13], fields[12]
             if (fields[4] ~ /^[0-9]+$/ && fields[7] ~ /^[0-9]+$/ &&
                 fields[8] ~ /^[0-9]+$/ && fields[11] ~ /^[0-9]+$/ && fields[14] ~ /^[0-9]+$/)
                 printf "\t%s\t%s\t%s\t%s\t%s", fields[4], fields[7], fields[8], fields[11], fields[14]
             else
                 status = "partial"
             print ""
         }
         close(path)
         if (row > 0 || scan == 0)
             printf "block-io-end\t%s\t%s\n", uptime, scan < 0 ? "partial" : status
     }
     FILENAME == "/proc/uptime" { uptime = $1; printf "uptime\t%s\n", uptime }
     FILENAME == "/proc/loadavg" { printf "load\t%s\t%s\t%s\n", $1, $2, $3 }
     FILENAME == "/proc/stat" && $1 ~ /^cpu([0-9]+)?$/ {
         printf "cpu\t%s", $1
         for (i = 2; i <= NF && i <= 9; i++) printf "\t%s", $i
         print ""
     }
     FILENAME == "/proc/meminfo" && $1 ~ /^(MemTotal|MemAvailable|MemFree|Buffers|Cached|SReclaimable|Shmem|SwapTotal|SwapFree):$/ {
         sub(/:$/, "", $1)
         printf "memory\t%s\t%s\n", $1, $2
     }
     END {
         mounts()
         network()
         block_io()
         path = "/proc/vmstat"
         for (row = 0; row < 512 && (getline entry < path) > 0; row++) {
             if (entry ~ /^(oom_kill|pswpin|pswpout|pgmajfault)[[:blank:]]+[0-9]+[[:blank:]]*$/) {
                 split(entry, vmstat_fields, /[[:blank:]]+/)
                 key = vmstat_fields[1]
                 if (seen_vmstat[key]++) continue
                 if (key == "oom_kill") printf "oom-kill\t%s\n", vmstat_fields[2]
                 else printf "memory-activity\t%s\t%s\n", key, vmstat_fields[2]
             }
         }
         close(path)
         split("cpu memory io", pressure_resources, " ")
         for (resource_index = 1; resource_index <= 3; resource_index++) {
             resource = pressure_resources[resource_index]
             path = "/proc/pressure/" resource
             for (row = 0; row < 2 && (getline entry < path) > 0; row++) {
                 if (entry ~ /^(some|full) /) printf "pressure\t%s\t%s\n", resource, entry
             }
             close(path)
         }
     }' /proc/uptime /proc/loadavg /proc/stat /proc/meminfo

# The inventory above includes remote mounts. Only ask local filesystems for
# capacity, and keep slow devices or missing GNU implementations optional.
if command -v timeout >/dev/null 2>&1 && command -v df >/dev/null 2>&1 &&
    command -v head >/dev/null 2>&1; then
    # Append the status without a leading newline, so it cannot finish a cut row.
    # Bound raw input even when df returns a huge table or one oversized line.
    (
        status=0
        timeout -k 1 1 df --local --block-size=1 --output=size,used,avail,itotal,iavail,target 2>/dev/null || status=$?
        printf '\t%s\t%s\tend\n' w11term-df-exit "$status"
    ) | head -c 262144 | awk -v max_bytes="$filesystem_data_bytes" -v max_rows="$filesystem_rows" '
        function fits_u64(value) {
            sub(/^0+/, "", value)
            return length(value) < 20 ||
                (length(value) == 20 && "x" value <= "x18446744073709551615")
        }
        function space(line,    total, used, available, entry, size, values, counts) {
            sub(/^[[:blank:]]+/, "", line)
            split(line, values, /[[:blank:]]+/)
            if (!sub(/^[0-9]+[[:blank:]]+[0-9]+[[:blank:]]+[0-9]+[[:blank:]]+[-0-9]+[[:blank:]]+[-0-9]+[[:blank:]]+/, "", line) || line !~ /^\//) {
                partial = 1
                return
            }
            total = values[1]; used = values[2]; available = values[3]
            if (!fits_u64(total) || !fits_u64(used) || !fits_u64(available)) { partial = 1; return }
            counts = total "\t" used "\t" available
            # Filesystems without a usable inode count still have valid byte data.
            if (values[4] ~ /^[0-9]+$/ && values[5] ~ /^[0-9]+$/ &&
                fits_u64(values[4]) && fits_u64(values[5]))
                entry = "space-inodes\t" counts "\t" values[4] "\t" values[5] "\t" line
            else
                entry = "space\t" counts "\t" line
            size = length(entry) + 1
            if (rows >= max_rows || bytes + size > max_bytes) { partial = 1; return }
            print entry
            rows++
            bytes += size
        }
        # Only the next line proves that this physical row ended before the cut.
        NR > 2 { space(previous) }
        { previous = $0 }
        END {
            if (match(previous, /\tw11term-df-exit\t[0-9]+\tend$/)) {
                if (RSTART > 1) partial = 1
                code = substr(previous, RSTART + length("\tw11term-df-exit\t")) + 0
                if (code == 124 || code == 137) status = "timed-out"
                else status = code == 0 && !partial ? "complete" : "partial"
            } else {
                status = "partial"
            }
            printf "space-end\t%s\n", status
        }'
else
    printf 'space-end\tunavailable\n'
fi

if [ "${1:-}" = processes ] || [ "${1:-}" = processes-io ]; then
    if command -v timeout >/dev/null 2>&1 &&
        ticks=$(getconf CLK_TCK 2>/dev/null) &&
        page=$(getconf PAGESIZE 2>/dev/null) &&
        read -r sample_uptime idle < /proc/uptime; then
        scope=process
        if [ "$1" = processes-io ]; then scope=process-io; fi
        printf '%s-units\t%s\t%s\t%s\n' "$scope" "$sample_uptime" "$ticks" "$page"
        printf '%s\n' /proc/[0-9]*/stat | emit_health_scan process-end timeout -k 1 2 awk -v scope="$scope" '
            BEGIN { OFS = "\t" }
            function read_stat(path, record, line, status) {
                if ((getline record < path) <= 0) { close(path); return "" }
                while ((status = (getline line < path)) > 0) record = record "\n" line
                close(path)
                return status < 0 ? "" : record
            }
            function storage(path, pid, started, io, line, status, parts, read, write, current) {
                io = substr(path, 1, length(path) - 4) "io"
                while ((status = (getline line < io)) > 0) {
                    if (split(line, parts, /[[:blank:]]+/) != 2 || parts[2] !~ /^[0-9]+$/) continue
                    if (parts[1] == "read_bytes:") read = parts[2]
                    if (parts[1] == "write_bytes:") write = parts[2]
                }
                close(io)
                if (status < 0 || read == "" || write == "") return "-" OFS "-"
                # A PID can exit and be reused while these files are being read.
                current = read_stat(path)
                if (index(current, pid " (") != 1 || !sub(/^.*\) /, "", current) ||
                    split(current, parts, / +/) < 20 || "t" parts[20] != "t" started) return "-" OFS "-"
                return read OFS write
            }
            NR > 4096 { exit 3 }
            $0 ~ /^\/proc\/[0-9]+\/stat$/ {
                path = $0
                pid = path
                sub(/^\/proc\//, "", pid)
                sub(/\/stat$/, "", pid)
                record = read_stat(path)
                if (index(record, pid " (") != 1) next
                fields = record
                if (!sub(/^.*\) /, "", fields)) next
                # The comm field may itself contain closing parens or line breaks.
                name = substr(record, length(pid) + 3, length(record) - length(fields) - length(pid) - 4)
                gsub(/[[:cntrl:]]/, "?", name)
                if (split(fields, f, / +/) < 22 ||
                    f[2] !~ /^[0-9]+$/ ||
                    f[12] !~ /^[0-9]+$/ || f[13] !~ /^[0-9]+$/ ||
                    f[20] !~ /^[0-9]+$/ || f[22] !~ /^[0-9]+$/) next
                # The tail starts at stat field 3, so majflt (field 12) is f[10].
                faults = f[10] ~ /^[0-9]+$/ ? f[10] : "-"
                state = f[1] ~ /^[A-Za-z]$/ ? f[1] : "-"
                # num_threads (field 20) belongs to this same /proc/PID/stat sample.
                threads = f[18] ~ /^[1-9][0-9]*$/ ? f[18] : "-"
                if (scope == "process-io")
                    print "process-io-linked", pid, f[2], f[20], f[12], f[13], f[22], name, storage(path, pid, f[20]), faults, state, threads
                else
                    print "process-linked", pid, f[2], f[20], f[12], f[13], f[22], name, faults, state, threads
            }'
    else
        printf 'process-end\tunavailable\n'
    fi
fi
printf 'end\n'
