"""Verify the Windows release ZIP against the package job's outputs."""

import argparse
import hashlib
import os
import re
import stat
from contextlib import contextmanager
from pathlib import Path


ARCHIVE = "w11term-windows-x64.zip"
MAX_ARTIFACT_ID = (1 << 53) - 1


def package_digest():
    artifact_id = os.environ.get("WINDOWS_PACKAGE_ARTIFACT_ID", "")
    # The pinned downloader interprets the ID as a JavaScript Number.
    if not re.fullmatch(r"[1-9][0-9]{0,15}", artifact_id) or int(artifact_id) > MAX_ARTIFACT_ID:
        raise ValueError(
            "Invalid WINDOWS_PACKAGE_ARTIFACT_ID: expected one decimal ID "
            f"from 1 to {MAX_ARTIFACT_ID} without leading zeros"
        )

    digest = os.environ.get("WINDOWS_PACKAGE_SHA256", "")
    if not re.fullmatch(r"[a-f0-9]{64}", digest):
        raise ValueError("Invalid WINDOWS_PACKAGE_SHA256: expected a lowercase SHA-256 digest")
    return digest


@contextmanager
def package_file(directory, name):
    path = directory / name
    regular_file_error = f"Expected a regular Windows release package file: {name}"
    try:
        if not stat.S_ISREG(path.lstat().st_mode):
            raise ValueError(regular_file_error)

        def open_leaf(filename, flags):
            flags |= getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
            return os.open(filename, flags)

        with open(path, "rb", opener=open_leaf) as handle:
            if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
                raise ValueError(regular_file_error)
            yield handle
    except OSError as error:
        raise ValueError(
            f"Could not read Windows release package file {name}: {error.strerror}"
        ) from error


def verify_package(directory, digest):
    with package_file(directory, ARCHIVE) as archive:
        actual = hashlib.file_digest(archive, "sha256").hexdigest()
    if actual != digest:
        raise ValueError("Windows release ZIP SHA-256 does not match the package job output")

    expected = f"{digest}  {ARCHIVE}\n".encode("ascii")
    with package_file(directory, f"{ARCHIVE}.sha256") as sidecar:
        if sidecar.read(len(expected) + 1) != expected:
            raise ValueError("Windows release SHA-256 sidecar does not match the package job output")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_mutually_exclusive_group(required=True)
    actions.add_argument("--outputs-only", action="store_true", help="validate outputs before download")
    actions.add_argument("--directory", type=Path, help="verify the downloaded ZIP and sidecar")
    arguments = parser.parse_args()
    try:
        digest = package_digest()
        if arguments.directory is not None:
            verify_package(arguments.directory, digest)
    except ValueError as error:
        raise SystemExit(str(error)) from None


if __name__ == "__main__":
    main()
