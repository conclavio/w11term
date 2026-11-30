from datetime import datetime
from pathlib import Path
import subprocess


probe = Path(__file__).resolve().parents[1] / "src/ssh/health-service-details.sh"
unit = "systemd-journald.service"
output = subprocess.run(
    ["sh", probe, unit], capture_output=True, text=True, check=True, timeout=12
).stdout
properties = dict(line.split("=", 1) for line in output.splitlines() if line)
assert properties["Id"] == unit, properties
assert unit in properties["Names"].split(), properties
assert properties["LoadState"] == "loaded", properties
assert properties["ActiveState"] == "active", properties
assert int(properties["MainPID"]) > 0, properties
assert properties["FragmentPath"].endswith(f"/{unit}"), properties
assert "Environment" not in properties and "ExecStart" not in properties
datetime.strptime(properties["ExecMainStartTimestamp"], "%a %Y-%m-%d %H:%M:%S UTC")
