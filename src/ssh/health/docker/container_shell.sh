# w11term-docker-container-shell-v1
actual=$(LC_ALL=C docker container inspect --format '{{.Id}} {{.State.Status}}' -- "$1") || exit $?
if [ "$actual" != "$1 running" ]; then
    printf '%s\n' 'Docker no longer reports the selected ID as a running container' >&2
    exit 1
fi
exec docker container exec --interactive --tty -- "$1" /bin/sh -i
