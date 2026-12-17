"""Exercise command review, perf launch, and deadline cleanup on Linux."""

import base64
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time
from perf_data_fixture import LIVE_STARTUP_TIMEOUT, run_perf_review, split_perf_data, stop_recording

SCRIPTS = Path("src/ssh/triage")
SUPERVISOR = (SCRIPTS / "cpu-profile-supervisor.sh").read_text()
WORKER = ((SCRIPTS / "tool-probe.sh").read_text() + "\n"
          + (SCRIPTS / "cpu-perf-data.sh").read_text() + (SCRIPTS / "cpu-launch-worker.sh").read_text())
RUNNER = (SCRIPTS / "cpu-launch-command.sh").read_text()
PERF = """#!/usr/bin/env python3
import os
from pathlib import Path
import signal
import subprocess
import sys
import resource
import time

args = sys.argv[1:]
if args == ["--version"]:
    if "W11TERM_TEST_PERF_STUB" in os.environ:
        print("WARNING: perf not found for kernel", file=sys.stderr)
        sys.exit(1)
    sys.exit(0)
if "W11TERM_TEST_INSPECT" in os.environ:
    assert Path.cwd() == Path("/")
    assert args == [
        "record", "--no-buildid-cache", "--all-user", "--user-callchains",
        "-e", "cpu-clock:u", "-F", "99", "--call-graph", "fp",
        "-o", "-", "--", "/bin/true",
    ], args
    Path(os.environ["W11TERM_TEST_INSPECT"]).touch()
    os.write(1, b"PERFILE2\\x00\\xff")
    if "W11TERM_TEST_DENY" in os.environ:
        sys.exit("No permission to enable cpu-clock:u event.")
    sys.exit(0)
if args[0] == "record":
    assert "--no-inherit" not in args and "-p" not in args
    path = Path(args[args.index("-o") + 1])
    assert resource.getrlimit(resource.RLIMIT_FSIZE)[0] == 64 * 1024
    Path(os.environ["W11TERM_TEST_RECORD_DIR"]).write_text(str(path.parent))
    subprocess.run(args[args.index("--") + 1:], check=True)
    path.write_bytes(b"perf-data")
else:
    assert args == ["script", "-i", args[2], "-F", "pid,time,event,ip,sym,dso"]
    assert Path(args[2]).read_bytes() == b"perf-data"
    if "W11TERM_TEST_DRAIN" in os.environ:
        marker = Path(os.environ["W11TERM_TEST_DRAIN"])
        def finish(signum, frame):
            time.sleep(0.15)
            assert Path(args[2]).read_bytes() == b"perf-data"
            marker.write_text("flushed")
            sys.exit(0)
        signal.signal(signal.SIGTERM, finish)
        marker.write_text("ready")
        time.sleep(30)
    print("42 12.5: cpu-clock:u: ab original (/tmp/cmd)")
    print("45 12.5: cpu-clock:u: ab child (/tmp/cmd)")
"""
COMMAND = """#!/usr/bin/env python3
import json
from pathlib import Path
import signal
import subprocess
import sys
import time

def flush(signum, frame):
    time.sleep(0.15)
    Path("flushed").write_text("done")
    sys.exit(0)

if sys.argv[1] == "delay":
    signal.signal(signal.SIGTERM, flush)
Path("args.json").write_text(json.dumps(sys.argv[1:]))
Path("regular-output").write_bytes(b"x" * 128 * 1024)
child = subprocess.Popen(["sleep", "30"])
Path("child-pid").write_text(str(child.pid))
if sys.argv[1] == "delay":
    time.sleep(30)
sys.exit(137 if sys.argv[1] == "exit137" else 124)
"""


def review_command(script, root, executable, argv, **kwargs):
    return run_perf_review(script, WORKER, RUNNER, "1", "99", "fp", "64", "16",
                           str(root), executable, "", "", "", *argv, **kwargs)


def arguments(script, mode, root, executable, reviewed, argv, record_kib="64", stacks_kib="16",
              seconds="1"):
    deadline = str(int(seconds) + 8)
    return [
        "/bin/sh", "-c", script, "w11term-cpu-profile", WORKER, deadline, mode,
        RUNNER, seconds, "99", "fp", record_kib, stacks_kib, str(root), executable,
        *reviewed, *argv,
    ]


def run(*args, **kwargs):
    return subprocess.run(
        arguments(*args), stdin=subprocess.DEVNULL,
        capture_output=True, timeout=14, **kwargs,
    )


def paths(stdout):
    header, rest = stdout.split(b"\n", 1)
    marker, directory, program, identity = header.split(b"\t")
    assert marker == b"w11term-cpu-launch-v2"
    fields = [base64.b64decode(value, validate=True).decode() for value in (directory, program, identity)]
    return fields, rest


def assert_child_stopped(root):
    stat = Path("/proc") / (root / "child-pid").read_text() / "stat"
    try:
        assert stat.read_text().rsplit(") ", 1)[1].split()[0] == "Z", stat
    except FileNotFoundError:
        pass


def fixture():
    with tempfile.TemporaryDirectory(prefix="w11term command launch ") as directory:
        root = Path(directory)
        for name, content in (("perf", PERF), ("cpu worker", COMMAND)):
            path = root / name
            path.write_text(content)
            path.chmod(0o700)
        record_directory = root / "record-dir"
        env = {**os.environ, "W11TERM_TEST_RECORD_DIR": str(record_directory)}
        supervisor = SUPERVISOR.replace(
            "PATH=/usr/sbin:", f"PATH={shlex.quote(str(root))}:/usr/sbin:", 1
        )
        argv = ["quote' and $(literal)", "", "-literal", "two\nlines"]
        probe = root / "inspection"

        def inspect(**extra):
            probe.unlink(missing_ok=True)
            result = review_command(supervisor, root, "./cpu worker", argv, check=False,
                                    env={**env, "W11TERM_TEST_INSPECT": str(probe), **extra})
            assert not (root / "args.json").exists(), "review launched the requested program"
            assert not record_directory.exists() and not list(root.glob("perf.data*"))
            return result

        missing = inspect(W11TERM_TEST_PERF_STUB="1")
        assert missing.returncode == 0 and not missing.stderr, missing
        assert missing.stdout.startswith(b"w11term-perf-unavailable-v1\t"), missing
        assert not probe.exists(), "an unavailable perf wrapper cannot record"
        denied = inspect(W11TERM_TEST_DENY="1")
        assert probe.exists() and denied.returncode != 0 and not denied.stdout, denied
        assert b"No permission to enable cpu-clock:u event." in denied.stderr, denied
        assert denied.stderr.startswith(b"The host denied perf recording"), denied
        preview = inspect()
        assert probe.exists() and preview.returncode == 0, preview
        reviewed, rest = paths(preview.stdout)
        assert reviewed[:2] == [str(root), str(root / "./cpu worker")] and reviewed[2] and not rest
        rejected = run(supervisor, "launch", root, "./cpu worker",
                       [reviewed[0], "/wrong", reviewed[2]], argv, env=env)
        assert rejected.returncode != 0 and b"changed" in rejected.stderr
        assert not (root / "args.json").exists()
        (root / "cpu worker").write_text(COMMAND + "\n")
        replaced = run(supervisor, "launch", root, "./cpu worker", reviewed, argv, env=env)
        assert replaced.returncode != 0 and b"changed" in replaced.stderr
        assert not (root / "args.json").exists()
        preview = inspect()
        assert probe.exists() and preview.returncode == 0, preview
        new_review, _ = paths(preview.stdout)
        assert new_review[:2] == reviewed[:2] and new_review[2] != reviewed[2]
        reviewed = new_review

        for status, values in ((b"exit\t124", argv), (b"exit\t137", ["exit137"]),
                               (b"timeout", ["delay"])):
            taken = run(supervisor, "launch", root, "./cpu worker", reviewed, values, env=env)
            assert taken.returncode == 0, taken.stderr
            actual, stacks = paths(taken.stdout)
            assert actual == reviewed
            assert stacks.startswith(status + b"\n"), stacks
            assert b"child (/tmp/cmd)" in stacks
            assert stacks.endswith(b"\nw11term-cpu-profile-end\n")
            assert json.loads((root / "args.json").read_text()) == values
            assert (root / "regular-output").stat().st_size == 128 * 1024
            assert_child_stopped(root)
            assert not Path(record_directory.read_text()).exists()

        assert (root / "flushed").read_text() == "done"
        (root / "flushed").unlink()
        stopped = stop_recording(
            arguments(supervisor, "launch-raw", root, "./cpu worker", reviewed, ["delay"],
                      seconds="20"),
            root / "child-pid",
            env=env,
        )
        assert stopped.returncode == 0, stopped.stderr
        recording, text = split_perf_data(stopped.stdout)
        assert recording == b"perf-data"
        actual, stacks = paths(text)
        assert actual == reviewed, (actual, reviewed)
        assert stacks.startswith(b"stopped\n"), (stacks[:256], stopped.stderr)
        assert (root / "flushed").read_text() == "done"
        assert b"child (/tmp/cmd)" in stacks
        assert_child_stopped(root)
        assert not Path(record_directory.read_text()).exists()

        # The supervisor must leave the recording in place while a foreground
        # perf script finishes handling TERM, then remove its scratch directory.
        marker = root / "stack-drain"
        with subprocess.Popen(
            arguments(supervisor, "launch", root, "./cpu worker", reviewed, argv, seconds="20"),
            env={**env, "W11TERM_TEST_DRAIN": str(marker)},
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ) as proc:
            deadline = time.monotonic() + 5
            while not marker.exists() or marker.read_text() != "ready":
                assert proc.poll() is None and time.monotonic() < deadline
                time.sleep(0.01)
            proc.terminate()
            proc.wait(timeout=6)
            stdout, stderr = proc.communicate(timeout=6)
            assert proc.returncode and not stdout, (stdout, stderr)
            assert marker.read_text() == "flushed", stderr
        assert not Path(record_directory.read_text()).exists()


def live():
    with tempfile.TemporaryDirectory(prefix="w11term-cpu-launch-live.") as directory:
        root = Path(directory)
        subprocess.run(
            ["cc", "-x", "c", "-", "-g", "-O1", "-fno-omit-frame-pointer",
             "-fno-optimize-sibling-calls", "-o", root / "hotspot"],
            input=b"""
#include <stdio.h>
volatile unsigned long counter;
__attribute__((noinline)) void launched_hotspot(void) { for (;;) ++counter; }
int main(void) {
    FILE *ready = fopen("hotspot-ready", "w");
    if (!ready) return 1;
    fputs("ready\\n", ready);
    fclose(ready);
    launched_hotspot();
    return 0;
}
""",
            check=True, timeout=10,
        )
        preview = review_command(SUPERVISOR, root, "./hotspot", [])
        assert not (root / "hotspot-ready").exists() and not (root / "perf.data").exists()
        reviewed, _ = paths(preview.stdout)
        capture = stop_recording(
            arguments(SUPERVISOR, "launch-raw", root, "./hotspot", reviewed, [],
                      "32768", "4096", seconds="20"),
            root / "hotspot-ready", sample_time=0.5, startup_timeout=LIVE_STARTUP_TIMEOUT,
        )
        assert capture.returncode == 0, capture.stderr
        recording, text = split_perf_data(capture.stdout)
        actual, stacks = paths(text)
        assert actual == reviewed, (actual, reviewed)
        assert stacks.startswith(b"stopped\n"), (stacks[:256], capture.stderr)
        assert b" launched_hotspot " in stacks, stacks[:2048]
        assert stacks.endswith(b"\nw11term-cpu-profile-end\n")
        raw_file = root / "launched.perf.data"
        raw_file.write_bytes(recording)
        reopened = subprocess.run(
            ["perf", "report", "--stdio", "-i", raw_file],
            capture_output=True, check=True, timeout=10,
        )
        assert b"launched_hotspot" in reopened.stdout, reopened.stdout[:2000]
        print("Live perf report reopened the raw launch recording after an early stop.")


if __name__ == "__main__":
    if sys.argv[1:] == ["--live"]:
        live()
    else:
        assert len(sys.argv) == 1, "Usage: linux-cpu-launch.py [--live]"
        fixture()
