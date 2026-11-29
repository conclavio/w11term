# w11term-health-v1
set -eu
LC_ALL=C
export LC_ALL

printf 'w11term-health-v1\n'
awk 'FILENAME == "/proc/uptime" { printf "uptime\t%s\n", $1 }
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
     FILENAME == "/proc/self/mountinfo" {
         for (i = 7; i < NF; i++)
             if ($i == "-") { printf "mount\t%s\t%s\t%s\n", $1, $5, $(i + 1); break }
     }
     END {
         split("cpu memory io", pressure_resources, " ")
         for (resource_index = 1; resource_index <= 3; resource_index++) {
             resource = pressure_resources[resource_index]
             path = "/proc/pressure/" resource
             for (row = 0; row < 2 && (getline entry < path) > 0; row++) {
                 if (entry ~ /^(some|full) /) printf "pressure\t%s\t%s\n", resource, entry
             }
             close(path)
         }
     }' /proc/uptime /proc/loadavg /proc/stat /proc/meminfo /proc/self/mountinfo

# The inventory above includes remote mounts. Only ask local filesystems for
# capacity, and keep slow devices or missing GNU implementations optional.
if command -v timeout >/dev/null 2>&1 && command -v df >/dev/null 2>&1; then
    if space=$(timeout -k 1 1 df --local --block-size=1 --output=size,used,avail,target 2>/dev/null); then
        printf '%s\n' "$space" | awk 'NR > 1 && $1 ~ /^[0-9]+$/ && $2 ~ /^[0-9]+$/ && $3 ~ /^[0-9]+$/ {
            total = $1; used = $2; available = $3
            sub(/^[[:blank:]]*[^[:blank:]]+[[:blank:]]+[^[:blank:]]+[[:blank:]]+[^[:blank:]]+[[:blank:]]+/, "")
            if ($0 ~ /^\//) printf "space\t%s\t%s\t%s\t%s\n", total, used, available, $0
        }'
    fi
fi

if [ "${1:-}" = processes ]; then
    if command -v timeout >/dev/null 2>&1 &&
        ticks=$(getconf CLK_TCK 2>/dev/null) &&
        page=$(getconf PAGESIZE 2>/dev/null) &&
        read -r sample_uptime idle < /proc/uptime; then
        printf 'process-units\t%s\t%s\t%s\n' "$sample_uptime" "$ticks" "$page"
        if printf '%s\n' /proc/[0-9]*/stat | timeout -k 1 2 awk '
            BEGIN { OFS = "\t" }
            NR > 4096 { exit 3 }
            $0 ~ /^\/proc\/[0-9]+\/stat$/ {
                path = $0
                pid = path
                sub(/^\/proc\//, "", pid)
                sub(/\/stat$/, "", pid)
                if ((getline record < path) <= 0) { close(path); next }
                while ((getline line < path) > 0) record = record "\n" line
                close(path)
                if (index(record, pid " (") != 1) next
                fields = record
                if (!sub(/^.*\) /, "", fields)) next
                # The comm field may itself contain closing parens or line breaks.
                name = substr(record, length(pid) + 3, length(record) - length(fields) - length(pid) - 4)
                gsub(/[[:cntrl:]]/, "?", name)
                if (split(fields, f, / +/) < 22 ||
                    f[12] !~ /^[0-9]+$/ || f[13] !~ /^[0-9]+$/ ||
                    f[20] !~ /^[0-9]+$/ || f[22] !~ /^[0-9]+$/) next
                print "process", pid, f[20], f[12], f[13], f[22], name
            }'; then
            printf 'process-end\tcomplete\n'
        else
            printf 'process-end\tpartial\n'
        fi
    else
        printf 'process-end\tunavailable\n'
    fi
fi
printf 'end\n'
