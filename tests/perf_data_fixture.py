"""Checks for the opt-in perf.data stream on Linux."""

import hashlib
import subprocess
import tempfile
import time
from pathlib import Path


# Allow perf to initialize on a busy runner within the live supervisor's
# 29-second budget. Fake recorders still use the shorter fixture timeout.
LIVE_STARTUP_TIMEOUT = 20
STOP_TIMEOUT = 8


def split_perf_data(stdout):
    header, remainder = stdout.split(b"\n", 1)
    marker, length, digest = header.split(b"\t")
    assert marker == b"w11term-perf-data-v1"
    size = int(length)
    assert 0 < size <= 32 * 1024 * 1024
    recording, text = remainder[:size], remainder[size:]
    assert len(recording) == size
    assert hashlib.sha256(recording).hexdigest().encode() == digest
    return recording, text


def stop_recording(argv, ready, env=None, sample_time=0, *, startup_timeout=8):
    ready.unlink(missing_ok=True)
    with tempfile.TemporaryDirectory(prefix="w11term-perf-diagnostics-") as directory:
        diagnostics = Path(directory) / "stderr"
        # A pipe could fill before perf has a chance to signal readiness.
        with diagnostics.open("wb") as stderr, subprocess.Popen(
            argv, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr
        ) as recording:
            deadline = time.monotonic() + startup_timeout
            while not ready.is_file() or not ready.stat().st_size:
                if recording.poll() is not None:
                    diagnostic = diagnostics.read_text(encoding="utf-8", errors="replace").strip()
                    raise AssertionError(
                        f"Recorder exited with status {recording.returncode} before it was ready. "
                        f"{diagnostic}"
                    )
                if time.monotonic() >= deadline:
                    # Give the supervisor a chance to stop its worker and remove its files.
                    stop_note = ""
                    try:
                        recording.communicate(b"stop\n", timeout=STOP_TIMEOUT)
                    except subprocess.TimeoutExpired:
                        stop_note = " The recorder did not exit after the stop request."
                    diagnostic = diagnostics.read_text(encoding="utf-8", errors="replace").strip()
                    raise AssertionError(
                        f"Recorder was still waiting for readiness after {startup_timeout:g}s."
                        f"{stop_note} {diagnostic}"
                    )
                time.sleep(0.01)
            time.sleep(sample_time)
            stdout, _ = recording.communicate(b"stop\n", timeout=STOP_TIMEOUT)
        return subprocess.CompletedProcess(
            argv, recording.returncode, stdout, diagnostics.read_bytes()
        )
