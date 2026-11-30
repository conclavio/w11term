# w11term-health-service-runs-v1
export LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0
# Older journalctl versions and units without an indexed invocation can
# still use a metadata-only scan.
if listed=$(journalctl --system --no-pager --quiet --unit="$1" --reverse --lines="$2" \
    --list-invocations --output=json 2>/dev/null); then
    printf 'invocations\n%s\n' "$listed"
else
    printf 'records\n'
    exec journalctl --system --no-pager --quiet --unit="$1" --reverse --lines="$3" \
        --output=json --output-fields=_SYSTEMD_INVOCATION_ID,OBJECT_SYSTEMD_INVOCATION_ID,INVOCATION_ID,USER_INVOCATION_ID
fi
