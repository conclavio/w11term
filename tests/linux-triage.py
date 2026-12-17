"""Exercise the exact remote triage supervisor and worker on Linux."""

import base64
import select
import shlex
import shutil
import subprocess
import tempfile
import time
from pathlib import Path


SUPERVISOR = Path("src/ssh/triage-supervisor.sh").read_text()
WORKER = Path("src/ssh/triage-worker.sh").read_text()
IDS = ["uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev", "sar-tcp", "top"]
PROGRESS = "w11term-triage-progress\t"
SOURCES = {
    "mpstat": "/proc/stat", "vmstat": "/proc/vmstat", "iostat": "/proc/diskstats",
    "sar-dev": "/proc/net/dev", "sar-tcp": "/proc/net/snmp",
}


def collect(supervisor, worker, limit_kib=None):
    args = ["/bin/sh", "-c", supervisor, "w11term-triage", worker]
    if limit_kib is not None:
        args.append(str(limit_kib))
    clock_offset = time.time_ns() - time.monotonic_ns()
    completed = subprocess.run(
        args,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=True,
        timeout=60,
    )
    # A VM clock correction during a short probe can move UNIX time backwards.
    # Only allow a reversal the test process also saw against its monotonic clock.
    step = clock_offset - (time.time_ns() - time.monotonic_ns())
    allowance_ms = (step + 999_999) // 1_000_000 if step >= 1_000_000 else 0
    status, reason, progress, checks = parse_report(completed.stdout, limit_kib or 16, allowance_ms)
    assert reason == [], reason
    return status, progress, checks


def parse_report(output, limit_kib=16, allowance_ms=0):
    records = iter(output.decode("ascii").splitlines())
    progress = []
    marker = next(records)
    while marker.startswith(PROGRESS):
        progress.append(marker[len(PROGRESS):])
        marker = next(records)
    *lines, end = records
    assert end == "end", output
    version, started, finished, status, *reason = marker.split("\t")
    assert version == "w11term-linux-triage-v1", marker
    assert started.isdecimal() and finished.isdecimal(), marker
    assert int(started) <= int(finished) + allowance_ms, (marker, allowance_ms)
    checks = {}
    for line in lines:
        name, _, _, code, out, err, *source = line.split("\t")
        stdout = base64.b64decode(out, validate=True)
        stderr = base64.b64decode(err, validate=True)
        assert max(len(stdout), len(stderr)) <= limit_kib * 1024, name
        if source:
            assert source == [SOURCES[name]] and code == "127" and stdout and stderr, line
        checks[name] = (code, stdout, stderr, *source)
    assert list(checks) == IDS, checks
    assert len(progress) == len(set(progress)), progress
    assert all(check in checks and checks[check][0] != "-" for check in progress), progress
    return int(status), reason, progress, checks


def timestamp_precision(workers):
    # Reproduce uutils 0.10's width bug on GNU runners too.
    clock = r"""
date() {
    case "$1" in
        +%s%N) echo 1700000000037000000 ;;
        +%s%3N) echo 1700000000370 ;;
        *) return 1 ;;
    esac
}
"""
    result = subprocess.run(
        ["/bin/sh", "-c", clock + SUPERVISOR, "w11term-triage",
         clock + workers + "run_check uptime true\n"],
        stdin=subprocess.DEVNULL, capture_output=True, check=True, timeout=5,
    )
    records = result.stdout.decode("ascii").splitlines()
    assert records[0] == PROGRESS + "uptime"
    for line in records[1:3]:
        assert line.split("\t")[1:3] == ["1700000000037"] * 2, line


def missing_tools(workers):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        # Use a minimal PATH to exercise real command lookup and exit 127,
        # regardless of which packages the runner has installed.
        for tool in ("date", "cat", "grep", "head", "tail", "wc", "sleep"):
            (root / tool).symlink_to(shutil.which(tool))
        fixture = f"PATH={shlex.quote(temp)}\n" + r"""
cat() { command cat "$PATH$1"; }
grep() { command grep "${@:1:$#-1}" "$PATH${!#}"; }
"""
        readings = {
            "mpstat": b"cpu 1 2 3 4\ncpu0 1 2 3 4\n",
            "vmstat": b"pgpgin 7\npgpgout 8\npswpin 0\npswpout 4\npgmajfault 9\n",
            "iostat": b"8 0 sda 1 2 3 4 5 6 7 8 9 10 11\n",
            "sar-dev": b"Inter-| Receive | Transmit\neth0: 1 2 3 4\n",
            "sar-tcp": b"Tcp: InSegs OutSegs\nTcp: 80 94\n",
        }
        for name, data in readings.items():
            path = root / SOURCES[name].lstrip("/")
            path.parent.mkdir(parents=True, exist_ok=True)
            noise = b"other 100\n" if name in ("mpstat", "vmstat", "sar-tcp") else b""
            path.write_bytes(data + noise)
        status, progress, checks = collect(SUPERVISOR, fixture + WORKER)
        assert status == 0 and set(progress) == set(IDS)
        for name, data in readings.items():
            code, output, error, source = checks[name]
            assert code == "127" and source == SOURCES[name] and output == data * 2, name
            assert b"command not found" in error, error
        assert checks["pidstat"][:2] == ("127", b"") and len(checks["pidstat"]) == 3

        # Installed commands can also fail with 127. Keep their own evidence.
        # Discard an oversized read and a second read that fails or is empty.
        failed = fixture + workers + r"""
vmstat() { printf 'failed\n' >&2; return 127; }
mpstat() { printf 'denied\n' >&2; return 126; }
sleep() { [[ $1 == 2 ]]; }
cat() {
    if [[ $1 == /proc/diskstats ]]; then
        head -c 17000 /dev/zero
    elif [[ -e $work/first ]]; then
        printf 'partial\n'
        return 1
    else
        : > "$work/first"
        printf 'first\n'
    fi
}
grep() {
    if [[ ! -e $work/tcp ]]; then
        : > "$work/tcp"
        printf 'first\n'
    fi
}
run_check vmstat vmstat
run_check mpstat mpstat
run_check iostat iostat
run_check sar-dev sar
run_check sar-tcp sar
"""
        status, progress, checks = collect(SUPERVISOR, failed)
        assert status == 0 and set(progress) == set(SOURCES)
        assert checks["vmstat"] == ("127", b"", b"failed\n")
        assert checks["mpstat"] == ("126", b"", b"denied\n")
        for name in ("iostat", "sar-dev", "sar-tcp"):
            code, output, error = checks[name]
            assert code == "127" and not output and b"command not found" in error

        # Even a zero exit cannot make a partial record or warning clean.
        incomplete = fixture + workers + r"""
sleep() { [[ $1 == 2 ]]; }
grep() {
    if [[ $1 == '^cpu' ]]; then
        printf 'cpu 1 2'
    else
        printf 'pgpgin 1\n'
        printf 'read warning\n' >&2
    fi
}
run_check mpstat mpstat
run_check vmstat vmstat
"""
        status, progress, checks = collect(SUPERVISOR, incomplete)
        assert status == 0 and progress == ["mpstat", "vmstat"]
        for name in progress:
            code, output, error = checks[name]
            assert code == "127" and not output and b"command not found" in error
            assert b"read warning" not in error

        # Stop after the first snapshot, before the second can be published.
        paused = fixture + workers + r"""
sleep() { : > "$PATH/paused"; command sleep 30; }
run_check mpstat mpstat
"""
        with subprocess.Popen(
            ["/bin/sh", "-c", SUPERVISOR, "w11term-triage", paused],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ) as child:
            deadline = time.monotonic() + 5
            while not (root / "paused").exists():
                assert child.poll() is None and time.monotonic() < deadline
                time.sleep(0.01)
            output, error = child.communicate(b"stop\n", timeout=6)
            assert child.returncode == 0, error
        status, reason, progress, checks = parse_report(output)
        assert status != 0 and reason == ["stopped"] and not progress
        assert len(checks["mpstat"]) == 3 and checks["mpstat"][:2] == ("-", b"")


def stop_collection(worker):
    with tempfile.TemporaryDirectory() as temp:
        marker = Path(temp) / "ready"
        worker += f"""
run_check uptime uptime
printf '%s\\n' "$work" > "$work/top.out"
run_check mpstat bash -c '
    trap "" TERM
    printf "%s\\n" "$$" > "$1"
    exec sleep 30
' fixture {shlex.quote(str(marker))} &
wait
"""
        with subprocess.Popen(
            ["/bin/sh", "-c", SUPERVISOR, "w11term-triage", worker],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            bufsize=0,
        ) as child:
            deadline = time.monotonic() + 5
            while not marker.is_file() or not marker.stat().st_size:
                assert child.poll() is None and time.monotonic() < deadline
                time.sleep(0.01)
            ready, _, _ = select.select([child.stdout], [], [], 2)
            assert ready and child.poll() is None, "No progress while probe was running"
            first = child.stdout.readline()
            assert first.decode() == PROGRESS + "uptime\n", first
            stdout, stderr = child.communicate(b"stop\n", timeout=6)
            assert child.returncode == 0, stderr
        status, reason, progress, checks = parse_report(first + stdout)
        assert status != 0 and reason == ["stopped"], (status, reason)
        assert progress == ["uptime"], progress
        assert checks["uptime"][0] == "0" and checks["uptime"][1], checks
        assert checks["mpstat"][0] == "-", checks["mpstat"]
        scratch = Path(checks["top"][1].decode().strip())
        assert scratch.name.startswith("w11term-triage.") and not scratch.exists(), scratch
        proc_stat = Path("/proc") / marker.read_text().strip() / "stat"
        deadline = time.monotonic() + 2
        while True:
            try:
                state = proc_stat.read_text().rsplit(") ", 1)[1][0]
            except FileNotFoundError:
                break
            if state == "Z":
                break
            assert time.monotonic() < deadline, (proc_stat, state)
            time.sleep(0.01)


def interrupted_collection():
    with tempfile.TemporaryDirectory() as temp:
        marker = Path(temp) / "ready"
        worker = f'printf "%s\\n" "$1" > {shlex.quote(str(marker))}; exec sleep 30'
        for action in ("disconnect", "terminate"):
            marker.unlink(missing_ok=True)
            with subprocess.Popen(
                ["/bin/sh", "-c", SUPERVISOR, "w11term-triage", worker],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            ) as child:
                deadline = time.monotonic() + 5
                while not marker.exists() or not marker.stat().st_size:
                    assert child.poll() is None and time.monotonic() < deadline
                    time.sleep(0.01)
                if action == "terminate":
                    child.terminate()
                    child.wait(timeout=6)
                output, error = child.communicate(timeout=6)
                assert child.returncode and not output, (action, output, error)
            scratch = Path(marker.read_text().strip())
            assert scratch.name.startswith("w11term-triage.") and not scratch.exists(), scratch


def output_limits(worker):
    # A writer that hits RLIMIT_FSIZE can take longer than the short deadline
    # below to exit. Give each stream the normal supervisor deadline.
    worker += """
run_check free head -c 300000 /dev/zero &
run_check dmesg bash -c 'exec head -c 300000 /dev/zero >&2' &
wait
"""
    for limit in [None, 16, 64, 256]:
        status, progress, checks = collect(SUPERVISOR, worker, limit)
        assert status == 0, status
        assert set(progress) == {"free", "dmesg"}, progress
        for name, stream in [("free", 1), ("dmesg", 2)]:
            code = checks[name][0]
            assert code not in ("-", "0"), (name, code)
            assert checks[name][stream] == bytes((limit or 16) * 1024), (name, limit)
    for invalid in ["", "0", "128", "257", "unlimited", "64+1"]:
        result = subprocess.run(
            ["/bin/sh", "-c", SUPERVISOR, "w11term-triage", "exit 9", invalid],
            stdin=subprocess.DEVNULL, capture_output=True, timeout=5,
        )
        assert result.returncode == 2 and b"Invalid triage stream limit" in result.stderr


def deadline(worker):
    worker += """
run_check uptime uptime &
run_check free free -m &
run_check mpstat sleep 30 &
printf '%s\\n' "$work" > "$work/top.out"
wait
"""
    status, progress, checks = collect(SUPERVISOR.replace(" 50s ", " 2s "), worker)
    assert status == 124, status
    assert set(progress) == {"uptime", "free"}, progress
    for name in progress:
        assert checks[name][0] == "0" and checks[name][1], name
    assert checks["mpstat"][0] == "-", checks["mpstat"]
    directory = Path(checks["top"][1].decode().strip())
    assert directory.name.startswith("w11term-triage.") and not directory.exists()


def main():
    status, progress, checks = collect(SUPERVISOR, WORKER)
    assert status == 0, status
    assert set(progress) == set(IDS), progress
    for name in ["uptime", "vmstat", "free"]:
        assert checks[name][0] == "0" and checks[name][1], name
    assert checks["top"][1] and (
        checks["top"][0] == "0" or len(checks["top"][1]) == 16384
    ), checks["top"][0]

    workers = WORKER.split("run_check uptime uptime &", 1)[0]
    timestamp_precision(workers)
    missing_tools(workers)
    stop_collection(workers)
    interrupted_collection()
    output_limits(workers)
    deadline(workers)


if __name__ == "__main__":
    main()
