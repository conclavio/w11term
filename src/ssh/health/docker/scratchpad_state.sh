# Docker container state
set -e
row=$(LC_ALL=C docker container inspect --format "{{.Id}} State: {{.State.Status}}
Health: {{with index .State \"Health\"}}{{.Status}}{{else}}none{{end}}
Restarts: {{.RestartCount}}
OOM killed: {{.State.OOMKilled}}
Exit code: {{.State.ExitCode}}" -- "$1")
case "$row" in
    "$1 "*) printf "%s\n" "${row#* }" ;;
    *) echo "Docker did not return the inspected container ID" >&2; exit 82 ;;
esac
