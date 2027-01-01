# Never source the SSH host's release file or run a package manager.
detect_packages() {
    local release line candidate contents= id= version=
    distro=unknown manager=unknown
    local field="^(ID|VERSION_ID)=([\"']?)([a-z0-9._-]{1,48})([\"']?)$"
    for release in /etc/os-release /usr/lib/os-release; do
        [[ -f $release && -r $release ]] || continue
        # Read just this file. A successful read hit a NUL or the size cap
        # before EOF, so do not interpret partial or binary input.
        if IFS= read -r -d '' -n 65536 contents < "$release"; then
            break
        fi
        while IFS= read -r line; do
            [[ $line =~ $field && ${BASH_REMATCH[2]} == "${BASH_REMATCH[4]}" ]] || continue
            case ${BASH_REMATCH[1]} in
                ID) id=${BASH_REMATCH[3]} ;;
                VERSION_ID) version=${BASH_REMATCH[3]} ;;
            esac
        done <<< "$contents"
        break
    done
    distro=${id:-unknown}
    local -a choices=()
    case "$distro" in
        ubuntu|debian) choices=(apt-get) ;;
        arch) choices=(pacman) ;;
        rhel|rocky|almalinux|centos|fedora|ol) choices=(dnf yum) ;;
    esac
    # Ubuntu 26.04 and later ship perf independently of the kernel ABI.
    if [[ $distro == ubuntu && $version =~ ^(2[6-9]|[3-9][0-9])\.(04|10)$ ]]; then
        distro=ubuntu-linux-perf
    fi
    for candidate in "${choices[@]}"; do
        if command -v "$candidate" >/dev/null; then
            manager=$candidate
            break
        fi
    done
}

report_unavailable() {
    local distro manager
    detect_packages
    printf 'w11term-%s-unavailable-v1\t%s\t%s\t%s\n' "$1" "$distro" "$manager" "$EUID"
    exit 0
}
