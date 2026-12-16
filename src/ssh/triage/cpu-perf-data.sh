review_perf() {
    if command -v perf >/dev/null && perf --version >/dev/null 2>&1; then
        return
    fi

    # Read only a simple ID. Never execute os-release or transmit a shell command.
    local release line distro=unknown manager=unknown candidate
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
    for candidate in apt-get dnf yum pacman; do
        if command -v "$candidate" >/dev/null; then
            manager=$candidate
            break
        fi
    done
    printf 'w11term-perf-unavailable-v1\t%s\t%s\t%s\n' "$distro" "$manager" "$EUID"
    exit 0
}

emit_perf_data() {
    local recording=$1 size digest
    size=$(wc -c < "$recording")
    digest=$(sha256sum < "$recording")
    printf 'w11term-perf-data-v1\t%s\t%s\n' "$size" "${digest%% *}"
    cat -- "$recording"
}
