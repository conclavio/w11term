# w11term-health-systemd-timer-control-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
unit=$1
action=$2
expected=$3
case "$action" in
    start|stop|restart) file_state= ;;
    enable) file_state=disabled ;;
    disable) file_state=enabled ;;
    *) exit 2 ;;
esac
properties=$(systemctl --system --no-pager --no-ask-password --all \
    --property=Id,LoadState,Triggers,UnitFileState show -- "$unit") || exit "$?"
id= load= triggers= reported= installed=
while IFS= read -r line; do
    case "$line" in
        Id=*) id=${line#Id=} ;;
        LoadState=*) load=${line#LoadState=} ;;
        Triggers=*) triggers=${line#Triggers=} ; reported=yes ;;
        UnitFileState=*) installed=${line#UnitFileState=} ;;
    esac
done <<EOF
$properties
EOF
if [ "$id" != "$unit" ] || [ -z "$load" ] || [ "$load" = not-found ]; then
    printf '%s\n' 'The reviewed timer identity changed. Refresh timer details.' >&2
    exit 1
fi

# Triggers is a space-separated list of escaped systemd unit names.
set -f
current=$(printf '%s\n' $triggers | sort -u) || exit "$?"
if [ "$reported" != yes ] || [ "$current" != "$expected" ]; then
    printf '%s\n' 'The units activated by this timer changed. Refresh timer details.' >&2
    exit 1
fi
if [ -n "$file_state" ] && { [ "$load" != loaded ] || [ "$installed" != "$file_state" ]; }; then
    printf '%s\n' 'The reviewed timer file state changed. Refresh timer details.' >&2
    exit 1
fi
exec systemctl --system --no-ask-password --no-pager "$action" -- "$unit"
