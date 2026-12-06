import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
import uuid


def docker(*args, data=None):
    return subprocess.run(
        ["docker", *args], input=data, stdout=subprocess.PIPE, check=True, timeout=30
    ).stdout.decode().strip()


def fixture_image(directory):
    binary = Path(directory) / "fixture"
    subprocess.run(
        ["cc", "-static", "-x", "c", "-", "-o", str(binary)],
        input=b"#include <unistd.h>\nint main(void) { for (;;) pause(); }\n",
        check=True,
        timeout=20,
    )
    contents = io.BytesIO()
    with tarfile.open(fileobj=contents, mode="w") as archive:
        archive.add(binary, arcname="fixture")
    return contents.getvalue()


def check_usage(container):
    args = ("container", "stats", "--no-stream", "--no-trunc", "--format", "{{json .}}",
            "--", container)
    docker("container", "start", container)
    running = json.loads(docker(*args))
    assert running["ID"] == container, running
    assert running["CPUPerc"].endswith("%"), running
    assert running["MemUsage"].endswith(" / 64MiB"), running
    assert running["PIDs"] == "1", running
    assert all(" / " in running[field] for field in ("NetIO", "BlockIO")), running
    docker("container", "stop", "--timeout=0", container)
    stopped = json.loads(docker(*args))
    assert stopped["ID"] == container, stopped
    assert stopped["MemUsage"] == "0B / 0B", stopped


def check_restart_policy(container, tag, projection):
    probe = Path(__file__).resolve().parents[1] / "src/ssh/health-docker-restart-policy.sh"
    initial = f"{container} false on-failure 0"
    rejected = subprocess.run(
        ["sh", probe, container, f"{container} false on-failure 1", "always"],
        capture_output=True, text=True, timeout=15,
    )
    assert rejected.returncode != 0 and "restart policy changed" in rejected.stderr, rejected
    expected = initial
    for new, name, retries in (
        ("on-failure:3", "on-failure", 3),
        ("always", "always", 0),
        ("unless-stopped", "unless-stopped", 0),
        ("no", "no", 0),
    ):
        subprocess.run(["sh", probe, container, expected, new], check=True, timeout=15)
        details = json.loads(docker("container", "inspect", "--format", projection, "--", container))
        assert details["restart_policy"] == name and details["restart_max_retries"] == retries, details
        assert details["status"] == "exited" and details["auto_remove"] is False, details
        expected = f"{container} false {name} {retries}"

    disposable = docker("container", "create", "--rm", tag, "/fixture")
    try:
        rejected = subprocess.run(
            ["sh", probe, disposable, f"{disposable} false no 0", "always"],
            capture_output=True, text=True, timeout=15,
        )
        assert rejected.returncode != 0 and "restart policy changed" in rejected.stderr, rejected
        details = json.loads(docker("container", "inspect", "--format", projection, "--", disposable))
        assert details["auto_remove"] is True and details["restart_policy"] in ("no", ""), details
    finally:
        docker("container", "rm", "--force", disposable)


def main():
    template = (
        Path(__file__).resolve().parents[1] / "src/ssh/health/docker/inspect.gotmpl"
    )
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    tag = f"w11term-inspect-test:{uuid.uuid4().hex}"
    secret = "w11term-unrequested-environment-value"
    with tempfile.TemporaryDirectory(prefix="w11term Docker mount ") as directory:
        docker("image", "import", "-", tag, data=fixture_image(directory))
        try:
            container = docker(
                "container", "create", "--memory=64m", "--cpus=1.5",
                "--restart=on-failure", "--log-driver=json-file",
                "--env", f"W11TERM_INSPECT_SECRET={secret}",
                "--mount", f"type=bind,source={directory},target=/fixture-mount,readonly",
                "--expose=8080/tcp", tag, "/fixture",
            )
            try:
                output = docker("container", "inspect", "--format", projection, "--", container)
                details = json.loads(output)
                assert details["id"] == container, details
                assert details["image"] == tag, details
                assert details["status"] == "created", details
                assert details["health"] is None, details
                assert details["memory"] == 64 * 1024 * 1024, details
                assert details["nanocpus"] == 1_500_000_000, details
                assert details["restart_policy"] == "on-failure", details
                assert details["restart_max_retries"] == 0 and details["auto_remove"] is False, details
                assert details["logging_driver"] == "json-file", details
                assert details["mounts"] == [{
                    "kind": "bind", "source": directory,
                    "destination": "/fixture-mount", "read_write": False,
                }], details
                assert isinstance(details["networks"], list), details
                assert details["ports"] is None or isinstance(details["ports"], dict), details
                assert secret not in output and "W11TERM_INSPECT_SECRET" not in output
                check_usage(container)
                check_restart_policy(container, tag, projection)
            finally:
                docker("container", "rm", "--force", container)
        finally:
            docker("image", "rm", tag)


if __name__ == "__main__":
    main()
