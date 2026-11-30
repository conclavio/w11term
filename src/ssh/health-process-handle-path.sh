number=$3
path=$4
boot=$5
mount_id=$6
inode=$7
fd=$process/fd/$number

check_process
if [ -n "$boot" ]; then
    current_boot=$(head -c 37 /proc/sys/kernel/random/boot_id 2>/dev/null) || current_boot=
    [ "$current_boot" = "$boot" ] || fail 'The Linux boot identity changed or is unavailable.'
fi

check_descriptor_path() {
    link=$(readlink -n "$fd" 2>/dev/null && printf '.') || link=
    [ "$link" = "$path." ] && [ "$fd" -ef "$path" ] ||
        fail 'The descriptor no longer resolves to the captured path in the SSH filesystem.'
    if [ -n "$mount_id$inode" ]; then
        awk -v mount_id="$mount_id" -v inode="$inode" '
            $1 == "mnt_id:" { mount_seen = $2 }
            $1 == "ino:" { inode_seen = $2 }
            NR == 8 { exit }
            END {
                exit ((mount_id != "" && "n" mount_seen != "n" mount_id) ||
                      (inode != "" && "n" inode_seen != "n" inode))
            }
        ' "$process/fdinfo/$number" 2>/dev/null || fail 'The open descriptor now refers to a different file or directory.'
    fi
}

check_descriptor_path
if [ -d "$fd" ]; then
    kind=directory
elif [ -f "$fd" ]; then
    kind=file
else
    fail 'This descriptor is not a regular file or directory.'
fi
check_process
check_descriptor_path
printf '%s\n' "$kind"
