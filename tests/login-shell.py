"""Exercise the deployed login-shell script with synthetic NSS records."""

import shutil
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "src/ssh/health/login_shell.sh").read_text(encoding="utf-8")
PROBE = " ".join(line.strip() for line in SOURCE.splitlines())
MOCK = r"""
id() { test "$#" = 1 && test "$1" = -u && printf '1002\n'; }
getent() {
    test "$#" = 2 && test "$1" = passwd && test "$2" = 1002 &&
        printf '%s\n' "$account"
}
account=$1
"""
PREFIX = "reader:x:1002:1002:Full Name *:/home/reader:"
CASES = [
    (PREFIX + "/bin/bash", "bash"),
    (PREFIX + "/usr/bin/zsh", "zsh"),
    (PREFIX + "/usr/local/bin/fish", "fish"),
    (PREFIX + "/bin/tcsh", "unsupported"),
    ("reader:x:1002:1002::/home/reader:/bin/bash", "bash"),
    (PREFIX + "/bin/nologin", "unsupported"),
    (PREFIX + "bash", "unsupported"),
    (PREFIX + "/bin/myfish", "unsupported"),
    (PREFIX, "unsupported"),
    (PREFIX + "/bin/bash:extra", None),
    (PREFIX + "/bin/bash\n" + PREFIX + "/bin/zsh", None),
    ("reader:x:1001:1002:Name:/home/reader:/bin/bash", None),
    ("missing fields", None),
]


def check(shell):
    for record, expected in CASES:
        result = subprocess.run(
            [shell, "-c", MOCK + PROBE, "w11term-login-shell", record],
            capture_output=True,
            timeout=5,
            check=False,
        )
        if expected is None:
            assert result.returncode != 0 and not result.stdout, (record, result)
        else:
            assert result.returncode == 0, (record, result)
            assert result.stdout == f"w11term-login-shell-v1\t{expected}\n".encode(), result
    print(f"{shell} passed {len(CASES)} account records")


def check_outer_shell(shell):
    # sshd invokes the account's shell with -c first. Keep the simulated NSS
    # functions on the same line too, so even tcsh can pass the script to sh.
    mock = 'id() { echo 1002; }; getent() { echo "reader:x:1002:1002::/home/reader:/bin/tcsh"; }; '
    assert not any(char in PROBE for char in "'!\r\n")
    command = f"/bin/sh -c '{mock}{PROBE}' w11term-login-shell"
    result = subprocess.run([shell, "-c", command], capture_output=True, timeout=5, check=True)
    assert result.stdout == b"w11term-login-shell-v1\tunsupported\n", result
    print(f"{shell} passed the one-line probe to sh")


if __name__ == "__main__":
    for executable in sys.argv[1:] or ["/bin/sh", "/bin/bash"]:
        check(executable)
    if not sys.argv[1:]:
        for executable in ["sh", "bash", "zsh", "fish", "tcsh", "csh"]:
            if shutil.which(executable):
                check_outer_shell(executable)
