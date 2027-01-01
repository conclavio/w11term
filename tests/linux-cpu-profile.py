"""Exercise the CPU profile launcher with a real Linux process and a perf fixture."""

import base64
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from perf_data_fixture import LIVE_STARTUP_TIMEOUT, run_perf_review, split_perf_data, stop_recording


SUPERVISOR = Path("src/ssh/triage/cpu-profile-supervisor.sh").read_text()
RUNNER = Path("src/ssh/triage/cpu-launch-command.sh").read_text()
WORKER = (Path("src/ssh/triage/tool-probe.sh").read_text() + "\n"
          + Path("src/ssh/triage/cpu-perf-data.sh").read_text()
          + Path("src/ssh/triage/cpu-profile-worker.sh").read_text())


def worker(runner=RUNNER):
    return f"runner={shlex.quote(runner)}\n{WORKER}"


PERF = """#!/usr/bin/env python3
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

args = sys.argv[1:]
scenario = os.environ["W11TERM_TEST_PERF"]
if args == ["--version"]:
    sys.exit(0)
if "W11TERM_TEST_INSPECT" in os.environ:
    assert Path.cwd() == Path("/")
    assert args == [
        "record", "--no-buildid-cache", "--no-inherit", "--all-user", "--user-callchains",
        "-e", "cpu-clock:u", "-F", "73", "--call-graph", "dwarf,8192",
        "-o", "-", "--", "/bin/true",
    ], args
    Path(os.environ["W11TERM_TEST_INSPECT"]).write_text(scenario)
    # perf's binary stream must not be mixed into the process identity header.
    os.write(1, b"PERFILE2\\x00\\xff")
    if scenario == "hang":
        time.sleep(30)
    if scenario == "slow":
        # Exceed the old four-second deadline and fill more than a pipe buffer.
        time.sleep(4.2)
        sys.stderr.buffer.write(b"x" * (128 * 1024))
        sys.stderr.buffer.flush()
    if scenario == "deny":
        print("build-id warning " * 25, file=sys.stderr)
        sys.exit("No permission to enable cpu-clock:u event.")
    if scenario == "unsupported":
        sys.exit("DWARF unwind support is disabled.")
    sys.exit(0)
tid = os.environ.get("W11TERM_TEST_TID")
pid = os.environ["W11TERM_TEST_PID"]
if args[0] == "record":
    assert args[:args.index("-o")] == [
        "record", "--no-buildid-cache", "--no-inherit", "--all-user", "--user-callchains",
        "-e", "cpu-clock:u",
        "-F", "73", "--call-graph", "dwarf,8192", "-t" if tid else "-p", tid or pid,
    ]
    destination = Path(args[args.index("-o") + 1])
    window = args[args.index("--") + 1:]
    assert window[:2] == ["/bin/bash", "-c"]
    assert window[-2:] == ["sleep", "20" if scenario == "stop" else "2"]
    assert destination.parent.stat().st_mode & 0o777 == 0o700
    if scenario == "ignore-term":
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    Path(os.environ["W11TERM_TEST_REMOTE_DIR"]).write_text(str(destination.parent))
    if scenario == "exit-thread":
        Path(os.environ["W11TERM_TEST_EXIT"]).touch()
        deadline = time.monotonic() + 3
        while Path(f"/proc/{pid}/task/{tid}").exists():
            assert time.monotonic() < deadline
            time.sleep(0.01)
    if scenario in ("hang", "ignore-term"):
        time.sleep(30)
    if scenario == "stop":
        subprocess.run(window, check=True)
    if scenario == "deny":
        print("No permission to enable cpu-clock:u event.", file=sys.stderr)
        sys.exit(1)
    if scenario == "large-record":
        destination.write_bytes(b"x" * (1024 * 1024))
    else:
        destination.write_bytes(b"perf-data")
else:
    assert args == [
        "script", "-i", args[2], "--tid" if tid else "--pid", tid or pid,
        "-F", ("tid" if tid else "pid") + ",time,event,ip,sym,dso",
    ]
    assert Path(args[2]).read_bytes() == b"perf-data"
    if scenario == "large-stacks":
        os.write(1, b"x" * (1024 * 1024))
    else:
        print(f"  {tid or pid} 22.01: cpu-clock:u:")
        print("\\t   deadbeef hot_loop (/tmp/worker)")
        print("\\t   12ab34cd main (/tmp/worker)")
        print("Processed 3 events and lost 1 chunks!", file=sys.stderr)
"""


def missing_perf_test(root, target_pid):
    # Exclude any real perf binary, even on the CI host that runs live captures.
    tools = root / "tools"
    tools.mkdir()
    for name in "uname bash timeout base64 mktemp mkfifo rm cat wc sleep".split():
        (tools / name).symlink_to(shutil.which(name))
    marker = root / "executed"
    apt = tools / "apt-get"
    apt.write_text(f"#!/bin/sh\necho package-manager > {marker}\n")
    apt.chmod(0o700)
    release = root / "os-release"
    supervisor = SUPERVISOR.replace("/usr/sbin:/usr/bin:/sbin:/bin", str(tools))
    probe = worker().replace("/etc/os-release", str(release))
    for fields, distro in [
        ('ID="ubuntu"\n', "ubuntu"),
        ('ID=ubuntu\nVERSION_ID="24.04"', "ubuntu"),
        ('ID=ubuntu\nVERSION_ID=25.10', "ubuntu"),
        ('VERSION_ID="26.04"\nID=ubuntu', "ubuntu-linux-perf"),
        ("ID='ubuntu'\nVERSION_ID='26.10'\n", "ubuntu-linux-perf"),
        ('ID=ubuntu\nVERSION_ID=26.04-lts', "ubuntu"),
        ('ID=ubuntu\nVERSION_ID="26.04', "ubuntu"),
        (f'ID=ubuntu\nVERSION_ID=$(echo unsafe > {marker})', "ubuntu"),
        ('ID=debian\nVERSION_ID="26.04"', "debian"),
        ('ID=ubuntu\nVERSION_ID=26.04\n\x00', "unknown"),
        ('ID=ubuntu\nVERSION_ID=26.04\n' + "x" * 65536, "unknown"),
    ]:
        release.write_text(f'NAME=$(echo unsafe > {marker})\n{fields}')
        result = run_perf_review(supervisor, probe, target_pid, "0", "2", "99", "fp", "64", "16")
        manager = "unknown" if distro == "unknown" else "apt-get"
        expected = f"w11term-perf-unavailable-v1\t{distro}\t{manager}\t{os.geteuid()}\n"
        assert result.stdout == expected.encode(), (distro, result)
        assert not marker.exists(), "review executed os-release or the package manager"


def fixture_tests():
    with tempfile.TemporaryDirectory(prefix="w11term-perf-test.") as root:
        root = Path(root)
        fixture = root / "perf"
        fixture.write_text(PERF)
        fixture.chmod(0o700)
        recorded_directory = root / "worker-directory"
        # Use an awkward Linux comm to test /proc/<pid>/stat parsing.
        Path("/proc/self/comm").write_text("cpu) work\nname")
        target_pid = str(os.getpid())
        missing_perf_test(root, target_pid)
        env = {
            **os.environ,
            "W11TERM_TEST_PID": target_pid,
            "W11TERM_TEST_REMOTE_DIR": str(recorded_directory),
        }
        script = SUPERVISOR.replace(
            "PATH=/usr/sbin:", f"PATH={shlex.quote(str(root))}:/usr/sbin:", 1
        )

        def inspect(scenario="ok", thread=(), **kwargs):
            probe = root / "inspection"
            probe.unlink(missing_ok=True)
            result = run_perf_review(
                script, worker(), target_pid, "0", "2", "73", "dwarf,8192", "64", "16", *thread,
                cwd=root, env={**env, "W11TERM_TEST_PERF": scenario, "W11TERM_TEST_INSPECT": str(probe)},
                **kwargs,
            )
            assert probe.is_file() and probe.read_text() == scenario, result
            assert not recorded_directory.exists() and not list(root.glob("perf.data*"))
            return result

        def run(scenario="ok", mode="capture", start="0", deadline="6", thread=(), pid=target_pid):
            extra = {"W11TERM_TEST_TID": thread[0], "W11TERM_TEST_EXIT": str(root / "exit")} if thread else {}
            return subprocess.run(
                ["/bin/sh", "-c", script, "w11term-cpu-profile", worker(), deadline,
                 mode, pid, start, "2", "73", "dwarf,8192", "64", "16", *thread],
                cwd=root, env={**env, **extra, "W11TERM_TEST_PERF": scenario},
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=12,
            )

        preview = inspect()
        assert preview.stdout.endswith(b"\n") and preview.stdout.count(b"\n") == 1, preview
        version, recorded_start, name = preview.stdout[:-1].split(b"\t")
        assert version == b"w11term-cpu-profile-v1"
        assert base64.b64decode(name, validate=True) == b"cpu) work\nname"
        start = recorded_start.decode()
        assert start == Path("/proc/self/stat").read_text().rsplit(") ", 1)[1].split()[19]

        slow = inspect("slow")
        assert slow.stdout == preview.stdout and not slow.stderr, (slow.stdout[:256], slow.stderr[:256])

        for scenario, reason in [
            ("deny", b"No permission to enable cpu-clock:u event."),
            ("unsupported", b"DWARF unwind support is disabled."),
        ]:
            failed = inspect(scenario, check=False)
            assert failed.returncode != 0 and not failed.stdout, failed
            assert reason in failed.stderr, failed
            expected = b"The host denied perf recording" if scenario == "deny" else b"The perf recording check failed"
            assert failed.stderr.startswith(expected), failed

        # A stuck permission check must respect the supervisor's review deadline.
        hung = inspect("hang", deadline=1, check=False)
        assert hung.returncode in (124, 137) and not hung.stdout, hung

        reused = run(start=str(int(start) + 1))
        assert b"target PID was reused" in reused.stderr and reused.returncode != 0
        assert not recorded_directory.exists(), "perf must not start for a reused PID"

        # Use a live non-leader TID. A group member can expose /proc/TID/task
        # too, so the reversed pair must fail even with the correct start ticks.
        exit_marker = root / "exit"
        def wait_for_exit():
            while not exit_marker.exists():
                time.sleep(0.01)

        thread = threading.Thread(target=wait_for_exit)
        thread.start()
        try:
            tid = str(thread.native_id)
            stat = Path(f"/proc/self/task/{tid}/stat").read_text()
            ticks = stat.rsplit(") ", 1)[1].split()[19]
            review = inspect(thread=(tid, "-"))
            header = f"w11term-cpu-thread-v1\t{start}\t{name.decode()}\t{tid}\t{ticks}\n".encode()
            assert review.stdout == header, review
            for invalid in [
                run(start=start, thread=(tid, str(int(ticks) + 1))),
                run(start=str(int(start) + 1), thread=(tid, ticks)),
                run(pid=tid, start=ticks, thread=(target_pid, start)),
                run(start=start, thread=(tid, "-")),
            ]:
                assert invalid.returncode and not invalid.stdout, invalid
                assert not recorded_directory.exists(), "perf started with stale or missing identity"

            capture = run(mode="capture-raw", start=start, thread=(tid, ticks))
            assert capture.returncode == 0, capture.stderr
            raw, text = split_perf_data(capture.stdout)
            assert raw == b"perf-data"
            assert text.startswith(header + f"  {tid} 22.01:".encode()), text
            assert not Path(recorded_directory.read_text()).exists()

            # Exit during perf record. Even raw mode must discard all bytes.
            gone = run("exit-thread", mode="capture-raw", start=start, thread=(tid, ticks))
            assert gone.returncode and b"no longer visible" in gone.stderr and not gone.stdout, gone
            assert not Path(recorded_directory.read_text()).exists()
        finally:
            exit_marker.touch()
            thread.join()

        capture = run(start=start)
        assert capture.returncode == 0, capture.stderr
        assert capture.stdout.startswith(preview.stdout)
        assert b"hot_loop" in capture.stdout
        assert capture.stdout.endswith(b"\nw11term-cpu-profile-end\n")
        assert b"lost 1 chunks" in capture.stderr
        assert not Path(recorded_directory.read_text()).exists()

        stopped = stop_recording(
            ["/bin/sh", "-c", script, "w11term-cpu-profile", worker(), "29",
             "capture-raw", target_pid, start, "20", "73", "dwarf,8192", "64", "16"],
            recorded_directory,
            env={**env, "W11TERM_TEST_PERF": "stop"},
        )
        assert stopped.returncode == 0, stopped.stderr
        recording, text = split_perf_data(stopped.stdout)
        assert recording == b"perf-data"
        assert text.startswith(preview.stdout + b"w11term-cpu-profile-stopped-v1\n")
        assert b"hot_loop" in text
        assert not Path(recorded_directory.read_text()).exists()

        raw_only = run(scenario="large-stacks", mode="capture-raw", start=start)
        assert raw_only.returncode == 0, raw_only.stderr
        recording, text = split_perf_data(raw_only.stdout)
        assert recording == b"perf-data"
        assert text == preview.stdout + b"\nw11term-cpu-profile-end\n"
        assert b"stack output limit" in raw_only.stderr or b"stacks reached" in raw_only.stderr
        assert not Path(recorded_directory.read_text()).exists()

        for scenario, expected, deadline in [
            ("deny", b"No permission to enable", "6"),
            ("large-record", b"limit", "6"),
            ("large-stacks", b"limit", "6"),
            ("hang", b"exceeded its deadline", "1"),
        ]:
            failed = run(scenario=scenario, start=start, deadline=deadline)
            assert failed.returncode != 0 and expected in failed.stderr, failed
            assert b"w11term-cpu-profile-end" not in failed.stdout
            assert not Path(recorded_directory.read_text()).exists(), scenario

        # A hang before perf starts its workload still needs an SSH monitor.
        # A TERM-resistant perf retains stderr until timeout escalates to KILL.
        for action, scenario in (("disconnect", "ignore-term"), ("terminate", "hang")):
            recorded_directory.unlink(missing_ok=True)
            with subprocess.Popen(
                ["/bin/sh", "-c", script, "w11term-cpu-profile", worker(), "29",
                 "capture", target_pid, start, "2", "73", "dwarf,8192", "64", "16"],
                env={**env, "W11TERM_TEST_PERF": scenario},
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            ) as proc:
                deadline = time.monotonic() + 5
                while not recorded_directory.exists() or not recorded_directory.stat().st_size:
                    assert proc.poll() is None and time.monotonic() < deadline
                    time.sleep(0.01)
                if action == "terminate":
                    proc.terminate()
                    proc.wait(timeout=6)
                stdout, stderr = proc.communicate(timeout=6)
                assert proc.returncode and not stdout, (action, stdout, stderr)
            assert not Path(recorded_directory.read_text()).exists(), action


def live_perf_smoke():
    with tempfile.TemporaryDirectory(prefix="w11term-perf-live.") as root:
        executable = Path(root) / "hotspot"
        subprocess.run(
            ["cc", "-x", "c", "-", "-pthread", "-g", "-O1", "-fno-omit-frame-pointer",
             "-fno-optimize-sibling-calls", "-o", executable],
            input=b"""
#include <pthread.h>
volatile unsigned long counter, other_counter;
__attribute__((noinline)) void hot_loop(void) { for (;;) ++counter; }
void *thread_loop(void *unused) { for (;;) ++other_counter; }
int main(void) {
    pthread_t worker;
    if (pthread_create(&worker, NULL, thread_loop, NULL)) return 1;
    hot_loop();
}
""",
            check=True,
            timeout=10,
        )
        with subprocess.Popen([executable]) as hot:
            try:
                pid = str(hot.pid)
                ticks = Path(f"/proc/{pid}/stat").read_text().rsplit(") ", 1)[1].split()[19]
                ready = Path(root) / "recording-started"
                runner = f"printf 'ready\\n' > {shlex.quote(str(ready))}\n{RUNNER}"
                review = run_perf_review(SUPERVISOR, worker(runner), pid, "0", "20", "99",
                                         "fp", "32768", "4096")
                assert review.stdout.startswith(f"w11term-cpu-profile-v1\t{ticks}\t".encode())
                assert review.stdout.count(b"\n") == 1 and not ready.exists()
                profile = stop_recording(
                    ["/bin/sh", "-c", SUPERVISOR, "w11term-cpu-profile", worker(runner), "29",
                     "capture-raw", pid, ticks, "20", "99", "fp", "32768", "4096"],
                    ready, sample_time=0.5, startup_timeout=LIVE_STARTUP_TIMEOUT,
                )
                assert profile.returncode == 0, profile.stderr
                assert hot.poll() is None, "Stopping perf killed the attached process"
                recording, stacks = split_perf_data(profile.stdout)
                assert b"w11term-cpu-profile-stopped-v1\n" in stacks
                assert re.search(rb"(?m)^\s*" + pid.encode() + rb" +\d+\.\d+: +cpu-clock(?::u)?:",
                                 stacks), stacks[:2000]
                assert b" hot_loop " in stacks, stacks[:2000]
                assert stacks.endswith(b"\nw11term-cpu-profile-end\n")
                raw_file = Path(root) / "captured.perf.data"
                raw_file.write_bytes(recording)
                reopened = subprocess.run(
                    ["perf", "report", "--stdio", "-i", raw_file],
                    capture_output=True, check=True, timeout=10,
                )
                assert b"hot_loop" in reopened.stdout, reopened.stdout[:2000]
                print("Live perf report reopened the raw recording and resolved the hotspot.")

                # Both loops are still running. Check the raw recording without
                # any replay filter too, so a whole-process recording cannot pass.
                task, = (p for p in Path(f"/proc/{pid}/task").iterdir() if p.name != pid)
                tid = task.name
                thread_ticks = (task / "stat").read_text().rsplit(") ", 1)[1].split()[19]
                probe = run_perf_review(SUPERVISOR, worker(runner), pid, "0", "20", "99",
                                        "fp", "32768", "4096", tid, "-")
                prefix = f"w11term-cpu-thread-v1\t{ticks}\t".encode()
                assert probe.stdout.startswith(prefix) and probe.stdout.endswith(
                    f"\t{tid}\t{thread_ticks}\n".encode()
                ), probe.stdout
                selected = stop_recording(
                    ["/bin/sh", "-c", SUPERVISOR, "w11term-cpu-profile", worker(runner), "29",
                     "capture-raw", pid, ticks, "20", "99", "fp", "32768", "4096", tid, thread_ticks],
                    ready, sample_time=0.75, startup_timeout=LIVE_STARTUP_TIMEOUT,
                )
                assert selected.returncode == 0, selected.stderr
                assert hot.poll() is None and task.exists()
                recording, stacks = split_perf_data(selected.stdout)
                assert stacks.startswith(probe.stdout + b"w11term-cpu-profile-stopped-v1\n")
                raw_file.write_bytes(recording)
                unfiltered = subprocess.run(
                    ["perf", "script", "-i", raw_file, "-F", "tid,time,event,ip,sym,dso"],
                    capture_output=True, check=True, timeout=10,
                )
                for output in (stacks, unfiltered.stdout):
                    ids = re.findall(rb"(?m)^\s*(\d+)\s+\d+\.\d+: +cpu-clock(?::u)?:", output)
                    assert set(ids) == {tid.encode()}, output[:2000]
                    assert b" thread_loop " in output and b" hot_loop " not in output, output[:2000]
                print("Live perf recorded only the selected thread and excluded the busy leader.")
            finally:
                hot.terminate()


if __name__ == "__main__":
    if sys.argv[1:] == ["--live"]:
        live_perf_smoke()
    else:
        assert len(sys.argv) == 1, "Usage: linux-cpu-profile.py [--live]"
        fixture_tests()
