# Read, compare and wait for completed commands

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Completed shell commands](#completed-shell-commands)
  - [Compare retained command output](#compare-retained-command-output)
  - [Wait for a completed command](#wait-for-a-completed-command)

## Completed shell commands

`list-commands --pane ID` reads the pane’s OSC 133 or OSC 633 command history. It
returns `pane`, `connection_generation`, `latest_id`, and a `commands` array,
newest first. Use `latest_id` as the wait cursor even if a filter or terminal
reset leaves the listing empty. It starts at zero. Each entry
contains `id`, `command`, `reported_directory`, `exit_code`, and `output_available`. The array is empty
until the shell marks a completed command. A missing command line or exit status
is JSON `null`. Listing transfers only this metadata and preserves keyboard focus
and the scroll position.

The command comes from the shell’s OSC 133 C `cmdline_url` field when
available, including whitespace and line breaks. Otherwise it comes from
visible text between the B and C markers. When those input cells contain
concealed text (SGR 8), the fallback command is unavailable. An explicit
command line reported by the shell remains unchanged. Both running and
completed output omit concealed cell contents and preserve the column
spacing between visible characters.

Both `list-commands` and `get-command` include `reported_directory`. This is the
shell’s file URI from the start of that command, or JSON `null` if unavailable.
The value is the original shell report, including its authority and escapes.
To inspect the most recent command's folder on a direct SSH connection, let
the GUI check and decode that report by command ID.

```powershell
$listing = & $ctl --pid 12345 list-commands --pane 42 | ConvertFrom-Json
if (!$listing.ok) { throw $listing.error }
$entry = $listing.result.commands[0]
if (!$entry) { throw 'No retained commands' }
& $ctl --pid 12345 open-ssh-shell --pane 42 --connection-generation $listing.result.connection_generation --command-directory $entry.id
```

Both commands also include `started_unix_ms`, `finished_unix_ms`, and
`duration_ms`. The timestamps use the Windows client's clock. Duration uses
monotonic time between the observed shell markers, through the next prompt
when it closes a capture without an explicit finish marker. Start time and
duration are JSON `null` when there is no command start marker.

Use `--status failed` for nonzero exit codes, `--status succeeded` for zero, or
`--status unknown` when the shell omitted the exit code. The default is `all`.
Filtered listings keep the original IDs, generation, latest ID, and newest-first order.

Use `find-command-output` to search the retained output of completed commands,
including captures whose original text has since left scrollback. To find the
first ten lines containing an error or timeout from failed commands, run

```powershell
$report = & $ctl --pid 12345 find-command-output --pane 42 --status failed --regex --limit 10 'error|timed out' | ConvertFrom-Json
if (!$report.ok) { throw $report.error }
$report.result.matches | Format-Table id, exit_code, line, text
```

The default search is case-insensitive literal text. Add `--match-case` for
case sensitivity or `--regex` for a regular expression. A pattern can contain
up to 4,096 UTF-8 bytes. Place `--` before a pattern that begins with dashes.
Matching runs separately on each logical output line. A line appears once
even if several words match. The reply orders commands newest first and
lines within each command from the start, with one-based line numbers.
Blank lines count. Command names and directories are excluded from the search.

The reply includes `pane`, `connection_generation`, `latest_id`, the counts
`searched_commands`, `matched_commands` and `total` matching lines, plus
`unavailable_ids` for commands whose output could not be captured. The same
`--status` filters apply. Pass `--connection-generation N` to reject a changed
login. Add `--id ID` with that generation to search just one retained command.

`--limit` accepts 1–64 matching lines and defaults to 32. Each page contains
up to 256 KiB of line text. If one line alone exceeds that limit, use
`get-command --output-file` for the indicated ID. To continue, pass
`next_offset` as `--offset` until it is null. Each page reads a fresh snapshot.
Keep the same generation and restart at offset zero if `latest_id` changes.

Add `--context N` (0–50 lines on each side) for a `context` array in
the same reply. Each row carries its command `id`, one-based `line`, full
`text` and a `selected` flag. Only matches on this page are selected.
The result joins overlapping ranges, keeps blank lines and stops at each
command boundary. Paging still counts matching lines. The 256 KiB text
budget covers both arrays. Reduce the page size or context on a size error.

```powershell
$report = & $ctl --pid 12345 find-command-output --pane 42 --context 2 'timed out' | ConvertFrom-Json
if (!$report.ok) { throw $report.error }
$report.result.context | Format-Table id, line, selected, text
```

To get the latest command’s output, pass its ID and the generation from the same
listing. A generation of zero is valid.

```powershell
$historyReply = & $ctl --pid 12345 list-commands --pane $pane | ConvertFrom-Json
if (!$historyReply.ok) { throw $historyReply.error }
$history = $historyReply.result
if ($history.commands.Count -gt 0) {
    $id = $history.commands[0].id
    $reply = & $ctl --pid 12345 get-command --pane $pane --id $id --connection-generation $history.connection_generation | ConvertFrom-Json
    if (!$reply.ok) { throw $reply.error }
    if ($null -ne $reply.result.output_error) { throw $reply.result.output_error }
    $reply.result.output
}
```

### Inspect repeated runs

`command-runs --pane ID --id ID --connection-generation N` returns the timing
history for one retained capture. It uses the same full command line and
reported directory as [Run history](../guide/history.md). Case and whitespace
matter. Two absent directory reports match. Results stop at the selected run.

```powershell
$history = & $ctl --pid 12345 list-commands --pane 42 | ConvertFrom-Json
if (!$history.ok) { throw $history.error }
$latest = $history.result.commands[0]
if (!$latest) { throw 'No retained commands' }
$runs = & $ctl --pid 12345 command-runs --pane 42 --id $latest.id --connection-generation $history.result.connection_generation | ConvertFrom-Json
if (!$runs.ok) { throw $runs.error }
$runs.result.runs | Format-Table id, exit_code, duration_ms
$runs.result.baseline
```

The pipe verb `command-runs` requires `pane`, `id` and `connection_generation`.
It returns those fields and the following two values, omitting command lines,
paths and output. A missing command line, expired capture or changed connection
returns an error.

- `runs` lists `id`, `finished_unix_ms`, `duration_ms`, `exit_code` and
  `output_available` from oldest to newest. A missing duration is null.
- `baseline.count` counts **earlier** timed runs with exit code zero.
  `median_ms` is their median. `delta_ms` is the selected duration minus
  that median, positive for a slowdown. Both can include half a millisecond.
  `nearest_id`, `fastest_id` and `slowest_id` identify real captures from
  those samples. The most recent capture wins ties. With no samples, the count
  is zero and all other baseline fields are null. An untimed selection leaves
  the delta null even if there is a baseline.

### Compare retained command output

`compare-command-output` compares completed captures without running a command.
Choose the pane, ID and connection generation from one `list-commands` reply.
Generation zero is valid. Pick one reference from the following options.

| Reference | Selection |
| --- | --- |
| `--previous` | Previous run of the exact same command in the same reported directory on this connection |
| `--previous-success` | Most recent earlier run matching those conditions with exit code zero |
| `--against-run nearest-median` | Earlier timed success closest to the median elapsed time |
| `--against-run fastest` | Fastest earlier timed success |
| `--against-run slowest` | Slowest earlier timed success |
| `--against-id ID` | Specific retained capture on the same pane and connection |
| `--against-id ID --against-pane P --against-connection-generation N` | Specific retained capture from a separate listing, including a different host |
| `--against-comparison PATH --side before\|after` | Reference or current capture in an existing command comparison, even after its pane closes |
| `--against-file PATH --expect-exit-code N` | Local UTF-8 reference and the expected numeric shell exit code |
| `--against-file PATH --output-only` | Local UTF-8 reference, comparing the text alone |

The three `--against-run` choices use the [same samples as run history](#inspect-repeated-runs).
For example, if two earlier successes took 100 and 150 ms, their median is
125 ms. Both runs are equally close, so the more recent one supplies the
output, exit status and duration. The difference and any duration limit use
that **actual run**. The pipe accepts `"against":{"kind":"timed-run","choice":"nearest-median"}`
with the same choices. A missing baseline or unavailable chosen output is an error.

For automatic selection, two missing directory reports match each other.
The full command must be present, including its original case and whitespace.
Both captures must have retained output. An empty capture is valid.

```powershell
$history = & $ctl --pid 12345 list-commands --pane 42 | ConvertFrom-Json
if (!$history.ok) { throw $history.error }
$latest = $history.result.commands[0]
if (!$latest) { throw 'No retained commands' }
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --previous-success --require-match
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --against-comparison .\known-good.w11diff --side after --require-match --save-comparison .\today.w11diff
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --against-file .\expected.txt --expect-exit-code 0 --ignore-line-endings --require-match
```

The JSON reply identifies live captures by pane, generation and command ID,
with exit status, timing, line count and byte count. For a saved reference,
`before` reports `kind: "comparison"`, the selected `side`, its recorded exit
code and counts. It omits the source path and labels. Both forms exclude command lines
and output text. `first_difference` is null or the first differing line number
and reason. Use `--ignore-line-endings` to ignore line ending differences.
Add `--ignore-timestamps` (pipe field `ignore_timestamps`) to compare messages
without leading zone-qualified timestamps, as in `compare-text-files`.
Use **Ignore timestamps** in Command history to review the same messages
with their original line numbers and exit codes.
`exact_output_matches` checks the original bytes. Both options leave exit
status checks and the saved output unchanged.
`matches` normally requires both `output_matches` and `exit_codes_match`. Two missing
exit codes compare equal and provide no evidence of success.

The reply includes `before.duration_ms` and `after.duration_ms`. The signed
`duration_delta_ms` is the selected duration minus the reference duration.
A positive value means the selected run took longer. A zero is a measured
result. A missing start marker, a local text file or an older archive can
leave a duration unavailable. If either side is missing, the delta is JSON
`null`. By default timing has no effect on `matches`.

Use `--output-only` to ignore exit codes. The reply still reports any
known status difference and sets `exit_codes_compared` to false. Older
command archives and plain pane comparisons have no structured exit codes.
They require `--output-only`, report a null `exit_codes_match` and produce
a text-only archive if saved again. File comparisons cannot supply command
references. For pipe requests, use an absolute path and `"output_only":true`
when appropriate.

A local text reference must be a regular UTF-8 file of up to 256 KiB
without NUL bytes. Empty files are allowed. Supply exactly one of
`--expect-exit-code N` or `--output-only`. The reply identifies the
reference with `before.kind` set to `file`, its byte and line counts and
the expected exit code, or null for text alone. It omits the input path.
An unknown shell status never matches a numeric expectation. If you save
the comparison, it keeps the original file text and any explicit exit
expectation for offline checks.

With `--require-match`, a completed comparison exits 0 for a match or 2 for a
difference. Without a match requirement or a timing limit, both results exit 0.
An unavailable capture, changed generation or other error exits 1.

To catch a slower command even when the output and exit status match, set a
maximum increase in milliseconds. For example, allow an extra 250 ms and
save the captures so you can try a tighter limit offline.

```powershell
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --previous-success --max-duration-increase-ms 250 --save-comparison run.w11diff
& $ctl check-file-comparison run.w11diff --max-duration-increase-ms 100
```

`--max-duration-increase-ms N` implies `--require-match`. The limit is inclusive.
A faster run counts as zero increase. The pipe field is `max_duration_increase_ms`.
The result adds `duration_check` with `maximum_increase_ms`, `increase_ms` and
`outcome`. If both durations are available, the timing outcome is `passed` or
`exceeded`. Exceeding the limit or failing the text or exit-code comparison
sets `matches` to false and exits 2. With either timing missing, the check is
`inconclusive`, `increase_ms` is null, `matches` is false and the CLI exits 1.
`--output-only` ignores exit codes and keeps the requested timing check.
A plain `--against-file` reference has no timing and rejects this option.
The saved file contains the observations, so each replay can use a different limit.

Add `--save-comparison PATH` to keep both full outputs as a reopenable
`.w11diff` file, including when `--require-match` reports a difference.
The CLI requires a new path. The pipe accepts an absolute `save_comparison`
path and returns `saved_comparison` after the file is published. Each side
can contain up to 256 KiB. Larger captures still support direct comparison
without an archive. Use `get-command --output-file` to save them separately.

The file contains the original output text, which can be sensitive. Labels
identify the pane, connection generation, capture ID and reported exit code.
The file omits separate command, directory and host fields. Open it with
`w11term --open-file-comparison run.w11diff` or recheck it offline
with `w11term-cli check-file-comparison run.w11diff --require-match`.
The offline check uses the saved `command_exit_codes` pair, never the labels.
New command archives also retain `command_durations_ms` in reference and
selected order. Offline checks use the recorded durations, including when
the two outputs are identical.
It reports `output_matches`, `exit_codes_match` and each side's `exit_code`.
Two unknown statuses match each other. An unknown status differs from any
known status. A status-only difference leaves `first_difference` null.
`exit_codes_compared` is false with `--output-only` or when the pair is
absent. In the latter case `exit_codes_match` is null.

```json
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"previous-success"}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"capture","pane":7,"connection_generation":3,"id":5}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"comparison","path":"C:\\checks\\known-good.w11diff","side":"after"}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"file","path":"C:\\checks\\expected.txt","expected_exit_code":0}}
```

### Wait for a completed command

To wait for a new completion, read the cursor before triggering the command.
`wait-command` returns the first completed capture after that cursor in the
same generation, with the same fields as `get-command`. A command that has
already finished since the cursor was read is returned immediately. The shell
exit code is in `result.exit_code`, and a successfully retrieved capture
returns CLI exit code zero even when the shell command failed.

```powershell
$cursor = & $ctl --pid 12345 list-commands --pane $pane | ConvertFrom-Json
if (!$cursor.ok) { throw $cursor.error }
# Trigger the shell command here.
$completion = & $ctl --pid 12345 wait-command --pane $pane --after-id $cursor.result.latest_id --connection-generation $cursor.result.connection_generation --timeout 60 | ConvertFrom-Json
if (!$completion.ok) { throw $completion.error }
$completion.result.exit_code
```

Add `--command TEXT` to wait for the first capture with that exact recorded
command line. Matching is case-sensitive and preserves spacing and line
breaks. Captures whose shell integration supplied no command line are skipped.
The cursor still advances past inspected captures, and a gap in uninspected
history remains an error.

To wait for a specific command, use the `start_token` from `inspect` or the
pane's `command-started` event.

```powershell
& $ctl --pid 12345 wait-command --pane $pane --start-token $token --timeout 60
```

This form returns the exact capture when the parser receives its completion
marker. If it already completed, the reply comes from retained history and
is available even after the shell exits. The result includes `start_token`
along with the usual command fields. Replacement, reset, disconnection before
completion, and expired history produce errors. Use `--start-token` on its own
as the command selector. It is exclusive with `--after-id`,
`--connection-generation`, and `--command`.

Use `--require-success` to make the CLI exit 0 for shell exit code zero,
2 for a nonzero or unknown shell exit status, and 1 if the wait or file save
fails. The JSON reply and any requested output file are available for exit 2.
This flag affects the CLI process and is independent of the pipe request.

Both forms default to 30 seconds and accept 1 to 3600 seconds. The cursor-based
wait fails if the pane closes, its SSH connection ends, or the next capture has already fallen
out of the retained history. After a gap or reconnect, take a new cursor with
`list-commands`. Use a pane dedicated to the script if it needs to attribute
the next completion to a particular input.

Add `--output-file PATH` to either `get-command` or `wait-command` to save
the captured text as UTF-8 without a BOM. The file preserves the capture's
line endings and trailing whitespace. The CLI resolves relative paths from
its current directory. The destination directory must already exist.

The reply still includes the command metadata and exit code. It sets
`output` to `null` and returns `output_file` with the absolute `path` and
`bytes` saved. An empty capture produces a zero-byte file. A failed or
unavailable capture leaves the destination untouched. Pass `--overwrite`
to replace an existing file with the complete new capture.

Direct pipe clients use these JSON requests.

```json
{"verb":"list-commands","pane":2}
{"verb":"list-commands","pane":2,"status":"failed"}
{"verb":"find-command-output","pane":2,"status":"failed","pattern":"timeout","limit":10,"context":2}
{"verb":"get-command","pane":2,"id":5,"connection_generation":1}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"timeout_seconds":60}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"command":"make test"}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"output_file":{"path":"C:\\Logs\\capture.txt"}}
{"verb":"wait-command-capture","pane":2,"start_token":27,"timeout_seconds":60}
```

For either command, direct pipe clients send an absolute `output_file.path`
and may set `output_file.overwrite` to `true`.

`get-command` returns `pane`, `connection_generation`, `id`, `command`,
`exit_code`, `output`, and `output_error`. Output preserves Unicode text,
joins soft wraps, and uses CRLF between hard lines. A successful capture sets
`output_error` to `null`. A silent command can have an empty output string and
`output_available: true` in the listing. If capture failed, the command still
has a record with `output: null` and an explanation in `output_error`.

Each pane retains up to 64 completed commands within a 4 MiB text budget.
Capture limits are 4,096 UTF-8 bytes per command line and 1 MiB per command’s
output. Keep the pane ID, command ID and connection generation together. A lookup
fails if its record has been evicted or its connection generation has changed.
After a reconnect, list again to see the new session’s history.

<a id="retained-ssh-group-runs"></a>
