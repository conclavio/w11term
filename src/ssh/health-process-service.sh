query() { busctl --system --no-pager --timeout=3 "$@"; }

check_process
manager=org.freedesktop.systemd1
reply=$(query call "$manager" /org/freedesktop/systemd1 "$manager.Manager" GetUnitByPID u "$pid")
case "$reply" in
    'o "/org/freedesktop/systemd1/unit/'*'"') ;;
    *) fail 'Systemd returned an invalid unit path.' ;;
esac
object=${reply#'o "'}
object=${object%'"'}
case "$object" in
    *[!a-zA-Z0-9_/]*) fail 'Systemd returned an invalid unit path.' ;;
esac
unit=$(query get-property "$manager" "$object" "$manager.Unit" Id)
check_process
printf '%s\n' "$unit"
