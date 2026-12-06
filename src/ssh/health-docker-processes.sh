# w11term-health-docker-processes-v1
export LC_ALL=C
id=$1
probe() {
    docker container inspect --format '{{.Id}} {{.State.Status}} {{.State.StartedAt}}' -- "$id"
}
before=$(probe) || exit "$?"
case "$before" in
    "$id "*) ;;
    *)
        printf '%s\n' 'Docker no longer reports the selected container ID' >&2
        exit 1
        ;;
esac
state=${before#* }
state=${state%% *}
printf 'w11term-docker-processes-v1 %s %s\n' "$id" "$state"
case "$state" in
    running|paused) ;;
    *) exit 0 ;;
esac
docker container top "$id" -o pid=PID -o ppid=PPID -o pcpu=CPU -o rss=RSS -o stat=STATE -o comm=COMMAND || exit "$?"
after=$(probe) || exit "$?"
if [ "$after" != "$before" ]; then
    printf '%s\n' 'The container changed while reading its processes. Refresh the process list.' >&2
    exit 1
fi
