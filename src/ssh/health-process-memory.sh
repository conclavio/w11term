check_process

read_kib='
    $1 ~ keys && NF == 3 && $2 ~ /^[0-9]+$/ && $3 == "kB" {
        sub(/:$/, "", $1)
        printf "%s\t%s\n", $1, $2
    }
'
status=$(awk -v 'keys=^(VmRSS|VmHWM|RssAnon|RssFile|RssShmem|VmSwap):$' \
    "$read_kib" "$process/status" 2>/dev/null) || status=
rollup=
if command -v timeout >/dev/null && [ -r "$process/smaps_rollup" ]; then
    rollup=$(timeout -k 1s 3s awk -v 'keys=^(Pss|Pss_Anon|Pss_File|Pss_Shmem|Private_Clean|Private_Dirty|SwapPss):$' \
        "$read_kib" "$process/smaps_rollup" 2>/dev/null) || rollup=
fi

cgroup=$(collect_cgroup_memory) || cgroup=
check_process
printf '%s\n' w11term-health-process-memory-v1 "$status" "$rollup" "$cgroup" end
