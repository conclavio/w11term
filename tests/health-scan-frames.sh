#!/bin/sh
set -eu
case "$0" in
    */*) test_dir=${0%/*} ;;
    *) test_dir=. ;;
esac
. "$test_dir/../src/ssh/health-scan-frames.sh"

sample() {
    printf '%b' "$1"
    return "$2"
}

check_scan() {
    marker=$1
    scan_output=$2
    scan_status=$3
    expected_rows=$4
    expected_status=$5
    # The sentinel preserves the newline preceding it in command substitution.
    actual=$(emit_health_scan "$marker" sample "$scan_output" "$scan_status" && printf end)
    expected=$(printf '%b%b\t%b\nend' "$expected_rows" "$marker" "$expected_status")
    if [ "$actual" != "$expected" ]; then
        printf 'Expected:\n%s\nReceived:\n%s\n' "$expected" "$actual" >&2
        return 1
    fi
}

row='process-linked\t42\t1\t100\t5\t2\t8\tworker\t0\n'
fragment='process-linked\t43\t1'
check_scan process-end "$row" 0 "$row" complete
check_scan process-end "" 0 "" complete
check_scan process-end "$row$fragment" 124 "$row" partial
check_scan process-end "$fragment" 124 "" partial
check_scan process-end "" 124 "" partial
check_scan process-end "$row$fragment" 0 "$row" partial
check_scan process-end "$row" 3 "$row" partial

thread='thread\t20\t101\t5\t2\tS\t0\tworker\n'
check_scan coverage "$thread" 0 "$thread" complete
check_scan coverage "$thread"'thread\t21' 124 "$thread" partial
