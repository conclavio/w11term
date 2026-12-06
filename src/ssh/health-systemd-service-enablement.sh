# w11term-health-systemd-service-enablement-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
selected=$1
unit=$2
file=$3
action=$4
case "$action" in
    enable) expected=disabled ;;
    disable) expected=enabled ;;
    *) exit 2 ;;
esac
properties=$(systemctl --system --no-pager --no-ask-password --all \
    --property=Id,LoadState,UnitFileState,FragmentPath show -- "$selected") || exit "$?"
id= load= installed= fragment=
while IFS= read -r line; do
    case "$line" in
        Id=*) id=${line#Id=} ;;
        LoadState=*) load=${line#LoadState=} ;;
        UnitFileState=*) installed=${line#UnitFileState=} ;;
        FragmentPath=*) fragment=${line#FragmentPath=} ;;
    esac
done <<EOF
$properties
EOF
if [ "$id" != "$unit" ] || [ "$fragment" != "$file" ]; then
    printf '%s\n' 'The reviewed service identity changed. Refresh service details.' >&2
    exit 1
fi
if [ "$load" != loaded ] || [ "$installed" != "$expected" ]; then
    printf '%s\n' 'The reviewed service file state changed. Refresh service details.' >&2
    exit 1
fi
exec systemctl --system --no-ask-password --no-pager "$action" -- "$unit"
