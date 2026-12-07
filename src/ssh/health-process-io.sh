sample_io() {
    check_process
    read -r uptime idle < /proc/uptime || fail 'Linux uptime is unavailable.'
    counters=$(awk -v phase="$1" '
        $1 ~ /^(read_bytes|write_bytes|cancelled_write_bytes|rchar|wchar|syscr|syscw):$/ {
            if (phase == "watch" && $1 !~ /^(read_bytes|write_bytes):$/) next
            if (NF != 2 || $2 !~ /^[0-9]+$/) exit 2
            sub(/:$/, "", $1)
            printf "%s\t%s\n", $1, $2
        }
    ' "$process/io" 2>/dev/null) || {
        check_process
        fail 'Process I/O counters are unavailable to this SSH account.'
    }
    check_process
    [ -n "$counters" ] || fail 'Linux did not report process I/O counters.'
    printf 'sample\t%s\t%s\n%s\nsample-end\n' "$1" "$uptime" "$counters"
}

printf '%s\n' w11term-health-process-io-v1
if [ "${3:-}" = watch ]; then
    sample_io watch
else
    sample_io before
    sleep 1
    sample_io after
fi
printf '%s\n' end
