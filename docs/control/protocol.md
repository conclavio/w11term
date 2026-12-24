# Named pipe protocol and smoke tests

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Pipe protocol, version 1](#pipe-protocol-version-1)
- [Verification](#verification)

## Pipe protocol, version 1

Each GUI owns `\\.\pipe\w11term-<pid>` and publishes `%LOCALAPPDATA%\w11term\instances\<pid>.json`:

```json
{"version":1,"pid":12345,"pipe":"\\\\.\\pipe\\w11term-12345"}
```

The pipe accepts only the process's Windows user and SYSTEM, and rejects remote clients. Treat access as permission to type into that user's SSH and local sessions and save screenshots with that user's filesystem permissions. Discovery records are removed on normal exit; stale records from a crash are ignored when the pipe cannot be opened.

Open a new pipe connection for each command. Write one UTF-8 JSON object followed
by LF. Replies are UTF-8 JSON objects followed by LF. `follow-ssh-group-output`
sends a sequence of replies on the same connection. Maximum request size is
2 MiB. The server allows eight ordinary requests and sixteen waits or followers
concurrently. The initial read and each reply write time out after ten seconds.
Input and snapshot requests have a ten-second execution timeout, and the CLI
allows thirty seconds for a reply to accommodate rendering.

Keep the connection open while waiting for replies. Disconnecting cancels a
pending wait or output follower and releases its slot. A screenshot write that
already started after a text match can still finish.

```json
{"verb":"list"}
{"verb":"send-text","pane":1,"no_paste":true,"data_base64":"Qk9BUkQN"}
{"verb":"send-text","pane":1,"no_paste":true,"connection_generation":2,"data_base64":"Qk9BUkQN"}
{"verb":"get-text","pane":1}
{"verb":"inspect","pane":1}
{"verb":"save-text","pane":1,"path":"C:\\tests\\shell-transcript.txt","overwrite":false}
{"verb":"save-text","pane":1,"view":"screen","connection_generation":2,"path":"C:\\tests\\live.txt"}
{"verb":"save-text","pane":1,"view":"viewport","path":"C:\\tests\\as-shown.txt"}
{"verb":"screenshot","pane":1,"path":"C:\\tests\\frame.png"}
```

Direct protocol screenshot paths, including `wait-for-text.screenshot_path`, must be absolute. The CLI resolves relative paths in the caller's working directory.

```json
{"version":1,"ok":true,"result":{"pane":1,"bytes_written":6}}
{"version":1,"ok":false,"error":"unknown pane 99"}
```

`list.result` contains `pid` and a `sessions` array. Use each entry’s `id` as the argument to `--pane`. Its `tab_id` identifies the containing tab. Both IDs are local to the running process. The `active` flag identifies the selected terminal pane, and `visible` reports whether the layout displays it. Selecting a utility tab leaves every terminal inactive. A script can address any pane independently of visibility or native keyboard focus.

Each entry’s `label` is its launch label and `title` is the application-reported terminal title when a capture is available. Explicit user names appear in separate optional fields. `pane_name` belongs to that individual pane and `tab_title` belongs to its group. Resetting either name removes its field from subsequent replies.

Each entry also has a `label` and `status`. Available sessions report `title`, `cols`, `rows`, `connection_generation`, and `prompt`. An unavailable session retains its IDs and flags and reports an `error`. Prompts expose public challenge metadata only. The connection generation increases after each new SSH login. `get-text.result` adds `generation`, `lines`, `text`, and `alternate_screen`. Screenshot replies contain `pane`, `generation`, absolute `path`, `width`, and `height` in pixels.

For an SSH authentication prompt, `prompt.question.endpoint` identifies the server requesting the credentials, including a jump host when applicable. It includes the numeric `port`, display-safe `host`, bounded display `account`, and the boolean `additional_factor`. Use these fields to identify the prompt. The `name` string remains available for display.

Available SSH entries also report the current `ssh_connection` and
`restart_token` using the same fields as `events`. One `list` request can
show the lifecycle state of all SSH panes in a process.

After a disconnect, each affected session includes [`ssh_interruption`](inspect.md)
with the time of the loss, duration and, once reconnected, recovery time.
For example, show only panes that are still down in PowerShell.

```powershell
(w11term-cli list | ConvertFrom-Json).result.sessions |
    Where-Object { $_.ssh_interruption.in_progress } |
    Select-Object window_id, tab_id, id, label, @{Name='OfflineSeconds'; Expression={ [math]::Floor($_.ssh_interruption.elapsed_ms / 1000) }}
```

## Verification

`cargo test --all-targets` includes an actual named-pipe/SSH roundtrip with raw control sequences, NUL, and invalid UTF-8, plus PNG checks for HUD text, kitty graphics, and sixel content.

`tests/sftp.rs` adds actual SSH/SFTP packets, a temporary server filesystem, binary transfers, Unicode filenames, overwrite protection, metadata, paged directory handles, raw file I/O, timeout recovery, and terminal input during a delayed download. It also invokes the console CLI against the running test pipe and checks subsystem rejection does not break the shell. No test credentials or external server are required.

The opt-in `tests\sftp-live-smoke.ps1 [-Configuration debug] [-Profile root]` checks a real OpenSSH server through a GUI instance it launches, including SHA-256 transfer equality, symlink/hardlink behavior, metadata, and advertised extensions. It creates one uniquely named `/tmp/w11term-sftp-...` directory, cleans up its known files, and closes only its own GUI. Artifacts remain under `.local\sftp-smoke`.

With the release GUI, CLI, and `echo_server` example built, run `tests\control-smoke.ps1` in PowerShell 7 (`-Configuration debug` for debug builds). It launches its own loopback SSH peer and GUI, checks launch geometry, inactive raw input/PNG capture, regex waits, background tab creation, active/background resizing, recording/events, JSON failures, and exact saved-grid restoration after reopening a profile. Window settings are isolated. It closes only the processes it started. Artifacts remain under `.local\control-smoke`.
