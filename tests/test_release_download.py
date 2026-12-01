import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
from threading import Thread
import unittest
from urllib.parse import parse_qs, urlsplit


SCRIPT = Path(__file__).resolve().parent / "support" / "download-release.sh"
PAYLOAD = b"pinned release fixture\x00\xff"
SHA256 = hashlib.sha256(PAYLOAD).hexdigest()


class AssetHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.paths.append(self.path)
        path = urlsplit(self.path).path
        if path == "/release":
            location = "/expired" if self.path == self.server.paths[0] else "/object"
            self.send_response(302)
            self.send_header("Location", location)
            self.end_headers()
        elif path == "/object":
            self.send_response(200)
            self.send_header("Content-Length", str(len(PAYLOAD)))
            self.end_headers()
            self.wfile.write(PAYLOAD)
        else:
            self.send_response(618)
            self.end_headers()


class ReleaseDownload(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), AssetHandler)
        self.server.paths = []
        worker = Thread(target=self.server.serve_forever, daemon=True)
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.destination = Path(directory.name) / "download fixture.tgz"

    def download(self, path, digest):
        return subprocess.run(
            [
                "sh",
                SCRIPT.as_posix(),
                f"http://127.0.0.1:{self.server.server_port}{path}",
                digest,
                self.destination.as_posix(),
            ],
            capture_output=True,
            text=True,
            timeout=20,
        )

    def test_refreshes_an_expired_release_redirect(self):
        result = self.download("/release?kind=tar", SHA256)
        self.assertEqual(result.returncode, 0, result.stderr)
        first, expired, retry, received = self.server.paths
        self.assertEqual((expired, received), ("/expired", "/object"))
        self.assertNotEqual(first, retry)
        self.assertEqual(parse_qs(urlsplit(retry).query)["kind"], ["tar"])
        self.assertEqual(self.destination.read_bytes(), PAYLOAD)
        self.assertEqual(list(self.destination.parent.iterdir()), [self.destination])

    def test_does_not_replace_a_file_when_the_digest_differs(self):
        self.destination.write_bytes(b"preserved")
        result = self.download("/object", "0" * 64)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA-256 mismatch", result.stderr)
        self.assertEqual(len(self.server.paths), 1)
        self.assertEqual(self.destination.read_bytes(), b"preserved")
        self.assertEqual(list(self.destination.parent.iterdir()), [self.destination])

    def test_stops_after_three_failed_requests(self):
        result = self.download("/unavailable", SHA256)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.server.paths), 3)
        self.assertEqual(len(set(self.server.paths)), 3)
        self.assertEqual(list(self.destination.parent.iterdir()), [])
