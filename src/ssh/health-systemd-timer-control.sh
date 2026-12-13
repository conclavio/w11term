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

activations_changed() {
    printf '%s\n' 'The units activated by this timer changed. Refresh timer details.' >&2
    exit 1
}

# Match the decoder for systemctl unit name lists in the client. Pass the text
# on stdin so awk does not interpret the unit name backslashes as escapes.
if [ "$reported" != yes ] || ! names=$(printf '%s\n' "$triggers" | awk '
    {
        for (i = 1; i <= NF; i++) {
            name = $i
            if (name ~ /^"([A-Za-z0-9:_.@-]|\\\\)+"$/) {
                count = split(substr(name, 2, length(name) - 2), parts, /\\\\/)
                name = parts[1]
                for (part = 2; part <= count; part++)
                    name = name "\\" parts[part]
            }
            if (name !~ /^[A-Za-z0-9:_.@\\-]+$/)
                exit 1
            print name
        }
    }
'); then
    activations_changed
fi
current=$(printf '%s\n' "$names" | sort -u) || exit "$?"
[ "$current" = "$expected" ] || activations_changed
if [ -n "$file_state" ] && { [ "$load" != loaded ] || [ "$installed" != "$file_state" ]; }; then
    printf '%s\n' 'The reviewed timer file state changed. Refresh timer details.' >&2
    exit 1
fi
exec systemctl --system --no-ask-password --no-pager "$action" -- "$unit"
