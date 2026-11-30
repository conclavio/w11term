unit=$2
invocation=$4

check_service_main() {
    state=$(SYSTEMD_COLORS=0 systemctl --system --no-pager --no-ask-password \
        --property=Id,MainPID,InvocationID show -- "$unit")
    printf '%s\n' "$state" | grep -Fqx -- "Id=$unit" &&
        printf '%s\n' "$state" | grep -Fqx -- "InvocationID=$invocation" &&
        printf '%s\n' "$state" | grep -Fqx -- "MainPID=$pid" ||
        fail 'The service main process changed. Refresh its service details.'
}

check_service_main
read_process_stat
started=$process_start
