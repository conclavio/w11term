# Inspect live panes and running commands

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Live pane inspection](#live-pane-inspection)
- [Waiting for pane activity](#waiting-for-pane-activity)
- [Running command output](#running-command-output)

## Live pane inspection

`inspect --pane ID` reads the selected pane’s local terminal parser once. It works on background and read-only panes and preserves keyboard focus. During a synchronized update, `inspect` can already show the new modes while `get-text` still returns the last committed screen.

When a pane has automatic alerts or one-shot watches, the reply includes the same [`notifications` object as `list`](instances.md#armed-notifications). Reading a watch leaves it armed.

```powershell
$reply = & $ctl --pid 12345 inspect --pane $pane | ConvertFrom-Json
if (!$reply.ok) { throw $reply.error }
$modes = $reply.result
"$($modes.cols) × $($modes.rows) cells, $($modes.pixel_width) × $($modes.pixel_height) pixels"
if ($modes.in_band_resize) { 'This pane has subscribed to resize reports.' }
```

The reply includes `pane`, `connection_generation`, `cols`, `rows`, `pixel_width`, `pixel_height` and `dpi`. Pixel dimensions describe the drawable text area. An unavailable measurement is zero. The booleans `alternate_screen`, `bracketed_paste`, `synchronized_output` and `in_band_resize` reflect the modes at the time of the read.

When the current shell has reported a directory, `inspect` includes its latest
`reported_directory` URI, such as `file://host.example/srv/build%20work`.
The field is absent before the first report, after the report clears, or
after the shell disconnects. This is parser data and can identify a different
host, contain percent escapes or precede the committed screen. Treat it as
untrusted text. To start another shell on the same login, use
`open-ssh-shell --current-directory` with the pane ID and connection generation
so w11term checks the reported host and path.

For a live shell that emits supported integration markers, `running_command`
appears after the command start marker. It contains `id`, `start_token`, `command`,
`reported_directory`, `started_unix_ms`, `elapsed_ms` and `baseline`. The command line
and initial directory can be `null`. Elapsed time uses the local monotonic
clock. The command remains visible through alternate-screen programs and the
field clears when completion, a new prompt, reset, or disconnect ends the
observation. When the shell finishes normally, the capture uses the same ID
in `list-commands` for this pane and connection generation.

`running_command.baseline` uses the same earlier timed successes as
`command-runs` for the exact command and starting directory on this pane and
connection. It includes `count`, `median_ms`, `nearest_id`, `fastest_id` and
`slowest_id`. The live `delta_ms` equals `elapsed_ms - median_ms`. A negative
value means the command hasn't reached the median yet. The median and delta can
include half a millisecond. With no matching samples the count is zero
and the other baseline fields are `null`.

SSH panes also include `ssh_connection`, with the same phase and optional reason or retry attempt as `list`. While a shell is opening, `ssh_progress` reports the current `step`, `host`, `port` and `user`. A one-based `jump` identifies a ProxyJump hop. Its absence identifies the destination. A connection that ends in failure during an endpoint operation retains that step. Steps are `opening-tcp`, `opening-jump-channel`, `key-exchange`, `authenticating`, `opening-session-channel`, `requesting-terminal` and `preparing-remote-program`. Each observed step also appears in the pane's event journal as `ssh-step`. Local and replay panes omit these SSH fields.

After an established SSH session ends, `inspect`, `events` and the pane in `list` include `ssh_interruption`. Its `count` is the number of disconnects for this pane, including manual ones. For the most recent interruption, `connection_generation` identifies the connection that ended and `started_unix_ms` gives the time of the disconnect. The monotonic `elapsed_ms` increases while `in_progress` is true, including any retries or time waiting for a manual restart. It freezes at the next successful connection. Initial login failures do not count.

After recovery, `restored_unix_ms` gives the Windows time of the successful login. It is absent during an outage. Both timestamps are Unix milliseconds from the client clock. Use them to locate the [corresponding journal windows in SSH Health](../guide/health.md). Use `elapsed_ms` for the duration because the clock can change during a disconnect.

A connected SSH pane also reports `ssh.destination` and `ssh.jump_hosts`, ordered from the first jump toward the destination. Each peer contains `host`, `user`, `port`, the verified SHA256 `key_fingerprint`, and `host_key_alias` when configured. The `ssh` object is available only while that pane has an authenticated connection.

Each peer's `initial_algorithms` reports `key_exchange`, `host_key`, `cipher`, and the boolean `strict_key_exchange` from the first key exchange on that transport. `host_key` includes the SSH certificate algorithm suffix when a certificate was presented. Panes that share a transport report the same initial algorithms. Reopening the transport uses the next connection's negotiation.

Each peer's `authentication` reports the completed user authentication. The `method` is `none`, `password`, `keyboard-interactive`, or `public-key`. With `public-key`, `source` is `file` or `agent`, and `key_fingerprint` identifies the accepted user key. An OpenSSH user certificate adds `certificate_authority_fingerprint`. The optional `additional_methods` array lists successful password or keyboard-interactive steps in order. These fields describe the authenticated transport and are shared by all panes that use it.

While the pane has an active SSH transport, `inspect` reports `ssh_transport` with its numeric `id` and a sorted `pane_ids` list, including the inspected pane. Match it to `ssh_transport_id` in `list` to find other panes on the same authenticated connection across the process's windows. Independent logins have different IDs, even for the same profile. A fresh transport gets a new ID. These fields are omitted when the pane has no active SSH transport.

For a connected SSH pane, `inspect` also reports `ssh_setup` for this pane’s current login. The snapshot uses local observations and sends nothing to the host. For example, this login updated the dotfiles, found the tool bundle current and skipped the managed PATH change.

```json
{"connection_generation":7,"dotfiles":{"status":"updated"},"tools":{"status":"current","path":"skipped"},"shell_markers":"command"}
```

- `connection_generation` matches the enclosing inspection. A reconnect starts a new set of results. Disconnected, local and replay panes omit `ssh_setup`.
- `dotfiles.status` and `tools.status` describe login sync. Each can be `updated`, `current`, `held` (paused by a manual change), `skipped`, `unconfirmed` or `not-run` (an alternate startup path). An absent section means this login recorded no result for that bundle. Later manual installations do not change these outcomes.
- `tools.path` reports `updated`, `current` or `skipped` when a managed PATH outcome was recorded. Inspect omits bundle names, file paths and diagnostic text from `ssh_setup`. For failure details, check the matching generation of the `dotfiles-sync` or `tool-bundle-sync` event.
- `shell_markers` reports the strongest evidence since the shell’s last reset. Values are `absent`, `reset`, `regex-only`, `partial`, `prompt` and `command`. A prompt regex alone does not enable command history. `command` means the shell marked the start of command output. Use `wait-command` to verify completion. Panes without shell tracking omit this field.

`mouse` contains the booleans `click`, `drag` and `motion`, and an `encoding` of `x10`, `utf8`, `sgr` or `sgr-pixels`. `keyboard.encoding` is `xterm`, `csi-u`, `win32` or `kitty`. `keyboard.flags` is the numeric kitty keyboard protocol bitmask, or zero for other encodings.

When xterm modified-key reporting or its alternate format is enabled, `keyboard.modify_other_keys` is the active level from 0 through 3 and `keyboard.format_other_keys` is `xterm-27` or `csi-u`.

## Waiting for pane activity

Use `wait-for-activity` on a connected SSH or local pane. A state filter matches the current report immediately or waits for the first matching change. Only `--state waiting` accepts `--request permission|question|auth`. The timeout defaults to 30 seconds and accepts 1–3600 seconds.

```powershell
& $ctl --pid 12345 wait-for-activity --pane $pane --state waiting --request permission --timeout 60

# Take a baseline before starting work. Even a brief error can then be observed.
$session = (& $ctl --pid 12345 list | ConvertFrom-Json).result.sessions | Where-Object id -eq $pane
# Start work in that pane here.
& $ctl --pid 12345 wait-for-activity --pane $pane --state error `
    --after-activity $session.activity_id --connection-generation $session.connection_generation
```

With `--after-activity N`, the command searches changes strictly after N in order before waiting for new reports. Omit `--state` to get the next change of any kind, including a clear. The result contains `pane`, `connection_generation`, `activity_id` and `activity` (null on a clear). Pass the returned ID to the next wait. A pipe request can look like this.

```json
{"verb":"wait-for-activity","pane":7,"state":"waiting","request":"auth","after_activity":12,"connection_generation":3,"timeout_seconds":60}
```

Each pane keeps the last 128 changes to its effective status, separate from the event journal. Repeated identical reports and changes to free-form messages do not advance the cursor. Updates within a single terminal output batch can coalesce. A wait stays on one connection and fails on disconnect or closure. `--connection-generation` also guards against reconnects before the wait starts. A future, expired or previous-connection cursor returns an error. Read `list` again to get a fresh baseline. These reports are program hints. Use `wait-command` for shell command completion.

## Running command output

`get-running-output --pane ID --start-token TOKEN` reads a bounded sample from
one active command. Take the token from `inspect.result.running_command.start_token`
or from the same pane's `command-started` event. The token is valid only for that
capture in the running w11term process. A capture can reuse its history ID after
an abandoned or repeated start marker. A new start has a new token. Use
`inspect` to find the current token after a replacement.

```powershell
$inspection = & $ctl --pid 12345 inspect --pane $pane | ConvertFrom-Json
$token = $inspection.result.running_command.start_token
if ($inspection.ok -and $token) {
    & $ctl --pid 12345 get-running-output --pane $pane --start-token $token
}
```

The reply includes `pane`, `id`, `connection_generation`, `start_token`, and
`state`. With `state: "ready"`, `text` contains up to six primary-screen rows
joined with LF, including the current unfinished line. An empty string means
there is no text in the sample. `earlier_omitted` marks rows outside the sample,
and a trailing ellipsis marks a shortened line. `"updating"` indicates an
uncommitted synchronized update. `"alternate-screen"` indicates that an
application is using the alternate screen. `"unavailable"` indicates that
the active capture's output range could not be located. Those three states
omit `text`. A finished, replaced, wrong-pane, or disconnected token returns
an error. Use `get-command` for a completed capture's retained output.

The read preserves focus and scroll position, including on background and
read-only panes. The equivalent pipe request is
`{"verb":"get-running-output","pane":2,"start_token":27}`.

`wait-running-output --pane ID --start-token TOKEN [--regex] [--match-case]
[--timeout SECONDS] [--] TEXT` waits for a completed logical line in that
same active command. It checks retained output first, then watches lines as
the parser receives them. Soft wraps are joined, and the shell's completion
marker makes the final line eligible even without a newline. Matching is a
case-insensitive literal search by default. It runs on parsed primary-screen
output independently of when a synchronized update is painted.

The timeout defaults to 30 seconds and accepts 1–3600. A match returns
`pane`, `id`, `connection_generation`, `start_token`, and the matched line
as `text` without its newline. If the capture ends without a match, is
replaced, or disconnects, the wait fails immediately. An already stale token
is rejected. Each scan can read at most 128 physical rows and 1,024 UTF-8 bytes
per logical line. Dropped or reflowed rows and overlong lines return an
incomplete-output error. Alternate-screen contents are excluded.

The pipe request uses `verb: "wait-running-output"` with `pane`,
`start_token`, and `pattern`. Optional fields are `regex`, `match_case`,
and `timeout_seconds`. It uses the same wait capacity as `wait-for-text` and
leaves focus, scroll position, and shell input in place.

`interrupt-command --pane ID --start-token TOKEN` sends Ctrl+C to that
observed running command on native SSH or local ConPTY. Take the token from
`inspect` or `command-started`. It works on a background pane and uses the
pane's negotiated keyboard encoding. The worker checks that the pane accepts
input, then the transport rechecks the queued interrupt against the client's
latest observed capture before writing. A newer interrupt request for the same
pane supersedes an older request still waiting to write.

The result contains `pane`, `start_token`, and `sent: true`. This confirms
the transport write. Use `wait-command --start-token` to check whether the
shell reports completion and which exit status it returns. Read-only panes,
authentication prompts, stale tokens, and disconnections produce errors.
The equivalent pipe request is
`{"verb":"interrupt-command","pane":2,"start_token":27}`.
