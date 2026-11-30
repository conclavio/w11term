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


def main():
    template = (
        Path(__file__).resolve().parents[1] / "src/ssh/health/docker/inspect.gotmpl"
    )
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    contents = io.BytesIO()
    with tarfile.open(fileobj=contents, mode="w") as archive:
        entry = tarfile.TarInfo("fixture")
        entry.size = 7
        archive.addfile(entry, io.BytesIO(b"fixture"))
    tag = f"w11term-inspect-test:{uuid.uuid4().hex}"
    secret = "w11term-unrequested-environment-value"
    docker("image", "import", "-", tag, data=contents.getvalue())
    try:
        with tempfile.TemporaryDirectory(prefix="w11term Docker mount ") as directory:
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
                assert details["logging_driver"] == "json-file", details
                assert details["mounts"] == [{
                    "kind": "bind", "source": directory,
                    "destination": "/fixture-mount", "read_write": False,
                }], details
                assert isinstance(details["networks"], list), details
                assert details["ports"] is None or isinstance(details["ports"], dict), details
                assert secret not in output and "W11TERM_INSPECT_SECRET" not in output
            finally:
                docker("container", "rm", container)
    finally:
        docker("image", "rm", tag)


if __name__ == "__main__":
    main()
