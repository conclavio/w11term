check_process
limit=$3
command -v timeout >/dev/null || fail 'Thread inspection requires the timeout utility.'
clock=$(getconf CLK_TCK 2>/dev/null) || fail 'The Linux clock tick rate is unavailable.'
[ -r "$process/task" ] && [ -x "$process/task" ] || fail 'Threads are unavailable to this SSH account.'
printf 'w11term-health-process-threads-v1\t%s\n' "$clock"

sample_threads() {
    check_process
    read -r uptime idle < /proc/uptime || fail 'Linux uptime is unavailable.'
    printf 'sample\t%s\t%s\n' "$1" "$uptime"
    # Cap both enumeration and stat reads. The sentinel is emitted only on a successful scan.
    if { find "$process/task" -mindepth 1 -maxdepth 1 -type d -name '[0-9]*' -print 2>/dev/null && printf 'end\n'; } |
        timeout -k 1 2 awk -v limit="$limit" '
            BEGIN { OFS = "\t" }
            $0 == "end" { complete = 1; next }
            NR > limit { exit 3 }
            /^\/proc\/[0-9]+\/task\/[0-9]+$/ {
                path = $0 "/stat"
                count = split($0, parts, "/")
                tid = parts[count]
                if ((getline record < path) <= 0) { close(path); partial = 1; next }
                while ((getline line < path) > 0) record = record "\n" line
                close(path)
                if (index(record, tid " (") != 1) { partial = 1; next }
                fields = record
                if (!sub(/^.*\) /, "", fields)) { partial = 1; next }
                name = substr(record, length(tid) + 3, length(record) - length(fields) - length(tid) - 4)
                gsub(/[[:cntrl:]]/, "?", name)
                if (split(fields, f, / +/) < 20 || f[1] !~ /^[A-Za-z]$/ ||
                    f[12] !~ /^[0-9]+$/ || f[13] !~ /^[0-9]+$/ || f[20] !~ /^[0-9]+$/) {
                    partial = 1
                    next
                }
                cpu = f[37] ~ /^[0-9]+$/ ? f[37] : ""
                print "thread", tid, f[20], f[12], f[13], f[1], cpu, name
            }
            END { if (!complete || partial) exit 3 }
        '; then
        printf 'coverage\tcomplete\n'
    else
        printf 'coverage\tpartial\n'
    fi
    check_process
}

sample_threads before
sleep 1
sample_threads after
printf 'end\n'
