# w11term-systemd-services-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
printf 'w11term-systemd-services-v1\nloaded\n'
systemctl --system --no-pager --no-legend --plain --full --type=service --all list-units || exit $?
printf 'installed\n'
systemctl --system --no-pager --no-legend --full --type=service list-unit-files || exit $?
printf 'end\n'
