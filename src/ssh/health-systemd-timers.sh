# w11term-health-systemd-timers-v1
exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 \
    systemctl --system --no-pager --no-ask-password --no-legend --full --all \
    --output=json list-timers
