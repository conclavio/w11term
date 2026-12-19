from contextlib import ExitStack
import io
import json
import os
from pathlib import Path
import select
import subprocess
import tarfile
import tempfile
import time
import uuid


def docker(*args, data=None):
    return subprocess.run(
        ["docker", *args], input=data, stdout=subprocess.PIPE, check=True, timeout=30
    ).stdout.decode().strip()


def fixture_image(directory):
    binary = Path(directory) / "fixture"
    subprocess.run(
        ["cc", "-static", "-x", "c", "-", "-o", str(binary)],
        input=(
            b"#include <stdio.h>\n#include <string.h>\n#include <unistd.h>\n"
            b"int main(int argc, char **argv) {\n"
            b"  if (strcmp(argv[0], \"/bin/sh\") == 0) {\n"
            b"    if (argc != 2 || strcmp(argv[1], \"-i\") || !isatty(0) || !isatty(1)) return 2;\n"
            b"    printf(\"container-shell-ready uid=%ld\\n\", (long)getuid()); fflush(stdout);\n"
            b"    char line[128];\n"
            b"    while (fgets(line, sizeof(line), stdin)) {\n"
            b"      if (strcmp(line, \"exit\\n\") == 0) return 0;\n"
            b"      printf(\"container-shell:%s\", line); fflush(stdout);\n"
            b"    }\n"
            b"    return 3;\n"
            b"  }\n"
            b"  if (argc > 1 && strcmp(argv[1], \"--write-volume\") == 0) {\n"
            b"    char block[4096]; memset(block, 'x', sizeof(block));\n"
            b"    FILE *file = fopen(\"/data/fixture-volume-payload\", \"wb\");\n"
            b"    if (!file) return 2;\n"
            b"    for (int i = 0; i < 64; ++i) {\n"
            b"      if (fwrite(block, sizeof(block), 1, file) != 1) return 2;\n"
            b"    }\n"
            b"    return fclose(file) == EOF ? 2 : 0;\n"
            b"  }\n"
            b"  if (argc > 1 && strcmp(argv[1], \"--filesystem-changes\") == 0) {\n"
            b"    FILE *file = fopen(\"/fixture-base\", \"ab\");\n"
            b"    if (!file || fputs(\"changed\", file) < 0 || fclose(file) == EOF) return 2;\n"
            b"    if (unlink(\"/fixture-obsolete\") != 0) return 2;\n"
            b"    file = fopen(\"/new file\\nD fake path\", \"wb\");\n"
            b"    const char bytes[] = {'w', 0, 'z', '\\n'};\n"
            b"    if (!file || fwrite(bytes, sizeof(bytes), 1, file) != 1 || fclose(file) == EOF) return 2;\n"
            b"    if (symlink(\"/fixture-base\", \"/fixture-link\") != 0) return 2;\n"
            b"    for (int i = 0; i < 96; ++i) {\n"
            b"      char path[64]; snprintf(path, sizeof(path), \"/fixture-added-%03d\", i);\n"
            b"      file = fopen(path, \"wb\");\n"
            b"      if (!file || fclose(file) == EOF) return 2;\n"
            b"    }\n"
            b"    return 0;\n"
            b"  }\n"
            b"  if (argc > 1 && strcmp(argv[1], \"--wait\") != 0) {\n"
            b"    puts(\"probe stdout\"); fputs(\"probe stderr\\n\", stderr); return 1;\n"
            b"  }\n"
            b"  for (;;) pause();\n"
            b"}\n"
        ),
        check=True,
        timeout=20,
    )
    contents = io.BytesIO()
    with tarfile.open(fileobj=contents, mode="w") as archive:
        archive.add(binary, arcname="fixture")
        archive.add(binary, arcname="bin/sh")
        for name in ("fixture-base", "fixture-obsolete"):
            baseline = b"image baseline"
            entry = tarfile.TarInfo(name)
            entry.size = len(baseline)
            archive.addfile(entry, io.BytesIO(baseline))
    return contents.getvalue()


def scratchpad_check(kind, container, expected_exit=0):
    script = Path(__file__).resolve().parents[1] / f"src/ssh/health/docker/scratchpad_{kind}.sh"
    result = subprocess.run(
        ["/bin/sh", "-c", script.read_text().rstrip(), "w11term-docker-check", container],
        capture_output=True, text=True, timeout=15,
    )
    assert result.returncode == expected_exit, result
    if expected_exit:
        assert not result.stdout and "inspected container ID" in result.stderr, result
        return
    assert container not in result.stdout
    assert "w11term-unrequested-environment-value" not in result.stdout
    assert "w11term-private-process-argument" not in result.stdout
    return result.stdout.splitlines()


def check_usage(container, tag):
    args = ("container", "stats", "--no-stream", "--no-trunc", "--format", "{{json .}}",
            "--", container)
    docker("container", "start", container)
    running = json.loads(docker(*args))
    assert running["ID"] == container, running
    assert running["CPUPerc"].endswith("%"), running
    assert running["MemUsage"].endswith(" / 64MiB"), running
    assert running["PIDs"] == "1", running
    assert all(" / " in running[field] for field in ("NetIO", "BlockIO")), running
    state = scratchpad_check("state", container)
    assert state == ["State: running", "Health: none", "Restarts: 0", "OOM killed: false", "Exit code: 0"], state
    usage = scratchpad_check("usage", container)
    assert [line.split(": ", 1)[0] for line in usage] == [
        "CPU", "Memory", "Memory percent", "Network I/O", "Block I/O", "Tasks",
    ], usage
    assert usage[1].endswith(" / 64MiB") and usage[5] == "Tasks: 1", usage
    # Docker accepts a prefix. Both scripts must withhold a different returned ID.
    for kind in ("state", "usage"):
        scratchpad_check(kind, container[:12], expected_exit=82)
    peer = docker("container", "create", tag, "/fixture")
    try:
        rows = [json.loads(line) for line in docker(*args, peer).splitlines()]
        assert len(rows) == 2, rows
        batch = {row["ID"]: row for row in rows}
        assert set(batch) == {container, peer}, batch
        assert batch[container]["MemUsage"].endswith(" / 64MiB"), batch
        assert batch[peer]["MemUsage"] == "0B / 0B", batch
    finally:
        docker("container", "rm", "--force", peer)
    docker("container", "stop", "--timeout=0", container)
    docker("container", "wait", container)
    stopped = json.loads(docker(*args))
    assert stopped["ID"] == container, stopped
    assert stopped["MemUsage"] == "0B / 0B", stopped
    assert scratchpad_check("state", container)[0] == "State: exited"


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


def container_events(container, projection):
    output = docker(
        "events", "--since=1h", "--until=-1s", "--filter=type=container",
        f"--filter=container={container}", "--format", projection,
    )
    events = [json.loads(line) for line in output.splitlines()]
    assert events and all(event["id"] == container and event["kind"] == "container" for event in events), events
    assert all(event["time_nano"] > 0 for event in events), events
    return output, events


def check_container_events(container, tag, projection):
    private_argument = "w11term-private-exec-argument"
    shadow = docker("container", "create", tag, "/fixture")
    volume = f"w11term-activity-{uuid.uuid4().hex}"
    try:
        docker("volume", "create", "--label", "private-activity-fixture=hidden", volume)
        docker("container", "start", container)
        result = subprocess.run(
            ["docker", "container", "exec", container, "/fixture", private_argument],
            capture_output=True, timeout=15,
        )
        assert result.returncode == 1, result
        docker("container", "stop", "--timeout=0", container)
        output, events = container_events(container, projection)
        assert shadow not in output and private_argument not in output, output
        actions = [event["action"] for event in events]
        assert {"create", "start", "exec_start", "die", "stop"}.issubset(actions), events
        assert any(event["action"] == "die" and event["exit_code"] == "137" for event in events), events
        assert any(event["action"] == "kill" and event["signal"] == "9" for event in events), events
        activity = docker("events", "--since=1h", "--until=-1s", "--format", projection)
        rows = [json.loads(line) for line in activity.splitlines()]
        assert any(row["id"] == shadow and row["kind"] == "container" and row["name"] for row in rows), rows
        assert any(row["id"] == volume and row["kind"] == "volume" and row["scope"] == "local" for row in rows), rows
        assert private_argument not in activity and "private-activity-fixture" not in activity, activity
        check_activity_follow(projection, volume)
    finally:
        docker("volume", "rm", volume)
        docker("container", "rm", "--force", shadow)


def check_activity_follow(projection, retained_volume):
    with tempfile.TemporaryDirectory() as directory, ExitStack() as cleanup:
        output = Path(directory) / "events.jsonl"
        with output.open("wb") as writer:
            follower = subprocess.Popen(
                ["docker", "events", "--since=1h", "--format", projection], stdout=writer,
            )
            try:
                def await_volume(name):
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline and follower.poll() is None:
                        text = output.read_bytes()
                        complete = text[:text.rfind(b"\n") + 1]
                        for line in complete.splitlines():
                            event = json.loads(line)
                            if event["id"] == name and event["kind"] == "volume" and event["action"] == "create":
                                return
                        time.sleep(0.05)
                    raise AssertionError(f"Docker activity stream did not report volume {name}")

                await_volume(retained_volume)
                live_volume = docker("volume", "create", f"w11term-live-activity-{uuid.uuid4().hex}")
                cleanup.callback(docker, "volume", "rm", live_volume)
                await_volume(live_volume)
                assert follower.poll() is None
            finally:
                follower.terminate()
                try:
                    follower.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    follower.kill()
                    follower.wait()


def check_attached_network(container, peer):
    templates = Path(__file__).resolve().parents[1] / "src/ssh/health/docker"
    network_format = "".join(line.strip() for line in (templates / "network.gotmpl").read_text().splitlines())
    list_format = "".join(line.strip() for line in (templates / "network_list.gotmpl").read_text().splitlines())
    container_format = "".join(line.strip() for line in (templates / "inspect.gotmpl").read_text().splitlines())
    event_format = "".join(line.strip() for line in (templates / "events.gotmpl").read_text().splitlines())
    name = f"w11term-network-{uuid.uuid4().hex}"
    with ExitStack() as cleanup:
        network = docker("network", "create", "--driver=bridge", "--internal",
                         "--label=private-fixture=hidden", "--label=com.docker.compose.project=fixture-project",
                         "--label=com.docker.compose.network=frontend", name)
        cleanup.callback(docker, "network", "rm", network)
        inventory = docker("network", "ls", "--no-trunc", "--format", list_format)
        row = next(record for record in map(json.loads, inventory.splitlines()) if record["name"] == name)
        assert row == {"id": network, "name": name, "driver": "bridge", "scope": "local",
                       "compose_project": "fixture-project", "compose_network": "frontend"}, row
        assert "private-fixture" not in inventory
        empty_network = docker("network", "inspect", "--format", network_format, "--", row["id"])
        assert not json.loads(empty_network)["endpoints"], empty_network
        for endpoint in (container, peer):
            docker("network", "connect", network, endpoint)
            cleanup.callback(docker, "network", "disconnect", network, endpoint)
        output = docker("network", "inspect", "--format", network_format, "--", network)
        details = json.loads(output)
        assert details["id"] == network and details["name"] == name, details
        assert details["driver"] == "bridge" and details["scope"] == "local" and details["internal"], details
        assert details["subnets"] and details["subnets"][0]["subnet"], details
        assert details["subnets"][0]["gateway"], details
        addresses = {row["id"]: row["ipv4"] for row in details["endpoints"]}
        assert {container, peer} == addresses.keys() and all(addresses.values()), details
        events = docker("events", "--since=1h", "--until=-1s", "--filter=type=network",
                        "--filter", f"network={network}", "--format", event_format)
        assert any(event["id"] == network and event["name"] == name and event["action"] == "connect"
                   for event in map(json.loads, events.splitlines())), events
        inspected = json.loads(docker("container", "inspect", "--format", container_format, "--", container))
        attached = next(row for row in inspected["networks"] if row["name"] == name)
        assert attached["network_id"] == network and attached["ipv4"] == addresses[container].split("/")[0]
        assert "private-fixture" not in output


def check_volume_consumers(tag):
    templates = Path(__file__).resolve().parents[1] / "src/ssh/health/docker"
    def projection(name):
        return "".join(line.strip() for line in (templates / name).read_text().splitlines())

    name = f"w11term-data-{uuid.uuid4().hex}"
    with ExitStack() as cleanup:
        volume = docker("volume", "create", "--label=private-fixture=hidden", name)
        cleanup.callback(docker, "volume", "rm", volume)
        spare = docker("volume", "create", "--label=private-fixture=hidden",
                       "--label=com.docker.compose.project=fixture-project",
                       "--label=com.docker.compose.volume=snapshots", f"{name}-spare")
        cleanup.callback(docker, "volume", "rm", spare)
        catalog = docker("volume", "ls", "--format", projection("volume_list.gotmpl"))
        catalog_rows = {row["name"]: row for row in map(json.loads, catalog.splitlines())}
        assert catalog_rows[spare] == {
            "name": spare, "driver": "local", "scope": "local",
            "compose_project": "fixture-project", "compose_volume": "snapshots",
        }, catalog_rows[spare]
        assert catalog_rows[volume]["compose_project"] == "" and "private-fixture" not in catalog, catalog
        ids = []
        for attributes in ("", ",readonly"):
            container = docker("container", "create", "--mount",
                               f"type=volume,source={volume},target=/data{attributes}", tag, "/fixture")
            cleanup.callback(docker, "container", "rm", "--force", container)
            ids.append(container)
        running, stopped = ids
        docker("container", "start", running, stopped)
        docker("container", "stop", "--timeout=0", stopped)
        docker("container", "exec", running, "/fixture", "--write-volume")
        usage = docker("system", "df", "--verbose", "--format", projection("volume_disk_usage.gotmpl"))
        header, *lines = usage.splitlines()
        assert header == "w11term-docker-volume-disk-v1", usage
        listed = {row["name"]: row for row in map(json.loads, lines)}
        attached = listed[volume]
        assert attached["driver"] == "local" and attached["references"] == "2", attached
        assert attached["size"].endswith("kB") and abs(float(attached["size"][:-2]) * 1000 - 262144) < 5000, attached
        assert listed[spare]["references"] == "0", listed[spare]
        assert set(attached) == {"name", "driver", "size", "references"} and "private-fixture" not in usage, usage
        output = docker("volume", "inspect", "--format", projection("volume.gotmpl"), "--", volume)
        details = json.loads(output)
        assert details["name"] == name and details["driver"] == "local" and details["scope"] == "local", details
        assert details["mountpoint"].startswith("/") and details["created"], details
        assert "private-fixture" not in output
        inventory = docker("container", "ls", "--all", "--no-trunc",
                           "--filter", f"volume={volume}", "--format", projection("list.gotmpl"))
        rows = [json.loads(line) for line in inventory.splitlines()]
        assert {row["ID"]: row["State"] for row in rows} == {running: "running", stopped: "exited"}, rows
        attachment_rows = [json.loads(line) for line in docker(
            "container", "inspect", "--format", projection("compose_resources.gotmpl"), "--", running, stopped
        ).splitlines()]
        assert {row["id"] for row in attachment_rows} == {running, stopped}, attachment_rows
        for attachment_row in attachment_rows:
            assert set(attachment_row) == {"id", "project", "network_ids", "volumes"}, attachment_row
            assert attachment_row["volumes"] == [{"name": volume, "driver": "local"}], attachment_row
        assert not docker("container", "ls", "--all", "--no-trunc",
                          "--filter", f"volume={spare}", "--format", projection("list.gotmpl"))
        consumer = json.loads(docker("container", "inspect", "--format", projection("inspect.gotmpl"), "--", stopped))
        assert consumer["mounts"] == [{
            "kind": "volume", "name": name, "driver": "local", "source": details["mountpoint"],
            "destination": "/data", "read_write": False,
        }], consumer


def check_disk_usage():
    output = docker("system", "df", "--format", "{{json .}}")
    rows = {row["Type"]: row for row in map(json.loads, output.splitlines())}
    assert {"Images", "Containers", "Local Volumes"} <= rows.keys(), rows
    assert int(rows["Images"]["TotalCount"]) > 0 and int(rows["Containers"]["TotalCount"]) > 0, rows
    for row in rows.values():
        assert int(row["TotalCount"]) >= int(row["Active"]) >= 0, row
        assert row["Size"] and row["Reclaimable"], row


def check_build_cache_disk_usage(directory):
    template = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/build_cache_disk_usage.gotmpl"
    projection = "".join(line.strip() for line in template.read_text().splitlines())

    def records():
        output = docker("system", "df", "--verbose", "--format", projection)
        header, *lines = output.splitlines()
        assert header == "w11term-docker-build-cache-disk-v1", output
        rows = [json.loads(line) for line in lines]
        ids = {row["id"].removesuffix("*"): row for row in rows}
        assert len(ids) == len(rows), rows
        return ids

    before = records()
    context = Path(directory) / "build-cache-context"
    context.mkdir()
    suffix = uuid.uuid4().hex
    tag = f"w11term-build-cache-{suffix}:fixture"
    (context / "payload").write_text(suffix * 2048, encoding="ascii")
    (context / "Dockerfile").write_text("FROM scratch\nCOPY payload /payload\n", encoding="ascii")
    docker("build", "--no-cache", "--network=none", "--tag", tag, str(context))
    try:
        after = records()
        new = [after[key] for key in after.keys() - before.keys()]
        assert new, after
        assert any(row["last_used_at"] for row in new), new
        for row in new:
            assert set(row) == {"id", "kind", "size", "in_use", "shared", "uses", "last_used_at"}, row
            assert row["kind"] and row["size"].endswith("B") and int(row["uses"]) >= 0, row
            assert row["in_use"] in ("true", "false") and row["shared"] in ("true", "false"), row
            assert row["id"].endswith("*") == (row["in_use"] == "true"), row
    finally:
        docker("image", "rm", tag)


def check_container_disk_usage(directory, tag):
    template = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/container_disk_usage.gotmpl"
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    payload = Path(directory) / "layer-payload"
    payload.write_bytes(b"fixture writable layer\n" * 16384)
    with ExitStack() as cleanup:
        running = docker("container", "create", tag, "/fixture")
        cleanup.callback(docker, "container", "rm", "--force", running)
        stopped = docker("container", "create", tag, "/fixture")
        cleanup.callback(docker, "container", "rm", "--force", stopped)
        docker("container", "start", running, stopped)
        docker("container", "stop", "--timeout=0", stopped)
        docker("cp", str(payload), f"{stopped}:/layer-payload")
        output = docker("system", "df", "--verbose", "--format", projection)
        header, *lines = output.splitlines()
        assert header == "w11term-docker-container-disk-v1", output
        rows = {row["id"]: row for row in map(json.loads, lines)}
        assert rows[running]["state"] == "running", rows[running]
        written = rows[stopped]
        assert written["state"] == "exited" and written["status"].startswith("Exited"), written
        assert written["size"].endswith("kB") and "virtual" not in written["size"], written
        assert abs(float(written["size"][:-2]) * 1000 - payload.stat().st_size) < 5000, written
        assert set(written) == {"id", "name", "image", "state", "status", "size"}, written


def check_container_filesystem_changes(tag):
    probe = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/filesystem_changes.sh"
    with ExitStack() as cleanup:
        target = docker("container", "create", tag, "/fixture")
        cleanup.callback(docker, "container", "rm", "--force", target)
        docker("container", "start", target)
        docker("container", "exec", target, "/fixture", "--filesystem-changes")
        for state in ("running", "exited"):
            if state == "exited":
                docker("container", "stop", "--timeout=0", target)
            request = f"GET /containers/{target}/changes HTTP/1.0\r\nHost: docker\r\nConnection: close\r\n\r\n"
            with tempfile.TemporaryFile() as response, subprocess.Popen(
                ["sh", probe, target], stdin=subprocess.PIPE, stdout=response,
            ) as process:
                try:
                    process.stdin.write(request.encode("ascii"))
                    process.stdin.flush()
                    assert process.wait(timeout=15) == 0
                finally:
                    if process.poll() is None:
                        process.kill()
                response.seek(0)
                reply = response.read()
            header, delimiter, body = reply.partition(b"\r\n\r\n")
            assert delimiter and header.startswith(b"HTTP/1.0 200 ") and len(body) > 2048, header
            changes = {row["Path"]: row["Kind"] for row in json.loads(body)}
            assert changes["/fixture-base"] == 0, changes
            assert changes["/new file\nD fake path"] == 1 and "/fake path" not in changes, changes
            assert changes["/fixture-obsolete"] == 2, changes
            assert all(changes.get(f"/fixture-added-{i:03}") == 1 for i in range(96)), changes
            saved = subprocess.check_output(["sh", probe, target, "/new file\nD fake path"], timeout=15)
            with tarfile.open(fileobj=io.BytesIO(saved), mode="r:") as archive:
                (entry,) = archive
                assert entry.name == "new file\nD fake path" and entry.isfile(), entry
                assert archive.extractfile(entry).read() == b"w\0z\n"
        link = subprocess.check_output(["sh", probe, target, "/fixture-link"], timeout=15)
        with tarfile.open(fileobj=io.BytesIO(link), mode="r:") as archive:
            (entry,) = archive
            assert entry.name == "fixture-link" and entry.issym(), entry

        name = uuid.uuid4().hex + uuid.uuid4().hex
        substitute = docker("container", "create", "--name", name, tag, "/fixture")
        cleanup.callback(docker, "container", "rm", "--force", substitute)
        rejected = subprocess.run(["sh", probe, name], capture_output=True, timeout=15)
        assert rejected.returncode and rejected.stdout == b"", rejected
        assert b"Docker no longer reports the selected container ID" in rejected.stderr, rejected


def check_container_shell(tag):
    probe = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/container_shell.sh"

    def expect(master, marker):
        seen = b""
        deadline = time.monotonic() + 8
        while marker not in seen:
            remaining = max(0, deadline - time.monotonic())
            readable, _, _ = select.select([master], [], [], remaining)
            if not readable:
                break
            try:
                packet = os.read(master, 4096)
            except OSError:
                break
            if not packet:
                break
            seen += packet
        assert marker in seen, seen

    with ExitStack() as cleanup:
        container = docker("container", "create", "--user", "65534:65534", tag, "/fixture")
        cleanup.callback(docker, "container", "rm", "--force", container)
        docker("container", "start", container)
        master, slave = os.openpty()
        try:
            with subprocess.Popen(["sh", probe, container], stdin=slave, stdout=slave, stderr=slave) as shell:
                try:
                    expect(master, b"container-shell-ready uid=65534")
                    os.write(master, b"hello\n")
                    expect(master, b"container-shell:hello")
                    os.write(master, b"exit\n")
                    assert shell.wait(timeout=8) == 0
                finally:
                    if shell.poll() is None:
                        shell.kill()
        finally:
            os.close(master)
            os.close(slave)

        docker("container", "stop", "--timeout=0", container)
        rejected = subprocess.run(["sh", probe, container], capture_output=True, timeout=15)
        assert rejected.returncode and not rejected.stdout, rejected
        assert b"Docker no longer reports the selected ID as a running container" in rejected.stderr, rejected


def check_image_disk_usage(tag, container):
    template = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/image_disk_usage.gotmpl"
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    pinned = docker("container", "inspect", "--format", "{{.Image}}", "--", container)
    output = docker("system", "df", "--verbose", "--format", projection)
    header, *lines = output.splitlines()
    assert header == "w11term-docker-image-disk-v1", output
    rows = [json.loads(line) for line in lines]
    selected = [row for row in rows if row["id"] == pinned]
    assert len(selected) == 1 and pinned.startswith("sha256:") and len(pinned) == 71, selected
    image = selected[0]
    assert f"{image['repository']}:{image['tag']}" == tag, image
    assert int(image["containers"]) >= 1, image
    for field in ("size", "shared", "unique"):
        assert image[field].endswith("B"), image
    assert set(image) == {"id", "repository", "tag", "size", "shared", "unique", "containers"}, image


def check_image_consumers(tag, container, contents):
    templates = Path(__file__).resolve().parents[1] / "src/ssh/health/docker"

    def projection(name):
        return "".join(line.strip() for line in (templates / name).read_text().splitlines())

    identity = '{"id":{{json .Id}},"image":{{json (index . "Image")}}}'
    pinned = json.loads(docker("container", "inspect", "--format", identity, "--", container))["image"]
    output = docker("image", "inspect", "--format", projection("image.gotmpl"), "--", pinned)
    image = json.loads(output)
    assert image["id"] == pinned and tag in image["tags"], image
    assert image["os"] == "linux" and image["architecture"], image
    assert image["size"] > 0 and image["created"] and len(image["layers"]) == 1, image
    assert image["layers"][0].startswith("sha256:"), image
    assert set(image) == {"id", "tags", "digests", "os", "architecture", "variant", "size", "created", "layers"}
    with ExitStack() as cleanup:
        label = uuid.uuid4().hex
        alias_repository = f"w11term-image-catalog-{label}"
        alias = f"{alias_repository}:release"
        docker("image", "tag", pinned, alias)
        cleanup.callback(docker, "image", "rm", alias)
        events = docker("events", "--since=1h", "--until=-1s", "--filter=type=image",
                        "--format", projection("events.gotmpl"))
        assert any(event["id"] == pinned and event["name"] == alias and event["action"] == "tag"
                   for event in map(json.loads, events.splitlines())), events
        untagged = docker("image", "import", "--change", f"LABEL fixture.catalog={label}", "-", data=contents)
        cleanup.callback(docker, "image", "rm", untagged)
        catalog = docker("image", "ls", "--no-trunc", "--digests", "--format", projection("image_list.gotmpl"))
        entries = [json.loads(line) for line in catalog.splitlines()]
        tags = {(row["repository"], row["tag"]) for row in entries if row["id"] == pinned}
        assert (alias_repository, "release") in tags and tuple(tag.rsplit(":", 1)) in tags, tags
        assert any(row == {"id": untagged, "repository": "<none>", "tag": "<none>", "digest": "<none>"}
                   for row in entries), entries
        assert label not in catalog.replace(alias_repository, ""), catalog
    peer = docker("container", "create", pinned, "/fixture")
    try:
        docker("container", "start", peer)
        docker("container", "stop", "--timeout=0", peer)
        docker("container", "wait", peer)
        output = docker("container", "ls", "--all", "--no-trunc",
                        "--filter", f"ancestor={pinned}", "--format", projection("list.gotmpl"))
        rows = [json.loads(line) for line in output.splitlines()]
        assert {row["ID"]: row["State"] for row in rows} == {container: "created", peer: "exited"}, rows
        output = docker("container", "inspect", "--format", identity, "--", container, peer)
        assert {row["id"]: row["image"] for row in map(json.loads, output.splitlines())} == {
            container: pinned,
            peer: pinned,
        }, output
    finally:
        docker("container", "rm", "--force", peer)


def check_compose_inventory(directory, tag, standalone):
    template = Path(__file__).resolve().parents[1] / "src/ssh/health/docker/list.gotmpl"
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    compose_file = Path(directory) / "compose.yaml"
    compose_file.write_text(json.dumps({
        "services": {
            "gateway": {
                "image": tag, "command": ["/fixture"],
                "labels": {"private-fixture": "w11term-unrequested-compose-label"},
                "depends_on": {"worker": {"condition": "service_completed_successfully", "restart": True}},
            },
            "worker": {"image": tag, "command": ["/fixture", "emit"]},
        },
    }), encoding="utf-8")
    override_file = Path(directory) / "compose.override.yaml"
    override_file.write_text("services: {}\n", encoding="utf-8")
    project = f"w11term-compose-{uuid.uuid4().hex}"
    compose = ("compose", "-f", str(compose_file), "-f", str(override_file), "-p", project)
    try:
        docker(*compose, "create", "--scale", "gateway=2")
        # Start the replicas directly so Compose does not run their dependency.
        gateway_ids = docker(*compose, "ps", "--all", "--quiet", "gateway").splitlines()
        assert len(gateway_ids) == 2, gateway_ids
        docker("container", "start", "--", *gateway_ids)
        one_off_name = f"{project}-gateway-job"
        docker(*compose, "run", "--detach", "--no-deps", "--name", one_off_name, "gateway")
        output = docker("container", "ls", "--all", "--no-trunc", "--format", projection)
        rows = [json.loads(line) for line in output.splitlines()]
        members = [row for row in rows if row["ComposeProject"] == project]
        one_off = next(row for row in members if row["Names"] == one_off_name)
        assert one_off["ComposeService"] == "gateway" and one_off["ComposeOneOff"].lower() == "true", one_off
        assert sorted((row["ComposeService"], row["State"]) for row in members if row is not one_off) == [
            ("gateway", "running"), ("gateway", "running"), ("worker", "created"),
        ], members
        assert all(row["ComposeOneOff"].lower() == "false" for row in members if row is not one_off), members
        assert all(len(row["ID"]) == 64 for row in members), members
        event_format = "".join(line.strip() for line in template.with_name("events.gotmpl").read_text().splitlines())
        activity_args = ("events", "--since=1h", "--until=-1s", "--filter=type=container",
                         "--filter", f"label=com.docker.compose.project={project}")
        for service in (None, "worker"):
            service_filter = ("--filter", f"label=com.docker.compose.service={service}") if service else ()
            activity = docker(*activity_args, *service_filter, "--format", event_format)
            events = [json.loads(line) for line in activity.splitlines()]
            expected = {row["ID"] for row in members if service is None or row["ComposeService"] == service}
            assert {event["id"] for event in events} == expected, events
            assert all(event["kind"] == "container" and event["compose_project"] == project for event in events), events
            services = {event["compose_service"] for event in events}
            assert services == ({"gateway", "worker"} if service is None else {"worker"}), events
            assert "w11term-unrequested-compose-label" not in activity
        separate = next(row for row in rows if row["ID"] == standalone)
        assert not any(separate[name] for name in ("ComposeProject", "ComposeService", "ComposeOneOff")), separate
        assert "w11term-unrequested-compose-label" not in output
        config_projection = "".join(line.strip() for line in template.with_name("compose_configuration.gotmpl").read_text().splitlines())
        ids = docker("container", "ls", "--all", "--no-trunc",
                     "--filter", f"label=com.docker.compose.project={project}", "--format", "{{.ID}}").splitlines()
        assert set(ids) == {row["ID"] for row in members}, ids
        dependency_format = "".join(line.strip() for line in template.with_name("compose_dependencies.gotmpl").read_text().splitlines())
        dependency_output = docker("container", "inspect", "--format", dependency_format, "--", *ids, standalone)
        dependency_rows = [json.loads(line) for line in dependency_output.splitlines()]
        assert {row["id"] for row in dependency_rows} == {*ids, standalone}, dependency_rows
        for row in dependency_rows:
            assert set(row) == {"id", "name", "project", "service", "one_off", "depends_on", "state", "health", "exit_code"}, row
            member = next((member for member in members if member["ID"] == row["id"]), separate)
            assert row["name"] == f"/{member['Names']}", row
            assert row["health"] is None and row["exit_code"] == 0, row
            if row["id"] in gateway_ids:
                assert row["project"] == project and row["state"] == "running" and row["service"] == "gateway", row
                assert row["depends_on"] == "worker:service_completed_successfully:true", row
            elif row["service"] == "worker":
                assert row["depends_on"] == "" and row["state"] == "created", row
            elif row["id"] == standalone:
                assert row["depends_on"] is None, row
        assert "w11term-unrequested-compose-label" not in dependency_output
        attachment_format = "".join(line.strip() for line in template.with_name("compose_resources.gotmpl").read_text().splitlines())
        attachments = [json.loads(line) for line in docker(
            "container", "inspect", "--format", attachment_format, "--", *ids
        ).splitlines()]
        assert {attachment["id"] for attachment in attachments} == set(ids), attachments
        assert all(attachment["project"] == project for attachment in attachments), attachments
        compose_network = docker("network", "ls", "--no-trunc", "--filter", f"label=com.docker.compose.project={project}",
                                 "--format", "{{.ID}}")
        gateway_ids = {row["ID"] for row in members if row["ComposeService"] == "gateway" and row["State"] == "running"}
        assert gateway_ids and all(compose_network in attachment["network_ids"] for attachment in attachments
                                   if attachment["id"] in gateway_ids), attachments
        config_output = docker("container", "inspect", "--format", config_projection, "--", *ids)
        configurations = [json.loads(line) for line in config_output.splitlines()]
        assert {row["id"] for row in configurations} == set(ids), configurations
        for source in configurations:
            assert source["project"] == project and source["directory"] == directory, source
            assert source["files"] == f"{compose_file},{override_file}", source
            assert set(source) == {"id", "name", "project", "directory", "files"}, source
        assert "w11term-unrequested-compose-label" not in config_output
        worker = next(row["ID"] for row in members if row["ComposeService"] == "worker")
        docker(*compose, "start", "worker")
        assert docker("container", "wait", worker) == "1"
        logs = subprocess.run(
            ["docker", "container", "logs", "--timestamps", "--tail=100", "--follow", "--", worker],
            capture_output=True, text=True, check=True, timeout=30,
        )
        for stream, expected in ((logs.stdout, "probe stdout"), (logs.stderr, "probe stderr")):
            timestamp, message = stream.strip().split(" ", 1)
            assert "T" in timestamp and timestamp.endswith("Z") and message == expected, stream
    finally:
        docker(*compose, "down", "--timeout", "0", "--remove-orphans")


def check_container_processes(container, tag, private_argument):
    probe = Path(__file__).resolve().parents[1] / "src/ssh/health-docker-processes.sh"

    def snapshot():
        return subprocess.check_output(["sh", probe, container], text=True, timeout=15)

    shadow = docker("container", "create", tag, "/fixture")
    try:
        docker("container", "start", container, shadow)
        pid = docker("container", "inspect", "--format", "{{.State.Pid}}", "--", container)
        other_pid = docker("container", "inspect", "--format", "{{.State.Pid}}", "--", shadow)
        output = snapshot()
        rows = output.splitlines()
        assert rows[0] == f"w11term-docker-processes-v1 {container} running", output
        assert rows[1].split() == ["PID", "PPID", "CPU", "RSS", "STATE", "COMMAND"], output
        processes = [line.split(None, 5) for line in rows[2:]]
        assert {process[0] for process in processes} == {pid} and other_pid != pid, output
        assert processes[0][5] == "fixture" and private_argument not in output, output
        check_attached_network(container, shadow)

        docker("container", "pause", container)
        try:
            paused = snapshot().splitlines()
            assert paused[0] == f"w11term-docker-processes-v1 {container} paused", paused
            assert paused[2].split()[0] == pid, paused
        finally:
            docker("container", "unpause", container)
        docker("container", "stop", "--timeout=0", container)
        assert snapshot().splitlines() == [f"w11term-docker-processes-v1 {container} exited"]
    finally:
        docker("container", "rm", "--force", shadow)


def check_health_checks(contents, tag, projection, health_projection, event_projection):
    probe_argument = "w11term-probe-command-argument"
    docker(
        "image", "import", "--change",
        f'HEALTHCHECK --interval=1s --timeout=1s --retries=1 CMD ["/fixture","{probe_argument}"]',
        "-", tag, data=contents,
    )
    try:
        container = docker("container", "create", tag, "/fixture")
        disabled = None
        try:
            details = json.loads(docker("container", "inspect", "--format", projection, "--", container))
            assert details["healthcheck_configured"] is True, details
            checks = json.loads(docker("container", "inspect", "--format", health_projection, "--", container))
            assert checks["id"] == container and checks["configured"] is True, checks
            assert checks["state"] is None or not checks["state"]["runs"], checks
            disabled = docker("container", "create", "--no-healthcheck", tag, "/fixture")
            checks = json.loads(docker("container", "inspect", "--format", health_projection, "--", disabled))
            assert checks["id"] == disabled and checks["configured"] is False and checks["state"] is None, checks

            docker("container", "start", container)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                output = docker("container", "inspect", "--format", health_projection, "--", container)
                checks = json.loads(output)
                state = checks["state"]
                if state and state["runs"]:
                    break
                time.sleep(0.1)
            else:
                raise AssertionError(f"Docker did not report a completed health check: {checks}")
            assert checks["id"] == container and checks["configured"] is True, checks
            assert state["status"] == "unhealthy" and state["failing_streak"] >= 1, state
            run = state["runs"][-1]
            assert run["started"] and run["finished"] and run["exit_code"] == 1, run
            assert "probe stdout" in run["output"] and "probe stderr" in run["output"], run
            assert probe_argument not in output, output
            ordinary = docker("container", "inspect", "--format", projection, "--", container)
            assert "probe stdout" not in ordinary and "probe stderr" not in ordinary, ordinary
            assert probe_argument not in ordinary, ordinary
            _, events = container_events(container, event_projection)
            assert any(event["action"] == "health_status: unhealthy" for event in events), events
        finally:
            docker("container", "rm", "--force", container, *([disabled] if disabled else []))
    finally:
        docker("image", "rm", tag)


def main():
    template = (
        Path(__file__).resolve().parents[1] / "src/ssh/health/docker/inspect.gotmpl"
    )
    projection = "".join(line.strip() for line in template.read_text().splitlines())
    health_projection = "".join(line.strip() for line in template.with_name("health.gotmpl").read_text().splitlines())
    event_projection = "".join(line.strip() for line in template.with_name("events.gotmpl").read_text().splitlines())
    tag = f"w11term-inspect-test:{uuid.uuid4().hex}"
    secret = "w11term-unrequested-environment-value"
    private_argument = "w11term-private-process-argument"
    with tempfile.TemporaryDirectory(prefix="w11term Docker mount ") as directory:
        contents = fixture_image(directory)
        docker("image", "import", "-", tag, data=contents)
        try:
            container = docker(
                "container", "create", "--memory=64m", "--cpus=1.5",
                "--restart=on-failure", "--log-driver=json-file",
                "--env", f"W11TERM_INSPECT_SECRET={secret}",
                "--mount", f"type=bind,source={directory},target=/fixture-mount,readonly",
                "--expose=8080/tcp", tag, "/fixture", "--wait", private_argument,
            )
            try:
                output = docker("container", "inspect", "--format", projection, "--", container)
                details = json.loads(output)
                assert details["id"] == container, details
                assert details["image"] == tag, details
                assert details["status"] == "created", details
                assert details["health"] is None, details
                assert details["healthcheck_configured"] is False, details
                assert details["memory"] == 64 * 1024 * 1024, details
                assert details["nanocpus"] == 1_500_000_000, details
                assert details["restart_policy"] == "on-failure", details
                assert details["restart_max_retries"] == 0 and details["auto_remove"] is False, details
                assert details["logging_driver"] == "json-file", details
                assert details["mounts"] == [{
                    "kind": "bind", "name": None, "driver": None, "source": directory,
                    "destination": "/fixture-mount", "read_write": False,
                }], details
                assert isinstance(details["networks"], list), details
                assert details["ports"] is None or isinstance(details["ports"], dict), details
                assert secret not in output and "W11TERM_INSPECT_SECRET" not in output
                check_disk_usage()
                check_build_cache_disk_usage(directory)
                check_container_disk_usage(directory, tag)
                check_container_filesystem_changes(tag)
                check_container_shell(tag)
                check_image_disk_usage(tag, container)
                check_image_consumers(tag, container, contents)
                check_compose_inventory(directory, tag, container)
                check_usage(container, tag)
                check_restart_policy(container, tag, projection)
                check_container_events(container, tag, event_projection)
                check_container_processes(container, tag, private_argument)
                check_volume_consumers(tag)
            finally:
                docker("container", "rm", "--force", container)
        finally:
            docker("image", "rm", tag)
        check_health_checks(contents, tag + "-health", projection, health_projection, event_projection)


if __name__ == "__main__":
    main()
