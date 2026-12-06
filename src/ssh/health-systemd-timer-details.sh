# w11term-health-systemd-timer-details-v1
export LC_ALL=C TZ=UTC0 SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
systemctl --system --no-pager --no-ask-password --no-legend --full --all \
    --output=json list-timers -- "$1" || exit "$?"
printf '\n--w11term-timer-properties--\n'
exec systemctl --system --no-pager --no-ask-password --all \
    --property=Id,Description,LoadState,ActiveState,SubState,Result,UnitFileState,FragmentPath,DropInPaths,Triggers \
    --property=TimersCalendar,TimersMonotonic,AccuracyUSec,RandomizedDelayUSec,Persistent,WakeSystem,OnClockChange,OnTimezoneChange \
    show -- "$1"
