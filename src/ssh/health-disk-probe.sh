# w11term-health-disk-v1
set -u
LC_ALL=C
export LC_ALL

if ! command -v du >/dev/null || ! command -v head >/dev/null ||
   ! command -v realpath >/dev/null || ! command -v findmnt >/dev/null ||
   ! command -v timeout >/dev/null; then
    printf '%s\n' 'Disk scans require du, head, realpath, findmnt, and timeout.' >&2
    exit 2
fi

# The client supplies one octal escape per path byte. Keep the pathname in a
# variable so shell metacharacters and newlines remain literal.
printf -v directory '%b' "$2"
if ! IFS= read -r -d '' resolved < <(timeout -k 1 1 realpath -ez -- "$directory" 2>/dev/null) ||
   [[ "$directory" != "$resolved" ]]; then
    printf '%s\n' 'The disk scan path could not be resolved without following a symbolic link.' >&2
    exit 2
fi
columns=ID
expected=$1
if [[ -n ${3:-} ]]; then
    columns=ID,MAJ:MIN
    expected+=" $3"
fi
if ! mount=$(timeout -k 1 1 findmnt --noheadings --raw --output "$columns" --target "$directory" 2>/dev/null) ||
   [[ "$mount" != "$expected" ]]; then
    printf '%s\n' 'The selected mount changed or the directory is on a different mount.' >&2
    exit 2
fi

printf 'w11term-health-disk-v1\0'
timeout -k 1 3 du -P -x -d 1 -B 1 -0 -- "$directory" 2>/dev/null |
    head -z -n 1025 | head -c 524288
statuses=("${PIPESTATUS[@]}")
if (( statuses[0] == 0 && statuses[1] == 0 && statuses[2] == 0 )); then
    printf '\0disk-end=complete\0'
else
    printf '\0disk-end=partial\0'
fi
