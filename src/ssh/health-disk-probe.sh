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

if [[ ${4:-} == files ]]; then
    if ! command -v find >/dev/null || ! command -v stat >/dev/null; then
        printf '%s\n' 'File scans require GNU find and stat.' >&2
        exit 2
    fi
    if ! identity=$(timeout -k 1 1 stat -c '%d %F' -- "$directory" 2>/dev/null) ||
       [[ ${identity#* } != directory ]]; then
        printf '%s\n' 'The file scan target is no longer an accessible directory.' >&2
        exit 2
    fi
    # A file itself can be a mountpoint. Include st_dev so the reader can
    # exclude such entries even though find never descends into a child.
    printf 'w11term-health-files-v1\0device=%s\0' "${identity%% *}"
    scan=(find -P "$directory" -xdev -mindepth 1 -maxdepth 1 -type f -printf '%D\t%b\t%s\t%p\0')
elif [[ ${4:-} == inodes ]]; then
    printf 'w11term-health-inodes-v1\0'
    scan=(du -P -x -d 1 --inodes -0 -- "$directory")
else
    printf 'w11term-health-disk-v1\0'
    scan=(du -P -x -d 1 -B 1 -0 -- "$directory")
fi
seconds=3
if [[ ${4:-} != files ]]; then
    # du buffers NUL-delimited rows in a pipe. Keep finished directories
    # available even when the timeout interrupts a much larger sibling.
    if command -v stdbuf >/dev/null; then
        scan=(stdbuf -o0 "${scan[@]}")
    fi
    if [[ ${5:-} == extended ]]; then
        seconds=20
    fi
fi
timeout -k 1 "$seconds" "${scan[@]}" 2>/dev/null |
    head -z -n 1025 | head -c 524288
statuses=("${PIPESTATUS[@]}")
if (( statuses[0] == 0 && statuses[1] == 0 && statuses[2] == 0 )); then
    printf '\0disk-end=complete\0'
elif [[ ${4:-} != files ]] && (( statuses[0] == 124 || statuses[0] == 137 )); then
    printf '\0disk-end=timeout\0'
else
    printf '\0disk-end=partial\0'
fi
