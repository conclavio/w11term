"""Verify the capture supervisor against real strace and local Linux processes."""

import hashlib
import os
from pathlib import Path
import re
import select
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

SCRIPTS = Path("src/ssh/triage")
SCRIPT = (SCRIPTS / "syscall-capture.sh").read_text().replace(
    "# w11term-tool-probe", (SCRIPTS / "tool-probe.sh").read_text()
)
MIB = 1024 * 1024


def command(mode, directory, program, args, *, seconds=15, job="", plan=("", "", "")):
    return [
        "/bin/bash", "-c", SCRIPT, "w11term-syscall-capture", mode,
        str(seconds), str(MIB), "128", "all", directory, program, *plan, job, *args,
    ]


def missing_strace():
    with tempfile.TemporaryDirectory(prefix="w11term-no-strace-") as tmp:
        tools = Path(tmp)
        (tools / "uname").symlink_to(shutil.which("uname"))
        (tools / "apt-get").symlink_to("/bin/false")
        release = tools / "os-release"
        release.write_text('ID="debian"\n')
        script = SCRIPT.replace("/usr/sbin:/usr/bin:/sbin:/bin", tmp).replace(
            "/etc/os-release", str(release)
        )
        for suffix, target in (("", "/bin/true"), ("-pid", str(os.getpid())), ("-thread", str(os.getpid()))):
            for mode in ("inspect", "capture"):
                cmd = command(mode + suffix, "", target, [target] if suffix == "-thread" else [])
                cmd[2] = script
                result = subprocess.run(cmd, capture_output=True, timeout=5)
                if mode == "inspect":
                    expected = f"w11term-strace-unavailable-v1\tdebian\tapt-get\t{os.geteuid()}\n"
                    assert result.returncode == 0 and result.stdout == expected.encode(), result
                else:
                    assert result.returncode == 2 and not result.stdout, result
                    assert b"Syscall capture requires strace." in result.stderr, result


def read_line(process):
    ready, _, _ = select.select([process.stdout], [], [], 25)
    assert ready, "syscall capture did not respond"
    line = process.stdout.readline()
    if not line:
        _, error = process.communicate(timeout=3)
        raise AssertionError((process.returncode, error))
    return line.decode().rstrip("\n")


def wait_for_path(path):
    deadline = time.monotonic() + 5
    while not path.exists() or path.stat().st_size == 0:
        assert time.monotonic() < deadline, path
        time.sleep(0.02)


def reviewed(directory, program, args):
    response = subprocess.run(
        command("inspect", directory, program, args),
        capture_output=True, check=True, timeout=8,
    )
    token, actual_directory, actual_program, identity = response.stdout.decode().rstrip("\n").split("\t")
    assert token == "w11term-syscall-plan-v1"
    assert actual_directory == directory and actual_program == program
    return actual_directory, actual_program, identity


def run(directory, program, args, *, seconds=15, stop_after=None, disconnect_after=None):
    plan = reviewed(directory, program, args)
    job = uuid.uuid4().hex
    work = Path(f"/tmp/w11term-strace-{job}")
    cmd = command("capture", directory, program, args, seconds=seconds, job=job, plan=plan)
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as capture:
        try:
            if disconnect_after:
                wait_for_path(disconnect_after)
                out, error = capture.communicate(b"", timeout=6)
                assert capture.returncode != 0 and not out and not work.exists(), (out, error)
                return
            if stop_after:
                wait_for_path(stop_after)
                capture.stdin.write(b"stop\n")
                capture.stdin.flush()
            token, reason, status, size, sha256 = read_line(capture).split("\t")
            assert token == "w11term-syscall-ready-v1"
            raw = (work / "trace.strace").read_bytes()
            assert len(raw) == int(size) and len(raw) <= MIB
            assert hashlib.sha256(raw).hexdigest() == sha256
            assert work.stat().st_mode & 0o777 == 0o700
            out, error = capture.communicate(b"verified\n", timeout=5)
            assert capture.returncode == 0 and out == b"w11term-syscall-complete-v1\n", (out, error)
            assert not work.exists()
            return reason, status, raw
        finally:
            if capture.poll() is None:
                capture.terminate()
                capture.wait(timeout=5)


def dead(pid):
    entry = Path(f"/proc/{pid}/stat")
    try:
        state = entry.read_text().rsplit(") ", 1)[1].split()[0]
        return state == "Z"
    except FileNotFoundError:
        return True


def changing_state_leader():
    # Exercise the supervisor's exact leader check without starting a tracer
    # per sample. Switching between sleep and running changes the byte offset
    # of Tgid in /proc/PID/status while the identity stays the same.
    check = re.search(r"^is_process_leader\(\) \{.*?^\}", SCRIPT, re.M | re.S)[0]
    workload = """
import time
end = time.monotonic() + 30
print('ready', flush=True)
while time.monotonic() < end:
    wake = time.monotonic() + .00015
    while time.monotonic() < wake:
        pass
    time.sleep(.00025)
"""
    with subprocess.Popen([sys.executable, "-c", workload], stdout=subprocess.PIPE) as target:
        try:
            assert read_line(target) == "ready"
            subprocess.run([
                "/bin/bash", "-c",
                "set -euo pipefail\n" + check +
                '\nfor ((i=0; i<2500; ++i)); do is_process_leader "$1" || exit 1; done',
                "leader-check", str(target.pid),
            ], check=True, timeout=20)
            assert target.poll() is None
        finally:
            target.terminate()
            target.wait(timeout=5)


def thread_smoke():
    # Give the worker and its leader unmistakably different syscall streams.
    workload = """
import ctypes, os, threading, time
ctypes.CDLL(None).prctl(0x59616d61, os.getppid(), 0, 0, 0)
until = time.monotonic() + 45
def loop(path):
    while time.monotonic() < until:
        os.stat(path)
        time.sleep(.005)
def worker_loop():
    # Where the runner permits CLONE_FS, give this worker its own cwd.
    if ctypes.CDLL(None).unshare(0x00000200) == 0:
        os.chdir("/proc")
    print(threading.get_native_id(), flush=True)
    loop("/proc/self/status")
worker = threading.Thread(target=worker_loop, daemon=True)
worker.start()
loop("/proc/self/cmdline")
"""
    with subprocess.Popen([sys.executable, "-c", workload], stdout=subprocess.PIPE) as target:
        try:
            tid = read_line(target)
            pid = str(target.pid)
            assert tid.isdigit() and tid != pid

            def detached():
                return target.poll() is None and all(
                    re.search(r"TracerPid:\s+0\b", Path(f"/proc/{pid}/task/{task}/status").read_text())
                    for task in (pid, tid)
                )

            # PID must be the actual process leader and own TID.
            for owner, task in ((pid, str(os.getpid())), (tid, tid)):
                result = subprocess.run(command("inspect-thread", "", owner, [task]),
                                        capture_output=True, timeout=8)
                assert result.returncode == 2 and detached(), result

            for task in (tid, pid, None):
                suffix, args = ("-thread", [task]) if task else ("-pid", [])
                preview = subprocess.run(command("inspect" + suffix, "", pid, args),
                                         capture_output=True, timeout=8, check=True)
                token, *plan = preview.stdout.decode().rstrip("\n").split("\t")
                assert token == "w11term-syscall-plan-v1" and len(plan) == 3 and detached()
                assert plan[0] == os.readlink(f"/proc/{pid}/task/{task or pid}/cwd")
                if task:
                    process_ticks, kind, reviewed_tid, ticks, exe = plan[2].split(":", 4)
                    assert kind == "thread" and reviewed_tid == task
                    assert ticks.isdecimal() and process_ticks.isdecimal() and exe
                    changed = f"{process_ticks}:thread:{task}:{int(ticks)+1}:{exe}"
                    stale = subprocess.run(command("capture-thread", "", pid, args,
                                                   job=uuid.uuid4().hex, plan=(*plan[:2], changed)),
                                           capture_output=True, timeout=5)
                    assert stale.returncode == 2 and detached()
                if task == tid:
                    # Simulate losing access or observing a different identity
                    # only at the last check, after the plan already matched.
                    checkpoint = "if ! observed=$(process_identity); then"
                    assert SCRIPT.count(checkpoint) == 1
                    for change, expected in (
                        ("task=/proc/0", b"Could not recheck"),
                        ("identity=stale", b"changed before attach"),
                    ):
                        job = uuid.uuid4().hex
                        cmd = command("capture-thread", "", pid, args, job=job, plan=plan, seconds=1)
                        cmd[2] = SCRIPT.replace(checkpoint, change + "\n" + checkpoint)
                        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                              stderr=subprocess.PIPE) as rejected:
                            assert rejected.wait(timeout=6) == 2
                            out, err = rejected.communicate()
                            assert not out and expected in err, err
                        assert detached() and not Path(f"/tmp/w11term-strace-{job}").exists()
                job = uuid.uuid4().hex
                work = Path(f"/tmp/w11term-strace-{job}")
                cmd = command("capture" + suffix, "", pid, args, job=job, plan=plan, seconds=1)
                with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE) as capture:
                    token, reason, status, size, digest = read_line(capture).split("\t")
                    assert (token, reason, status) == ("w11term-syscall-ready-v1", "time", "-")
                    data = (work / "trace.strace").read_bytes()
                    assert len(data) == int(size) and hashlib.sha256(data).hexdigest() == digest
                    out, err = capture.communicate(b"verified\n", timeout=5)
                    assert capture.returncode == 0 and out == b"w11term-syscall-complete-v1\n", err
                assert not work.exists() and detached()
                assert (b"/proc/self/status" in data) == (task != pid)
                assert (b"/proc/self/cmdline" in data) == (task != tid)
            print("Single-thread strace isolated the worker and leader. Process capture included both.")
        finally:
            target.terminate()
            target.wait(timeout=5)


def attach_smoke():
    # The fixture explicitly permits its own test harness and children to
    # trace it on hosts with Yama enabled. Never change a host-wide setting.
    workload = """
import ctypes, os, time
ctypes.CDLL(None).prctl(0x59616d61, os.getppid(), 0, 0, 0)  # PR_SET_PTRACER
print("ready", flush=True)
until = time.monotonic() + 45
while time.monotonic() < until:
    os.getpid()
    time.sleep(0.001)
"""
    with subprocess.Popen([sys.executable, "-c", workload], stdout=subprocess.PIPE) as target:
        try:
            assert read_line(target) == "ready"
            pid = str(target.pid)
            status = Path(f"/proc/{pid}/status")
            def detached():
                return target.poll() is None and re.search(r"TracerPid:\s+0\b", status.read_text())
            preview = subprocess.run(command("inspect-pid", "", pid, []),
                                     capture_output=True, timeout=8, check=True)
            token, *plan = preview.stdout.decode().rstrip("\n").split("\t")
            assert token == "w11term-syscall-plan-v1" and len(plan) == 3 and detached()
            assert Path(plan[1]).samefile(sys.executable)
            stale = subprocess.run(command("capture-pid", "", pid, [], job=uuid.uuid4().hex,
                                           plan=(*plan[:2], "wrong-start-time")),
                                   capture_output=True, timeout=5)
            assert stale.returncode == 2 and detached()
            for action in ("time", "stopped", "disconnect", "terminate", "bytes"):
                job = uuid.uuid4().hex
                work = Path(f"/tmp/w11term-strace-{job}")
                cmd = command("capture-pid", "", pid, [], plan=plan, job=job,
                              seconds=1 if action == "time" else 10)
                if action == "bytes":
                    cmd[6] = "4096"
                with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE) as capture:
                    try:
                        trace = work / "trace.strace"
                        if action in ("stopped", "disconnect", "terminate"):
                            wait_for_path(trace)
                            if action == "stopped":
                                capture.stdin.write(b"stop\n")
                                capture.stdin.flush()
                        if action == "terminate":
                            capture.terminate()
                            capture.wait(timeout=6)
                            out, err = capture.communicate(timeout=6)
                            assert capture.returncode != 0 and not out, (out, err)
                        elif action == "disconnect":
                            out, err = capture.communicate(b"", timeout=6)
                            assert capture.returncode != 0 and not out, (out, err)
                        else:
                            token, reason, code, size, sha = read_line(capture).split("\t")
                            assert token == "w11term-syscall-ready-v1"
                            assert (reason, code) == (action, "-"), (reason, code)
                            raw = trace.read_bytes()
                            assert b"getpid(" in raw and len(raw) == int(size)
                            assert sha == hashlib.sha256(raw).hexdigest()
                            out, err = capture.communicate(b"verified\n", timeout=6)
                            assert capture.returncode == 0 and b"complete-v1" in out, (out, err)
                    finally:
                        if capture.poll() is None:
                            capture.terminate()
                            capture.wait(timeout=5)
                assert not work.exists()
                assert detached(), action
        finally:
            target.terminate()
            target.wait(timeout=5)
    print("PID review, stale identity, timeout, Stop, disconnect and byte cap passed. Target survived.")


def smoke():
    with tempfile.TemporaryDirectory(prefix="w11term syscall ") as tmp:
        directory = Path(tmp)
        # Inspect must catch a shared home before offering approval. A safe
        # preview must leave a new account free of lock directories.
        home = directory / "home"
        home.mkdir()
        home.chmod(0o770)
        inspect = command("inspect", tmp, "/bin/true", [])
        inspect[2] = 'getent() { echo "fixture:x:$EUID:0::$PWD/home:/bin/bash"; }\n' + SCRIPT
        rejected = subprocess.run(inspect, capture_output=True, timeout=8)
        assert rejected.returncode == 2 and b"not writable by other users" in rejected.stderr
        home.chmod(0o700)
        subprocess.run(inspect, capture_output=True, check=True, timeout=8)
        assert not list(home.iterdir())
        literal = "quoted '$ path.txt"
        (directory / literal).write_text("w11term fixture")
        shell = "/bin/sh"
        mutable = directory / "mutable executable"
        shutil.copy2("/bin/true", mutable)
        plan = reviewed(tmp, str(mutable), [])
        mutable.write_text("#!/bin/sh\nexit 0\n")
        stale = subprocess.run(
            command("capture", tmp, str(mutable), [], job=uuid.uuid4().hex, plan=plan),
            input=b"", capture_output=True, timeout=5,
        )
        assert stale.returncode == 2 and b"executable or working directory changed" in stale.stderr

        args = ["-c", 'cat "$1" & wait "$!"; cat missing-fixture; exit 124', "fixture", literal]
        reason, status, raw = run(tmp, shell, args)
        assert (reason, status) == ("exit", "124")
        assert literal.encode() in raw and b"missing-fixture" in raw and b"ENOENT" in raw
        pids = set(re.findall(rb"^(\d+)\s+\d+\.\d+\s", raw, re.MULTILINE))
        assert len(pids) >= 2 and b"openat(" in raw and b" <0." in raw, raw[:4000]

        reason, status, _ = run(tmp, shell, ["-c", "exit 137"])
        assert (reason, status) == ("exit", "137")

        timed, status, _ = run(tmp, shell, ["-c", "sleep 30 & wait"], seconds=1)
        assert (timed, status) == ("time", "-")

        for disconnect in (False, True):
            pid_path = directory / ("disconnected" if disconnect else "stopped")
            fixture = [
                "-c", """
import os
from pathlib import Path
import sys
import time

parent = os.getpid()
child = os.fork()
if child == 0:
    os.setsid()
    assert not any(Path(f"/proc/self/fd/{fd}").exists() for fd in (7, 8, 9))
    Path(sys.argv[1]).write_text(f"{parent} {os.getpid()}")
    time.sleep(30)
else:
    os.waitpid(child, 0)
""", str(pid_path),
            ]
            if disconnect:
                run(tmp, sys.executable, fixture, seconds=30, disconnect_after=pid_path)
            else:
                reason, status, raw = run(tmp, sys.executable, fixture, seconds=30, stop_after=pid_path)
                assert (reason, status) == ("stopped", "-") and b"setsid(" in raw
            assert all(dead(int(pid)) for pid in pid_path.read_text().split()), pid_path.read_text()

        reason, status, raw = run(tmp, sys.executable, [
            "-c", 'import os\nfor _ in range(500000):\n os.close(os.open("/dev/null", os.O_RDONLY))',
        ], seconds=20)
        assert (reason, status, len(raw)) == ("bytes", "-", MIB)
        print("Real strace preserved descendant IDs, timing and errno. The byte cap, timeout, stop and disconnect cleanup passed.")


if __name__ == "__main__":
    missing_strace()
    changing_state_leader()
    smoke()
    attach_smoke()
    thread_smoke()
