"""Exercise the actual health probe against a Linux runner's /proc."""

from pathlib import Path
import subprocess
import unittest


ROOT = Path(__file__).resolve().parent.parent


class HealthProbe(unittest.TestCase):
    def test_collects_linux_inventory_and_counters(self):
        completed = subprocess.run(
            ["/bin/sh", ROOT / "src/ssh/health-probe.sh"],
            capture_output=True,
            check=True,
            timeout=5,
        )
        lines = completed.stdout.splitlines()
        self.assertEqual(lines[0], b"w11term-health-v1")
        self.assertEqual(lines[-1], b"end")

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

        for size, used, available, path in records.get(b"space", []):
            self.assertTrue(path.startswith(b"/"))
            self.assertGreaterEqual(min(map(int, (size, used, available))), 0)


if __name__ == "__main__":
    unittest.main()
