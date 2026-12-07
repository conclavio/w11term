from contextlib import ExitStack
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import shlex
import socket
import subprocess
import sys
import tempfile
import time
import uuid


PROBE = Path(__file__).resolve().parents[1] / "src/ssh/health-service-details.sh"


def properties(unit, probe=PROBE):
    output = subprocess.run(
        ["sh", probe, unit], capture_output=True, text=True, check=True, timeout=12
    ).stdout
    return dict(line.split("=", 1) for line in output.splitlines() if line)


def check_live_service():
    unit = "systemd-journald.service"
    state = properties(unit)
    assert state["Id"] == unit, state
    assert unit in state["Names"].split(), state
    assert state["LoadState"] == "loaded", state
    assert state["ActiveState"] == "active", state
    assert int(state["MainPID"]) > 0, state
    assert state["FragmentPath"].endswith(f"/{unit}"), state
    assert "Environment" not in state and "ExecStart" not in state
    datetime.strptime(state["ExecMainStartTimestamp"], "%a %Y-%m-%d %H:%M:%S UTC")
    check_main_process(unit, state["MainPID"], state["InvocationID"])


def check_main_process(unit, pid, invocation):
    scripts = ("health-process-identity.sh", "health-service-main-process.sh",
               "health-process-details.sh")
    probe = "".join((PROBE.parent / name).read_text() for name in scripts)
    command = ["sudo", "-n", "sh", "-c", probe + "check_service_main\n",
               "w11term-health-service-main-process", pid, unit, "16385"]
    result = subprocess.run(
        [*command, invocation], capture_output=True, check=True, timeout=12
    )
    fields = result.stdout.split(b"\0", 8)
    assert fields[0] == b"w11term-health-process-details-v2", fields
    assert int(fields[1]) > 0, fields
    assert b"systemd-journald" in fields[3], fields
    assert fields[6].isdigit(), fields
    assert fields[7] == b"1", fields
    other = "b" * 32 if invocation != "b" * 32 else "a" * 32
    result = subprocess.run([*command, other], capture_output=True, timeout=12)
    assert result.returncode != 0 and not result.stdout, result
    assert b"The service main process changed" in result.stderr, result.stderr


def root(*args):
    subprocess.run(["sudo", "-n", *args], check=True, timeout=12)


def proc_socket_address(address):
    host, port = address[:2]
    encoded = socket.inet_pton(socket.AF_INET6 if ":" in host else socket.AF_INET, host)
    words = (int.from_bytes(encoded[i:i + 4], sys.byteorder) for i in range(0, len(encoded), 4))
    return ("".join(f"{word:08X}" for word in words) + f":{port:04X}").encode("ascii")


def check_process_handles():
    probe = "".join(
        PROBE.with_name(name).read_text()
        for name in ("health-process-identity.sh", "health-process-handles.sh")
    )
    pid = str(os.getpid())
    stat = Path(f"/proc/{pid}/stat").read_bytes().rsplit(b") ", 1)[1].split()
    started = stat[19].decode("ascii")
    command = ["sh", "-c", probe, "w11term-health-process-handles", pid]

    with tempfile.TemporaryDirectory() as scratch, ExitStack() as sockets:
        listener = sockets.enter_context(socket.socket())
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        client = sockets.enter_context(socket.socket())
        client.connect(listener.getsockname())
        sockets.enter_context(listener.accept()[0])
        udp = sockets.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
        udp.connect(listener.getsockname())
        listener6 = sockets.enter_context(socket.socket(socket.AF_INET6))
        listener6.bind(("::1", 0))
        listener6.listen()
        udp6 = sockets.enter_context(socket.socket(socket.AF_INET6, socket.SOCK_DGRAM))
        udp6.bind(("::1", 0))
        local = sockets.enter_context(socket.socket(socket.AF_UNIX))
        name = os.fsencode(scratch) + b"/file-\xff\n"
        with open(name, "w+b", buffering=0) as file:
            file.write(b"123456")
            file.seek(4)
            read_end, write_end = os.pipe()
            try:
                raw = subprocess.check_output([*command, started, "256", "65536"], timeout=12)
                fields = raw.split(b"\0")
                boot_id = Path("/proc/sys/kernel/random/boot_id").read_bytes().strip()
                assert fields[:2] == [b"w11term-health-process-handles-v5", boot_id], fields[:2]
                fd_end = fields.index(b"end", 6)
                expected_scope = b"complete" if fields[3] == b"complete" else b"limited"
                assert fields[fd_end + 1:fd_end + 3] == [expected_scope, sys.byteorder.encode()]
                assert fields[fd_end + 3] == os.readlink(f"/proc/{pid}/ns/net")[5:-1].encode()
                assert fields[-3:] == [b"end", b"complete", b""], fields[-3:]
                records = {
                    int(number): (target, metadata.split(b":"))
                    for number, target, metadata in zip(
                        fields[6:fd_end:3], fields[7:fd_end:3], fields[8:fd_end:3], strict=True
                    )
                }
                assert int(fields[2]) == len(records) and fields[3] in (b"complete", b"partial"), fields[2:4]
                target, metadata = records[file.fileno()]
                assert target == name, target
                assert metadata[0] == b"4" and int(metadata[1], 8) & os.O_ACCMODE == os.O_RDWR
                assert int(metadata[3]) == os.fstat(file.fileno()).st_ino
                assert records[write_end][0] == records[read_end][0]
                assert records[read_end][0].startswith(b"pipe:[")
                endpoints = {
                    int(inode): (family, source, peer, state)
                    for family, inode, source, peer, state in
                    (row.split(b"|") for row in fields[fd_end + 4:-3])
                }
                for sock, family, peer, state in (
                    (listener, b"tcp", ("0.0.0.0", 0), b"0A"),
                    (client, b"tcp", listener.getsockname(), b"01"),
                    (udp, b"udp", listener.getsockname(), b"01"),
                    (listener6, b"tcp6", ("::", 0), b"0A"),
                    (udp6, b"udp6", ("::", 0), b"07"),
                ):
                    inode = os.fstat(sock.fileno()).st_ino
                    assert records[sock.fileno()][0] == f"socket:[{inode}]".encode()
                    assert endpoints[inode] == (
                        family, proc_socket_address(sock.getsockname()), proc_socket_address(peer), state
                    ), endpoints[inode]
                assert os.fstat(local.fileno()).st_ino not in endpoints
                captured = {target for target, _ in records.values()}
                assert all(f"socket:[{inode}]".encode() in captured for inode in endpoints)
                partial = subprocess.check_output([*command, started, "1", "65536"], timeout=12)
                partial_fields = partial.split(b"\0")
                assert int(partial_fields[2]) > 1
                assert partial_fields[partial_fields.index(b"end", 6) + 1] == b"limited"
            finally:
                os.close(read_end)
                os.close(write_end)
    stale = subprocess.run([*command, str(int(started) + 1), "256", "65536"], capture_output=True, timeout=12)
    assert stale.returncode != 0 and not stale.stdout
    assert b"This PID now belongs to a different process" in stale.stderr


def check_process_handle_path():
    probe = "".join(
        PROBE.with_name(name).read_text()
        for name in ("health-process-identity.sh", "health-process-handle-path.sh")
    )
    process = Path(f"/proc/{os.getpid()}")
    started = (process / "stat").read_bytes().rsplit(b") ", 1)[1].split()[19].decode("ascii")
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()

    def location(fd, path, boot_id=boot, inode=None):
        info = dict(line.split(":", 1) for line in (process / "fdinfo" / str(fd)).read_text().splitlines())
        return subprocess.run(
            ["/bin/sh", "-c", probe, "w11term-health-process-handle-path", str(os.getpid()), started,
             str(fd), os.fspath(path), boot_id, info["mnt_id"].strip(),
             str(inode) if inode is not None else info.get("ino", "").strip()],
            capture_output=True, timeout=7,
        )

    with tempfile.TemporaryDirectory(prefix="w11term-handle-path-") as scratch:
        directory = Path(scratch)
        fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
        try:
            result = location(fd, directory)
            assert result.returncode == 0 and result.stdout == b"directory\n", result
        finally:
            os.close(fd)

        file = directory / "worker's note (deleted)"
        with file.open("wb") as handle:
            result = location(handle.fileno(), file)
            assert result.returncode == 0 and result.stdout == b"file\n", result
            result = location(handle.fileno(), file, boot_id="00000000-0000-0000-0000-000000000000")
            assert result.returncode != 0 and not result.stdout and b"boot identity changed" in result.stderr, result
            result = location(handle.fileno(), file, inode=os.fstat(handle.fileno()).st_ino + 1)
            assert result.returncode != 0 and not result.stdout and b"different file or directory" in result.stderr, result
            file.rename(directory / "renamed")
            file.touch()
            result = location(handle.fileno(), file)
            assert result.returncode != 0 and not result.stdout and b"captured path" in result.stderr, result


def check_dependencies():
    prefix = f"w11term-dependencies-{uuid.uuid4().hex}"
    cache = rf"{prefix}@cache\x2d1.service"
    # systemd-run unquotes dependency properties before sending them over D-Bus.
    dependency = cache.replace("\\", "\\\\")
    worker = prefix + ".service"
    probe = PROBE.with_name("health-service-dependencies.sh")
    transient = ("systemd-run", "--quiet", "--collect", "--property=Type=oneshot",
                 "--property=RemainAfterExit=yes", "--property=DefaultDependencies=no")
    root(*transient, f"--unit={cache}", "/bin/true")
    try:
        root(*transient, f"--unit={worker}", f"--property=Requires={dependency}",
             f"--property=After={dependency}", "/bin/true")
        try:
            downstream = properties(worker, probe)
            upstream = properties(cache, probe)
            assert downstream["Id"] == worker and upstream["Id"] == cache
            assert cache in shlex.split(downstream["Requires"]), downstream
            assert cache in shlex.split(downstream["After"]), downstream
            assert worker in shlex.split(upstream["RequiredBy"]), upstream
            assert worker in shlex.split(upstream["Before"]), upstream
        finally:
            root("systemctl", "stop", "--", worker)
    finally:
        root("systemctl", "stop", "--", cache)


def check_drop_ins():
    # Inspect a uniquely named fixture in the hosted runner's runtime directory.
    # The unit is never started and has no dependencies enabled by this test.
    unit = f"w11term-inspect-{uuid.uuid4().hex}.service"
    fragment = Path("/run/systemd/system") / unit
    directory = fragment.with_name(unit + ".d")
    first = directory / "10-vendor settings.conf"
    second = directory / "90-operator's café $1.conf"
    root("mkdir", "--", directory)
    try:
        with tempfile.TemporaryDirectory() as scratch:
            source = Path(scratch) / "unit"
            source.write_text("[Service]\nExecStart=/bin/true\n")
            root("install", "-m", "0644", "--", source, fragment)
            source.write_text("[Service]\nNice=5\n")
            root("install", "-m", "0644", "--", source, first)
            source.write_text("[Service]\nNice=9\n")
            root("install", "-m", "0644", "--", source, second)
        state = properties(unit)
        assert state["Id"] == unit and state["ActiveState"] == "inactive", state
        drop_ins = state["DropInPaths"]
        quoted_second = str(second).replace("$", r"\$")
        assert drop_ins.index(f'"{first}"') < drop_ins.index(f'"{quoted_second}"'), state
    finally:
        root("rm", "-f", "--", first, second, fragment)
        root("rmdir", "--", directory)


def record_invocation(unit, journal, message):
    # Keep the writer in the service cgroup until journald attributes its marker.
    detail = f"{message} detail"
    root("systemd-run", "--quiet", "--collect", f"--unit={unit}", "--property=Type=exec",
         "--property=StandardOutput=journal", "--property=SyslogLevelPrefix=yes",
         sys.executable, "-c",
         "import sys, time; print('<4>' + sys.argv[1], flush=True); "
         "print('<6>' + sys.argv[2], flush=True); time.sleep(30)", message, detail)
    try:
        invocation = subprocess.check_output(
            ["systemctl", "show", "--property=InvocationID", "--value", "--", unit],
            text=True, timeout=3,
        ).strip()
        assert invocation, f"Service manager did not return an invocation ID for {unit}"
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            output = subprocess.check_output(journal, text=True, timeout=3)
            markers = {
                entry["MESSAGE"]: entry
                for entry in map(json.loads, output.splitlines())
                if entry.get("MESSAGE") in (message, detail)
                and entry.get("_SYSTEMD_INVOCATION_ID") == invocation
            }
            if message in markers and detail in markers:
                assert markers[message]["PRIORITY"] == "4", markers
                assert markers[detail]["PRIORITY"] == "6", markers
                return markers[message]
            time.sleep(0.1)
        raise AssertionError(f"Journal did not attribute {message!r} to {invocation} for {unit}")
    finally:
        root("systemctl", "stop", "--", unit)


def check_invocation_journal():
    unit = f"w11term-journal-{uuid.uuid4().hex}.service"
    messages = ("w11term first service run", "w11term second service run")
    journal = ["sudo", "-n", "journalctl", "--no-pager", "--quiet", "--output=json",
               "--system", f"--unit={unit}"]
    observed = []
    for message in messages:
        observed.append(record_invocation(unit, journal, message))
        # The next transient run can reuse the unit once the manager collects it.
        for _ in range(25):
            status = subprocess.run(
                ["systemctl", "show", "--property=LoadState", "--value", "--", unit],
                capture_output=True, text=True, timeout=3,
            )
            if status.stdout.strip() == "not-found":
                break
            time.sleep(0.1)
        else:
            raise AssertionError(f"Transient unit was not collected: {unit}")
    root("journalctl", "--sync")
    first, second = observed
    older = first["_SYSTEMD_INVOCATION_ID"]
    newer = second["_SYSTEMD_INVOCATION_ID"]
    assert older != newer, (older, newer)

    def invocation_fields(invocation):
        return ["--", f"_SYSTEMD_INVOCATION_ID={invocation}", "+",
                f"OBJECT_SYSTEMD_INVOCATION_ID={invocation}", "+", f"INVOCATION_ID={invocation}", "+",
                f"USER_INVOCATION_ID={invocation}"]

    for options in ([], ["--priority=warning"], ["--priority=warning", f"--boot={first['_BOOT_ID']}"]):
        filtered = subprocess.check_output(
            [*journal, *options, *invocation_fields(older)], text=True, timeout=12
        )
        result = [entry["MESSAGE"] for entry in map(json.loads, filtered.splitlines())]
        assert messages[0] in result and messages[1] not in result, result
        assert (f"{messages[0]} detail" in result) == (not options), result
        assert f"{messages[1]} detail" not in result, result
    for index, (entry, invocation) in enumerate(zip(observed, [older, newer])):
        second_at = int(entry["__REALTIME_TIMESTAMP"]) // 1_000_000
        filtered = subprocess.check_output(
            [*journal, "--priority=warning", f"--since=@{second_at}",
             f"--until=@{second_at}.999999", *invocation_fields(invocation)], text=True, timeout=12
        )
        rows = list(map(json.loads, filtered.splitlines()))
        saved = [row["MESSAGE"] for row in rows]
        assert messages[index] in saved and messages[1 - index] not in saved, saved
        assert all(int(row["__REALTIME_TIMESTAMP"]) // 1_000_000 == second_at for row in rows), rows
    check_service_runs(unit, older, newer)
    check_historical_journal_services(unit, first, second)


def check_historical_journal_services(unit, first, second):
    boot = first["_BOOT_ID"]
    assert second["_BOOT_ID"] == boot
    start = int(first["__REALTIME_TIMESTAMP"]) // 1_000_000
    stop = int(second["__REALTIME_TIMESTAMP"]) // 1_000_000
    output = subprocess.check_output(
        ["sudo", "-n", "journalctl", "--system", "--no-pager", "--quiet", "--reverse",
         "--output=json",
         "--output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID",
         "--lines=2049", f"--since=@{start}", f"--until=@{stop}.999999", f"--boot={boot}"],
        text=True, timeout=12,
    )
    entries = [json.loads(line) for line in output.splitlines()]
    assert 0 < len(entries) <= 2049, len(entries)
    assert any(entry.get("_SYSTEMD_UNIT") == unit for entry in entries), unit
    assert all(entry["_BOOT_ID"] == boot and "MESSAGE" not in entry for entry in entries)
    times = [int(entry["__REALTIME_TIMESTAMP"]) for entry in entries]
    assert times == sorted(times, reverse=True), times
    assert all(start * 1_000_000 <= stamp < (stop + 1) * 1_000_000 for stamp in times), times


def check_service_runs(unit, older, newer):
    probe = PROBE.with_name("health-service-runs.sh")
    output = subprocess.check_output(
        ["sudo", "-n", "sh", probe, unit, "21", "2049"], text=True, timeout=12
    )
    mode, body = output.split("\n", 1)
    help_text = subprocess.check_output(["journalctl", "--help"], text=True, timeout=5)
    if "--list-invocations" in help_text:
        assert mode == "invocations", output
        rows = json.loads(body)
        assert [row["invocation_id"] for row in rows] == [newer, older], rows
        assert all(0 < row["first_entry"] <= row["last_entry"] for row in rows), rows
    else:
        assert mode == "records", output
        rows = [json.loads(line) for line in body.splitlines()]
        ids = [row.get("_SYSTEMD_INVOCATION_ID") for row in rows]
        assert ids.index(newer) < ids.index(older), rows
        assert all("MESSAGE" not in row for row in rows), rows


def check_timers():
    prefix = f"w11term-timers-{uuid.uuid4().hex}"
    calendar = prefix + "-calendar"
    elapsed = prefix + "-elapsed"
    probe = PROBE.with_name("health-systemd-timers.sh")
    start = ("systemd-run", "--quiet", "--collect", "--timer-property=AccuracySec=1ms")
    root(*start, f"--unit={calendar}", "--on-calendar=2099-07-01 00:05:00 UTC", "/bin/true")
    try:
        before = time.time()
        root(*start, f"--unit={elapsed}", "--on-active=50ms", "--on-unit-active=1h", "/bin/true")
        try:
            for _ in range(30):
                output = subprocess.check_output(["sh", probe], timeout=12)
                rows = {row["unit"]: row for row in json.loads(output)}
                elapsed_row = rows.get(elapsed + ".timer", {})
                if elapsed_row.get("last") and elapsed_row.get("next"):
                    break
                time.sleep(0.1)
            else:
                raise AssertionError(f"Elapsed timer did not trigger and rearm: {elapsed_row}")
            calendar_row = rows[calendar + ".timer"]
            expected = datetime(2099, 7, 1, 0, 5, tzinfo=timezone.utc).timestamp()
            assert calendar_row["next"] == int(expected * 1_000_000), calendar_row
            assert calendar_row["last"] in (None, 0), calendar_row
            assert before - 1 <= elapsed_row["last"] / 1_000_000 <= time.time() + 1, elapsed_row
            assert 3595 <= (elapsed_row["next"] - elapsed_row["last"]) / 1_000_000 <= 3605, elapsed_row
            for (row, name) in ((calendar_row, calendar), (elapsed_row, elapsed)):
                unit = name + ".service"
                assert row["activates"] in (unit, [unit]), row
                timer = name + ".timer"
                details = probe.with_name("health-systemd-timer-details.sh")
                output = subprocess.check_output(["sh", details, timer], text=True, timeout=12)
                listing, properties = output.split("\n--w11term-timer-properties--\n", 1)
                [selected] = json.loads(listing)
                assert selected["unit"] == timer and selected["activates"] == row["activates"], selected
                assert selected["last"] == row["last"], selected
                lines = properties.splitlines()
                assert f"Id={timer}" in lines and "LoadState=loaded" in lines, properties
                assert any(line.startswith("AccuracyUSec=") for line in lines), properties
                if name == calendar:
                    assert selected["next"] == row["next"], selected
                    assert any(line.startswith("TimersCalendar={ OnCalendar=") for line in lines), properties
                else:
                    assert abs(selected["next"] - row["next"]) < 1_000_000, selected
                    assert any(line.startswith("TimersMonotonic={ OnActiveUSec=") for line in lines), properties
                    assert any(line.startswith("TimersMonotonic={ OnUnitActiveUSec=") for line in lines), properties
        finally:
            root("systemctl", "stop", "--", elapsed + ".timer")
    finally:
        root("systemctl", "stop", "--", calendar + ".timer")


def check_timer_control_encodings():
    unit = r"worker@a\x2db.timer"
    service = r"worker@a\x2db.service"
    target = r"worker@a\\x2db.target"
    reviewed = f"{target}\n{service}"
    control = PROBE.with_name("health-systemd-timer-control.sh")
    with tempfile.TemporaryDirectory() as scratch:
        command = Path(scratch, "systemctl")
        command.write_text(
            "#!/bin/sh\n"
            "case \"$*\" in\n"
            "    *' show -- '*) printf '%s\\n' \"$TIMER_PROPERTIES\" ;;\n"
            "    *) printf '%s\\n' \"$@\" ;;\n"
            "esac\n",
            encoding="utf-8",
            newline="\n",
        )
        command.chmod(0o755)
        env = dict(os.environ, PATH=scratch + os.pathsep + os.environ["PATH"])
        properties = f"Id={unit}\nLoadState=loaded\nUnitFileState=disabled\n"
        for triggers, expected, succeeds in (
            (f"Triggers={service} {target} {service}", reviewed, True),
            (r'Triggers="worker@a\\x2db.service" "worker@a\\\\x2db.target"', reviewed, True),
            ("Triggers=", "", True),
            ("", "", False),
            (f'Triggers={service} "{target}', reviewed, False),
            (f'Triggers={service} "{service}"', service, False),
            (f"Triggers={target} {service}", reviewed.replace(r"\x2d", "-"), False),
        ):
            result = subprocess.run(
                ["sh", "-c", 'exec sh "$1" "$2" enable "$TIMER_REVIEWED_TARGETS"',
                 "timer-control-fixture", control, unit],
                env=dict(env, TIMER_PROPERTIES=properties + triggers, TIMER_REVIEWED_TARGETS=expected),
                capture_output=True, text=True, timeout=12,
            )
            if succeeds:
                assert result.returncode == 0, result
                assert result.stdout.splitlines() == [
                    "--system", "--no-ask-password", "--no-pager", "enable", "--", unit,
                ], result
            else:
                assert result.returncode == 1 and not result.stdout, result
                assert "The units activated by this timer changed" in result.stderr, result


def check_installed_timer():
    name = f"w11term-inactive-{uuid.uuid4().hex}.timer"
    service = name.removesuffix(".timer") + r"\x2djob.service"
    installed = Path("/etc/systemd/system", name)
    installed_service = installed.with_name(service)
    probe = PROBE.with_name("health-systemd-timers.sh")
    details = probe.with_name("health-systemd-timer-details.sh")
    with tempfile.TemporaryDirectory() as scratch:
        fixture = Path(scratch, name)
        service_fixture = Path(scratch, service)
        service_fixture.write_text("[Service]\nType=oneshot\nExecStart=/usr/bin/true\n", encoding="utf-8")
        fixture.write_text(
            "[Unit]\nDescription=Inactive timer fixture\n"
            f"[Timer]\nOnCalendar=2099-07-01 00:05:00 UTC\nUnit={service}\n"
            "[Install]\nWantedBy=timers.target\n",
            encoding="utf-8",
        )
        try:
            root("install", "-m", "0644", "--", str(service_fixture), str(installed_service))
            root("install", "-m", "0644", "--", str(fixture), str(installed))
            root("systemctl", "daemon-reload")
            output = subprocess.check_output(["sh", probe, "installed"], text=True, timeout=12)
            schedule, files = output.split("\n--w11term-installed-timers--\n", 1)
            assert name not in {row["unit"] for row in json.loads(schedule)}, schedule
            unit_files, end = files.split("\n--w11term-installed-timers-end--\n", 1)
            assert not end, files
            states = dict(row.split()[:2] for row in unit_files.splitlines() if row.strip())
            assert states[name] == "disabled", files

            output = subprocess.check_output(["sh", details, name], text=True, timeout=12)
            schedule, lines = output.split("\n--w11term-timer-properties--\n", 1)
            assert json.loads(schedule) == [], schedule
            properties = lines.splitlines()
            assert f"Id={name}" in properties, lines
            assert "ActiveState=inactive" in properties, lines
            quoted_service = '"' + service.replace("\\", "\\\\") + '"'
            assert f"Triggers={service}" in properties or f"Triggers={quoted_service}" in properties, lines
            assert any(line.startswith("TimersCalendar={ OnCalendar=") for line in properties), lines

            control = probe.with_name("health-systemd-timer-control.sh")
            wrong = subprocess.run(
                ["sudo", "-n", "sh", control, name, "start", service.replace(r"\x2d", "-")],
                capture_output=True, text=True, timeout=12,
            )
            assert wrong.returncode != 0 and "The units activated by this timer changed" in wrong.stderr, wrong
            current = subprocess.check_output(["sh", details, name], text=True, timeout=12)
            assert "ActiveState=inactive" in current.splitlines(), current

            root("sh", control, name, "enable", service)
            current = subprocess.check_output(["sh", details, name], text=True, timeout=12)
            assert "UnitFileState=enabled" in current.splitlines(), current
            assert "ActiveState=inactive" in current.splitlines(), current
            stale = subprocess.run(
                ["sudo", "-n", "sh", control, name, "enable", service],
                capture_output=True, text=True, timeout=12,
            )
            assert stale.returncode != 0 and "The reviewed timer file state changed" in stale.stderr, stale

            root("sh", control, name, "start", service)
            root("sh", control, name, "disable", service)
            current = subprocess.check_output(["sh", details, name], text=True, timeout=12)
            assert "UnitFileState=disabled" in current.splitlines(), current
            assert "ActiveState=active" in current.splitlines(), current
            root("sh", control, name, "stop", service)

            for action, expected in (("start", "active"), ("restart", "active"), ("stop", "inactive")):
                root("sh", control, name, action, service)
                current = subprocess.check_output(["sh", details, name], text=True, timeout=12)
                assert f"ActiveState={expected}" in current.splitlines(), current
        finally:
            try:
                root("systemctl", "stop", "--", name)
            finally:
                try:
                    root("systemctl", "disable", "--", name)
                finally:
                    root("rm", "-f", "--", str(installed), str(installed_service))
                    root("systemctl", "daemon-reload")


def check_service_enablement():
    unit = f"w11term-service-enablement-{uuid.uuid4().hex}.service"
    installed = Path("/etc/systemd/system", unit)
    alias = installed.with_stem(installed.stem + "-alias")
    probe = PROBE.with_name("health-systemd-service-enablement.sh")
    with tempfile.TemporaryDirectory() as scratch:
        fixture = Path(scratch, unit)
        fixture.write_text(
            "[Unit]\nDescription=Service enablement fixture\n"
            "[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/bin/true\n"
            "[Install]\nWantedBy=multi-user.target\n",
            encoding="utf-8",
        )
        root("install", "-m", "0644", "--", str(fixture), str(installed))
        try:
            root("systemctl", "daemon-reload")
            state = properties(unit)
            assert state["Id"] == unit and state["UnitFileState"] == "disabled", state
            root("sh", probe, unit, unit, str(installed), "enable")
            state = properties(unit)
            assert state["UnitFileState"] == "enabled" and state["ActiveState"] == "inactive", state

            root("ln", "-s", "--", unit, str(alias))
            root("systemctl", "daemon-reload")
            state = properties(alias.name)
            assert state["Id"] == unit and state["UnitFileState"] == "enabled", state
            for selected, canonical, fragment, verb, error in (
                (alias.name, unit, str(installed), "enable", "file state changed"),
                (alias.name, alias.name, str(installed), "disable", "identity changed"),
                (alias.name, unit, str(alias), "disable", "identity changed"),
            ):
                rejected = subprocess.run(
                    ["sudo", "-n", "sh", probe, selected, canonical, fragment, verb],
                    capture_output=True, text=True, timeout=12,
                )
                assert rejected.returncode != 0 and error in rejected.stderr, rejected
            assert properties(unit)["UnitFileState"] == "enabled"

            root("systemctl", "start", "--", unit)
            root("sh", probe, alias.name, unit, str(installed), "disable")
            state = properties(unit)
            assert state["UnitFileState"] == "disabled" and state["ActiveState"] == "active", state
            assert not os.path.lexists(alias), alias
        finally:
            try:
                root("systemctl", "stop", "--", unit)
                root("systemctl", "disable", "--", unit)
            finally:
                root("rm", "-f", "--", str(alias), str(installed))
                root("systemctl", "daemon-reload")


def check_calendar_occurrences():
    command = [
        "env", "-u", "TZ", "LC_ALL=C", "SYSTEMD_COLORS=0", "SYSTEMD_URLIFY=0",
        "systemd-analyze", "--no-pager", "--iterations=5", "--", "calendar",
    ]
    output = subprocess.check_output(
        [*command, "2099-07-01..02 00:30:00 America/Los_Angeles"], text=True, timeout=8
    )
    assert "Wed 2099-07-01 07:30:00 UTC" in output, output
    assert "Thu 2099-07-02 07:30:00 UTC" in output, output
    assert "#3:" not in output, output
    output = subprocess.check_output([*command, "2000-01-01 00:00:00 UTC"], text=True, timeout=8)
    assert "Next elapse: never" in output, output


if __name__ == "__main__":
    if "--journal-and-timers-only" not in sys.argv[1:]:
        check_live_service()
        check_drop_ins()
        check_dependencies()
        check_process_handles()
        check_process_handle_path()
    check_invocation_journal()
    check_timers()
    check_timer_control_encodings()
    check_installed_timer()
    check_service_enablement()
    check_calendar_occurrences()
