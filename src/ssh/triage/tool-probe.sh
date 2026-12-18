# Never source the SSH host's release file or run a package manager.
detect_packages() {
    local release line candidate
    distro=unknown manager=unknown
    local id_pattern="^ID=[\"']?([a-z0-9._-]{1,48})[\"']?$"
    for release in /etc/os-release /usr/lib/os-release; do
        [[ -f $release && -r $release ]] || continue
        while IFS= read -r -n 4096 line || [[ -n $line ]]; do
            if [[ $line =~ $id_pattern ]]; then
                distro=${BASH_REMATCH[1]}
                break
            fi
        done < "$release"
        break
    done
    local -a choices=()
    case "$distro" in
        ubuntu|debian) choices=(apt-get) ;;
        arch) choices=(pacman) ;;
        rhel|rocky|almalinux|centos|fedora|ol) choices=(dnf yum) ;;
    esac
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
