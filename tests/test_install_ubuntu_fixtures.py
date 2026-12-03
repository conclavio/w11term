import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parent / "support" / "install-ubuntu-fixtures.sh"
SOURCES = """Types: deb
URIs: mirror+file:/etc/apt/apt-mirrors.txt
Suites: resolute resolute-updates resolute-security
Components: main universe
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
"""
SUDO = """#!/bin/sh
set -eu
phase=install
for arg do
    case "$arg" in
        update) phase=update ;;
        --download-only) phase=download ;;
        Dir::Etc::sourcelist=*) sources=${arg#*=} ;;
    esac
done
mirror=runner
if grep -Fq 'https://archive.ubuntu.com/ubuntu/' "$sources"; then mirror=archive; fi
printf '%s|%s|%s\n' "$mirror" "$phase" "$*" >> "$APT_LOG"
cat "$sources" > "$APT_LOG.$mirror"
case "$APT_FAILURE:$mirror:$phase" in
    fallback:runner:download|both:*:download) exit 124 ;;
    install:*:install) exit 100 ;;
esac
"""


class FixtureInstall(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.sources = self.folder / "runner Ubuntu.sources"
        self.sources.write_text(SOURCES, encoding="utf-8", newline="\n")
        sudo = self.folder / "sudo"
        sudo.write_text(SUDO, encoding="utf-8", newline="\n")
        sudo.chmod(0o755)
        self.log = self.folder / "apt.log"

    def install(self, failure="none"):
        return subprocess.run(
            ["sh", SCRIPT.as_posix(), self.sources.as_posix(), "kitty=0.45.0-*", "xvfb"],
            env={
                **os.environ,
                "PATH": str(self.folder) + os.pathsep + os.environ["PATH"],
                "APT_LOG": self.log.as_posix(),
                "APT_FAILURE": failure,
            },
            capture_output=True,
            text=True,
            timeout=20,
        )

    def calls(self):
        return [line.split("|", 2) for line in self.log.read_text().splitlines()]

    def phases(self):
        return [tuple(entry[:2]) for entry in self.calls()]

    def test_bounds_network_work_and_installs_already_fetched_packages(self):
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            self.phases(),
            [("runner", "update"), ("runner", "download"), ("runner", "install")],
        )
        update, download, install = [entry[2] for entry in self.calls()]
        self.assertTrue(update.startswith("timeout --kill-after=5s 60s apt-get "))
        self.assertIn("update --error-on=any", update)
        self.assertTrue(download.startswith("timeout --kill-after=5s 105s apt-get "))
        self.assertIn("Acquire::Retries=1", download)
        self.assertIn("Acquire::http::Timeout=15", download)
        self.assertIn("Acquire::https::Timeout=15", download)
        self.assertIn("--download-only", download)
        self.assertTrue(install.startswith("apt-get "))
        self.assertIn("--no-download", install)

    def test_switches_only_the_mirror_after_a_timed_out_download(self):
        result = self.install("fallback")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            self.phases(),
            [
                ("runner", "update"),
                ("runner", "download"),
                ("archive", "update"),
                ("archive", "download"),
                ("archive", "install"),
            ],
        )
        self.assertEqual(self.sources.read_text(), SOURCES)
        alternate = self.folder / "apt.log.archive"
        self.assertEqual(
            alternate.read_text(),
            SOURCES.replace(
                "mirror+file:/etc/apt/apt-mirrors.txt", "https://archive.ubuntu.com/ubuntu/"
            ),
        )
        for _, phase, command in self.calls():
            if phase != "update":
                self.assertTrue(command.endswith("kitty=0.45.0-* xvfb"))

    def test_failed_downloads_do_not_enter_installation(self):
        result = self.install("both")
        self.assertEqual(result.returncode, 124, result.stderr)
        self.assertEqual(
            self.phases(),
            [("runner", "update"), ("runner", "download"), ("archive", "update"), ("archive", "download")],
        )

    def test_does_not_retry_installation_errors_against_another_mirror(self):
        result = self.install("install")
        self.assertEqual(result.returncode, 100, result.stderr)
        self.assertEqual(
            self.phases(),
            [("runner", "update"), ("runner", "download"), ("runner", "install")],
        )


if __name__ == "__main__":
    unittest.main()
