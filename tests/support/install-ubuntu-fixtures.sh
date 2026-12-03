#!/bin/sh
# Fetch fixture dependencies with a time limit before allowing dpkg to install them.
set -eu

if [ "$#" -lt 2 ]; then
    echo 'Usage: install-ubuntu-fixtures.sh UBUNTU.sources PACKAGE...' >&2
    exit 2
fi

sources=$1
shift

fetch() {
    limit=$1
    shift
    sudo timeout --kill-after=5s "$limit" apt-get \
        -o "Dir::Etc::sourcelist=$sources" -o Dir::Etc::sourceparts=- \
        -o APT::Get::List-Cleanup=0 -o Acquire::Retries=1 \
        -o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15 "$@"
}

prepare() {
    fetch 60s update --error-on=any &&
        fetch 105s install --download-only --yes --no-install-recommends "$@"
}

if ! prepare "$@"; then
    echo 'Ubuntu dependency fetch failed. Retrying through archive.ubuntu.com.' >&2
    fallback=$(mktemp --suffix=.sources)
    trap 'rm -f -- "$fallback"' EXIT
    # Keep the runner's suites, components and Signed-By key. Change only its mirror URI.
    if ! awk '
        $1 == "URIs:" {
            for (i = 2; i <= NF; i++) {
                if ($i == "mirror+file:/etc/apt/apt-mirrors.txt") {
                    $i = "https://archive.ubuntu.com/ubuntu/"
                    replaced = 1
                }
            }
        }
        { print }
        END { if (!replaced) exit 1 }
    ' "$sources" > "$fallback"; then
        echo 'Could not find the runner Ubuntu mirror URI for the fallback.' >&2
        exit 1
    fi
    chmod a+r "$fallback"
    sources=$fallback
    prepare "$@"
fi

sudo apt-get -o "Dir::Etc::sourcelist=$sources" -o Dir::Etc::sourceparts=- \
    install --no-download --yes --no-install-recommends "$@"
