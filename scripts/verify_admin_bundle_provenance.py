"""Recheck the built-in Linux admin additions against upstream release evidence."""

import argparse
from dataclasses import dataclass
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import time
from urllib.error import URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, build_opener


CATALOG = Path(__file__).resolve().parents[1] / "examples" / "tool-bundles"
MAX_ASSET = 64 * 1024 * 1024
MAX_EXPANDED = 256 * 1024 * 1024
MAX_CHECKSUMS = 64 * 1024
MAX_MEMBERS = 4096
RELEASE_HOSTS = {"github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"}
CHECKSUM_LINE = re.compile(r"([0-9A-Fa-f]{64})[ \t]+\*?(.+)")


@dataclass(frozen=True)
class Build:
    tool: str
    architecture: str
    url: str
    archive_sha256: str
    member: str
    sha256: str
    repository: str
    tag: str
    checksum_url: str | None
    signer_workflow: str | None
    source_digest: str | None
    archive_only_reason: str | None

    @property
    def filename(self):
        return self.url.rsplit("/", 1)[1]


def require_match(value, pattern, description):
    if not isinstance(value, str) or not re.fullmatch(pattern, value):
        raise ValueError(f"Invalid {description}")
    return value


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate JSON field {key}")
        result[key] = value
    return result


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_fields)


def load_catalogs(manifest: Path, provenance: Path) -> list[Build]:
    tools = read_json(manifest)
    evidence = read_json(provenance)
    if set(evidence) != {"version", "tools"} or evidence["version"] != 1:
        raise ValueError("Unsupported provenance catalog version or fields")
    tool_names = [tool["name"] for tool in tools]
    if len(set(tool_names)) != len(tool_names) or set(tool_names) != set(evidence["tools"]):
        raise ValueError("The admin catalog must have exactly one provenance record per tool")

    builds = []
    component = r"[A-Za-z0-9][A-Za-z0-9._+-]*"
    for tool in tools:
        name = require_match(tool["name"], component, "tool name")
        source = evidence["tools"][name]
        if source.keys() - {
            "repository", "tag", "checksum_asset", "signer_workflow", "source_digest",
            "archive_only_reason",
        }:
            raise ValueError(f"{name} has unknown provenance fields")
        repository = require_match(
            source["repository"], r"[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9][A-Za-z0-9._-]*",
            f"{name} repository",
        )
        tag = require_match(source["tag"], component, f"{name} release tag")
        prefix = f"https://github.com/{repository}/releases/download/{tag}/"
        checksum_asset = source.get("checksum_asset")
        if checksum_asset is not None and checksum_asset != "{archive}.sha256":
            require_match(checksum_asset, component, f"{name} checksum asset")
        workflow = source.get("signer_workflow")
        source_digest = source.get("source_digest")
        if workflow is not None or source_digest is not None:
            require_match(workflow, r"\.github/workflows/[A-Za-z0-9][A-Za-z0-9._-]*\.ya?ml",
                          f"{name} signer workflow")
            require_match(source_digest, r"[a-f0-9]{40}", f"{name} source commit")
        reason = source.get("archive_only_reason")
        if checksum_asset or workflow:
            if reason is not None:
                raise ValueError(f"{name} declares release evidence and an archive-only exception")
        elif not isinstance(reason, str) or not reason.strip():
            raise ValueError(f"{name} requires release evidence or an archive-only reason")

        architectures = set()
        for build in tool["builds"]:
            architecture = require_match(build["architecture"], r"x86_64|aarch64", "architecture")
            if architecture in architectures:
                raise ValueError(f"Duplicate build {name}/{architecture}")
            architectures.add(architecture)
            download = build["download"]
            if download["format"] != "tar-gz":
                raise ValueError(f"{name} has an unsupported archive format")
            url = download["url"]
            if not url.startswith(prefix):
                raise ValueError(f"{name} download is outside its recorded release")
            filename = require_match(url[len(prefix):], component, f"{name} release asset")
            checksum_url = None
            if checksum_asset:
                asset = f"{filename}.sha256" if checksum_asset == "{archive}.sha256" else checksum_asset
                checksum_url = prefix + asset
            member = require_match(download["member"], rf"{component}(?:/{component})*", "member")
            builds.append(Build(
                name, architecture, url,
                require_match(download["archive_sha256"], r"[a-f0-9]{64}", "archive SHA-256"),
                member, require_match(build["sha256"], r"[a-f0-9]{64}", "executable SHA-256"),
                repository, tag, checksum_url, workflow, source_digest, reason,
            ))
        if not architectures:
            raise ValueError(f"{name} has no builds")
    if not builds:
        raise ValueError("No admin builds to verify")
    return builds


def checksum_from_text(text: str, filename: str) -> str:
    matches = []
    for line in text.splitlines():
        match = CHECKSUM_LINE.fullmatch(line)
        if match and match[2] == filename:
            matches.append(match[1].lower())
    if len(matches) != 1:
        raise ValueError(f"Expected exactly one upstream SHA-256 checksum for {filename}")
    return matches[0]


def copy_limited(source, destination, limit, description):
    while chunk := source.read(64 * 1024):
        limit -= len(chunk)
        if limit < 0:
            raise ValueError(f"{description} exceeds its size limit")
        destination.write(chunk)


class ReleaseRedirects(HTTPRedirectHandler):
    def redirect_request(self, request, file, code, message, headers, new_url):
        target = urlsplit(new_url)
        if target.scheme != "https" or target.netloc not in RELEASE_HOSTS:
            raise ValueError("Release download redirected outside GitHub")
        return super().redirect_request(request, file, code, message, headers, new_url)


def download(url, path, limit):
    opener = build_opener(ReleaseRedirects())
    for attempt in range(3):
        try:
            with opener.open(url, timeout=25) as response, path.open("wb") as output:
                copy_limited(response, output, limit, "Release download")
            return
        except (URLError, TimeoutError):
            if attempt == 2:
                raise
            time.sleep(attempt + 1)


def verify_payload(build: Build, archive: Path) -> None:
    if not 0 < archive.stat().st_size <= MAX_ASSET:
        raise ValueError("Release archive size is out of bounds")
    with archive.open("rb") as handle:
        if hashlib.file_digest(handle, "sha256").hexdigest() != build.archive_sha256:
            raise ValueError("Release archive SHA-256 does not match its pin")

    expected = None
    with gzip.open(archive, "rb") as compressed, tempfile.TemporaryFile() as expanded:
        copy_limited(compressed, expanded, MAX_EXPANDED, "Expanded release archive")
        expanded.seek(0)
        with tarfile.open(fileobj=expanded, mode="r:") as contents:
            for index, entry in enumerate(contents):
                if index >= MAX_MEMBERS:
                    raise ValueError("Release archive has too many members")
                if entry.name.removeprefix("./") != build.member:
                    continue
                if expected is not None:
                    raise ValueError(f"Duplicate executable archive member {build.member}")
                if entry.type not in (tarfile.REGTYPE, tarfile.AREGTYPE) or entry.issparse():
                    raise ValueError("Executable archive member must be a regular file")
                if not 0 < entry.size <= MAX_ASSET:
                    raise ValueError("Executable archive member size is out of bounds")
                with contents.extractfile(entry) as member:
                    expected = hashlib.file_digest(member, "sha256").hexdigest()
    if expected is None:
        raise ValueError(f"Release archive is missing {build.member}")
    if expected != build.sha256:
        raise ValueError("Executable SHA-256 does not match its pin")


def verify_build(build):
    with tempfile.TemporaryDirectory() as directory:
        archive = Path(directory) / build.filename
        download(build.url, archive, MAX_ASSET)
        verify_payload(build, archive)
        if build.checksum_url:
            checksums = Path(directory) / "release-checksums.txt"
            download(build.checksum_url, checksums, MAX_CHECKSUMS)
            digest = checksum_from_text(checksums.read_text(encoding="utf-8"), build.filename)
            if digest != build.archive_sha256:
                raise ValueError("Upstream archive checksum does not match its pin")
        if build.signer_workflow:
            subprocess.run([
                "gh", "attestation", "verify", str(archive),
                "--repo", build.repository,
                "--signer-workflow", f"{build.repository}/{build.signer_workflow}",
                "--source-ref", f"refs/tags/{build.tag}",
                "--source-digest", build.source_digest,
                "--predicate-type", "https://slsa.dev/provenance/v1",
            ], check=True, timeout=90)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true", help="Validate the catalog and evidence only")
    args = parser.parse_args()
    description = "Admin tool catalog"
    try:
        builds = load_catalogs(CATALOG / "admin-additions.json", CATALOG / "admin-additions-provenance.json")
        for build in builds:
            description = f"{build.tool}/{build.architecture}"
            if not args.offline:
                verify_build(build)
            if args.offline:
                evidence = "record validated"
            elif build.signer_workflow:
                evidence = "signed build verified"
            elif build.checksum_url:
                evidence = "upstream checksum matched"
            else:
                evidence = f"archive pins matched only ({build.archive_only_reason})"
            print(f"{description}: {evidence}", flush=True)
    except (ValueError, OSError, EOFError, KeyError, TypeError, tarfile.TarError,
            subprocess.SubprocessError) as error:
        raise SystemExit(f"{description}: {error}") from None


if __name__ == "__main__":
    main()
