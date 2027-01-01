# Wait for text, connections and events

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Waiting, geometry, tabs, and events](#waiting-geometry-tabs-and-events)
- [Resize, open and close](#resize-open-and-close)
- [Track SSH connections](#track-ssh-connections)
- [Read the event journal](#read-the-event-journal)

## Waiting, geometry, tabs, and events

`find-text` searches each selected pane’s retained scrollback and visible screen once. Use `--pane ID` for one pane or `--all-panes` for every pane in the process, across all its windows. The default is a case-insensitive Unicode literal. Use `--regex` for Rust regex syntax and `--match-case` to select case-sensitive matching. Both modes join soft wraps and stop at hard line breaks. Patterns can be up to 4,096 UTF-8 bytes. Use `--` before a pattern beginning with two hyphens. An alternate-screen pane searches its current screen.

Add `--whole-word` (JSON `"whole_word": true`) to exclude matches next to a Unicode word character. For example, `error` matches `error: denied` and skips `errors` and `error_count`. This works with literal text, regular expressions and `--match-case`. Counts and occurrence numbers include only the matches that pass the filter.

The JSON `panes` array is sorted by pane ID. Each row includes `pane`, `tab_id`, `window_id`, `count`, `truncated`, and `first`. A match includes a plain-text `excerpt`, a stable buffer `row` and a zero-based cell `column`. An empty result has a count of zero and `first: null`. A count of 10,000 with `truncated: true` means there are additional matches. The coordinates describe the buffer at search time and can go stale after output, resize or reconnection.

Use `--occurrence N` (JSON `occurrence`, 1 through 10,000) to request a specific match in each pane. By default, matches are numbered from the oldest retained text toward the bottom of the screen. The same scan returns `first`, `count` and an additional `occurrence` object with `number`, `row`, `column`, `excerpt` and `match`. The `match` field preserves the original spelling and omits the surrounding context. It is null if the match itself exceeds the 16 KiB preview limit. If a pane has fewer than N matches, `occurrence` is null. Without the option the original response shape is unchanged.

Use `--newest-first` (JSON `newest_first: true`) to count backwards from the bottom of each pane. The last match on the last matching line is number 1. This applies to `first`, `--occurrence` and pages, even when the oldest 10,000 hits would otherwise hide newer ones. The pane order stays the same. Each result row includes `newest_first: true` in this mode. On a growing log, new hits can shift the offset between requests.

For a list of matches from one pane, use `--limit N` (1 through 64) and optionally `--offset M` (0 through 9,999, default 0). The corresponding JSON fields are `limit` and `offset`. The offset skips that many matches. Each entry in `matches` has the same fields as `occurrence` and keeps its one-based number in the full search. The original `first` and `count` still describe the whole search.

Use `next_offset` for the next request. It is null at the end of the retained results, including at the 10,000-match cap. Check `truncated` and, for regexes, `incomplete` to see whether any results were omitted. A page and its count come from one scan. New output, resizing or lost history can change numbering between requests. Paging requires `--pane` and cannot be combined with `--occurrence`.

For one pane, add `--context N` (JSON `context`, 0 through 50) to include up to N complete logical lines before and after the first hit, the requested occurrence, or each hit on the requested page. Zero returns only the matching lines. The worker reads this text from the same buffer as the search. Without this option, replies omit `context`.

The pane’s `context` array follows screen order even with `--newest-first`. Overlapping ranges share lines. Each item contains the stable physical `row` and `last_row` (inclusive), plain `text` with soft wraps joined and concealed text masked, and `occurrences` listing the requested one-based hits that start on this line. A neighboring line can have an empty list. A missing occurrence or empty page returns an empty array. Context text is limited to 256 KiB across the request. If it or the encoded 2 MiB reply limit is exceeded, reduce `--context` or `--limit`.

Successful regex rows also include `incomplete`. It is true when the scan skipped a logical line larger than 64 KiB. An invalid pattern fails the entire request before any panes are searched.

All-pane results retain a row with an `error` for a closed, timed-out or mid-synchronized-frame pane. Other panes still return their results. A failure for an explicitly selected pane returns a CLI error. Searching preserves focus, scroll positions and any open Find queries.

```powershell
& $ctl --pid 12345 wait-for-text --pane $pane --regex --timeout 15 'fps=\d+'
& $ctl --pid 12345 resize --pane $pane --cols 170 --rows 48
$opened = & $ctl --pid 12345 open --profile play-6792 --cols 170 --rows 48 | ConvertFrom-Json
& $ctl --pid 12345 events --pane $pane --since 0
& $ctl --pid 12345 events --pane $pane --since 42 --timeout 30
```

`wait-for-text` waits on published live-screen changes; it does not poll or move
the user's scrollback. Patterns are literal UTF-8 unless `--regex` is supplied.
Regex uses Rust's regex syntax, is capped at 4096 pattern bytes and bounded compiled
size, and can match across LF-separated rows. It does not search scrollback or OCR
images. Timeout defaults to 30 seconds, range 1–3600; no match is a JSON error.
Success returns `pane`, `matched`, `generation`, `cols`, `rows`, and matching screen
`text`. It observes screen state, not every transient byte that may have appeared
between snapshots. Closing the target pane ends a pending text wait with
an error.

Pass `--screenshot PATH` to save the exact matched frame as a PNG, even if the
pane has already repainted. The reply includes `screenshot` with the absolute
`path`, `width`, and `height` in pixels. The same file replacement and rendering
rules as `screenshot` apply. A text match timeout leaves the destination
untouched. If the text matches but saving fails, the request returns a JSON error.

Pass `--after-frame N` to consider only committed frames with a generation
greater than `N`. Use the `generation` from `get-text` or a previous match
for the same process and pane. A cursor ahead of the pane's current frame is an
error. A later frame can satisfy the pattern with text that was also visible in
the baseline. Synchronized output becomes eligible when its frame commits.

Pass `--connection-generation N` to match frames from a particular live SSH
session or local process. Use the generation from `list` or
`wait-ssh-connected` with the same process and pane ID. A scoped wait fails as
soon as that connection ends or changes. On success, the reply includes
`connection_generation` as well as the frame's `generation`. Use the regular
unscoped wait to observe a pane across reconnects or to read its final screen.
`get-text` returns both generations from the same screen snapshot.

```powershell
$screen = (& $ctl --pid 12345 get-text --pane $pane | ConvertFrom-Json).result
& $ctl --pid 12345 wait-for-text --pane $pane --connection-generation $screen.connection_generation --after-frame $screen.generation --screenshot .\cockpit.png --regex 'fps=\d+'
```

## Resize, open and close

`resize` accepts the launch grid ranges. In a visible split it adjusts available dividers to reach the requested cell grid. Unzoom the focused pane before resizing it. A dimension fixed by the tab bounds, or a grid that leaves too little space for a sibling, produces a geometry error. The command keeps keyboard focus on its current pane.

Fullscreen and drop-down mode fix the outer window size. Exit that mode before resizing a visible single pane or using `open --activate` with an explicit grid. Split dividers and background panes remain available.

For a single pane it resizes an active pane's window or a
background pane's PTY without selecting the pane or activating the window. Changes
to the active grid require leaving fullscreen first. A grid that cannot fit the
current display/window constraints fails clearly; geometry may
already have changed. A resize applies to that pane. Switching to a different
profile can still restore its saved placement when tab restoration is enabled.
For a visible pane, success means the measured viewport and terminal grid both
match the request. For a background pane, success means its terminal model
accepted the new grid. A remote TUI can redraw afterward.

`open` creates an independent tab in the existing process from a saved profile.
Without `--activate`, the current tab stays selected. `--activate` selects the new
tab inside the app without requesting OS keyboard focus. Omitted dimensions use
the current window grid for the initial PTY. Activation can then restore a saved
profile size unless you specify `--cols` or `--rows`. Replies return `pane`,
`cols`, `rows`, and `active`. New
tabs may still be connecting or awaiting a native trust/authentication prompt;
scripts can inspect `list`. No command starts a new GUI process.

`close-pane --pane ID` closes one terminal pane and acknowledges after it has
been removed from `list`. It can close a background tab without selecting it, or
remove a split while keeping a surviving active pane selected. The reply contains
`pane` and `tab_closed`, which is true when the pane was alone in its tab. A
single-pane tab must be unpinned and have another tab in the same window. Closing
discards the pane's scrollback and shuts down its local process or SSH shell
channel. As with closing through the UI, an eligible closed layout can be reopened
with a fresh session. Use the pane ID returned by `open` to clean up a script's tab.

An unsaved command draft or SFTP edit blocks `close-pane`. The reply identifies
the kind of draft without including its contents. Use **Find unsaved drafts…**
in the original window to review the work before retrying. A refused close leaves
the active pane and keyboard focus alone.

## Track SSH connections

`wait-ssh-connected --pane ID [--after-generation N] [--timeout SECONDS]`
waits until an existing SSH pane reports a successful connection. The reply
contains `pane` and `connection_generation`. An already connected pane returns
immediately unless its generation is at or below `--after-generation`.
For an automatic reconnect or a manual `restart`, use the previous generation
from the same pane. A settled disconnect, a failed or stopped login, or a closed
pane returns an error. A pending login or scheduled retry can continue until the
timeout, which defaults to 30 seconds and accepts 1–3600 seconds. Use
`wait-for-text` separately when a script needs a specific remote shell prompt.

```powershell
& $ctl --pid 12345 wait-ssh-connected --pane 2 --after-generation 1 --timeout 60
```

The same pipe request is
`{"verb":"wait-ssh-connected","pane":2,"after_generation":1,"timeout_seconds":60}`.

`wait-ssh-disconnected --pane ID --connection-generation N [--timeout SECONDS]`
waits for a specific live SSH connection to end. Pass the generation from
`wait-ssh-connected` for the same pane. This works during automatic retries
and does not require enabling inbox notifications. It never initiates a disconnect.

```powershell
$login = (& $ctl --pid 12345 wait-ssh-connected --pane 2 | ConvertFrom-Json).result
$generation = $login.connection_generation
& $ctl --pid 12345 wait-ssh-disconnected --pane 2 --connection-generation $generation --timeout 600
& $ctl --pid 12345 wait-ssh-connected --pane 2 --after-generation $generation --timeout 60
```

The pipe request is
`{"verb":"wait-ssh-disconnected","pane":2,"connection_generation":1,"timeout_seconds":600}`.
The reply identifies the original `pane` and `connection_generation`, plus
the current `ssh_connection` and `current_connection_generation`. The latter
is `null` while offline. If a newer generation has already connected, the
wait returns immediately with that generation and the connected phase.
The generation is a boundary, not proof that every lower number was used.
A generation beyond the last successful login, a closed pane or a non-SSH
pane returns an error. The timeout defaults to 30 seconds and accepts
1–3600 seconds. Use `wait-pane-exit` when you need a settled exit token.

## Read the event journal

`events` returns `{"pane":1,"journal":{"events":[...],"next":42,"oldest":1,"lost":false},"restart_token":null}`.
Each event has `sequence`, Unix `timestamp_ms`, `kind`, and JSON `data`. Use the
returned `next` for the next request. `--timeout` long-polls until an event arrives
(default 0, range 0–3600). Cursors are per pane and process; a future cursor fails.
The journal retains 4096 entries and truncates data larger than 4096 serialized
bytes. `lost=true` reports eviction. Events include `bell`, `title`, `notification`,
`sound`, connection/reconnection, assets, and recording. A bell event does not imply
audible playback; inspect the `sound` outcome. See [the game protocol](../game-client-protocol.md).
The CLI allows the requested wait timeout plus 15 seconds for these replies.

Use `--kind KIND` to wait for an exact, case-sensitive kind. For example, after
saving the pane's current `journal.next` and triggering a bell, run
`events --pane 1 --since 42 --kind bell --timeout 15`. Unrelated events do not
complete the wait. Use `--kind sound` and check `data.outcome` for `played`
when playback is what the test needs to verify. With no match at the deadline,
the reply has an empty `journal.events` array. An unread history gap returns
`lost=true` immediately, with any matching retained events.

The cursor always follows the full pane journal and advances past skipped
events. Keep separate cursors if you also need to read those skipped kinds.
Closing the target pane ends a pending event wait with an error.

For SSH panes the reply also includes `ssh_connection`, an object with a
`phase` of `queued`, `connecting`, `connected`, `reconnecting`, `disconnected`,
`stopped`, or `failed`. Reconnecting includes an `attempt` number for an
automatic retry and `null` for an explicit restart. A queued pane is waiting for
a slot in a group launch. Failed includes a short
`reason`. The journal adds an `ssh-connection` event on each phase change
with the same data shape. The connection snapshot and restart token describe
the pane at reply time, including when recorded transitions have aged out.

The optional [`ssh_interruption`](inspect.md) describes the most recent
disconnect and when the pane reconnected. It is part of that current
snapshot even if `--kind` or `--since` excludes both transitions.

With **Notify on SSH disconnect** enabled for that pane, the first
`ssh-connection` event leaving an established connection also has
`"alert":"disconnected"`. Retries do not repeat it. The next successful
connection has `"alert":"restored"` if the watch stayed on. Closing a pane
disarms the watch. These optional fields belong to journal events only.

The `reconnecting` journal event records the scheduled wait's `attempt`,
`delay_seconds`, `retry_remaining_seconds`, and `will_retry`. The two time
values round up to whole seconds. When `will_retry` is false, the wait ends
at the retry deadline and the client starts no further automatic attempt.

While a direct SSH login or retry is pending, `list` and `events` also include
`ssh_attempt_token` for its pane. The `ssh-attempt` journal event carries
`attempt_token` and a `pending` flag whenever the token is offered or retired.
Use the token with the same process ID and pane ID.

```powershell
& $ctl --pid 12345 stop-ssh-attempt --pane 2 --attempt-token 4
```

An accepted stop returns `pane`, `attempt_token`, and `accepted: true`. Wait
for the pane's `stopped` phase or a `restart_token` before restarting it. A
retired token returns an error. The pane, its history, and desktop focus stay in place.

During an automatic retry wait for a direct SSH pane, `list` and `events`
include `ssh_retry_token`. Use it to start that specific retry early.

```powershell
& $ctl --pid 12345 retry-ssh-now --pane 2 --retry-token 3
```

A successful reply includes `pane`, `retry_token`, and `accepted: true`.
The `ssh-retry-wait` journal event records when each token becomes available
or retires. A successful early request retires the token with `requested: true`.
Each wait has its own token. The retry window and input behavior are the same
as for a scheduled retry.

To end a connected direct SSH shell, use the `connection_generation` from
`list` for the same process and pane.

```powershell
& $ctl --pid 12345 disconnect-ssh-shell --pane 2 --connection-generation 4
```

The reply includes `pane`, `connection_generation`, and `accepted: true`.
The pane journals `ssh-disconnect-requested` with that generation. Wait for
its `restart_token` with `wait-pane-exit` before starting a fresh shell. A
stale generation is rejected. Deliberate disconnect leaves the pane, scrollback, and focus in
place and skips automatic reconnect. Other shells on the same authenticated
transport can continue.

A live shell's integration start marker adds a `command-started` event to the pane's
journal. Its data contains `id`, `connection_generation`, `start_token`, and
`started_unix_ms` from the first observed start. Wait for it with
`events --pane ID --since CURSOR --kind command-started --timeout SECONDS`.
The journal records starts even when a command starts and finishes in one
read. Duplicate markers during the same capture produce one event. The ID
identifies the completed capture in that generation if the shell finishes it.
If the capture is abandoned before completion, the next command can reuse
that ID. Event data contains metadata only.

A command completion watch armed in the GUI adds one `command-finished` event to
the originating pane. Its data is `{"exit_code":17}` for a reported status or
`{"exit_code":null}` when the shell supplied none. Command lines and output stay
out of this event.

Automatic command alerts include integer `duration_ms`. **Notify for long commands**
matches commands that ran for at least the profile’s [minimum duration](../guide/alerts.md#watch-output-commands-and-disconnections)
(`long_command_seconds`, default 10). **Notify for failed commands**
matches an unambiguous command with a nonzero exit code, even if it finished
quickly. A completion that matches several rules or a one-shot watch produces
a single event.

A one-shot **Panes → Notifications → Output notifications** watch adds `pane-output` with
`{"connection":1}` on the next nonempty chunk, or `pane-quiet` with
`{"connection":1,"seconds":10}` after the selected interval without terminal
bytes. The connection number identifies the source generation. Neither event
contains terminal text. Cancellation and disconnect discard a pending watch.

The program input and completion choices in **Output notifications** emit one
`pane-program` event, for example `{"connection":1,"status":"needs-approval"}`.
Input requests use `needs-approval`, `needs-answer`, `needs-sign-in` or `waiting`.
Completion uses `done` or `error`. These reflect the pane's OSC 7501 status.
The event omits application names, titles and messages.

The bell in **Find** records one `pane-match` event with `{"connection":1}`
when a completed line matches. A repeating watch records the same event for
the first hit and then at most once per configured interval. Skipped hits
are never replayed. The event omits the query and terminal text.

**Pause on next process match** and **Pause on next earlier process match** in [SSH Health](../guide/processes.md#find-linux-processes) record one `ssh-process-match` event when the list pauses. The data contains only the SSH connection generation and the number of matching processes, for example `{"connection":1,"count":2}`. The count covers the watched list only. Parent rows shown for context are excluded. A manual pause, viewing a retained result or resuming does not emit another event.

A [descriptor watch](../guide/processes.md#descriptors-and-sockets) emits one `ssh-descriptor-limit` event when it pauses on a new complete count at or above 90% of the process’s soft limit. For example, `{"connection":1,"pid":42,"count":58,"soft_limit":64}` reports 58 open descriptors for PID 42 on SSH generation 1. The event omits process names, command lines and file paths. A manual pause or opening a saved snapshot emits no event.

[**Pause on health spike…**](../guide/health.md#pause-on-a-spike) emits one `ssh-health-spike` per hit. For example, `{"connection":1,"metric":"core","core":12,"percent":97,"limit":95}` reports CPU 12. The other percentage metrics are `cpu` (whole host), `ram`, `swap`, `root` (space used on `/`) and `root-inodes` (inodes used on `/`). The `mount` and `mount-inodes` metrics also include a numeric `mount_id` without a filesystem path. For example, `{"connection":1,"metric":"mount-inodes","mount_id":22,"percent":100,"limit":95}` means mount 22 ran out of inodes. Only `core` includes the logical CPU number. An OOM event reports the increase as `{"connection":1,"metric":"oom","count":2}`. No process names, host addresses or sampled history are included.

For **New packet errors or drops**, the event identifies the interface by its Linux index and reports the increases since the preceding comparable sample. For example, `{"connection":1,"metric":"packet-problems","ifindex":7,"receive_errors":0,"receive_drops":6,"transmit_errors":0,"transmit_drops":0}` means six newly dropped incoming packets. Interface names stay out of the event.

For `swap-in`, `swap-out` and `major-page-faults`, divide `rate_thousandths` and `limit_thousandths` by 1,000 to get pages or faults per second. For example, `{"connection":1,"metric":"swap-out","rate_thousandths":400,"limit_thousandths":200}` reports a final interval of 0.4 pages/s against a 0.2 pages/s limit.

For `network-rx` and `network-tx`, the event reports the interface index, the received or transmitted bytes per second in the final matching interval and the limit. For example, `{"connection":1,"metric":"network-rx","ifindex":7,"bytes_per_second":12582912,"limit_bytes_per_second":10485760}` means incoming traffic reached 12 MiB/s against a 10 MiB/s limit.

For `disk-busy`, the event identifies the device by major and minor numbers. For example, `{"connection":1,"metric":"disk-busy","major":8,"minor":0,"percent":91,"limit":75}` means device `8:0` was busy for 91% of the final matching interval against a 75% limit. The event omits the device name and disk sequence.

For `disk-read-wait` and `disk-write-wait`, the event gives the average wait per completed read or write in the final matching interval. For example, `{"connection":1,"metric":"disk-read-wait","major":8,"minor":0,"wait_micros":3500,"limit_micros":2125}` means reads on device `8:0` averaged 3.5 ms against a 2.125 ms limit.

For available RAM, `{"connection":1,"metric":"ram-available","available_bytes":805306368,"limit_bytes":1073741824}` means the host had 768 MiB available against a 1 GiB minimum. The alert fires at or below that minimum.

For available space, `{"connection":1,"metric":"mount-free","mount_id":22,"available_bytes":1024,"limit_bytes":2048}` reports the reading and limit in bytes. For free inodes, `{"connection":1,"metric":"mount-free-inodes","mount_id":22,"free_inodes":0,"limit_inodes":0}` reports counts. Both fire at or below the specified limit and omit the mount path.

For [pressure stalls](../guide/health.md#inspect-linux-pressure-stalls), the same event reports the 10-second average in hundredths of a percent. For example, `{"connection":1,"metric":"pressure","series":"io_full","basis_points":51,"limit_basis_points":50}` means 0.51% reached a 0.50% limit. Valid series are `cpu_some`, `memory_some`, `memory_full`, `io_some` and `io_full`.

**Pause on next matching Docker event** in [Docker or Compose activity](../guide/docker.md#container-details-and-activity) emits one `ssh-docker-activity-match` when the live list stops at a match. Its data contains only the current SSH generation, for example `{"connection":1}`. Event contents and the filter stay out of the journal.

**Pause on next match** in a live SSH Health log or SFTP file emits one `ssh-log-match` event when the reader pauses. For example, `{"connection":1,"source":"health","line":5}` identifies the fifth line since this follow began. The `sftp` source counts from the beginning of the current file and restarts at line 1 after rotation. This event omits the query, line text, unit and path. A manual pause, ordinary search or cancelled watch emits no match event.

```powershell
w11term-cli --pid 12345 events --pane 3 --kind ssh-process-match --since 0 --timeout 30
```

When an SFTP drawer transfer or batch ends, the originating pane records one
`sftp-transfer` event. The data includes `transfer_id`, `outcome`, the
`message` describing the result, and a `background` flag. Results with `background: true` also appear
in the Attention inbox.

When a direct SSH shell or local program finishes, a restartable pane emits
`pane-exited` with `{"exit_token":1}`. The top-level `restart_token` in the
events result identifies its current exit, even if the event has aged out.
Use that token with the same process and pane ID to restart the program in
place. Each exit can be claimed once. Live and reconnecting panes have a
null token. The restart reply acknowledges the request. Use
`wait-ssh-connected` for the new SSH generation or `wait-for-text` for an
application prompt.

`wait-pane-exit --pane ID [--after-exit-token N] [--timeout SECONDS]` waits for
an SSH session or local program to end and publish its final screen.
The reply contains `pane`, `exit_token`, and `restart_token`, plus the final
`ssh_connection` phase for SSH panes. A `null` restart token means the
program cannot restart in that pane. An already ended pane returns immediately
unless its exit token is at or below `--after-exit-token`. That option lets
scripts wait for a later exit after a restart. Automatic SSH retries keep the
wait pending. Replay and demo panes, closed panes, and a request for a newer
exit from a pane that cannot restart return errors. The timeout defaults to
30 seconds and accepts 1–3600 seconds.

```powershell
$exitReply = & $ctl --pid 12345 wait-pane-exit --pane $pane --timeout 60 | ConvertFrom-Json
if ($exitReply.ok -and $null -ne $exitReply.result.restart_token) {
    & $ctl --pid 12345 restart --pane $pane --exit-token $exitReply.result.restart_token
}
```

```json
{"verb":"wait-for-text","pane":1,"pattern":"fps=\\d+","regex":true,"timeout_seconds":15}
{"verb":"wait-for-text","pane":1,"connection_generation":2,"after_frame":35,"screenshot_path":"C:\\tests\\ready.png","pattern":"ready","timeout_seconds":15}
{"verb":"resize","pane":1,"cols":170,"rows":48}
{"verb":"open","profile":"play-6792","cols":170,"rows":48,"activate":false}
{"verb":"close-pane","pane":3}
{"verb":"events","pane":1,"since":42,"kind":"bell","timeout_seconds":30}
{"verb":"wait-pane-exit","pane":1,"after_exit_token":1,"timeout_seconds":30}
{"verb":"restart","pane":1,"exit_token":1}
```
