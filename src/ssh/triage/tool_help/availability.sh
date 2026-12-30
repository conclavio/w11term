set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
if [[ $(uname -s) != Linux ]]; then
    printf '%s\n' 'Checking diagnostic tools requires Linux.' >&2
    exit 2
fi
detect_packages
printf 'w11term-diagnostic-tools-v1\t%s\t%s\t%s\n' "$distro" "$manager" "$EUID"
for tool in "$@"; do
    available=0
    if command -v "$tool" >/dev/null; then
        available=1
        # A kernel-specific perf wrapper may be present but unusable.
        if [[ $tool == perf ]]; then
            if command -v timeout >/dev/null; then
                timeout -k 1s 2s perf --version >/dev/null 2>&1 || available=0
            else
                perf --version >/dev/null 2>&1 || available=0
            fi
        fi
    fi
    printf '%s\t%s\n' "$tool" "$available"
done
