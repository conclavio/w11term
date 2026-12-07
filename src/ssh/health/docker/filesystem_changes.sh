# w11term-docker-filesystem-v1
verify_container() {
    actual=$(LC_ALL=C docker container inspect --format '{{.Id}}' -- "$1") || return $?
    if [ "$actual" != "$1" ]; then
        printf '%s\n' 'Docker no longer reports the selected container ID' >&2
        return 1
    fi
}

verify_container "$1" || exit $?
# Forward stdin until the Engine closes its HTTP response. An early EOF can
# cancel the request on the daemon.
LC_ALL=C docker system dial-stdio || exit $?
verify_container "$1"
