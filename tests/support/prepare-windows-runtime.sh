#!/bin/sh
# Run in Git Bash before Cargo on fresh Windows runners. Reactor stages
# these archives by filename and can silently continue after a failed fetch.
set -eu

if ! grep -Fqx 'windows-reactor-setup = "=0.100.0"' Cargo.toml; then
    echo 'Review the pinned Windows runtime inputs for the new Reactor version.' >&2
    exit 1
fi

cache=$(cygpath -u "${LOCALAPPDATA:?}")/windows-reactor-setup/temp
mkdir -p -- "$cache"

stage_package() {
    filename="$1.$2.nupkg"
    package=$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')
    url="https://api.nuget.org/v3-flatcontainer/$package/$2/$package.$2.nupkg"
    echo "Verifying $filename"
    sh tests/support/download-release.sh "$url" "$3" "$cache/$filename"
}

stage_package Microsoft.WindowsAppSDK.Runtime 2.4.0 \
    93f48b096416ab7b908ea30690bba47de8264cd2f22dd7b0ad97187a86d00120
stage_package Microsoft.Web.WebView2 1.0.4078.44 \
    dc4d1d9168df26b830398303e50210b6e1729f6ce5a7ac69d2c766852f489962
