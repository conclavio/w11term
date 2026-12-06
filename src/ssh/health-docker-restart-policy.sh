# w11term-health-docker-restart-policy-v1
export LC_ALL=C
id=$1
expected=$2
next=$3
actual=$(docker container inspect --format '{{.Id}} {{.HostConfig.AutoRemove}} {{if .HostConfig.RestartPolicy.Name}}{{.HostConfig.RestartPolicy.Name}}{{else}}no{{end}} {{.HostConfig.RestartPolicy.MaximumRetryCount}}' -- "$id") || exit "$?"
if [ "$actual" != "$expected" ]; then
    printf '%s\n' 'The container or its restart policy changed. Refresh container details.' >&2
    exit 1
fi
exec docker container update --restart="$next" -- "$id"
