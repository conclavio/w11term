import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import verify_admin_bundle_provenance as verifier


REPOSITORY = "fixture/example"
TAG = "v1.2.3"
RELEASE = f"https://github.com/{REPOSITORY}/releases/download/{TAG}"
PAYLOAD = b"\x7fELFsynthetic unit-test contents"
PAYLOAD_SHA = hashlib.sha256(PAYLOAD).hexdigest()
OTHER_SHA = hashlib.sha256(b"other fixture").hexdigest()


class AdminBundleProvenance(unittest.TestCase):
    def setUp(self):
        self.directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.manifest = [{"name": "example", "builds": [
            {
                "architecture": arch,
                "sha256": PAYLOAD_SHA,
                "download": {
                    "format": "tar-gz",
                    "url": f"{RELEASE}/example-{arch}.tar.gz",
                    "member": "bin/example",
                    "archive_sha256": OTHER_SHA,
                },
            }
            for arch in ("x86_64", "aarch64")
        ]}]
        self.evidence = {"repository": REPOSITORY, "tag": TAG, "checksum_asset": "SHA256SUMS"}
        self.provenance = {"version": 1, "tools": {"example": self.evidence}}

    def load(self):
        manifest = self.directory / "manifest.json"
        provenance = self.directory / "provenance.json"
        manifest.write_text(json.dumps(self.manifest), encoding="utf-8")
        provenance.write_text(json.dumps(self.provenance), encoding="utf-8")
        return verifier.load_catalogs(manifest, provenance)

    def make_archive(self, *, member="bin/example", kind=tarfile.REGTYPE, payload=PAYLOAD):
        archive = self.directory / "example-x86_64.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            info = tarfile.TarInfo(member)
            info.type = kind
            if kind == tarfile.REGTYPE:
                info.size = len(payload)
                tar.addfile(info, io.BytesIO(payload))
            else:
                info.linkname = "other"
                target = tarfile.TarInfo(info.linkname)
                target.size = len(payload)
                tar.addfile(target, io.BytesIO(payload))
                tar.addfile(info)
        build = self.manifest[0]["builds"][0]
        build["download"]["archive_sha256"] = hashlib.sha256(archive.read_bytes()).hexdigest()
        build["sha256"] = hashlib.sha256(payload).hexdigest()
        return archive

    def x86_build(self):
        return next(build for build in self.load() if build.architecture == "x86_64")

    def test_release_checksum_templates_bind_each_architecture_to_its_own_asset(self):
        builds = self.load()
        self.assertEqual({build.architecture for build in builds}, {"x86_64", "aarch64"})
        self.assertEqual({build.checksum_url for build in builds}, {f"{RELEASE}/SHA256SUMS"})

        self.evidence["checksum_asset"] = "{archive}.sha256"
        for build in self.load():
            self.assertEqual(build.checksum_url, f"{RELEASE}/example-{build.architecture}.tar.gz.sha256")

    def test_every_manifest_tool_has_exactly_one_provenance_record(self):
        for tools in ({}, {"example": self.evidence, "retired": self.evidence}):
            with self.subTest(tools=list(tools)):
                self.provenance["tools"] = tools
                with self.assertRaises(ValueError):
                    self.load()
        self.provenance["tools"] = {"example": self.evidence}
        self.manifest.append(self.manifest[0])
        with self.assertRaises(ValueError):
            self.load()

    def test_evidence_is_bound_to_manifest_repository_and_tag(self):
        for key, different in (("tag", "v2.0.0"), ("repository", "other/example")):
            with self.subTest(key=key):
                self.provenance["tools"]["example"] = {**self.evidence, key: different}
                with self.assertRaises(ValueError):
                    self.load()

    def test_archive_only_evidence_is_explicit_and_exclusive(self):
        self.evidence.pop("checksum_asset")
        with self.assertRaises(ValueError):
            self.load()
        reason = "The fixture release publishes no independent evidence."
        self.evidence["archive_only_reason"] = reason
        archive = self.make_archive()
        build = self.x86_build()
        self.assertEqual(build.archive_only_reason, reason)
        self.assertIsNone(build.checksum_url)
        self.assertIsNone(build.signer_workflow)

        def download(url, path, limit):
            self.assertEqual(url, build.url)
            path.write_bytes(archive.read_bytes())

        with (
            patch.object(verifier, "download", side_effect=download) as fetch,
            patch.object(verifier.subprocess, "run") as gh,
        ):
            verifier.verify_build(build)
            fetch.assert_called_once()
            gh.assert_not_called()
        self.evidence["checksum_asset"] = "SHA256SUMS"
        with self.assertRaises(ValueError):
            self.load()

    def test_checksum_only_evidence_does_not_imply_a_signer(self):
        build = self.x86_build()
        self.assertIsNone(build.signer_workflow)
        self.assertIsNone(build.source_digest)
        for key, value in (("signer_workflow", ".github/workflows/release.yml"), ("source_digest", "a" * 40)):
            with self.subTest(key=key):
                self.provenance["tools"]["example"] = {**self.evidence, key: value}
                with self.assertRaises(ValueError):
                    self.load()

    def test_checksum_requires_the_exact_filename(self):
        filename = "example-x86_64.tar.gz"
        other_files = f"{OTHER_SHA}  {filename}.sig\n{OTHER_SHA}  example-aarch64.tar.gz\n"
        checksums = other_files + f"{PAYLOAD_SHA}  {filename}\n"
        self.assertEqual(verifier.checksum_from_text(checksums, filename), PAYLOAD_SHA)
        with self.assertRaises(ValueError):
            verifier.checksum_from_text(other_files, filename)
        with self.assertRaises(ValueError):
            verifier.checksum_from_text(f"{PAYLOAD_SHA}  {filename}\n{OTHER_SHA}  {filename}\n", filename)

    def test_archive_and_member_digests_are_verified_independently(self):
        archive = self.make_archive()
        self.assertIsNone(verifier.verify_payload(self.x86_build(), archive))
        entry = self.manifest[0]["builds"][0]
        original_digest = entry["download"]["archive_sha256"]
        entry["download"]["archive_sha256"] = OTHER_SHA
        with self.assertRaises(ValueError):
            verifier.verify_payload(self.x86_build(), archive)
        entry["download"]["archive_sha256"] = original_digest
        entry["sha256"] = OTHER_SHA
        with self.assertRaises(ValueError):
            verifier.verify_payload(self.x86_build(), archive)

    def test_pinned_member_must_be_present_and_regular(self):
        for member, kind in (("other/example", tarfile.REGTYPE), ("bin/example", tarfile.SYMTYPE)):
            with self.subTest(member=member, kind=kind):
                archive = self.make_archive(member=member, kind=kind)
                with self.assertRaises(ValueError):
                    verifier.verify_payload(self.x86_build(), archive)

    def test_pinned_member_must_be_nonempty_and_within_the_size_limit(self):
        for payload in (b"", b"\x7fELF" + b"x" * 4096):
            with self.subTest(size=len(payload)):
                archive = self.make_archive(payload=payload)
                self.assertLess(archive.stat().st_size, 1024)
                with patch.object(verifier, "MAX_ASSET", 1024), self.assertRaises(ValueError):
                    verifier.verify_payload(self.x86_build(), archive)

    def test_upstream_checksum_disagreement_fails_before_attestation(self):
        archive = self.make_archive()
        self.evidence.update(signer_workflow=".github/workflows/release.yml", source_digest="a" * 40)
        build = self.x86_build()
        upstream = {
            build.url: archive.read_bytes(),
            build.checksum_url: f"{OTHER_SHA}  {archive.name}\n".encode("ascii"),
        }

        def download(url, path, limit):
            path.write_bytes(upstream[url])

        with (
            patch.object(verifier, "download", side_effect=download),
            patch.object(verifier.subprocess, "run") as gh,
        ):
            with self.assertRaises(ValueError):
                verifier.verify_build(build)
            gh.assert_not_called()

    def test_attestation_uses_the_declared_release_workflow_and_source_commit(self):
        archive = self.make_archive()
        self.evidence.pop("checksum_asset")
        self.evidence.update(signer_workflow=".github/workflows/release.yml", source_digest="a" * 40)
        build = self.x86_build()

        def download(url, path, limit):
            self.assertEqual(url, build.url)
            path.write_bytes(archive.read_bytes())

        with (
            patch.object(verifier, "download", side_effect=download),
            patch.object(verifier.subprocess, "run") as gh,
        ):
            verifier.verify_build(build)
        gh.assert_called_once()
        args = gh.call_args.args[0]
        self.assertEqual(args[:3], ["gh", "attestation", "verify"])
        self.assertEqual(Path(args[3]).name, archive.name)
        self.assertEqual(args[args.index("--repo") + 1], REPOSITORY)
        self.assertEqual(args[args.index("--signer-workflow") + 1], f"{REPOSITORY}/.github/workflows/release.yml")
        self.assertEqual(args[args.index("--source-ref") + 1], f"refs/tags/{TAG}")
        self.assertEqual(args[args.index("--source-digest") + 1], "a" * 40)
        self.assertEqual(args[args.index("--predicate-type") + 1], "https://slsa.dev/provenance/v1")
        self.assertTrue(gh.call_args.kwargs["check"])


if __name__ == "__main__":
    unittest.main()
