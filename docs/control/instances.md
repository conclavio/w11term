# Find a session and read alerts

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Launch and select a pane](#launch-and-select-a-pane)
- [Progress and activity](#progress-and-activity)
- [Armed notifications](#armed-notifications)
- [Attention inbox](#attention-inbox)

## Launch and select a pane

Build both executables with `cargo build --release --bins`. `w11term.exe` is the GUI and `w11term-cli.exe` is its console companion. Control commands connect to an existing instance, write JSON to stdout, and exit with code 1 on errors. Commands use one reply, while `follow-ssh-group-output` emits JSON Lines.

Launch directly into a remote session with a known cell box:

```powershell
.\target\release\w11term.exe --profile play-6792 --cols 170 --rows 48
.\target\release\w11term.exe --cols 170 --rows 48 ssh pixeltest@conclav.io --port 6792 --identity .\hostinger
```

Geometry applies to the initial PTY as well as the window. Either dimension can be supplied separately (the other defaults to 120 columns / 32 rows). Allowed ranges are 1–1000 columns and 1–500 rows. Subsequent manual window resizing updates the PTY normally. The window must fit the requested grid on the available desktop.

Find the instance and pane:

```powershell
$ctl = '.\target\release\w11term-cli.exe'
& $ctl instances
$listing = & $ctl --pid 12345 list | ConvertFrom-Json
$pane = $listing.result.sessions[0].id
```

Omit `--pid` when exactly one process is running. Each process serves all its windows on one pipe. Zero processes fail immediately and multiple processes require an explicit PID. Each session in `list` includes its process-local `window_id`, `tab_id` and pane `id`. Moving a live tab between windows changes its window ID and preserves its tab and pane IDs. Visible panes in all windows report `visible: true`. At most one pane reports `active: true`, in the most recently active window. Settings and New Profile pages are excluded.

## Progress and activity

When a pane reports OSC 9;4 progress or OSC 7501 program status, `list` includes an `activity` object on that session. For example, `{"state":"working","percent":42}` identifies a build in progress and `{"state":"waiting","request":"permission"}` identifies an approval request. The possible states are `working`, `paused`, `waiting`, `done` and `error`. The optional `request` field distinguishes `permission`, `question` and `auth`. The optional `percent` is an integer from 0 to 100. With no current report the entire field is absent.

The report follows the sidebar's per-pane priority rules, including on background tabs. The `activity` object omits free-form application names, titles and messages. A program can report completion before its shell command exits. Use [list-commands](commands.md#completed-shell-commands) for the shell's reported exit code.

```powershell
$listing.result.sessions |
    Where-Object { $_.activity.state -eq 'waiting' } |
    Select-Object id, label, activity
```

Each pane also has an `activity_id`, even when idle. Use it with [wait-for-activity](inspect.md#waiting-for-pane-activity) to follow changes without polling or switching tabs.

## Armed notifications

`list` and [`inspect --pane ID`](inspect.md#live-pane-inspection) include a `notifications` object only when the pane has an active rule or watch. Both read the live pane, including overrides made since opening its profile. They leave the rules armed, preserve focus and omit empty groups. Check that the pane is available before treating an absent field as disabled.

```json
{
  "notifications": {
    "automatic": { "failed_commands": true, "long_command_seconds": 75, "ssh_disconnects": true },
    "one_shot": { "command_finish": true, "matching_line": true, "output": "quiet", "quiet_seconds": 60 }
  }
}
```

- `automatic` reports enabled [recurring rules](../guide/alerts.md#watch-output-commands-and-disconnections). The presence of `long_command_seconds` means the rule is enabled at that cutoff. Command rules require a live shell. The SSH disconnect rule can remain armed between connections.
- `automatic.matching_line_seconds` gives the minimum interval between recurring line alerts (10, 60 or 300 seconds). The rule ends on cancellation or disconnect and omits the query.
- `one_shot` reports pending command, matching-line and output watches. The optional `output` field is `next-output`, `program-input`, `program-finish` or `quiet`. Only `quiet` includes `quiet_seconds`. The object excludes search terms, commands and terminal output. Each watch disappears after it fires or is canceled.

```powershell
(& $ctl --pid 12345 list | ConvertFrom-Json).result.sessions |
    Where-Object { $_.notifications.automatic.failed_commands } |
    Select-Object id, window_id, label
```

## Attention inbox

Every pane in `list`, tab in `list-tabs` and window in `list-windows` or `find-window` includes an integer `unread_alerts`, including zero. The counts follow the Attention inbox. Group alerts count toward their group tab and window only. A window can also retain alerts from closed sources. These commands leave alerts unread and omit their text.

```powershell
(& $ctl --pid 12345 list | ConvertFrom-Json).result.sessions |
    Where-Object unread_alerts -gt 0 |
    Select-Object id, window_id, tab_id, unread_alerts
```

`list-alerts --window ID|@NAME [--unread] [--pane ID | --tab ID] [--filter QUERY] [--after-arrival ID] [--include-text] [--timeout SECONDS]` reads a snapshot of the Attention inbox without activating the window, marking anything read or responding to the remote application. The result includes the numeric `window_id` and up to 128 `alerts`, newest first. Use `--unread` to skip acknowledged rows.

Each alert includes `timestamp_ms` (Unix milliseconds) and `received_at` (the same instant in RFC 3339 with the Windows client’s local offset). Pane alerts retain the original event time, including events recorded before the inbox attached. Group notices use the time they reached the inbox. Each alert has a process-wide `arrival_id` (zero is valid), `unread`, `kind`, `pane` and `tab_id`. Alerts follow a moved pane and keep their IDs. A closed pane can have retained alerts with a null `tab_id`. Group alerts belong to the group tab and have a null `pane`, even when they identify a `matched_pane`. The `--pane` filter matches only the owner. Use this as a snapshot, since moving a pane can bring older alerts into another window.

The `category` identifies the event type for the inbox filter. Values are `bell`, `notification`, `command`, `ssh`, `sftp`, `output`, `program`, `recording` and `group`. The `kind` describes the destination. Pane and SFTP transfer alerts include their event `sequence`. Group runs, canaries and output checks include `run_id`, output hits add `matched_pane` and `line_id`, group login notices include `sequence` and health watches include `watch_id`. Add `--include-text` only when you want `source` and `message` previews. They may contain sensitive or remote-supplied text. Treat them as display data.

```powershell
& $ctl --pid 12345 list-alerts --window "@Build logs" --unread --filter "type:command !staging"
& $ctl --pid 12345 list-alerts --window 2 --pane 17 --include-text
& $ctl --pid 12345 list-alerts --window 2 --after-arrival 9 --filter "type:ssh | type:notification"
& $ctl --pid 12345 list-alerts --window 2 --pane 17 --filter exit:failed --after-arrival 12 --timeout 60
```

Command alerts include `exit_code` even without `--include-text`. Filter with `exit:failed` for nonzero codes, `exit:0` for success, a specific code such as `exit:137`, or `exit:unknown` for a null status. Other categories omit this field. Only [commands that trigger an alert](../guide/alerts.md#watch-output-commands-and-disconnections) appear here.

When the shell markers identify a capture, the alert also includes `command_id` and `connection_generation`. Pass both with the alert’s `pane` to [`get-command`](commands.md) to read the original output even if a later command has finished. Listing alerts never includes the captured command line or output. An unpaired alert omits both IDs. If the pane closed, reconnected or evicted the capture, treat the result as unavailable. Never retry with a newer generation.

```powershell
$inbox = & $ctl --pid 12345 list-alerts --window 2 --filter exit:failed | ConvertFrom-Json
$alert = $inbox.alerts | Where-Object { $null -ne $_.command_id } | Select-Object -First 1
if ($alert) {
    & $ctl --pid 12345 get-command --pane $alert.pane --id $alert.command_id --connection-generation $alert.connection_generation
}
```

Without `--timeout`, the command returns immediately, including when the list is empty. With `--timeout` (1–3600 seconds), it returns as soon as any retained alert matches, including a match already present. Combine it with `--after-arrival` to wait for a later alert. A change to read status or a pane moving into the selected tab can also make a retained alert match. The result is a snapshot and short-lived notices can expire before you see them.

The wait resolves the window once. Renaming it keeps the wait on the original window. Closing it or reaching the deadline returns an error. Unrelated activity does not extend the deadline. Direct clients can send `{"verb":"list-alerts","window_id":2,"unread":true,"filter":"type:ssh","timeout_seconds":30}`.

`--filter` uses the inbox search syntax against the recorded source label and message. Combine text with `type:command`, `is:read`, `is:unread`, `pane:17`, `run:3` or local dates like `on:2026-12-13`. The `before:` and `after:` date filters are exclusive. Quote a multiword query as a single argument. The filter is limited to 4096 UTF-8 bytes. Filtering does not enable `--include-text`.

`--after-arrival` excludes the supplied ID and all earlier arrivals. The first result is the newest match. Keep its ID for the next call with the same filters and GUI process. An empty result leaves your saved ID unchanged. If you need older notices moved from another window or marked unread again, omit the cursor. The inbox retains up to 128 notices. Direct clients can send `{"verb":"list-alerts","window_id":2,"filter":"type:ssh","after_arrival":9}`.

`mark-alerts-read --window ID|@NAME --arrival ID [--arrival ID ...]` marks only the specified alerts read. It leaves the window and keyboard focus alone and sends nothing to the remote application. Use the same running instance and the numeric window ID from `list-alerts`. IDs are local to that process and can repeat after a restart.

Supply 1 to 128 distinct arrival IDs. If any alert moved to another window, expired or was removed, the entire request fails without changing any alert. Read the inbox again before retrying. A successful reply includes `window_id` and `marked`, the number of newly acknowledged alerts. Repeating the same request while those alerts are retained returns zero. Direct clients can send `{"verb":"mark-alerts-read","window_id":2,"arrival_ids":[0,9]}`.

```powershell
$snapshot = (& $ctl --pid 12345 list-alerts --window 2 --pane 17 --unread | ConvertFrom-Json).result
if ($snapshot.alerts.Count) {
    & $ctl --pid 12345 mark-alerts-read --window $snapshot.window_id --arrival $snapshot.alerts[0].arrival_id
}
```
