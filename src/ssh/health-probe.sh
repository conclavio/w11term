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
printf 'end\n'
