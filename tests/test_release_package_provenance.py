import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "verify_windows_package.py"
ARCHIVE = "w11term-windows-x64.zip"
ARTIFACT_ID = "123456789"
MAX_SAFE_ARTIFACT_ID = "9007199254740991"
ID_ENV = "WINDOWS_PACKAGE_ARTIFACT_ID"
SHA_ENV = "WINDOWS_PACKAGE_SHA256"


class ReleasePackageProvenance(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.package = Path(directory.name)
        self.archive = self.package / ARCHIVE
        self.sidecar = self.package / f"{ARCHIVE}.sha256"

    def verify(self, *arguments, artifact_id=ARTIFACT_ID, sha256="a" * 64):
        environment = os.environ.copy()
        for name, value in ((ID_ENV, artifact_id), (SHA_ENV, sha256)):
            if value is None:
                environment.pop(name, None)
            else:
                environment[name] = value
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), *map(str, arguments)],
            cwd=self.package,
            env=environment,
            capture_output=True,
            encoding="utf-8",
            timeout=10,
        )

    @staticmethod
    def checksum_line(digest):
        return f"{digest}  {ARCHIVE}\n".encode("ascii")

    def write_package(self, content):
        with ZipFile(self.archive, "w") as package:
            package.writestr("w11term.exe", content)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.sidecar.write_bytes(self.checksum_line(digest))
        return digest

    def test_valid_package_job_outputs_need_no_downloaded_files(self):
        result = self.verify("--outputs-only", artifact_id=MAX_SAFE_ARTIFACT_ID)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_canonical_package_matches_the_independent_digest(self):
        expected = self.write_package(b"built package fixture")
        result = self.verify("--directory", self.package, sha256=expected)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_different_zip_and_its_matching_sidecar_fail_the_expected_digest(self):
        expected = self.write_package(b"built package fixture")
        other = self.write_package(b"second package fixture")
        self.assertNotEqual(other, expected)

        result = self.verify("--directory", self.package, sha256=expected)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("ZIP SHA-256 does not match the package job output", result.stderr)

    def test_missing_or_malformed_artifact_ids_fail_before_download(self):
        for value in (
            None, "", "0", "-1", "41,42", "41\n42", "42.0", "4e2",
            "9007199254740992", "9007199254740993",
        ):
            with self.subTest(value=value):
                result = self.verify("--outputs-only", artifact_id=value)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(f"Invalid {ID_ENV}", result.stderr)

    def test_missing_or_malformed_build_digests_fail_before_download(self):
        for value in (None, "", "a" * 63, "a" * 65, "g" * 64, "a" * 64 + "\n"):
            with self.subTest(value=value):
                result = self.verify("--outputs-only", sha256=value)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(f"Invalid {SHA_ENV}", result.stderr)

    def test_sidecar_must_be_one_canonical_record_for_the_verified_zip(self):
        expected = self.write_package(b"built package fixture")
        canonical = self.checksum_line(expected)
        for description, contents in (
            ("wrong name", canonical.replace(ARCHIVE.encode("ascii"), b"other.zip")),
            ("wrong digest", self.checksum_line("0" * 64)),
            ("extra record", canonical + canonical),
            ("noncanonical line ending", canonical.replace(b"\n", b"\r\n")),
        ):
            with self.subTest(description=description):
                self.sidecar.write_bytes(contents)
                result = self.verify("--directory", self.package, sha256=expected)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("sidecar does not match the package job output", result.stderr)


if __name__ == "__main__":
    unittest.main()
