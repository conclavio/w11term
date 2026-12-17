"""Exercise the remote packet worker with a real loopback exchange."""

import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import select
import shlex
import socket
import subprocess
import struct
import sys
import tempfile
import threading
import time
import uuid

SCRIPT = Path("src/ssh/triage/packet-capture.sh").read_text().replace(
    "# w11term-tool-probe", Path("src/ssh/triage/tool-probe.sh").read_text()
)
RING = Path("src/ssh/triage/packet-ring.py").read_text()


def run(mode, root, port, *, mount="", job="", count=3, seconds=8, script=SCRIPT,
        slots=None, namespace=None, packet_filter=None, interface="lo", ifindex=None):
    if mode == "interfaces":
        return ["/bin/bash", "-c", script, "w11term-packet-capture", mode]
    args = [
        "/bin/bash", "-c", script, "w11term-packet-capture", mode, interface, "192",
        str(count), str(seconds), "1024", "yes", str(root),
        packet_filter if packet_filter is not None else f"udp and dst port {port}",
        mount, job,
    ]
    if namespace is not None:
        args.extend(["w11term-netns-v1", str(namespace)])
    if ifindex is not None:
        args.extend(["w11term-ifindex-v1", str(ifindex)])
    if slots is not None:
        args.extend(["w11term-ring-v1", str(slots), RING])
    return args


def verify_missing_tcpdump(root, port):
    script = r"""
command() {
    if [[ $1 == -v && $2 == tcpdump ]]; then return 1; fi
    builtin command "$@"
}
""" + SCRIPT
    for mode in ("interfaces", "inspect", "capture"):
        result = subprocess.run(run(mode, root, port, script=script), capture_output=True, timeout=8)
        if mode == "capture":
            assert result.returncode == 2 and not result.stdout, result
            assert b"Packet capture requires tcpdump." in result.stderr, result
        else:
            assert result.returncode == 0 and not result.stderr, result
            assert re.fullmatch(rb"w11term-tcpdump-unavailable-v1\t[^\t\n]+\t[^\t\n]+\t\d+\n", result.stdout), result
    assert not list(root.glob("w11term-pcap-*"))


def verify_listener_filter(root, namespace):
    # Exercise both directions, including the false positives from a simpler
    # "host A and port P" expression where the peer happens to use port P.
    for family, local, peer in (("ip", "127.0.0.1", "192.0.2.1"), ("ip6", "::1", "2001:db8::1")):
        expression = (f"{family} and tcp and ((src host {local} and src port 8443) or "
                      f"(dst host {local} and dst port 8443))")
        review = subprocess.run(
            run("inspect", root, 8443, interface="any", namespace=namespace, packet_filter=expression),
            capture_output=True, check=True, timeout=10,
        )
        assert review.stdout.startswith(b"w11term-packet-plan-v1\t")
        capture = bytearray(struct.pack("<IHHIIII", 0xa1b2c3d4, 2, 4, 0, 0, 65535, 1))
        for index, (src, sport, dst, dport) in enumerate((
            (local, 8443, peer, 49153), (peer, 49153, local, 8443),
            (local, 49153, peer, 8443), (peer, 8443, local, 49153),
        )):
            if family == "ip":
                header = struct.pack("!HBBHHHBBH", 0x0800, 0x45, 0, 40, 0, 0, 64, 6, 0)
                af = socket.AF_INET
            else:
                header = struct.pack("!HIHBB", 0x86dd, 6 << 28, 20, 6, 64)
                af = socket.AF_INET6
            tcp = struct.pack("!HHIIHHHH", sport, dport, 0, 0, 0x5002, 1024, 0, 0)
            frame = bytes(12) + header + socket.inet_pton(af, src) + socket.inet_pton(af, dst) + tcp
            capture += struct.pack("<IIII", index, 0, len(frame), len(frame)) + frame
        # A standalone tcpdump binary may have no package-created service user.
        drop = ["-Z", "nobody"] if os.geteuid() == 0 else []
        decoded = subprocess.run(["tcpdump", *drop, "-tt", "-nn", "-r", "-", expression],
                                 input=capture, capture_output=True, check=True, timeout=10)
        assert [int(line.split(b".", 1)[0]) for line in decoded.stdout.splitlines()] == [0, 1], decoded


def verify_scoped_review(root, port):
    namespace = int(os.readlink("/proc/self/ns/net")[5:-1])
    verify_listener_filter(root, namespace)
    for family, protocol, local, peer, slots in (
        ("ip", "tcp", "127.0.0.1", "192.0.2.1", None),
        ("ip6", "udp", "::1", "2001:db8::1", 2),
    ):
        forward = f"src host {local} and src port {port} and dst host {peer} and dst port 49153"
        reverse = f"src host {peer} and src port 49153 and dst host {local} and dst port {port}"
        expression = f"{family} and {protocol} and (({forward}) or ({reverse}))"
        result = subprocess.run(
            run("inspect", root, port, namespace=namespace, packet_filter=expression, slots=slots),
            capture_output=True, check=True, timeout=10,
        )
        assert result.stdout.startswith(b"w11term-packet-plan-v1\t")
        for mode in ("inspect", "capture"):
            mismatch = subprocess.run(
                run(mode, root, port, namespace=namespace + 1, packet_filter=expression, slots=slots),
                capture_output=True, timeout=10,
            )
            assert mismatch.returncode != 0 and not mismatch.stdout, mismatch
            assert b"The socket network namespace changed" in mismatch.stderr, mismatch.stderr
    assert not list(root.glob("w11term-pcap-*"))


def verify_interface_review(root, port, mount, index):
    def reject(mode, expected, *, interface="lo", slots=None, worker=SCRIPT, invalid=False):
        result = subprocess.run(
            run(mode, root, port, mount=mount, job=uuid.uuid4().hex, interface=interface,
                ifindex=expected, slots=slots, script=worker),
            input=b"", capture_output=True, timeout=10,
        )
        reason = b"Invalid interface selection" if invalid else b"The network interface changed"
        assert result.returncode == 2 and not result.stdout, result
        assert reason in result.stderr and b"Select the interface again in SSH Health" in result.stderr, result
        assert not list(root.glob("w11term-pcap-*"))

    for name in ("any", "1", "-i", "./lo", "a" * 16):
        reject("inspect", index, interface=name, invalid=True)
    for bad in ("", "0", "-1", "1+0"):
        reject("inspect", bad, invalid=True)

    # Change a private copy of the index during setup, without touching Linux
    # interfaces. Both dry-run and live tcpdump must recheck after setup.
    device = root / "lo"
    device.mkdir()
    index_file = device / "ifindex"
    changed = r"""
getent() {
    command getent "$@" || return
    if [[ $mode == inspect ]]; then printf '0\n' > "$root/lo/ifindex"; fi
}
mkfifo() {
    command mkfifo "$@" || return
    printf '0\n' > "$root/lo/ifindex"
}
""" + SCRIPT.replace("/sys/class/net/", "$root/")
    for slots in (None, 2):
        result = subprocess.run(run("inspect", root, port, ifindex=index, slots=slots),
                                capture_output=True, check=True, timeout=10)
        assert result.stdout.startswith(b"w11term-packet-plan-v1\t")
        for mode in ("inspect", "capture"):
            reject(mode, index + 1, slots=slots)
            index_file.unlink(missing_ok=True)
            reject(mode, index, worker=changed, slots=slots)
            assert not index_file.exists(), "a missing interface reached setup"
            index_file.write_text(f"{index}\n")
            reject(mode, index, worker=changed, slots=slots)
            assert index_file.read_text() == "0\n", "the device was not replaced during setup"


def line(process):
    ready, _, _ = select.select([process.stdout], [], [], 12)
    assert ready, "packet worker didn't reply"
    return process.stdout.readline().decode().rstrip("\n")


def wait_for_file(path, *, minimum_size=0):
    deadline = time.monotonic() + 4
    while not path.exists() or path.stat().st_size < minimum_size:
        assert time.monotonic() < deadline, path
        time.sleep(0.02)


def verify_ring_writer():
    # Big-endian nanosecond pcap and deliberately reversed timestamps.
    # The ring must preserve record order without sorting by time.
    header = bytes.fromhex("a1b23c4d") + struct.pack(">HHIIII", 2, 4, 0, 0, 64, 1)
    records = [
        struct.pack(">IIII", 100 - index, 0, 48, 80) + bytes([index]) * 48
        for index in range(7)
    ]
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        runner = [sys.executable, "-I", "-S", "-c", RING, str(root), "152", "2", "64"]
        proc = subprocess.run(runner, input=header + b"".join(records),
                              capture_output=True, check=True)
        manifest = json.loads(proc.stdout)
        assert manifest["packets"] == 7
        assert [entry["sequence"] for entry in manifest["segments"]] == [2, 3]
        assert (root / "segment-0.pcap").read_bytes() == header + b"".join(records[4:6])
        assert (root / "segment-1.pcap").read_bytes() == header + records[6]
        assert sum(path.stat().st_size for path in root.glob("*.pcap")) <= 304
        proc = subprocess.run(runner, input=header + records[0][:-1], capture_output=True)
        assert proc.returncode != 0 and not proc.stdout and b"incomplete packet" in proc.stderr


def first_ring_packet(path):
    try:
        with path.open("rb") as source:
            packet = re.search(rb"fixture-ring-(\d{7})", source.read(24 + 16 + 192))
    except FileNotFoundError:
        return None
    return int(packet[1]) if packet else None


def live_ring(root, port, mount, *, stop_early=False, ifindex=None):
    job = uuid.uuid4().hex
    work = root / f"w11term-pcap-{job}"
    done = threading.Event()

    def send():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sender:
            index = 0
            while not done.wait(0.0003):
                payload = f"fixture-ring-{index:07}".encode() + b" " * 300
                sender.sendto(payload, ("127.0.0.1", port))
                index += 1

    traffic = threading.Thread(target=send, daemon=True)
    limit = 0 if stop_early else 6500
    with subprocess.Popen(run("capture", root, port, mount=mount, job=job,
                              slots=2, count=limit, seconds=30, ifindex=ifindex),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as capture:
        traffic.start()
        try:
            if stop_early:
                deadline = time.monotonic() + 14
                while True:
                    first = first_ring_packet(work / "segment-0.pcap")
                    second = first_ring_packet(work / "segment-1.pcap")
                    if first is not None and second is not None and first > second:
                        break
                    assert time.monotonic() < deadline, "the rolling capture did not wrap before Stop"
                    time.sleep(0.01)
                capture.stdin.write(b"stop\n")
                capture.stdin.flush()
            marker, reason, metadata = line(capture).split("\t")
            assert (marker, reason) == ("w11term-packet-ring-v1", "stopped" if stop_early else "packets")
            manifest = json.loads(metadata)
            if not stop_early:
                assert manifest["packets"] == limit
            segments = manifest["segments"]
            assert len(segments) == 2
            assert segments[0]["sequence"] > 0
            assert segments[0]["sequence"] + 1 == segments[1]["sequence"]
            assert len(list(work.glob("*.pcap"))) == 2
            assert sum((work / f"segment-{slot}.pcap").stat().st_size for slot in range(2)) <= 1024 * 1024
            packet_ids = []
            for segment in segments:
                path = work / f"segment-{segment['sequence'] % 2}.pcap"
                data = path.read_bytes()
                assert len(data) == segment["bytes"] <= 512 * 1024
                assert hashlib.sha256(data).hexdigest() == segment["sha256"]
                decoded = subprocess.run(["tcpdump", "-n", "-r", path, "-A"],
                                         capture_output=True, check=True, timeout=5)
                packet_ids.extend(map(int, re.findall(rb"fixture-ring-(\d{7})", decoded.stdout)))
            assert 0 < len(packet_ids) < manifest["packets"]
            assert all(a < b for a, b in zip(packet_ids, packet_ids[1:]))
            out, err = capture.communicate(b"verified\n", timeout=5)
            assert capture.returncode == 0 and out == b"w11term-packet-complete-v1\n", (out, err)
            assert not work.exists()
        finally:
            done.set()
            traffic.join(timeout=1)
            if capture.poll() is None:
                capture.kill()


def verify_termination(root, port, mount, helpers):
    # A recorder that flushes on TERM lets us check the supervisor is still
    # holding its private directory while the recorder exits.
    recorder = helpers / "tcpdump"
    recorder.write_text("""#!/usr/bin/env python3
import os
from pathlib import Path
import signal
import sys
import time

def finish(signum, frame):
    time.sleep(0.15)
    assert Path(os.environ["CAPTURE_WORK"]).is_dir()
    Path("recorder-finished").touch()
    sys.exit(0)

signal.signal(signal.SIGTERM, finish)
assert all(not Path(f"/proc/self/fd/{n}").exists() for n in (8, 9))
Path("recorder-ready").touch()
signal.pause()
""")
    recorder.chmod(0o700)
    script = SCRIPT.replace("PATH=/usr/sbin:", f"PATH={shlex.quote(str(helpers))}:/usr/sbin:", 1)
    job = uuid.uuid4().hex
    work = root / f"w11term-pcap-{job}"
    with subprocess.Popen(
        run("capture", root, port, mount=mount, job=job, script=script, slots=2, seconds=15),
        env={**os.environ, "CAPTURE_WORK": str(work)}, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    ) as proc:
        wait_for_file(root / "recorder-ready")
        proc.terminate()
        proc.wait(timeout=5)
        output, error = proc.communicate(timeout=5)
        assert proc.returncode and not output, (output, error)
    assert (root / "recorder-finished").is_file() and not work.exists()


def smoke():
    with tempfile.TemporaryDirectory(prefix="w11term packet ", dir="/dev/shm") as directory:
        root = Path(directory)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as receiver:
            receiver.bind(("127.0.0.1", 0))
            port = receiver.getsockname()[1]
            verify_missing_tcpdump(root, port)
            # An existing lock with unsafe permissions must fail at review.
            home = root / "home"
            home.mkdir(mode=0o700)
            guard = home / f".w11term-pcap-lock-{os.geteuid()}"
            guard.mkdir()
            guard.chmod(0o755)
            script = 'getent() { echo "fixture:x:$EUID:0::$PWD/home:/bin/bash"; }\n' + SCRIPT
            bad_lock = subprocess.run(run("inspect", root, port, script=script),
                                      capture_output=True, timeout=8)
            assert bad_lock.returncode == 2 and b"lock directory is unavailable" in bad_lock.stderr
            guard.rmdir()
            home.rmdir()
            devices = subprocess.run(run("interfaces", root, port), capture_output=True, check=True, timeout=8)
            assert re.search(rb"^\d+\.lo(?:\s|$)", devices.stdout, re.MULTILINE), devices.stdout
            assert not list(root.glob("w11term-pcap-*"))
            verify_scoped_review(root, port)
            print("Listed the Linux loopback device without starting a packet capture.")
            preflight = subprocess.run(run("inspect", root, port), capture_output=True, check=True, timeout=10)
            marker, kind, mount_id, resolved = preflight.stdout.decode().strip().split("\t")
            assert marker == "w11term-packet-plan-v1" and kind == "tmpfs" and resolved == str(root)
            index = socket.if_nametoindex("lo")
            verify_interface_review(root, port, mount_id, index)
            invalid = subprocess.run(run("capture", root, port, mount=mount_id, job="bad-job"),
                                     input=b"", capture_output=True, timeout=5)
            assert invalid.returncode == 2 and b"Invalid packet capture job" in invalid.stderr
            job = uuid.uuid4().hex
            work = root / f"w11term-pcap-{job}"
            done = threading.Event()

            def send():
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sender:
                    while not done.wait(0.03):
                        sender.sendto(b"w11term pcap fixture", ("127.0.0.1", port))

            traffic = threading.Thread(target=send, daemon=True)
            with subprocess.Popen(run("capture", root, port, mount=mount_id, job=job, ifindex=index),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as capture:
                traffic.start()
                try:
                    status, reason, size, sha256 = line(capture).split("\t")
                    assert status == "w11term-packet-ready-v1" and reason == "packets"
                    path = work / "capture.pcap"
                    data = path.read_bytes()
                    assert len(data) == int(size) and hashlib.sha256(data).hexdigest() == sha256
                    decoded = subprocess.run(["tcpdump", "-nn", "-r", path, "-A"],
                                             capture_output=True, check=True, timeout=5)
                    assert decoded.stdout.count(b"w11term pcap fixture") == 3, decoded.stdout
                    # A stop crossing the ready record must allow verification.
                    out, err = capture.communicate(b"stop\nverified\n", timeout=5)
                    assert capture.returncode == 0 and out == b"w11term-packet-complete-v1\n", (out, err)
                    assert b"3 packets captured" in err
                    assert not work.exists()
                finally:
                    done.set()
                    traffic.join(timeout=1)
                    if capture.poll() is None:
                        capture.kill()

            stopped_job = uuid.uuid4().hex
            stopped = root / f"w11term-pcap-{stopped_job}"
            done.clear()
            traffic = threading.Thread(target=send, daemon=True)
            with subprocess.Popen(run("capture", root, port, mount=mount_id,
                                      job=stopped_job, count=2048, seconds=20),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as capture:
                traffic.start()
                try:
                    path = stopped / "capture.pcap"
                    wait_for_file(path, minimum_size=25)
                    capture.stdin.write(b"stop\n")
                    capture.stdin.flush()
                    status, reason, size, digest = line(capture).split("\t")
                    assert (status, reason) == ("w11term-packet-ready-v1", "stopped")
                    data = path.read_bytes()
                    assert len(data) == int(size) and hashlib.sha256(data).hexdigest() == digest
                    decoded = subprocess.run(["tcpdump", "-nn", "-r", path, "-A"],
                                             capture_output=True, check=True, timeout=5)
                    packets = decoded.stdout.count(b"w11term pcap fixture")
                    assert 0 < packets < 2048, packets
                    out, err = capture.communicate(b"verified\n", timeout=5)
                    assert capture.returncode == 0 and out == b"w11term-packet-complete-v1\n", (out, err)
                    assert f"{packets} packets captured".encode() in err
                    assert not stopped.exists()
                finally:
                    done.set()
                    traffic.join(timeout=1)
                    if capture.poll() is None:
                        capture.kill()

            abandoned_job = uuid.uuid4().hex
            abandoned = root / f"w11term-pcap-{abandoned_job}"
            with subprocess.Popen(run("capture", root, port, mount=mount_id,
                                      job=abandoned_job, count=100, seconds=30),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as capture:
                wait_for_file(abandoned / "capture.pcap")
                guard = Path(f"/proc/{capture.pid}/fd/9").resolve(strict=True)
                assert guard.parent.samefile(pwd.getpwuid(os.geteuid()).pw_dir)
                assert guard.stat().st_mode & 0o777 == 0o700
                blocked = subprocess.run(run("capture", root, port, mount=mount_id, job=uuid.uuid4().hex),
                                         input=b"", capture_output=True, timeout=4,
                                         env={**os.environ, "XDG_RUNTIME_DIR": str(root), "HOME": str(root)})
                assert blocked.returncode == 2 and b"Another packet capture is active" in blocked.stderr, (
                    blocked.returncode, blocked.stdout, blocked.stderr, capture.poll(),
                )
                out, err = capture.communicate(b"", timeout=5)
                assert capture.returncode != 0 and not out, (out, err)
                assert not abandoned.exists()

            timed_job = uuid.uuid4().hex
            timed = root / f"w11term-pcap-{timed_job}"
            with subprocess.Popen(run("capture", root, port, mount=mount_id,
                                      job=timed_job, count=100, seconds=1),
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as capture:
                status, reason, size, _ = line(capture).split("\t")
                assert (status, reason, int(size)) == ("w11term-packet-ready-v1", "time", 24)
                out, err = capture.communicate(b"verified\n", timeout=5)
                assert capture.returncode == 0 and b"0 packets captured" in err, (out, err)
                assert not timed.exists()

            # Keep executable fixtures off /dev/shm, which may be mounted noexec.
            with tempfile.TemporaryDirectory(prefix="w11term-packet-fixtures-") as directory:
                tools = Path(directory)
                verify_termination(root, port, mount_id, tools)
                # Exercise the low-capacity path without filling the runner's RAM.
                df = tools / "df"
                df.write_text("#!/bin/sh\nprintf 'Avail\\n16\\n'\n")
                df.chmod(0o700)
                worker = SCRIPT.replace("PATH=/usr/sbin:", f"PATH={shlex.quote(str(tools))}:/usr/sbin:", 1)
                low = subprocess.run(run("inspect", root, port, script=worker),
                                     capture_output=True, timeout=5)
                assert low.returncode != 0 and b"cannot meet the capture budget" in low.stderr
            live_ring(root, port, mount_id, ifindex=index)
            live_ring(root, port, mount_id, stop_early=True)
            print("Real tcpdump rolled and reopened the retained packet files in capture order within 1 MiB.")
            print("Real tcpdump stopped and finalized a wrapped buffer without a packet limit.")
            print("Real tcpdump passed packet and time limits, early stop, late stop acknowledgement, and disconnect cleanup.")


if __name__ == "__main__":
    verify_ring_writer()
    if sys.argv[1:] != ["--ring-unit"]:
        smoke()
