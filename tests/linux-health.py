"""Exercise the actual health probe against a Linux runner's /proc."""

from pathlib import Path
import os
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent


class HealthProbe(unittest.TestCase):
    def probe(self, *args):
        return subprocess.run(
            ["/bin/sh", ROOT / "src/ssh/health-probe.sh", *args],
            capture_output=True,
            check=True,
            timeout=7,
        ).stdout.splitlines()

    def test_collects_linux_inventory_and_counters(self):
        lines = self.probe()
        self.assertEqual(lines[0], b"w11term-health-v1")
        self.assertEqual(lines[-1], b"end")
        self.assertFalse(any(line.startswith(b"process") for line in lines))

        records = {}
        for line in lines[1:-1]:
            kind, *fields = line.split(b"\t", 4) if line.startswith(b"space\t") else line.split(b"\t")
            records.setdefault(kind, []).append(fields)

        self.assertGreaterEqual(float(records[b"uptime"][0][0]), 0)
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
            expected.add((fields[0], fields[4], after.split()[0]))
        self.assertEqual({tuple(fields) for fields in records[b"mount"]}, expected)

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

    def test_pressure_files_are_optional(self):
        with tempfile.TemporaryDirectory(prefix="w11term-pressure-") as directory:
            cpu = b"some avg10=12.34 avg60=5.60 avg300=1.23 total=123456"
            (Path(directory) / "cpu").write_bytes(cpu + b"\n")
            probe = (ROOT / "src/ssh/health-probe.sh").read_bytes().replace(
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
            probe = (ROOT / "src/ssh/health-probe.sh").read_bytes().replace(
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

    def test_process_rows_preserve_identity_and_sanitize_the_linux_comm_field(self):
        comm_path = Path("/proc/self/comm")
        original = comm_path.read_bytes().removesuffix(b"\n")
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
        entry = next(line.split(b"\t") for line in lines if line.startswith(b"process\t" + pid + b"\t"))
        self.assertEqual(entry[2], own[19])
        self.assertEqual(entry[6], b"wk) x?end?z")
        self.assertIn(b"process-end\tcomplete", lines)

    def disk_probe(self, path, mount_id=None):
        if mount_id is None:
            mount_id = subprocess.check_output(
                ["findmnt", "--noheadings", "--raw", "--output", "ID", "--target", path],
                text=True,
            ).strip()
        encoded = "".join(f"\\0{byte:03o}" for byte in os.fsencode(path))
        return subprocess.run(
            ["/bin/bash", ROOT / "src/ssh/health-disk-probe.sh", mount_id, encoded],
            capture_output=True,
            timeout=8,
        )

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
            refused = self.disk_probe(link)
            self.assertEqual(refused.returncode, 2)
            self.assertIn(b"symbolic link", refused.stderr)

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


if __name__ == "__main__":
    unittest.main()
