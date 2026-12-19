# Docker container usage
set -e
row=$(LC_ALL=C docker container stats --no-stream --no-trunc --format "{{.ID}} CPU: {{.CPUPerc}}
Memory: {{.MemUsage}}
Memory percent: {{.MemPerc}}
Network I/O: {{.NetIO}}
Block I/O: {{.BlockIO}}
Tasks: {{.PIDs}}" -- "$1")
case "$row" in
    "$1 "*) printf "%s\n" "${row#* }" ;;
    *) echo "Docker did not return the inspected container ID" >&2; exit 82 ;;
esac
