from datetime import datetime
from pathlib import Path
import subprocess
import tempfile
import uuid


PROBE = Path(__file__).resolve().parents[1] / "src/ssh/health-service-details.sh"


def properties(unit):
    output = subprocess.run(
        ["sh", PROBE, unit], capture_output=True, text=True, check=True, timeout=12
    ).stdout
    return dict(line.split("=", 1) for line in output.splitlines() if line)


def check_live_service():
    unit = "systemd-journald.service"
    state = properties(unit)
    assert state["Id"] == unit, state
    assert unit in state["Names"].split(), state
    assert state["LoadState"] == "loaded", state
    assert state["ActiveState"] == "active", state
    assert int(state["MainPID"]) > 0, state
    assert state["FragmentPath"].endswith(f"/{unit}"), state
    assert "Environment" not in state and "ExecStart" not in state
    datetime.strptime(state["ExecMainStartTimestamp"], "%a %Y-%m-%d %H:%M:%S UTC")


def root(*args):
    subprocess.run(["sudo", "-n", *args], check=True, timeout=12)


def check_drop_ins():
    # Inspect a uniquely named fixture in the hosted runner's runtime directory.
    # The unit is never started and has no dependencies enabled by this test.
    unit = f"w11term-inspect-{uuid.uuid4().hex}.service"
    fragment = Path("/run/systemd/system") / unit
    directory = fragment.with_name(unit + ".d")
    first = directory / "10-vendor settings.conf"
    second = directory / "90-operator's café $1.conf"
    root("mkdir", "--", directory)
    try:
        with tempfile.TemporaryDirectory() as scratch:
            source = Path(scratch) / "unit"
            source.write_text("[Service]\nExecStart=/bin/true\n")
            root("install", "-m", "0644", "--", source, fragment)
            source.write_text("[Service]\nNice=5\n")
            root("install", "-m", "0644", "--", source, first)
            source.write_text("[Service]\nNice=9\n")
            root("install", "-m", "0644", "--", source, second)
        state = properties(unit)
        assert state["Id"] == unit and state["ActiveState"] == "inactive", state
        drop_ins = state["DropInPaths"]
        quoted_second = str(second).replace("$", r"\$")
        assert drop_ins.index(f'"{first}"') < drop_ins.index(f'"{quoted_second}"'), state
    finally:
        root("rm", "-f", "--", first, second, fragment)
        root("rmdir", "--", directory)


if __name__ == "__main__":
    check_live_service()
    check_drop_ins()
