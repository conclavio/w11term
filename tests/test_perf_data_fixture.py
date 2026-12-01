import sys
import tempfile
import unittest
from pathlib import Path

from perf_data_fixture import stop_recording


class RecorderReadinessTests(unittest.TestCase):
    def test_sends_stop_after_readiness_with_large_stderr_output(self):
        with tempfile.TemporaryDirectory() as directory:
            ready = Path(directory) / "ready"
            script = (
                "import sys; from pathlib import Path; "
                "sys.stderr.buffer.write(b'x' * 262144); sys.stderr.flush(); "
                "Path(sys.argv[1]).write_text('ready'); "
                "sys.stdout.buffer.write(sys.stdin.buffer.readline())"
            )
            result = stop_recording(
                [sys.executable, "-c", script, ready], ready, startup_timeout=5
            )
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, b"stop\n")
            self.assertEqual(len(result.stderr), 262144)

    def test_reports_status_and_stderr_from_an_early_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            ready = Path(directory) / "ready"
            script = "import sys; print('could not start perf', file=sys.stderr); sys.exit(7)"
            with self.assertRaisesRegex(
                AssertionError, "status 7 before it was ready.*could not start perf"
            ):
                stop_recording([sys.executable, "-c", script], ready, startup_timeout=5)

    def test_timed_out_startup_receives_stop_and_reports_stderr(self):
        with tempfile.TemporaryDirectory() as directory:
            ready = Path(directory) / "ready"
            script = (
                "import sys; assert sys.stdin.buffer.readline() == b'stop\\n'; "
                "print('stopped while initializing perf', file=sys.stderr)"
            )
            with self.assertRaisesRegex(
                AssertionError, "waiting for readiness after 0s.*stopped while initializing perf"
            ):
                stop_recording([sys.executable, "-c", script], ready, startup_timeout=0)


if __name__ == "__main__":
    unittest.main()
