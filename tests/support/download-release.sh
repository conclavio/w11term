#!/bin/sh
# Download a pinned CI fixture and publish it only after checking its digest.
set -eu

if [ "$#" -ne 3 ]; then
    echo 'Usage: download-release.sh URL SHA256 DESTINATION' >&2
    exit 2
fi

url=$1
expected=$2
destination=$3
partial=$(mktemp -- "$destination.download.XXXXXX")
trap 'rm -f -- "$partial"' EXIT
nonce=${partial##*.}
separator='?'
case "$url" in
    *\?*) separator='&' ;;
esac

for attempt in 1 2 3; do
    # A release download can redirect to a short-lived asset URL. Refresh the
    # original request on every retry, including HTTP errors curl would skip.
    if curl --disable -fsSL --connect-timeout 10 --max-time 45 \
        --output "$partial" "$url${separator}w11term_download=$nonce-$attempt"; then
        break
    else
        status=$?
    fi
    if [ "$attempt" -eq 3 ]; then
        exit "$status"
    fi
    sleep "$attempt"
done

actual=$(sha256sum < "$partial")
if [ "${actual%% *}" != "$expected" ]; then
    printf 'SHA-256 mismatch for %s (expected %s, got %s)\n' \
        "$destination" "$expected" "${actual%% *}" >&2
    exit 1
fi
mv -fT -- "$partial" "$destination"
