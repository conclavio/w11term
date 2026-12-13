# w11term-systemd-services-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
printf 'w11term-systemd-services-v1\nloaded\n'
systemctl --system --no-pager --no-legend --plain --full --type=service --all list-units || exit $?
printf 'starts\n'
# Optional, batched across loaded units. Monotonic microseconds are comparable
# within this boot even if the host's wall clock changed.
systemctl --system --no-pager --all show --property=Id,ExecMainStartTimestampMonotonic,ActiveEnterTimestampMonotonic -- '*.service' 2>/dev/null |
awk -F= '
function emit() {
    if (unit != "" && (start + 0 > 0 || entered + 0 > 0))
        print unit, (start + 0 > 0 ? start : entered)
    unit = start = entered = ""
}
!NF { emit() }
$1 == "Id" { unit = $2 }
$1 == "ExecMainStartTimestampMonotonic" { start = $2 }
$1 == "ActiveEnterTimestampMonotonic" { entered = $2 }
END { emit() }'
printf 'installed\n'
systemctl --system --no-pager --no-legend --full --type=service list-unit-files || exit $?
printf 'end\n'
