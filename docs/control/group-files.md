# Check one file across hosts

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture one file across an SSH group](#capture-one-file-across-an-ssh-group)
- [Check a live file across an SSH group](#check-a-live-file-across-an-ssh-group)
- [Wait for a rollout](#wait-for-a-rollout)
- [Check files against a per-host baseline](#check-files-against-a-per-host-baseline)

## Capture one file across an SSH group

Use `list-ssh-groups` to find a window and group tab, then `get-ssh-group-roster` to review the selection. Capture the same absolute file path on 2–64 checked, shown SSH hosts.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /opt/app --timeout 60 --output-file .\snapshot.json
w11term-cli check-ssh-group-files .\snapshot.json --local-file .\build\app --require-address ops@east:22
```

The capture pins the pane senders and SSH connection generations together, without activating the tab, editing the group, or sending shell input. It streams up to 64 MiB per host over SFTP with four reads at a time. A missing, oversized, disconnected or replaced file source appears as `unavailable`. The group timeout is 1–3600 seconds, default 600, with a separate 600-second limit per read. A group timeout fails the request and cancels pending reads.

Without `--output-file`, `result.snapshot` contains the same SHA-256 report as **Save full report as JSON**. With a new file path the reply identifies `result.snapshot_path`. A successful capture can contain differing versions and unavailable hosts. Use `check-ssh-group-files` for a pass or fail decision. The report includes host identities, the remote path and digests. Keep it private.

Direct pipe clients send `{"verb":"ssh-group-file-snapshot","window_id":1,"tab_id":9,"path":"/opt/app"}`. Optional fields are `timeout_seconds`, an absolute local `output_file`, and `expected_addresses`. Supply the last field as an array of unique `user@host:port` strings to require an exact roster match before SFTP starts.

## Check a live file across an SSH group

`check-live-ssh-group-files` collects the snapshot through the control pipe and checks it in memory. Provide `--local-file PATH` to hash a Windows build once before capture, or `--expected-sha256 HEX` to supply its digest. Without an explicit expectation or baseline, every selected host must have the same file.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app --require-address ops@east:22 --require-address ops@west:22
```

`--require-address` checks coverage after capture. Each specified address must be present. The check includes all checked, shown hosts, including additional hosts. The timeout and transfer limits match `ssh-group-file-snapshot`.

Add `--exact-roster` to the example above to allow only East and West. List 2 to 64 distinct `--require-address` values, including each SSH username and port. The GUI checks the selected, visible panes before starting SFTP. A missing host, an extra host or two panes for the same address stops the check with exit 1. Changing the pane order is fine. The CLI checks the returned addresses again. A verdict records `exact_roster` and `required_addresses` when this option is enabled.

The same option works offline with `check-ssh-group-files`. A roster mismatch leaves the verdict file unwritten. If you also give `--baseline`, the saved roster must match the address list too.

The CLI writes a JSON verdict to stdout or a new `--output-file PATH`. A successful check exits 0. A confirmed difference exits 2 even if coverage is incomplete. Incomplete evidence without a confirmed difference exits 1, as do invalid options and capture errors. Check `complete`, `missing_addresses` and the per-host results before treating a failed rollout as fully inventoried. A saved verdict is separate from a snapshot that can be checked again.

## Wait for a rollout

`check-live-ssh-group-files` runs once by default. Use `--attempts` to wait for a known build on a fixed set of hosts.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app --exact-roster --require-address ops@east:22 --require-address ops@west:22 --attempts 6 --interval 10
```

This makes up to six checks, waiting ten seconds after each unsuccessful check. The local build is hashed once. Alternatively, use `--expected-sha256` with the exact roster or a `--baseline` that contains a readable file for every host. The checker resolves the GUI process once and checks the SSH address list before each round. A changed roster, malformed reply, timeout or control error stops the command with exit 1.

The limit is 20 attempts. The interval defaults to five seconds and accepts 1 to 300 seconds. Each round has its own `--timeout` and reads the file again on every host, up to 64 MiB per host per round. A file difference or incomplete reading allows another round. The first complete match ends the wait.

With multiple attempts the final verdict includes `attempt_limit`, `interval_seconds` and an `attempts` array with each round's completion time, status, completeness and number of versions. Host details and the exit code describe the last round. Only the final verdict is written to `--output-file`.

## Check files against a per-host baseline

Use `--baseline` with a trusted snapshot when hosts have different configurations. For example, capture a known-good configuration, then check it against the running group or another snapshot.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /etc/app.conf --output-file .\before.json
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /etc/app.conf --baseline .\before.json
w11term-cli check-ssh-group-files .\after.json --baseline .\before.json
```

The baseline must be a full report for the same remote path with exactly one entry per address and the same addresses on both sides. Both checks pair by address, ignoring pane IDs and order. The live check validates the saved file and path locally and the checked, shown group before SFTP reads. It checks the addresses again when the snapshot arrives.

The baseline replaces the single expected digest and host agreement criteria. It uses the latest recorded size and SHA-256 for each host. The verdict includes `baseline_completed_at` and each host’s `baseline_bytes`, `baseline_sha256` and `change_since_baseline`. The possible changes are `unchanged`, `changed`, `lost`, `recovered` and `unavailable`. An unreadable file on either side makes coverage incomplete. The usual exit codes apply, including exit 2 for a confirmed difference even when another pair is incomplete.
