# w11term-health-systemd-timers-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
systemctl --system --no-pager --no-ask-password --no-legend --full --all \
    --output=json list-timers || exit "$?"
if [ "$#" -eq 0 ]; then
    exit 0
fi

printf '\n--w11term-installed-timers--\n'
if systemctl --system --no-pager --no-ask-password --no-legend --full \
    --type=timer list-unit-files; then
    printf '\n--w11term-installed-timers-end--\n'
else
    printf '\n--w11term-installed-timers-unavailable--\n'
fi
