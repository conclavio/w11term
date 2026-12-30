"""Exercise the actual health probe against a Linux runner's /proc."""

from pathlib import Path
from contextlib import ExitStack
import base64
import os
import resource
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent
SSH = ROOT / "src/ssh"


def with_health_scan_frames(script):
    return (SSH / "health-scan-frames.sh").read_bytes() + (SSH / script).read_bytes()


class HealthProbe(unittest.TestCase):
    def probe(self, *args, env=None, mountinfo=None):
        probe = with_health_scan_frames("health-probe.sh")
        if mountinfo is not None:
            probe = probe.replace(b"/proc/self/mountinfo", os.fsencode(mountinfo))
        return subprocess.run(
            ["/bin/sh", "-s", "--", *args],
            input=probe,
            env=env,
            capture_output=True,
            check=True,
            timeout=7,
        ).stdout.splitlines()

    def assert_resource_sample(self, lines):
        self.assertEqual(lines[0], b"w11term-health-v1")
        self.assertEqual(lines[-1], b"end")
        self.assertTrue(any(line.startswith(b"cpu\tcpu\t") for line in lines))
        self.assertTrue(any(line.startswith(b"memory\tMemTotal\t") for line in lines))

    def filesystem_fixture(self, root, output, status):
        timeout = root / "timeout"
        timeout.write_text(
            """#!/bin/sh
[ "$*" = '-k 1 1 df --local --block-size=1 --output=size,used,avail,itotal,iavail,target' ] || exit 99
cat "$W11TERM_TEST_DF_OUTPUT"
exit "$W11TERM_TEST_DF_STATUS"
""",
            encoding="ascii",
        )
        timeout.chmod(0o700)
        df = root / "df"
        df.write_text("#!/bin/sh\nexit 99\n", encoding="ascii")
        df.chmod(0o700)
        path = root / "df-output"
        path.write_bytes(output)
        env = os.environ.copy()
        env["PATH"] = str(root) + os.pathsep + env["PATH"]
        env["W11TERM_TEST_DF_OUTPUT"] = str(path)
        env["W11TERM_TEST_DF_STATUS"] = str(status)
        return env

    def test_capacity_coverage_retains_only_complete_rows(self):
        header = b"Size Used Avail Inodes IFree Target\n"
        root_row = b" 1000 700 300 - - /\n"
        path_row = b" 500 100 400 - - /media/New Drive\n"
        kept = [b"space\t1000\t700\t300\t/", b"space\t500\t100\t400\t/media/New Drive"]
        for status, output, rows, coverage in [
            (0, header + root_row + path_row, kept, b"complete"),
            (1, header + root_row + path_row + b"- - - - - /broken\n", kept, b"partial"),
            (124, header + root_row + path_row + b" 500 100 400 30 4 /truncated", kept, b"timed-out"),
            (137, b"", [], b"timed-out"),
            (0, header + root_row + b"18446744073709551616 1 1 12 0 /overflow\n", kept[:1], b"partial"),
            (0, header + root_row + b"1000 1000 -12 5 2 /overfull\n", kept[:1], b"partial"),
        ]:
            with self.subTest(status=status, coverage=coverage, output=output):
                with tempfile.TemporaryDirectory(prefix="w11term-df-scan-") as directory:
                    env = self.filesystem_fixture(Path(directory), output, status)
                    lines = self.probe(env=env)
                self.assert_resource_sample(lines)
                self.assertEqual([line for line in lines if line.startswith(b"space\t")], rows)
                self.assertIn(b"space-end\t" + coverage, lines)

    def test_inode_counts_share_the_capacity_probe_and_preserve_paths(self):
        output = (b"Size Used Avail Inodes IFree Target\n"
                  b" 500 100 400  99 0 /media/New Drive\n"
                  b" 1000 123 800 18446744073709551614 1234 /odd\tname\n"
                  b" 200 20 180 18446744073709551616 0 /overflow\n"
                  b" 300 100 200 - - /missing\n")
        with tempfile.TemporaryDirectory(prefix="w11term-inodes-") as directory:
            lines = self.probe(env=self.filesystem_fixture(Path(directory), output, 0))
        self.assertEqual([row for row in lines if row.startswith(b"space")], [
            b"space-inodes\t500\t100\t400\t99\t0\t/media/New Drive",
            b"space-inodes\t1000\t123\t800\t18446744073709551614\t1234\t/odd\tname",
            b"space\t200\t20\t180\t/overflow",
            b"space\t300\t100\t200\t/missing",
            b"space-end\tcomplete",
        ])

    def test_missing_mountinfo_keeps_the_base_sample(self):
        with tempfile.TemporaryDirectory(prefix="w11term-mount-scan-") as directory:
            root = Path(directory)
            env = self.filesystem_fixture(root, b"Size Used Avail Inodes IFree Target\n 1000 700 300 - - /\n", 0)
            lines = self.probe(env=env, mountinfo=root / "missing")
        self.assert_resource_sample(lines)
        self.assertIn(b"mount-end\tunavailable", lines)
        self.assertIn(b"space\t1000\t700\t300\t/", lines)

    def test_filesystem_rows_are_bounded_by_count_and_wire_bytes(self):
        def mount_row(number, path, filesystem=b"ext4"):
            return (f"{number} 1 8:1 / ".encode() + path + b" rw - " + filesystem
                    + b" /dev/root rw\n")

        def df_row(path):
            return b"1 1 1 - - " + path + b"\n"

        with tempfile.TemporaryDirectory(prefix="w11term-filesystem-scan-") as directory:
            root = Path(directory)
            table = root / "mountinfo"
            for name, paths in [
                ("rows", [b"/" + bytes((65 + i // 676, 65 + i // 26 % 26, 65 + i % 26))
                          for i in range(2, 2060)]),
                ("bytes", [b"/" + b"x" * 900 + str(i).encode() for i in range(2, 400)]),
                ("oversize", [b"/" + b"x" * (256 * 1024 + 8)]),
            ]:
                with self.subTest(limit=name):
                    filesystem = b"ufs" if name == "rows" else b"ext4"
                    table.write_bytes(mount_row(1, b"/") + b"".join(
                        mount_row(i, path, filesystem) for i, path in enumerate(paths, 2)
                    ))
                    env = self.filesystem_fixture(
                        root, b"Size Used Avail Inodes IFree Target\n" + df_row(b"/") + b"".join(map(df_row, paths)), 0,
                    )
                    lines = self.probe(env=env, mountinfo=table)
                    self.assert_resource_sample(lines)
                    for kind, root_row in [(b"mount", b"mount\t1\t/\text4\t8:1"), (b"space", b"space\t1\t1\t1\t/")]:
                        marker = kind + b"-end\tpartial"
                        self.assertIn(marker, lines)
                        rows = [line for line in lines if line.startswith(kind + b"\t")]
                        self.assertEqual(rows[0], root_row)
                        self.assertLessEqual(sum(len(line) + 1 for line in [*rows, marker]), 48 * 1024)
                        kept = set(paths)
                        for row in rows[1:]:
                            path = row.split(b"\t", 4)[2 if kind == b"mount" else 4]
                            self.assertIn(path, kept)
                        if name == "rows":
                            self.assertEqual(len(rows), 2048)
                        elif name == "bytes":
                            self.assertGreater(len(rows), 1)
                            self.assertLess(len(rows), len(paths))
                        else:
                            self.assertEqual(rows, [root_row])

    def test_scan_frames_discard_only_the_unterminated_tail(self):
        subprocess.run(
            ["/bin/sh", ROOT / "tests/health-scan-frames.sh"],
            check=True,
            timeout=5,
        )

    def test_executable_reveal_rejects_a_replacement_under_the_same_name(self):
        probe = (SSH / "health-process-identity.sh").read_bytes() + (
            SSH / "health-process-executable.sh"
        ).read_bytes()
        with tempfile.TemporaryDirectory(prefix="w11term-executable-") as directory:
            folder = Path(directory).resolve() / "worker's binaries"
            folder.mkdir()
            executable = folder / "sleep"
            shutil.copy("/bin/sleep", executable)
            with subprocess.Popen([executable, "30"]) as worker:
                try:
                    stat = Path(f"/proc/{worker.pid}/stat").read_bytes()
                    started = int(stat.rsplit(b") ", 1)[1].split()[19])

                    def inspect(tick):
                        return subprocess.run(
                            ["/bin/sh", "-c", probe, "w11term-health-process-executable",
                             str(worker.pid), str(tick)],
                            capture_output=True, timeout=7,
                        )

                    result = inspect(started)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout, os.fsencode(executable))
                    stale = inspect(started + 1)
                    self.assertEqual(stale.returncode, 82)
                    self.assertEqual(stale.stdout, b"")

                    # Simulate a deployment while the original inode is in use.
                    replacement = Path(directory) / "replacement"
                    shutil.copy("/bin/sleep", replacement)
                    replacement.replace(executable)
                    # Even the path now printed by readlink can be occupied.
                    Path(str(executable) + " (deleted)").touch()
                    result = inspect(started)
                    self.assertIsNone(worker.poll())
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(b"removed, replaced", result.stderr)
                    self.assertEqual(result.stdout, b"")
                finally:
                    worker.terminate()

    def test_process_probe_retains_resources_after_a_partial_row(self):
        real_timeout = shutil.which("timeout")
        if real_timeout is None:
            self.skipTest("Health process scans require timeout")
        with tempfile.TemporaryDirectory(prefix="w11term-process-scan-") as directory:
            timeout = Path(directory) / "timeout"
            timeout.write_text(
                """#!/bin/sh
case "$4:$6" in
    awk:scope=process)
        cat >/dev/null
        printf 'process-linked\\t42\\t1\\t100\\t5\\t2\\t8\\tworker\\t0\\n'
        printf 'process-linked\\t43\\t1'
        exit 124
        ;;
    awk:scope=process-io)
        cat >/dev/null
        printf 'process-io-linked\\t42\\t1\\t100\\t5\\t2\\t8\\tworker\\t1000\\t2000\\t0\\n'
        printf 'process-io-linked\\t43\\t1'
        exit 124
        ;;
esac
exec "$W11TERM_TEST_REAL_TIMEOUT" "$@"
""",
                encoding="ascii",
            )
            timeout.chmod(0o700)
            env = os.environ.copy()
            env["PATH"] = directory + os.pathsep + env["PATH"]
            env["W11TERM_TEST_REAL_TIMEOUT"] = real_timeout
            for scope, units, row in [
                (
                    "processes",
                    b"process-units\t",
                    b"process-linked\t42\t1\t100\t5\t2\t8\tworker\t0",
                ),
                (
                    "processes-io",
                    b"process-io-units\t",
                    b"process-io-linked\t42\t1\t100\t5\t2\t8\tworker\t1000\t2000\t0",
                ),
            ]:
                with self.subTest(scope=scope):
                    lines = self.probe(scope, env=env)
                    self.assertEqual(lines[0], b"w11term-health-v1")
                    self.assertEqual(lines[-1], b"end")
                    self.assertTrue(any(line.startswith(b"cpu\tcpu\t") for line in lines))
                    self.assertTrue(any(line.startswith(b"memory\tMemTotal\t") for line in lines))
                    frame = [line for line in lines if line.startswith(b"process")]
                    self.assertTrue(frame[0].startswith(units))
                    self.assertEqual(frame[1:], [row, b"process-end\tpartial"])

    def test_collects_linux_inventory_and_counters(self):
        lines = self.probe()
        self.assertEqual(lines[0], b"w11term-health-v1")
        self.assertEqual(lines[-1], b"end")
        self.assertFalse(any(line.startswith(b"process") for line in lines))

        records = {}
        for line in lines[1:-1]:
            limit = {b"space": 4, b"space-inodes": 6}.get(line.partition(b"\t")[0], -1)
            kind, *fields = line.split(b"\t", limit)
            records.setdefault(kind, []).append(fields)

        self.assertGreaterEqual(float(records[b"uptime"][0][0]), 0)
        try:
            boot_id = Path("/proc/sys/kernel/random/boot_id").read_bytes().strip()
        except OSError:
            self.assertNotIn(b"boot-id", records)
        else:
            self.assertEqual(records[b"boot-id"], [[boot_id]])
        self.assertEqual(len(list(map(float, records[b"load"][0]))), 3)
        cpus = {fields[0]: list(map(int, fields[1:])) for fields in records[b"cpu"]}
        self.assertGreater(len(cpus), 1)
        self.assertEqual(len(cpus[b"cpu"]), 8)
        memory = dict(records[b"memory"])
        self.assertGreater(int(memory[b"MemTotal"]), 0)

        expected = set()
        for line in Path("/proc/self/mountinfo").read_bytes().splitlines():
            before, after = line.split(b" - ", 1)
            fields = before.split()
            expected.add((fields[0], fields[4], after.split()[0], fields[2]))
        observed = {tuple(fields) for fields in records[b"mount"]}
        if records[b"mount-end"] == [[b"complete"]]:
            self.assertEqual(observed, expected)
        else:
            self.assertEqual(records[b"mount-end"], [[b"partial"]])
            self.assertTrue(observed <= expected)
            self.assertTrue(any(fields[1] == b"/" for fields in observed))

        expected_pressure = set()
        for resource in (b"cpu", b"memory", b"io"):
            try:
                entries = (Path("/proc/pressure") / resource.decode()).read_bytes().splitlines()
            except OSError:
                continue
            for entry in entries:
                kind = entry.partition(b" ")[0]
                if kind in (b"some", b"full"):
                    expected_pressure.add((resource, kind))
        seen_pressure = set()
        for resource, line in records.get(b"pressure", []):
            kind, *fields = line.split()
            averages = dict(field.split(b"=", 1) for field in fields)
            for window in (b"avg10", b"avg60", b"avg300"):
                self.assertTrue(0.0 <= float(averages[window]) <= 100.0)
            seen_pressure.add((resource, kind))
        self.assertEqual(seen_pressure, expected_pressure)

        for size, used, available, path in records.get(b"space", []):
            self.assertTrue(path.startswith(b"/"))
            self.assertGreaterEqual(min(map(int, (size, used, available))), 0)
        for size, used, available, total, free, path in records.get(b"space-inodes", []):
            self.assertTrue(path.startswith(b"/"))
            self.assertGreaterEqual(min(map(int, (size, used, available, total, free))), 0)

    def test_vmstat_counters_are_optional_and_preserve_integer_precision(self):
        with tempfile.TemporaryDirectory(prefix="w11term-vmstat-") as directory:
            fixture = Path(directory) / "vmstat"
            probe = with_health_scan_frames("health-probe.sh").replace(
                b"/proc/vmstat", os.fsencode(fixture)
            )
            for contents, expected in [
                (None, []),
                (b"pgfault 12\noom_kill_invalid 123\npswpin 7.5\n", []),
                (
                    b"pswpout 0\noom_kill 18446744073709551615\n"
                    b"pgmajfault 9223372036854775810\npswpin 12\npswpin 27\n",
                    [
                        b"memory-activity\tpswpout\t0",
                        b"oom-kill\t18446744073709551615",
                        b"memory-activity\tpgmajfault\t9223372036854775810",
                        b"memory-activity\tpswpin\t12",
                    ],
                ),
            ]:
                if contents is not None:
                    fixture.write_bytes(contents)
                lines = subprocess.run(
                    ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
                ).stdout.splitlines()
                self.assertEqual(lines[-1], b"end")
                self.assertEqual(
                    [line for line in lines if line.startswith((b"oom-kill\t", b"memory-activity\t"))],
                    expected,
                )

    def test_pressure_files_are_optional(self):
        with tempfile.TemporaryDirectory(prefix="w11term-pressure-") as directory:
            cpu = b"some avg10=12.34 avg60=5.60 avg300=1.23 total=123456"
            (Path(directory) / "cpu").write_bytes(cpu + b"\n")
            probe = with_health_scan_frames("health-probe.sh").replace(
                b"/proc/pressure/", os.fsencode(directory) + b"/"
            )
            lines = subprocess.run(
                ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
            ).stdout.splitlines()
            self.assertEqual(lines[-1], b"end")
            self.assertEqual(
                [line for line in lines if line.startswith(b"pressure\t")],
                [b"pressure\tcpu\t" + cpu],
            )

    def test_network_rows_use_the_receive_and_transmit_byte_error_and_drop_fields(self):
        with tempfile.TemporaryDirectory(prefix="w11term-network-") as directory:
            device = Path(directory) / "net-dev"
            device.write_bytes(
                b"Inter-| Receive | Transmit\n face |bytes ...\n"
                b"  lo: 18446744073709551615 7 8 9 10 11 12 13 2048 3 4 5 6 7 8 9\n"
            )
            probe = with_health_scan_frames("health-probe.sh").replace(
                b"/proc/net/dev", os.fsencode(device)
            )
            lines = subprocess.run(
                ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
            ).stdout.splitlines()
        index = Path("/sys/class/net/lo/ifindex").read_bytes().strip()
        self.assertIn(
            b"network\tlo\t" + index + b"\t18446744073709551615\t2048\t8\t9\t4\t5", lines
        )
        uptime = next(line.split(b"\t")[1] for line in lines if line.startswith(b"uptime\t"))
        self.assertIn(b"network-end\t" + uptime + b"\tcomplete", lines)

        missing = subprocess.run(
            ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
        ).stdout.splitlines()
        self.assertEqual(missing[-1], b"end")
        self.assertFalse(any(line.startswith(b"network") for line in missing))

    def test_disk_io_reads_sector_busy_and_queue_fields_with_device_identity(self):
        with tempfile.TemporaryDirectory(prefix="w11term-block-io-") as directory:
            root = Path(directory)
            stats = root / "diskstats"
            stats.write_bytes(
                b" 259 0 nvme0n1 10 21 123 1 44 7 456 43 3 789 99\n"
                b" 259 1 nvme0n1p1 1 2 30 4 5 6 70 8 9 110 11\n"
            )
            device = root / "device"
            partition = device / "partition"
            partition.mkdir(parents=True)
            (device / "diskseq").write_bytes(b"71\n")
            dev_block = root / "dev-block"
            dev_block.mkdir()
            (dev_block / "259:0").symlink_to(device, target_is_directory=True)
            (dev_block / "259:1").symlink_to(partition, target_is_directory=True)
            probe = with_health_scan_frames("health-probe.sh").replace(
                b"/proc/diskstats", os.fsencode(stats)
            ).replace(b"/sys/dev/block/", os.fsencode(dev_block) + b"/")
            lines = subprocess.run(
                ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
            ).stdout.splitlines()
            stats.write_bytes(b" 259 0 nvme0n1 10 21 123 1 44 7 456 43 3 789 invalid\n")
            partial = subprocess.run(
                ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
            ).stdout.splitlines()
            stats.unlink()
            missing = subprocess.run(
                ["/bin/sh"], input=probe, capture_output=True, check=True, timeout=7
            ).stdout.splitlines()
        self.assertIn(b"block-io\t259\t0\tnvme0n1\t71\t123\t456\t789\t3\t10\t1\t44\t43\t99", lines)
        self.assertIn(b"block-io\t259\t1\tnvme0n1p1\t71\t30\t70\t110\t9\t1\t4\t5\t8\t11", lines)
        uptime = next(line.split(b"\t")[1] for line in lines if line.startswith(b"uptime\t"))
        self.assertIn(b"block-io-end\t" + uptime + b"\tcomplete", lines)
        self.assertIn(b"block-io\t259\t0\tnvme0n1\t71\t123\t456\t789\t3", partial)
        self.assertTrue(any(line.startswith(b"block-io-end\t") and line.endswith(b"\tpartial") for line in partial))
        self.assertEqual(missing[-1], b"end")
        self.assertFalse(any(line.startswith(b"block-io") for line in missing))

    def test_process_io_measures_a_live_write_between_samples(self):
        ssh = ROOT / "src/ssh"
        probe = (ssh / "health-process-identity.sh").read_bytes() + (ssh / "health-process-io.sh").read_bytes()
        writer = """
import os, sys
print('ready', flush=True)
sys.stdin.buffer.readline()
with open(sys.argv[1], 'wb', buffering=0) as output:
    output.write(bytes(65536))
    os.fsync(output.fileno())
print('written', flush=True)
sys.stdin.buffer.read()
"""
        def counters(pipe):
            result = {}
            for line in pipe:
                if line == b"sample-end\n":
                    return result
                key, value = line.strip().split(b"\t")
                result[key] = value
            self.fail("Missing process I/O sample end")

        def storage_counters(pid):
            rows = self.probe("processes-io")
            self.assertTrue(any(row.startswith(b"process-io-units\t") for row in rows))
            prefix = f"process-io-linked\t{pid}\t".encode()
            row, = (row for row in rows if row.startswith(prefix))
            fields = row.split(b"\t")
            read, write, faults = map(int, fields[8:11])
            self.assertRegex(fields[11], rb"^[A-Za-z]$")
            stat_tail = Path(f"/proc/{pid}/stat").read_bytes().rsplit(b") ", 1)[1].split()
            self.assertEqual(faults, int(stat_tail[9]))
            self.assertEqual(int(fields[12]), int(stat_tail[17]))
            storage = (read, write)
            counters = dict(line.split(b": ") for line in Path(f"/proc/{pid}/io").read_bytes().splitlines())
            self.assertEqual(storage, (int(counters[b"read_bytes"]), int(counters[b"write_bytes"])))
            return storage

        # Some runners mount /tmp on tmpfs, whose writes do not reach storage.
        with tempfile.TemporaryDirectory(dir="/var/tmp") as root, subprocess.Popen(
            [sys.executable, "-c", writer, Path(root) / "payload"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        ) as child:
            self.assertEqual(child.stdout.readline(), b"ready\n")
            process = Path(f"/proc/{child.pid}")
            started = int((process / "stat").read_bytes().rsplit(b") ", 1)[1].split()[19])
            _, storage_before = storage_counters(child.pid)
            argv = ["/bin/sh", "-s", "--", str(child.pid)]
            watch = [*argv, str(started), "watch"]

            def watched_storage():
                result = subprocess.run(watch, input=probe, capture_output=True, timeout=5, check=True)
                header, stamp, *rows, sample_end, end = result.stdout.splitlines()
                self.assertEqual((header, sample_end, end),
                    (b"w11term-health-process-io-v1", b"sample-end", b"end"))
                self.assertTrue(stamp.startswith(b"sample\twatch\t"))
                result = dict(row.split(b"\t") for row in rows)
                self.assertEqual(set(result), {b"read_bytes", b"write_bytes"})
                return int(result[b"write_bytes"])

            self.assertEqual(watched_storage(), storage_before)
            with subprocess.Popen([*argv, str(started)], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as capture:
                capture.stdin.write(probe)
                capture.stdin.close()
                self.assertEqual(capture.stdout.readline(), b"w11term-health-process-io-v1\n")
                self.assertTrue(capture.stdout.readline().startswith(b"sample\tbefore\t"))
                before = counters(capture.stdout)
                self.assertIn(b"wchar", before)
                child.stdin.write(b"write\n")
                child.stdin.flush()
                self.assertEqual(child.stdout.readline(), b"written\n")
                self.assertTrue(capture.stdout.readline().startswith(b"sample\tafter\t"))
                after = counters(capture.stdout)
                self.assertEqual(capture.stdout.read(), b"end\n")
                self.assertEqual(capture.wait(timeout=7), 0)
            self.assertGreaterEqual(int(after[b"wchar"]) - int(before[b"wchar"]), 65536)
            self.assertGreater(int(after[b"syscw"]), int(before[b"syscw"]))
            self.assertIn(b"write_bytes", after)
            _, storage_after = storage_counters(child.pid)
            self.assertGreaterEqual(storage_after - storage_before, 65536)
            self.assertEqual(watched_storage(), storage_after)
            changed = subprocess.run([*argv, str(started + 1), "watch"], input=probe, capture_output=True, timeout=7)
            self.assertNotEqual(changed.returncode, 0)
            self.assertIn(b"different process", changed.stderr)

    def test_process_threads_samples_live_cpu_and_marks_a_limited_scan(self):
        ssh = ROOT / "src/ssh"
        probe = (ssh / "health-process-identity.sh").read_bytes() + with_health_scan_frames(
            "health-process-threads.sh"
        )
        workers = r"""
import ctypes, sys, threading
ids = {}
ready = threading.Barrier(3)
def worker(key, name):
    ctypes.CDLL(None).prctl(15, ctypes.c_char_p(name), 0, 0, 0)
    ids[key] = threading.get_native_id()
    ready.wait()
    if key == "busy":
        while True: pass
    else:
        threading.Event().wait()
threading.Thread(target=worker, args=("busy", b"busy)\nworker"), daemon=True).start()
threading.Thread(target=worker, args=("idle", b"idle-worker"), daemon=True).start()
ready.wait()
print(ids["busy"], ids["idle"], flush=True)
sys.stdin.buffer.read()
"""
        with subprocess.Popen(
            [sys.executable, "-c", workers], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        ) as child:
            busy, idle = child.stdout.readline().split()
            started = int(Path(f"/proc/{child.pid}/stat").read_bytes().rsplit(b") ", 1)[1].split()[19])
            args = ["/bin/sh", "-s", "--", str(child.pid)]
            response = subprocess.run([*args, str(started), "256"], input=probe, capture_output=True, check=True, timeout=9)
            self.assertTrue(response.stdout.startswith(b"w11term-health-process-threads-v1\t"))
            self.assertTrue(response.stdout.endswith(b"end\n"))
            self.assertEqual(response.stdout.count(b"coverage\tcomplete\n"), 2)
            samples = {}
            for line in response.stdout.splitlines():
                fields = line.split(b"\t")
                if fields[0] == b"sample":
                    sample = samples[fields[1]] = {}
                elif fields[0] == b"thread":
                    _, tid, _, user, system, _, _, name = fields
                    sample[tid] = int(user) + int(system), name
            before, after = samples[b"before"], samples[b"after"]
            prefix = f"process-linked\t{child.pid}\t".encode()
            row = next(row for row in self.probe("processes") if row.startswith(prefix))
            self.assertEqual(int(row.split(b"\t")[10]), len(after))
            self.assertEqual(after[busy][1], b"busy)?worker")
            self.assertGreater(after[busy][0] - before[busy][0], after[idle][0] - before[idle][0])
            limited = subprocess.run([*args, str(started), "1"], input=probe, capture_output=True, check=True, timeout=9)
            self.assertEqual(limited.stdout.count(b"coverage\tpartial\n"), 2)
            self.assertEqual(limited.stdout.count(b"thread\t"), 2)
            changed = subprocess.run([*args, str(started + 1), "256"], input=probe, capture_output=True, timeout=9)
            self.assertNotEqual(changed.returncode, 0)
            self.assertIn(b"different process", changed.stderr)

    def test_process_memory_reads_resident_and_available_proportional_counters(self):
        ssh = ROOT / "src/ssh"
        probe = b"".join((ssh / script).read_bytes() for script in (
            "health-process-identity.sh", "health-process-cgroup.sh", "health-process-memory.sh",
        ))
        allocate = (
            "import sys\n"
            "payload = bytearray(8 * 1024 * 1024)\n"
            "for page in range(0, len(payload), 4096): payload[page] = 1\n"
            "print('ready', flush=True)\n"
            "sys.stdin.buffer.read()\n"
        )
        with subprocess.Popen(
            [sys.executable, "-c", allocate], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        ) as child:
            self.assertEqual(child.stdout.readline(), b"ready\n")
            process = Path(f"/proc/{child.pid}")
            started = int((process / "stat").read_bytes().rsplit(b") ", 1)[1].split()[19])
            args = ["/bin/sh", "-s", "--", str(child.pid)]
            result = subprocess.run([*args, str(started)], input=probe, capture_output=True, check=True, timeout=7)
            lines = result.stdout.splitlines()
            self.assertEqual((lines[0], lines[-1]), (b"w11term-health-process-memory-v1", b"end"))
            counters = dict(line.split(b"\t") for line in lines[1:-1] if line)
            self.assertGreaterEqual(int(counters[b"VmRSS"]), 8192)
            self.assertGreater(int(counters[b"RssAnon"]), 0)
            if b"cgroup.path" in counters:
                memberships = (process / "cgroup").read_bytes().splitlines()
                group, = (line[3:] for line in memberships if line.startswith(b"0::/"))
                self.assertEqual(base64.b64decode(counters[b"cgroup.path"]), group)
            try:
                rollup = (process / "smaps_rollup").read_bytes()
            except OSError:
                rollup = b""
            if b"\nPss:" in rollup and shutil.which("timeout"):
                self.assertGreaterEqual(int(counters[b"Pss"]), 8192)
            changed = subprocess.run([*args, str(started + 1)], input=probe, capture_output=True, timeout=7)
            self.assertNotEqual(changed.returncode, 0)
            self.assertIn(b"different process", changed.stderr)
            self.assertEqual(changed.stdout, b"")

    def test_process_memory_maps_the_exact_cgroup_and_keeps_local_events_separate(self):
        ssh = ROOT / "src/ssh"
        identity = (ssh / "health-process-identity.sh").read_bytes().replace(
            b"process=/proc/$pid", b'process="$PWD/proc/$pid"'
        )
        # Keep the probe's mount mapping, but point its absolute result at the fixture.
        cgroup = (ssh / "health-process-cgroup.sh").read_bytes().replace(
            b"/proc/self/mountinfo", b"./proc/self/mountinfo"
        ).replace(b'cd -P "${marked_path%.}"', b'cd -P ".${marked_path%.}"')
        probe = identity + cgroup + b"""
stat() {
    if [ "$FIXTURE_GROUP_MOVED" = yes ]; then
        printf '%s\\n' '0::/unit/moved' > "$process/cgroup"
    fi
    printf '%s\\n' "$FIXTURE_FILESYSTEM"
}
cgroup_mount_id() {
    case "$PWD" in
        */broad|*/broad/*) printf '%s\\n' "$FIXTURE_WIDE_MOUNT" ;;
        */worker*) printf '%s\\n' 32 ;;
        *) printf '%s\\n' "$FIXTURE_PARENT_MOUNT" ;;
    esac
}
""" + (ssh / "health-process-memory.sh").read_bytes()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            process = root / "proc/42"
            process.mkdir(parents=True)
            (root / "proc/self").mkdir()
            (process / "stat").write_bytes(b"42 (worker) S " + b"0 " * 18 + b"123\n")
            (process / "status").write_bytes(b"VmRSS:\t4096 kB\n")
            name = r"worker \group"
            # Backslash isn't a literal filename character in NTFS. This test runs on Linux.
            mount = r"slice mount\branch"
            leaf = root / mount / name
            leaf.mkdir(parents=True)
            (root / "proc/self/mountinfo").write_bytes(
                b"31 1 0:25 / /broad rw - cgroup2 cgroup rw\n"
                b"32 1 0:25 /unit /slice\\040mount\\134branch rw - cgroup2 cgroup rw\n"
                b"33 1 0:25 /uni /wrong rw - cgroup2 cgroup rw\n"
                b"34 1 0:33 /unit/worker\\040\\134group /overlaid rw - ext4 disk rw\n"
            )
            for filename, content in {
                "memory.current": "1048576\n",
                "memory.high": "max\n",
                "memory.max": "4194304\n",
                "memory.swap.current": "0\n",
                "memory.events.local": "high 4\nmax 0\noom 2\noom_kill 0\nfuture_field 42\n",
                "memory.events": "oom_kill 99\n",
                "memory.stat": (
                    "pgmajfault 0\nfile 4194304\nanon 7340032\nshmem 2097152\npgsteal 17\n"
                    "anon 123\nfuture_value 42\nfile_dirty malformed\n"
                ),
                "memory.pressure": (
                    "some avg10=3.00 avg60=2.50 avg300=1.00 total=5000\n"
                    "full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
                ),
            }.items():
                (leaf / filename).write_bytes(content.encode("ascii"))
            (leaf.parent / "memory.max").write_bytes(b"3145728\n")
            (leaf.parent / "memory.current").write_bytes(b"2097152\n")
            (leaf.parent / "memory.pressure").write_bytes(b"some avg10=99.00 avg60=0 avg300=0 total=99\n")
            (leaf.parent / "memory.stat").write_bytes(b"anon 999\n")
            (root / "memory.max").write_bytes(b"1\n")

            def sample(
                group, pids=b"42\n", filesystem="63677270", moved=False, started="123",
                parent_mount="32", wide_mount="31",
            ):
                (process / "cgroup").write_bytes(b"0::" + group + b"\n")
                (leaf / "cgroup.procs").write_bytes(pids)
                return subprocess.run(
                    ["/bin/sh", "-s", "--", "42", started],
                    input=probe, cwd=root, capture_output=True, timeout=7,
                    env=dict(
                        os.environ, FIXTURE_FILESYSTEM=filesystem, FIXTURE_PARENT_MOUNT=parent_mount,
                        FIXTURE_WIDE_MOUNT=wide_mount,
                        FIXTURE_GROUP_MOVED="yes" if moved else "no",
                    ),
                )

            group = f"/unit/{name}".encode("ascii")
            success = sample(group)
            self.assertEqual(success.returncode, 0, success.stderr)
            values = dict(line.split(b"\t") for line in success.stdout.splitlines()[1:-1] if line)
            self.assertEqual(values, {
                b"VmRSS": b"4096",
                b"cgroup.path": base64.b64encode(group),
                b"cgroup.memory.current": b"1048576", b"cgroup.memory.high": b"max",
                b"cgroup.memory.max": b"4194304", b"cgroup.memory.swap.current": b"0",
                b"cgroup.event.high": b"4", b"cgroup.event.max": b"0",
                b"cgroup.event.oom": b"2", b"cgroup.event.oom_kill": b"0",
                b"cgroup.pressure.some": b"avg10=3.00 avg60=2.50 avg300=1.00 total=5000",
                b"cgroup.pressure.full": b"avg10=0.00 avg60=0.00 avg300=0.00 total=0",
                b"cgroup.stat.pgmajfault": b"0", b"cgroup.stat.file": b"4194304",
                b"cgroup.stat.anon": b"7340032", b"cgroup.stat.shmem": b"2097152",
                b"cgroup.stat.pgsteal": b"17", b"cgroup.stat.future_value": b"42",
                b"cgroup.parent": b"1", b"cgroup.parent.memory.current": b"2097152",
                b"cgroup.parent.memory.max": b"3145728", b"cgroup.parents": b"mount-root",
            })
            stopped = sample(group, parent_mount="77")
            self.assertEqual(stopped.returncode, 0, stopped.stderr)
            self.assertIn(b"cgroup.memory.current\t1048576", stopped.stdout.splitlines())
            self.assertIn(b"cgroup.parents\tpartial", stopped.stdout.splitlines())
            self.assertNotIn(b"cgroup.parent\t1", stopped.stdout.splitlines())
            shutil.copytree(leaf.parent, root / "broad/unit")
            (root / "broad/memory.max").write_bytes(b"5242880\n")
            wide = sample(group)
            self.assertEqual(wide.returncode, 0, wide.stderr)
            self.assertEqual(
                [line for line in wide.stdout.splitlines() if line.startswith(b"cgroup.parent")],
                [
                    b"cgroup.parent\t1", b"cgroup.parent.memory.current\t2097152",
                    b"cgroup.parent.memory.max\t3145728", b"cgroup.parent\t2",
                    b"cgroup.parent.memory.max\t5242880", b"cgroup.parents\tmount-root",
                ],
            )
            overlaid = sample(group, wide_mount="88")
            self.assertEqual(overlaid.returncode, 0, overlaid.stderr)
            self.assertIn(b"cgroup.parent\t1", overlaid.stdout.splitlines())
            self.assertNotIn(b"cgroup.parent\t2", overlaid.stdout.splitlines())
            shutil.rmtree(root / "broad")
            for rejected in [
                sample(b"/../unit/" + name.encode("ascii")), sample(group, pids=b"420\n"),
                sample(group, filesystem="ef53"), sample(group, moved=True),
            ]:
                self.assertEqual(rejected.returncode, 0, rejected.stderr)
                records = [line for line in rejected.stdout.splitlines()[1:-1] if line]
                self.assertEqual(records, [b"VmRSS\t4096"])
            reused = sample(group, started="124")
            self.assertNotEqual(reused.returncode, 0)
            self.assertEqual(reused.stdout, b"")

    def test_cgroup_mount_reader_uses_the_pinned_directory_descriptor(self):
        script = (ROOT / "src/ssh/health-process-cgroup.sh").read_bytes()
        descriptor = os.open(ROOT, os.O_RDONLY | os.O_DIRECTORY)
        try:
            info = Path(f"/proc/self/fdinfo/{descriptor}").read_bytes().splitlines()
            expected, = (line.split()[1] for line in info if line.startswith(b"mnt_id:"))
            result = subprocess.run(
                ["/bin/sh", "-s"], input=script + b"\ncgroup_mount_id\n", cwd=ROOT,
                capture_output=True, timeout=5, check=True,
            )
            self.assertEqual(result.stdout.strip(), expected)
        finally:
            os.close(descriptor)

    def test_process_state_identifies_an_exited_child_before_reaping(self):
        child = os.fork()
        if child == 0:
            os._exit(0)
        try:
            os.waitid(os.P_PID, child, os.WEXITED | os.WNOWAIT)
            lines = self.probe("processes")
            prefix = f"process-linked\t{child}\t".encode()
            entry = next(line.split(b"\t") for line in lines if line.startswith(prefix))
            self.assertEqual(int(entry[2]), os.getpid())
            self.assertEqual(entry[9], b"Z")
        finally:
            os.waitpid(child, 0)

    def test_process_rows_preserve_identity_and_sanitize_the_linux_comm_field(self):
        comm_path = Path("/proc/self/comm")
        original = comm_path.read_bytes().removesuffix(b"\n")
        before = Path("/proc/self/stat").read_bytes().rsplit(b") ", 1)[1].split()
        try:
            comm_path.write_bytes(b"wk) x\tend\nz")
            lines = self.probe("processes")
            own = Path("/proc/self/stat").read_bytes().rsplit(b") ", 1)[1].split()
        finally:
            comm_path.write_bytes(original)
        units = next(line.split(b"\t") for line in lines if line.startswith(b"process-units\t"))
        self.assertEqual(int(units[2]), os.sysconf("SC_CLK_TCK"))
        self.assertEqual(int(units[3]), os.sysconf("SC_PAGE_SIZE"))
        pid = str(os.getpid()).encode()
        entry = next(
            line.split(b"\t")
            for line in lines
            if line.startswith(b"process-linked\t" + pid + b"\t")
        )
        self.assertEqual(entry[2], own[1])
        self.assertEqual(entry[3], own[19])
        self.assertEqual(entry[7], b"wk) x?end?z")
        self.assertLessEqual(int(before[9]), int(entry[8]))
        self.assertLessEqual(int(entry[8]), int(own[9]))
        self.assertRegex(entry[9], rb"^[A-Za-z]$")
        self.assertEqual(int(entry[10]), int(own[17]))
        self.assertIn(b"process-end\tcomplete", lines)

    def test_process_identity_uses_inherited_tools_and_reports_missing_cat(self):
        real_cat = shutil.which("cat")
        if real_cat is None:
            self.skipTest("The Linux runner needs cat to read the process fixture")
        identity = (SSH / "health-process-identity.sh").read_bytes()
        comm = Path("/proc/self/comm")
        original_comm = comm.read_bytes().removesuffix(b"\n")
        pid = str(os.getpid())
        with tempfile.TemporaryDirectory(prefix="w11term-process-path-") as directory:
            root = Path(directory)
            conventional = root / "conventional"
            alternate = root / "alternate"
            conventional.mkdir()
            alternate.mkdir()
            cat = alternate / "cat"
            cat.write_text(
                '#!/bin/sh\nprintf "%s\\n" "$1" > "$W11TERM_TEST_CAT_TRACE"\n'
                'exec "$W11TERM_TEST_REAL_CAT" "$@"\n',
                encoding="ascii",
            )
            cat.chmod(0o700)
            trace = root / "cat.trace"
            probe = identity.replace(
                b"/usr/sbin:/usr/bin:/sbin:/bin", os.fsencode(conventional)
            ) + b'\ncheck_process\nprintf "%s\\n" "$process_start"\n'
            env = os.environ | {
                "PATH": str(alternate),
                "W11TERM_TEST_CAT_TRACE": str(trace),
                "W11TERM_TEST_REAL_CAT": os.path.abspath(real_cat),
            }

            def check(started, probe=probe, env=env):
                return subprocess.run(
                    ["/bin/sh", "-s", "--", pid, str(started)],
                    input=probe, env=env, cwd=root, capture_output=True, timeout=5,
                )

            try:
                # An embedded newline and closing parenthesis must survive the stat read.
                comm.write_bytes(b"wk) x\nworker")
                ticks = int(Path("/proc/self/stat").read_bytes().rsplit(b") ", 1)[1].split()[19])
                current = check(ticks)
                reused = check(ticks + 1)
            finally:
                comm.write_bytes(original_comm)
            self.assertEqual(current.returncode, 0, current.stderr)
            self.assertEqual(current.stdout.strip(), str(ticks).encode())
            self.assertEqual(trace.read_text(encoding="ascii").strip(), f"/proc/{pid}/stat")
            self.assertEqual(reused.returncode, 82)
            self.assertIn(b"different process", reused.stderr)

            ordinary_cat = conventional / "cat"
            ordinary_cat.symlink_to(os.path.abspath(real_cat))
            trace.unlink()
            self.assertEqual(check(ticks).returncode, 0)
            self.assertFalse(trace.exists())
            ordinary_cat.unlink()

            missing_process = probe.replace(b"process=/proc/$pid", b"process=./missing/$pid")
            gone = check(ticks, probe=missing_process)
            self.assertEqual(gone.returncode, 81)
            self.assertIn(b"no longer visible", gone.stderr)

            # An explicitly empty inherited path must not add a current-directory entry.
            cat.rename(root / "cat")
            missing_tool = check(ticks, env=env | {"PATH": ""})
            self.assertEqual(missing_tool.returncode, 1)
            self.assertIn(b"needs cat", missing_tool.stderr)
            self.assertNotIn(b"no longer visible", missing_tool.stderr)

    def test_handle_probe_reads_the_kernel_boot_id_and_accepts_an_unavailable_id(self):
        ssh = ROOT / "src/ssh"
        probe = (ssh / "health-process-identity.sh").read_bytes() + (ssh / "health-process-handles.sh").read_bytes()
        boot_file = Path("/proc/sys/kernel/random/boot_id")
        start = Path("/proc/self/stat").read_bytes().rsplit(b") ", 1)[1].split()[19]
        args = ["/bin/sh", "-s", "--", str(os.getpid()), start.decode("ascii"), "256", "65536"]
        with tempfile.NamedTemporaryFile(prefix="w11term-handle-") as handle:
            number = str(handle.fileno()).encode()
            for script, expected_id in [
                (probe, boot_file.read_bytes().strip()),
                (probe.replace(os.fsencode(boot_file), os.fsencode(handle.name + ".missing")), b""),
            ]:
                result = subprocess.run(args, input=script, capture_output=True, check=True, timeout=7)
                fields = result.stdout.split(b"\0")
                self.assertEqual(fields[:2], [b"w11term-health-process-handles-v5", expected_id])
                end = fields.index(b"end", 6)
                targets = dict(zip(fields[6:end:3], fields[7:end:3]))
                self.assertEqual(targets[number], os.fsencode(handle.name))

    def test_handle_probe_counts_past_the_detail_cap_and_marks_a_bounded_scan(self):
        ssh = ROOT / "src/ssh"
        probe = (ssh / "health-process-identity.sh").read_bytes() + (ssh / "health-process-handles.sh").read_bytes()
        limits = [b"unlimited" if n == resource.RLIM_INFINITY else str(n).encode()
                  for n in resource.getrlimit(resource.RLIMIT_NOFILE)]
        with ExitStack() as descriptors:
            fds = [descriptors.enter_context(open("/dev/null", "rb")).fileno() for _ in range(300)]
            # Keep the sampled process idle while the probe's own pipes are opened and closed.
            with subprocess.Popen(
                [sys.executable, "-c", "import sys; print('ready', flush=True); sys.stdin.read()"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, pass_fds=fds,
            ) as child:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                process = Path(f"/proc/{child.pid}")
                start = (process / "stat").read_bytes().rsplit(b") ", 1)[1].split()[19]
                args = ["/bin/sh", "-s", "--", str(child.pid), start.decode("ascii"), "256"]
                full = subprocess.run([*args, "65536"], input=probe, capture_output=True, check=True, timeout=7).stdout.split(b"\0")
                self.assertEqual(int(full[2]), len(fds) + 3)
                self.assertEqual(full[3:6], [b"complete", *limits])
                end = full.index(b"end", 6)
                self.assertEqual(end, 6 + 256 * 3)
                self.assertEqual(full[end + 1], b"limited")
                count_only = subprocess.run([*args[:-1], "0", "65536"], input=probe, capture_output=True,
                                            check=True, timeout=7).stdout.split(b"\0")
                self.assertEqual(count_only, full[:6] + [b"end", b"limited", b"none", b"", b"end", b"complete", b""])
                bounded = subprocess.run([*args, "3"], input=probe, capture_output=True, check=True, timeout=7).stdout.split(b"\0")
                self.assertEqual(bounded[2:4], [b"4", b"partial"])
                self.assertEqual(bounded.index(b"end", 6), 6 + 4 * 3)

    def disk_probe(self, path, mount_id=None, device=None, *, files=False, inodes=False,
                   extended=False, env=None):
        if mount_id is None:
            mount_id = subprocess.check_output(
                ["findmnt", "--noheadings", "--raw", "--output", "ID", "--target", path],
                text=True,
            ).strip()
        encoded = "".join(f"\\0{byte:03o}" for byte in os.fsencode(path))
        args = ["/bin/bash", ROOT / "src/ssh/health-disk-probe.sh", mount_id, encoded]
        if files or inodes or extended:
            args.extend([device or "", "files" if files else "inodes" if inodes else "space"])
            if extended:
                args.append("extended")
        elif device is not None:
            args.append(device)
        return subprocess.run(
            args,
            env=env,
            capture_output=True,
            timeout=8,
        )

    def test_disk_timeout_keeps_completed_rows_and_only_extends_directory_retries(self):
        real_timeout = shutil.which("timeout")
        if real_timeout is None:
            self.skipTest("Health disk scans require timeout")
        with tempfile.TemporaryDirectory(prefix="w11term disk retry ") as root:
            directory = Path(root).resolve() / "mount"
            (directory / "done").mkdir(parents=True)
            log = Path(root) / "budgets"
            timeout = Path(root) / "timeout"
            # Simulate a timeout after a complete row, leaving the mount checks
            # and the extended scan of the small test directory intact.
            timeout.write_text(
                r"""#!/bin/bash
cmd=$4
if [[ $cmd == stdbuf ]]; then cmd=$6; fi
if [[ $cmd == du || $cmd == find ]]; then
    printf '%s %s\n' "$cmd" "$3" >> "$W11TERM_TEST_BUDGETS"
    if [[ $cmd == du && $3 == 3 ]]; then
        printf '7\t%s/done\0' "${!#}"
        exit 124
    fi
fi
exec "$W11TERM_TEST_REAL_TIMEOUT" "$@"
""",
                encoding="ascii",
            )
            timeout.chmod(0o700)
            env = os.environ.copy()
            env["W11TERM_TEST_REAL_TIMEOUT"] = real_timeout
            env["W11TERM_TEST_BUDGETS"] = str(log)
            env["PATH"] = root + os.pathsep + env["PATH"]
            for inodes, header in [(False, b"w11term-health-disk-v1"), (True, b"w11term-health-inodes-v1")]:
                with self.subTest(inodes=inodes):
                    short = self.disk_probe(directory, inodes=inodes, env=env)
                    self.assertEqual(short.returncode, 0, short.stderr)
                    self.assertEqual(short.stdout.split(b"\0"), [
                        header, b"7\t" + os.fsencode(directory / "done"), b"", b"disk-end=timeout", b"",
                    ])
                    retry = self.disk_probe(directory, inodes=inodes, extended=True, env=env)
                    self.assertEqual(retry.returncode, 0, retry.stderr)
                    rows = retry.stdout.split(b"\0")
                    self.assertEqual(rows[0], header)
                    self.assertEqual(rows[-3:], [b"", b"disk-end=complete", b""])
                    self.assertIn(b"\t" + os.fsencode(directory / "done") + b"\0", retry.stdout)
            files = self.disk_probe(directory, files=True, extended=True, env=env)
            self.assertEqual(files.returncode, 0, files.stderr)
            self.assertTrue(files.stdout.endswith(b"\0disk-end=complete\0"))
            self.assertEqual(log.read_text().splitlines(), ["du 3", "du 20", "du 3", "du 20", "find 3"])

    def test_disk_probe_keeps_raw_names_and_refuses_a_changed_mount_or_symlink(self):
        with tempfile.TemporaryDirectory(prefix="w11term disk '") as directory:
            directory = os.fsencode(Path(directory).resolve())
            child = directory + b"/logs\t2025\n\xff"
            os.mkdir(child)
            with open(child + b"/allocated", "wb") as file:
                file.write(b"x" * 131072)
            link = directory + b"/linked"
            os.symlink(child, link)

            result = self.disk_probe(directory)
            self.assertEqual(result.returncode, 0, result.stderr)
            records = result.stdout.split(b"\0")
            self.assertEqual(records[0], b"w11term-health-disk-v1")
            self.assertEqual(records[-2], b"disk-end=complete")
            usage = {path: int(size) for size, path in (
                entry.split(b"\t", 1) for entry in records[1:-2] if entry
            )}
            self.assertIn(directory, usage)
            self.assertGreaterEqual(usage[child], os.stat(child + b"/allocated").st_blocks * 512)
            self.assertNotIn(link, usage)

            mismatch = self.disk_probe(directory, "0")
            self.assertEqual(mismatch.returncode, 2)
            self.assertIn(b"selected mount changed", mismatch.stderr)
            device = subprocess.check_output(
                ["findmnt", "--noheadings", "--raw", "--output", "MAJ:MIN", "--target", directory],
                text=True,
            ).strip()
            self.assertEqual(self.disk_probe(directory, device=device).returncode, 0)
            major, minor = map(int, device.split(":"))
            mismatch_device = self.disk_probe(directory, device=f"{major}:{minor + 1}")
            self.assertEqual(mismatch_device.returncode, 2)
            self.assertIn(b"selected mount changed", mismatch_device.stderr)
            refused = self.disk_probe(link)
            self.assertEqual(refused.returncode, 2)
            self.assertIn(b"symbolic link", refused.stderr)

    def test_disk_inodes_count_nested_entries_once_and_keep_mount_guards(self):
        with tempfile.TemporaryDirectory(prefix="w11term disk '") as root:
            directory = os.fsencode(Path(root).resolve())
            logs = directory + b"/events\tnew\n\xff"
            media = directory + b"/media"
            os.mkdir(logs)
            os.mkdir(media)
            os.mkdir(logs + b"/child")
            with open(logs + b"/empty", "wb"), open(logs + b"/child/nested", "wb"):
                pass
            os.link(logs + b"/empty", logs + b"/hard-link")
            with open(media + b"/large", "wb") as f:
                f.write(b"x" * 131072)
            os.symlink(logs, directory + b"/alias")
            device = subprocess.check_output(
                ["findmnt", "--noheadings", "--raw", "--output", "MAJ:MIN", "--target", directory],
                text=True,
            ).strip()
            for scope in (None, device):
                result = self.disk_probe(directory, device=scope, inodes=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                rows = result.stdout.split(b"\0")
                self.assertEqual(rows[0], b"w11term-health-inodes-v1")
                self.assertEqual(rows[-3:], [b"", b"disk-end=complete", b""])
                counts = {path: int(n) for n, path in (r.split(b"\t", 1) for r in rows[1:-3])}
                # Each directory and the symlink have their own inode.
                self.assertEqual(counts, {logs: 4, media: 2, directory: 8})
            self.assertEqual(self.disk_probe(directory + b"/alias", inodes=True).returncode, 2)
            self.assertEqual(self.disk_probe(directory, mount_id="0", inodes=True).returncode, 2)
            major, minor = map(int, device.split(":"))
            self.assertEqual(self.disk_probe(directory, device=f"{major}:{minor + 1}", inodes=True).returncode, 2)

    def test_disk_files_preserve_names_and_only_report_immediate_regular_files(self):
        with tempfile.TemporaryDirectory(prefix="w11term files '") as root:
            directory = os.fsencode(Path(root).resolve())
            header = b"w11term-health-files-v1\0device=%d\0" % os.stat(directory).st_dev
            footer = b"\0disk-end=complete\0"
            empty = self.disk_probe(directory, files=True)
            self.assertEqual(empty.returncode, 0, empty.stderr)
            self.assertEqual(empty.stdout, header + footer)

            log = directory + b"/-daily\tlog\xff\n"
            sparse = directory + b"/.sparse file"
            with open(log, "wb") as file:
                file.write(b"x" * 131072)
            with open(sparse, "wb") as file:
                file.truncate(32 * 1024 * 1024)
            os.mkdir(directory + b"/child")
            os.link(log, directory + b"/child/hidden")
            os.symlink(log, directory + b"/linked")
            os.mkfifo(directory + b"/pipe")
            result = self.disk_probe(directory, files=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(result.stdout.startswith(header))
            self.assertTrue(result.stdout.endswith(footer))
            rows = result.stdout[len(header):-len(footer)].split(b"\0")
            expected = [b""]
            for name in log, sparse:
                info = os.stat(name)
                expected.append(b"%d\t%d\t%d\t%s" % (info.st_dev, info.st_blocks, info.st_size, name))
            self.assertCountEqual(rows, expected)

    def test_disk_files_require_the_original_mount_device_and_directory(self):
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root).resolve()
            device = subprocess.check_output(
                ["findmnt", "--noheadings", "--raw", "--output", "MAJ:MIN", "--target", directory],
                text=True,
            ).strip()
            self.assertEqual(self.disk_probe(directory, device=device, files=True).returncode, 0)
            major, minor = map(int, device.split(":"))
            for target in ({"mount_id": "0"}, {"device": f"{major}:{minor + 1}"}):
                result = self.disk_probe(directory, files=True, **target)
                self.assertEqual(result.returncode, 2)
                self.assertIn(b"selected mount changed", result.stderr)
            link = directory / "linked"
            link.symlink_to(directory)
            refused = self.disk_probe(link, files=True)
            self.assertEqual(refused.returncode, 2)
            self.assertIn(b"symbolic link", refused.stderr)
            regular = directory / "regular"
            regular.touch()
            self.assertEqual(self.disk_probe(regular, files=True).returncode, 2)

    def test_disk_files_cap_rows_and_bytes(self):
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root).resolve()
            for index in range(1028):
                (directory / str(index)).touch()
            result = self.disk_probe(directory, files=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            body = result.stdout.split(b"\0", 2)[2].rsplit(b"\0disk-end=", 1)[0]
            self.assertEqual(body.count(b"\0"), 1025)
            # Long parent paths hit the byte limit before the row limit.
            nested = directory / ("a" * 200) / ("b" * 200) / ("c" * 200)
            nested.mkdir(parents=True)
            for index in range(1028):
                (nested / str(index)).touch()
            result = self.disk_probe(nested, files=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            body = result.stdout.split(b"\0", 2)[2].rsplit(b"\0disk-end=", 1)[0]
            self.assertEqual(len(body), 524288)

    def test_disk_probe_caps_large_directory_lists(self):
        with tempfile.TemporaryDirectory() as directory:
            for index in range(1028):
                (Path(directory) / str(index)).mkdir()
            result = self.disk_probe(Path(directory).resolve())
            self.assertEqual(result.returncode, 0, result.stderr)
            records = result.stdout.split(b"\0")
            rows = [row for row in records if b"\t" in row]
            self.assertGreater(len(rows), 0)
            self.assertLessEqual(len(rows), 1025)
            root = os.fsencode(Path(directory).resolve())
            self.assertFalse(any(row.split(b"\t", 1)[1] == root for row in rows))
            inode_scan = self.disk_probe(root, inodes=True)
            self.assertEqual(inode_scan.returncode, 0, inode_scan.stderr)
            rows = [row for row in inode_scan.stdout.split(b"\0") if b"\t" in row]
            self.assertGreater(len(rows), 0)
            self.assertLessEqual(len(rows), 1025)
            self.assertFalse(any(row.split(b"\t", 1)[1] == root for row in rows))


if __name__ == "__main__":
    unittest.main()
