# Capture, search and compare SSH logs

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture SSH log snapshots](#capture-ssh-log-snapshots)
- [Wait for a new SSH log line](#wait-for-a-new-ssh-log-line)
- [Wait for a new Docker event](#wait-for-a-new-docker-event)
- [Search a saved SSH log](#search-a-saved-ssh-log)
- [Find gaps between matching entries](#find-gaps-between-matching-entries)
- [Exchange saved SSH log bookmarks](#exchange-saved-ssh-log-bookmarks)
- [Build a timeline from saved SSH log bookmarks](#build-a-timeline-from-saved-ssh-log-bookmarks)
- [Search several saved SSH logs](#search-several-saved-ssh-logs)
- [Find the first difference in SSH log order](#find-the-first-difference-in-ssh-log-order)
- [Compare elapsed time between matching log entries](#compare-elapsed-time-between-matching-log-entries)
- [SSH log comparison JSON](#ssh-log-comparison-json)
- [Save an SSH log comparison bundle](#save-an-ssh-log-comparison-bundle)
- [Verify the source watches from the CLI](#verify-the-source-watches-from-the-cli)
- [Share journals with their source watches](#share-journals-with-their-source-watches)
- [Check SSH log limits](#check-ssh-log-limits)

## Capture SSH log snapshots

Run `w11term-cli ssh-health-log --pane ID --output-file PATH` against an already connected Linux SSH pane. It reads through a separate SSH channel and leaves focus and the sidebar alone. Use `--connection-generation N` to pin the request to the authenticated connection from `wait-ssh-connected`. The command writes a new UTF-8 snapshot atomically and returns `pane`, `connection_generation`, `endpoint`, `source`, and `snapshot_path`. Existing files are protected.

A recent SSH journal or Docker container snapshot retains up to 256 KiB from the newest lines within a 16 MiB transfer limit. The saved header records omissions so searches and comparisons can account for the reduced coverage. When lines were omitted, the reply also includes `dropped_lines` for earlier lines and `some_lines_shortened` for omissions at the end. A failed or interrupted command still returns an error.

The default source is the system journal. Use `--kernel` for kernel records, `--service UNIT` for a specific systemd service, `--timer UNIT` for a concrete systemd timer, or `--container FULL_ID` for Docker. All journal sources accept `--boot BOOT_ID` and `--severity all|notice|warning|error|critical`. Supply the 32-digit hexadecimal ID from the journal or the hyphenated `boot_id` from an SSH Health capture. The snapshot records the ID in hexadecimal without hyphens.

Add `--invocation ID` to `--service UNIT` to capture one systemd service run. Use the nonzero 32-digit hexadecimal invocation ID from SSH Health service details. Boot, severity, and time or command ranges also apply to an invocation capture. The saved snapshot and its receipt identify the unit and invocation.

The default query asks for the latest 200 entries. Supply both `--from` and `--before` for an inclusive start and exclusive end. A range has a 30-second deadline and a 128 MiB output limit. Plain dates and times use the Windows client's time zone. Include an offset for an hour that occurs twice. Recognized log timestamps and both range bounds carry the offset Windows applied at each instant. Use `--original-timestamps` to keep the server's log entry timestamps.

Use `--last DURATION` for an elapsed window such as `30s`, `15m`, `2h`, or `1d`. Days are 24 elapsed hours. Use `--today` to start at the beginning of the Windows client's local calendar day. Both options include the current second and save the resolved range in the snapshot. Choose one range option per capture.

Use `--around TIME` to capture five minutes around an incident, matching [Logs around service events](../guide/services.md#inspect-systemd-services). Paste the local timestamp and offset from SSH Health or supply an RFC 3339 timestamp. Set the **total** duration with `--window`. The CLI centers the window on the whole second containing the event. For odd durations the extra second goes on the later side. The earliest possible start is 1970-01-01 UTC.

For a completed shell command, use `--command-id ID` with the pane and connection generation returned by `list-commands` or `wait-command`. w11term captures the whole seconds containing the command's recorded start and finish and includes `command_id` in its receipt. It uses the Windows client's observed command times, so its clock and the server's log clock should agree. The command must still be retained and have a recorded start time. Use either a command ID or explicit range bounds.

```powershell
w11term-cli ssh-health-log --pane 4 --journal --severity warning --output-file recent.txt
w11term-cli ssh-health-log --pane 4 --journal --severity warning --last 15m --output-file last-15m.txt
w11term-cli ssh-health-log --pane 4 --kernel --severity error --last 15m --output-file kernel.txt
w11term-cli ssh-health-log --pane 4 --kernel --around '2026-11-01 01:30:00 -07:00' --window 10m --output-file incident.txt
w11term-cli ssh-health-log --pane 4 --timer apt-daily.timer --last 1h --output-file timer.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --today --output-file today.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --invocation 0123456789abcdef0123456789abcdef --severity warning --output-file run.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --boot 9bad41f7-3825-4cc5-b7e9-28eba53a1615 --output-file previous-boot.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --from '2026-11-01 01:30:00 -07:00' --before '2026-11-01 01:30:00 -08:00' --output-file fallback.txt
w11term-cli ssh-health-log --pane 4 --connection-generation 2 --command-id 37 --service worker.service --output-file deploy-37.txt
```

The direct request uses `verb: "ssh-health-log"` with `pane`, optional `connection_generation`, an absolute `output_file`, and `options`. The `options.source` object has a `kind` of `journal`, `kernel`, `service`, `timer`, or `container`. The `service` and `timer` sources require `unit`. A service also accepts optional `invocation`. The `container` source requires `id`. All journal sources accept optional `boot` and `severity`. The optional `options.range` object takes absolute Unix seconds in `from` and `before`. The CLI resolves `--around`, `--last` and `--today` into this same object. To use a command, pass `command_id` and `connection_generation` on the request and omit `options.range`. The optional `options.original_timestamps` defaults to false.

## Wait for a new SSH log line

`w11term-cli wait-for-ssh-log --pane ID [--connection-generation N] [--journal | --kernel | --service UNIT | --timer UNIT | --container FULL_ID] [--severity LEVEL] [--invocation ID] [--regex] [--match-case] [--whole-word] [--original-timestamps] [--timeout SECONDS] [--output-file PATH] [--] PATTERN`

Use this for a new event on an already connected SSH pane. The request opens a separate tool channel with zero initial history. It never types into the terminal. Use `ssh-health-log` to check for an event that may already have happened. A wait can only observe events after the remote follow command starts.

```powershell
$hit = w11term-cli wait-for-ssh-log --pane 4 --service worker.service --regex --timeout 90 --output-file job.txt 'started job [0-9]+' | ConvertFrom-Json
if (!$hit.ok) { throw $hit.error }
$hit.result.line
w11term --open-health-log $hit.result.snapshot_path --line $hit.result.line_number
```

With `--output-file`, the snapshot ends at the first matching entry, even when more lines arrived in the same packet. It includes preceding lines received during the wait, up to 2,000 lines and 256 KiB in total. It uses the regular SSH log snapshot format for offline search, comparison and bookmarks. Choose a new file in an existing directory. A timeout creates no snapshot. Direct pipe requests use an absolute `output_file`. The reply adds `snapshot_path`, `dropped_lines` and `some_lines_shortened`.

The default source is the system journal. Journal sources accept the severity levels used by `ssh-health-log`. Only a service accepts an invocation ID. Boot IDs, completed commands and historical time ranges are excluded. For a container use its full ID. Timestamped Docker standard error counts as log output. The pattern stays on Windows. Search uses Windows local timestamps and case-insensitive literal matching by default. It skips entries shortened at the 16 KiB live line limit.

Add `--whole-word` to wait for a distinct value. For example, `--whole-word 'job 12'` accepts `job 12:` and skips `job 123`. You can combine it with `--regex` and `--match-case`.

The pipe verb is `wait-for-ssh-log`. Supply `pane`, `source` (as in `ssh-health-log`) and `pattern`. Optional fields are `connection_generation`, `regex`, `match_case`, `whole_word`, `original_timestamps` and `timeout_seconds` (1–3600, default 30). The reply includes the pane, connection generation, source, timestamp preference, first matching `line`, one-based `line_number` since this wait started and zero-based `match_start_byte` in that UTF-8 line. Timeout, stream failure and a changed connection return an error.

## Wait for a new Docker event

`w11term-cli wait-for-docker-event --pane ID [--connection-generation N] [--filter QUERY] [--timeout SECONDS]`

Wait on a separate SSH channel for the first new Docker event. This leaves the pane and any open activity view alone. Docker starts a fresh stream without replaying retained entries. The [Docker and Compose activity filters](../guide/docker.md#container-details-and-activity) run locally. Omit the filter to accept the first event. A timeout or a closed connection ends the wait with an error.

```powershell
$reply = w11term-cli wait-for-docker-event --pane 4 --filter 'service:web action:die exit:nonzero' --timeout 120 | ConvertFrom-Json
if ($reply.ok) {
    $hit = $reply.result
    $hit.event
    if ($hit.event.time -and $hit.event.container_id) {
        $time = $hit.event.time
        if ($time -is [datetime]) { $time = $time.ToUniversalTime().ToString('o') }
        $path = Join-Path $PWD ("web-" + [guid]::NewGuid().ToString('N') + ".txt")
        w11term-cli ssh-health-log --pane $hit.pane --connection-generation $hit.connection_generation `
            --container $hit.event.container_id --around $time --output-file $path
    }
}
```

The pipe verb is `wait-for-docker-event`. Supply `pane` and optionally `connection_generation`, `filter` (up to 4096 UTF-8 bytes) and `timeout_seconds` (1–3600, default 30). The result contains the pane, connection generation and an `event` object with `kind`, `action`, `id`, `name`, `scope`, `compose_project`, `compose_service`, `time` (UTC RFC 3339), `exit_code`, `signal` and `container_id`. Unavailable fields are null. Only container events with a full ID and an action other than destroy supply a log target in `container_id`. The container may have been removed since the event.

If Docker cannot start, the wait reports the remote exit status and guidance for a missing CLI, denied access or an unreachable daemon. Check that the SSH account can run `docker` from a non-interactive session. The interactive shell stays open, so you can retry on the same connection.

## Search a saved SSH log

`w11term-cli search-ssh-log FILE [--side before|after] [--exact-message [--group-regex PATTERN | --clear-grouping]] [--regex] [--match-case] [--whole-word] [--original-timestamps] [--from TIME] [--before TIME] [--after-line N] [--limit N] [--context N] [--] TEXT` reads one saved SSH log offline, including Compose snapshots and snapshots from the SFTP full-log viewer. It searches the same text as the viewer, using case-insensitive literal matching and the Windows client's local time zone by default. Use `--original-timestamps` to search the timestamps as saved in the file. Use `--` before search text that starts with `--`.

Use `--whole-word` for the same boundaries as terminal Find. `error` matches `(error)` and skips `errors`, `error_count` and `雪error`. This works with regexes, archived logs, gap rankings and multi-file searches. `--exact-message` already compares the entire message and cannot be combined with `--whole-word`.

For a saved comparison, run `w11term-cli search-ssh-log pair.w11log --side after --context 3 'request failed'`. Choose `before` or `after` in the order stored in the archive. This works even if both snapshots have the same filename or the originals are unavailable. The result adds `archive.side`, `archive.file_name` and `archive.grouping_regex`. Searches use the selected snapshot’s original entries. Neither matching nor context crosses into the other snapshot or an attached watch. Use the same side when resuming with `--after-line`.

To view the first match in an open window, set `$windowId` from `list-windows` and run

```powershell
$pair = 'pair.w11log'
$search = w11term-cli search-ssh-log $pair --side after --limit 1 'request failed' | ConvertFrom-Json
if ($search.ok -and $search.result.matches.Count) {
    w11term-cli open-diagnostic --window $windowId --kind health-log-comparison --file $pair `
        --side $search.result.archive.side --line $search.result.matches[0].line
}
```

Use `--exact-message` with the `message` from a comparison row. It removes recognized leading timestamps, applies the comparison’s grouping rule to each source entry, and compares the entire result case-sensitively. A `*` in the supplied message is literal. Returned lines and context keep the original values that grouping replaced. You can use an empty string for an empty message.

```powershell
$pair = w11term-cli compare-ssh-logs pair.w11log --category frequency | ConvertFrom-Json
$key = $pair.rows[0].message
w11term-cli search-ssh-log pair.w11log --side after --exact-message --context 2 -- $key
```

For a standalone snapshot or to override the saved rule, add `--group-regex PATTERN`. Use `--clear-grouping` to ignore a saved rule. The response records the applied rule in `exact_message.grouping_regex`, or `null` when grouping is off. Omit `--regex`, `--match-case` and `--whole-word` in this mode. `--original-timestamps` controls how returned lines look and leaves message matching unchanged.

```powershell
$search = w11term-cli search-ssh-log journal.txt --regex 'request .* failed' | ConvertFrom-Json
if ($search.result.match_count -gt 0) {
    w11term --open-health-log journal.txt --line $search.result.matches[0].line
}
```

The JSON reply's `result` gives the source `endpoint` and `source`, `retained_lines`, `dropped_lines`, and `shortened` from the saved capture. `oversized_lines` counts the retained lines over the viewer's 64 KiB search limit. Those lines are skipped. Each row in `matches` has `line` and `text`. Line numbers include earlier omitted lines when the snapshot has an exact dropped count. The rows run in original file order.

`match_count` counts all matching lines after the optional exclusive `--after-line` cursor. The response returns up to 50 rows by default. Set `--limit` between 1 and 200. If more rows remain, pass `next_after_line` as `--after-line` with the same file and search options. Otherwise the cursor is null. A search with zero matches exits successfully. Input and read errors exit with code 1 and a JSON error on stderr.

Use `--context N` to include 1 to 20 lines before and after each returned match. The optional `context` array contains excerpts with `first_line`, `last_line`, and ordered `lines`. Excerpts on the same results page are combined when they overlap or touch. Each line includes `line`, `text`, `matched`, and `shortened`. Only matches returned in this page's `matches` array have `matched: true`. Surrounding lines can extend across the paging cursor and may reappear on another page. Excerpts stop at the edges of the capture.

Excerpt text uses the selected timestamp format and is limited to 2 KiB per line, with an ellipsis and `shortened: true` if clipped. Lines over the search limit can appear as shortened context. The `matches` array and `next_after_line` keep their usual format. A search without matches returns an empty `context` array when requested.

Use an inclusive `--from TIME`, an exclusive `--before TIME`, or both to limit matches to an incident window. Enter a Windows-local time such as `2026-11-01 03:15`, or give an offset to distinguish repeated local hours. Each entry is compared by its leading timestamp with an explicit offset, regardless of its display format. Lines without a recognized timestamp can still appear in context, as can surrounding lines outside the window.

With either bound, the per-file result includes `time_window`. Its `from` and `before` fields give the resolved bounds in Windows local time, with `null` at an open end. `lines_in_window` and `untimestamped_lines` describe the full retained capture, including any oversized lines. The match count and cursor still apply to searchable lines after the cursor within the window.

## Find gaps between matching entries

Use `--gaps` with `search-ssh-log` or `search-ssh-logs` to rank intervals in file order. For example, look for the longest pauses between heartbeats and open the entry where the longest pause ended.

```powershell
$log = 'service.txt'
$report = w11term-cli search-ssh-log $log --gaps --limit 5 'heartbeat' | ConvertFrom-Json
$gaps = $report.result.gaps.longest
$gaps | Format-Table from_line, to_line, from_time, to_time, elapsed_ms
if ($gaps.Count) { w11term --open-health-log $log --line $gaps[0].to_line }
```

The optional `gaps` section covers **all** matches in the search scope, including those beyond the returned page. `--limit` bounds both the normal match list and the separate `longest` ranking. `--after-line` starts a new scope. Each gap includes the one-based `from_match` within that scope, both original line numbers, both timestamps in the Windows time zone and the elapsed whole milliseconds. Ties favor the earlier pair. The regular match rows, context and cursor stay in file order.

`measured` counts usable intervals. The search counts intervals containing a skipped oversized line as `interrupted`, intervals with an untimed endpoint as `missing_timestamps` and those where the second time is earlier as `reversed_timestamps`, in that order of precedence. These intervals never enter the ranking. Other messages between matches can still occur during a gap. A batch search ranks each file separately. The chronological `--timeline` mode cannot be combined with `--gaps`.

## Exchange saved SSH log bookmarks

The bookmark commands work offline and share the Windows viewer's local bookmark store. Share a `.w11bookmarks` file alongside the saved log.

```powershell
w11term-cli list-ssh-log-bookmarks 'web journal.txt'
w11term-cli export-ssh-log-bookmarks 'web journal.txt' --output-file incident.w11bookmarks
w11term-cli import-ssh-log-bookmarks 'copied journal.txt' incident.w11bookmarks
```

Use `--side before` or `--side after` with a saved comparison. The CLI reads only the selected snapshot for the digest and line count. A bookmark file for a standalone snapshot works with its identical copy in the archive, even if both logs have the same filename. The reply adds `archive.side`, `archive.file_name` and `archive.grouping_regex`.

```powershell
w11term-cli import-ssh-log-bookmarks pair.w11log --side after incident.w11bookmarks
w11term-cli list-ssh-log-bookmarks pair.w11log --side after
w11term-cli export-ssh-log-bookmarks pair.w11log --side after --output-file review.w11bookmarks
```

Successful JSON replies include the snapshot's SHA-256 as `snapshot_sha256`. The list returns `bookmarks` with each original `line` and `label`. An empty list succeeds. Export requires at least one bookmark and returns the new file's `path` and `bookmark_count`. An existing destination is preserved.

Import accepts byte-identical copies under different filenames. Its receipt reports `added`, `unchanged`, `conflicts`, and the resulting `bookmark_count`. A conflicting local label stays in place. A mismatched snapshot or bookmark outside the retained line range fails before updating the local store.

## Build a timeline from saved SSH log bookmarks

In **Diagnostics → More diagnostic file actions**, choose **Build SSH log bookmark timeline…**, select up to 32 saved snapshots, and save the timeline. The CLI builds the same report offline.

```powershell
w11term-cli build-ssh-log-bookmark-timeline 'web journal.txt' 'database journal.txt' --output-file incident.w11timeline
w11term --open-health-log-timeline incident.w11timeline
```

The report includes labels, excerpts, and original line numbers for the bookmarks that match the selected snapshots' SHA-256 fingerprints. Byte-identical copies contribute one set of bookmarks. Timestamped entries run in chronological order. Entries without a timestamp follow in source and line order. The receipt includes `path`, `bookmark_count`, `source_count`, and `untimestamped`.

Choose **Open original log line** to see the entry in context. Opening or relinking a source verifies its saved fingerprint. Choose **Export → Save as Markdown…** to share the recorded bookmark entries, or **Save portable bundle…** in the same menu to share the timeline with its source snapshots.

## Search several saved SSH logs

`w11term-cli search-ssh-logs SNAPSHOT... [--regex] [--match-case] [--whole-word] [--original-timestamps] [--from TIME] [--before TIME] [--limit N] [--context N] [--timeline [--after-entry TOKEN] [--output-file PATH]] [--] TEXT` applies a single search to up to 32 saved logs offline. List the snapshot paths before the search options. In file order, the match limit and context apply separately to each capture.

```powershell
$search = w11term-cli search-ssh-logs 'web journal.txt' 'app-log.txt' --from '2026-11-01 03:15' --before '2026-11-01 03:45' --regex --limit 5 --context 2 'request .* failed' | ConvertFrom-Json
$hit = $search.result.files | Where-Object { $_.matches.Count -gt 0 } | Select-Object -First 1
if ($hit) {
    w11term --open-health-log $hit.path --line $hit.matches[0].line
}
```

`result.files` lists each supplied `path` in input order, with the same matches, context, and coverage fields as the single-file search. A failed file has a `path` and an `error`. The command keeps searching later files. The completed report is written to stdout with `result.failed_files` and the total `result.match_count` from successful searches. Any failed file sets `ok` to false and exits with code 1. An invalid query or option exits with code 1 and reports the error on stderr before opening files.

To continue a truncated result, run `search-ssh-log` on that file with its `next_after_line` as `--after-line`.

Use `--timeline` to merge the matches chronologically across the captures. The limit applies to the merged result. `result.timeline` contains the Windows-local `timestamp`, source `path`, zero-based `file_index` into `result.files`, original `line`, and displayed `text` for each hit. Entries with equal instants follow input file order and then original line order, even when the source file itself is out of order.

`result.files` gives coverage and match counts for the timeline search. Entries without a recognized timestamp are counted in each file's `time_window.untimestamped_lines`. Use the reported path and line to reopen a hit with its surrounding entries. If more results remain, repeat the command with the same file order and search options and pass `result.next_after_entry` verbatim to `--after-entry`.

Combine `--timeline` and `--context N` to include excerpts around the current timeline page in each file's `context` array. Nearby entries stay in original line order, including stack traces without timestamps and lines outside the incident window. Overlapping or adjacent excerpts from the same file are combined. Only hits on the current timeline page have `matched: true`. A file with no hits on that page has an empty `context` array.

Add `--output-file incident.w11timeline` to save the current timeline page and its requested context as a reopenable report. The command prints a JSON receipt with the absolute `result.path` and preserves any existing file at that destination. If some sources failed, the report contains their errors and the command exits with code 1.

Open the report with `w11term --open-health-log-timeline incident.w11timeline`, **Open saved diagnostic…**, or the control command `open-diagnostic --kind health-log-timeline --file incident.w11timeline`. You can inspect the saved context without the original snapshots. **Open original log line** uses the recorded source path and line number.
Reports with stored search options offer **Continue SSH log search** when more hits remain. Continuation uses the
original source order, query, match options (including whole words), time bounds, and context size. It verifies the last saved line's
position and timestamp in the original snapshot before returning later hits. In **Timeline sources**, use
**Locate…** to select a moved snapshot. w11term checks its SSH source, retained coverage, and the report's
saved entries for that file. **Export → Save relinked copy…** saves the updated locations in a separate report.

Use `resume-ssh-log-timeline REPORT [--limit N] [--output-file PATH]` to continue a saved search from a script.
It uses the same cursor and source checks as Diagnostics and defaults to 50 hits per page. Without an output
path, stdout is the full versioned JSON report. With a new output path, the JSON receipt includes
`result.path`, `result.returned_hits`, and `result.has_more`.

```powershell
$next = w11term-cli resume-ssh-log-timeline 'incident.w11timeline' --limit 50 --output-file 'incident-next.w11timeline' | ConvertFrom-Json
if ($next.ok -and $next.result.has_more) {
    w11term-cli resume-ssh-log-timeline $next.result.path
}
```

An unavailable non-cursor source is recorded as a file error, and the partial page is returned with exit code 1.
An exhausted report, unusable saved settings, or an unverifiable cursor produces an error before a new report
is written.

Reopening a timeline keeps its saved entries available. To read a file linked by the report, w11term requires a
regular file on a local Windows drive with no symbolic links or junctions in the path. The same check covers
adjacent bookmark files. Use **Locate…** or the CLI relink command to select a local copy of a missing snapshot.

Use `relink-ssh-log-timeline REPORT --source INDEX SNAPSHOT [--source INDEX SNAPSHOT ...] --output-file PATH`
to update moved snapshot paths before continuing from a script. Use the zero-based index from `result.files`
or `file_index` on a timeline hit. Every replacement must pass the SSH source, coverage, and saved-hit
checks before the command publishes the new report. The receipt includes the updated source indices and paths
in `result.sources`, the report's `result.failed_files`, and `result.has_more`.

```powershell
$linked = w11term-cli relink-ssh-log-timeline 'incident.w11timeline' --source 0 'new location/journal.txt' --source 1 'new location/application.txt' --output-file 'incident-relinked.w11timeline' | ConvertFrom-Json
if ($linked.ok -and $linked.result.has_more) {
    w11term-cli resume-ssh-log-timeline $linked.result.path
}
```

Choose **Export → Save as Markdown…** in the timeline header to write a report with entry times, bookmark labels, original line numbers, and any saved context. The report identifies snapshots by filename and source number. It uses the Windows client's time zone for entry times and identifies when the saved search has more results.

```powershell
w11term-cli export-ssh-log-timeline-markdown incident.w11timeline --output-file incident.md
```

Omit `--output-file` to print Markdown to stdout. With a destination, the CLI saves a new report and returns its path in JSON.

Pass `--filter QUERY` for the same matching entries and source references as the viewer's **Save matching entries as Markdown…**. Combine terms, abbreviate bookmark labels and source names, use `^` for a prefix, or exclude a term with `!`. The filter runs over every entry saved in the report. A filter with zero matches produces a valid Markdown report showing a count of zero.

```powershell
w11term-cli export-ssh-log-timeline-markdown incident.w11timeline --filter 'timeout !retry' --output-file incident-timeouts.md
```

Use `correlate-ssh-log-timeline REPORT --entry N` to check every saved source at a timestamped hit. Pass the displayed one-based entry number, including the offset in a continued report. The command verifies each source and searches its full saved capture for the earliest timestamp at or after the selected hit.

```powershell
$related = w11term-cli correlate-ssh-log-timeline 'incident.w11timeline' --entry 13 | ConvertFrom-Json
$related.result.sources | Select-Object source, status, line, timestamp, delta_ms, text
```

`result.anchor` identifies the selected entry. `result.sources` follows the report's source order. A `matched` source includes the original line number, the timestamp, the elapsed milliseconds from the anchor, and up to 2 KiB of captured text. Timestamp fields use the Windows client's time zone. A `no_entry` source includes its latest recognized timestamp, or `null` if it has no timestamped entries. An `unavailable` source includes an error. The CLI returns exit code 1 and includes the partial results when any source is unavailable.

Choose **Export SSH log source comparison as Markdown** in the comparison header to share the anchor, matched excerpts, timing offsets, and coverage. The Markdown lists source filenames, SSH endpoints, and log names. For a script, use `--format markdown`. The optional `--output-file PATH` saves either format and returns a JSON receipt, including for a partial comparison.

```powershell
w11term-cli correlate-ssh-log-timeline 'incident.w11timeline' --entry 13 --format markdown --output-file 'source-comparison.md'
```

Choose **Export → Save portable bundle…** to save a report and its original snapshots.
Select **Include saved bookmarks** in the Save dialog to include local bookmark labels and original line numbers for the bundled snapshots.
Open the bundle with **Open saved diagnostic…** or drop it in Diagnostics, then choose a folder. w11term creates a
new subfolder there and opens the restored timeline. The window shows verification and copy progress. Choose
**Cancel** before the finishing step to stop the operation and discard its temporary files.

Use `pack-ssh-log-timeline` to carry the timeline and its original snapshots in one `.w11timelinebundle` file.
Packing requires the full set of original snapshots or verified replacements. Unpacking checks the stored
checksums and restores the snapshots in source order with a timeline that can be opened in Diagnostics.

```powershell
w11term-cli pack-ssh-log-timeline incident.w11timeline --output-file incident.w11timelinebundle
$restored = w11term-cli unpack-ssh-log-timeline incident.w11timelinebundle --output-dir 'restored incident' | ConvertFrom-Json
w11term --open-health-log-timeline $restored.result.report
```

The unpack receipt includes the new `result.directory`, `result.report`, and the ordered `result.sources`
paths. Choose a new directory in an existing parent folder.

Use `--include-bookmarks` after the output path to include saved bookmarks in a CLI export. Restore verifies each bookmark file against the corresponding snapshot's SHA-256 and retained lines, then writes it next to that snapshot as `snapshot-NN.w11bookmarks`. When bookmarks are included, `result.bookmark_files` lists each `snapshot`, bookmark file `path`, and `bookmark_count`. In the saved timeline, expand **Timeline sources** and choose **Import bookmarks** for a snapshot with a matching bookmark file. Import reports added bookmarks, matching labels, and local labels kept. Scripts can add the same labels with the offline import command. [Offline bookmark commands](#exchange-saved-ssh-log-bookmarks)

## Find the first difference in SSH log order

Use `w11term-cli compare-ssh-logs before.txt after.txt --first-difference` or `w11term-cli compare-ssh-logs incident.w11log --first-difference` to check the sequence of retained entries, including repeats. The scan stops at the first mismatch or the end of either sequence. It strips recognized leading timestamps and applies the comparison's message grouping before comparing messages exactly. Reordering can produce a difference even when all message counts match.

The JSON report gives `matched_pairs` and `equal`. Each of `before` and `after` includes the source filename, dropped line count, original `previous_line` of the last matched pair if any, and the first mismatched `entry` with its original `line`, saved `text` and normalized `message`. A null entry means that side ran out of matching lines. Both are null for equal sequences. The result covers retained lines only. A line over 64 KiB encountered during the scan fails the comparison.

Use `--filter TEXT` with optional `--regex`, `--match-case` and `--whole-word` to select messages independently in each log. The report records the filter and `grouping_regex`. You can override grouping with `--group-regex PATTERN`, clear saved grouping with `--clear-grouping`, reverse the roles with `--swap`, or save the JSON with `--output-file PATH`. Archive members keep their stored `archive_side` even when swapped. Use that side and the original line when opening the source.

```powershell
$file = 'incident.w11log'
$diff = w11term-cli compare-ssh-logs $file --first-difference | ConvertFrom-Json
if ($diff.after.entry) {
    w11term --open-health-log-comparison $file --side $diff.after.archive_side --line $diff.after.entry.line
}
```

## Compare elapsed time between matching log entries

The `--first-difference` report also includes `step_timing`. It measures gaps between consecutive matching entries up to the first difference, even when both logs have the same message counts and order. Each gap uses the timestamps in its own log, so the two runs can start on different dates. This also works with snapshots that have no recorded capture start time.

Step 1 runs from matched pair 1 to pair 2. A filter selects the entries before numbering the steps. The reported gaps include any time spent between the selected entries. An interval between two log lines does not establish the duration of a particular function.

- `comparable_steps` counts steps with four recognized timestamps and no backward clock movement within either log. `missing_timestamps` and `reversed_timestamps` count excluded steps, with missing timestamps taking precedence. The scan never bridges an excluded interval.
- `largest_delay` and `largest_speedup` give the greatest positive and negative changes, or `null` when none qualify. Ties keep the earliest step. Each has a one-based `step`, normalized `from_message` and `to_message`, and `before` and `after` objects with original `from_line`, `to_line` and `elapsed_ms`. Each interval is truncated to whole milliseconds. The signed `delta_ms` is After minus Before.

```powershell
$diff = w11term-cli compare-ssh-logs baseline.txt incident.txt --first-difference | ConvertFrom-Json
$diff.step_timing.largest_delay
```

## SSH log comparison JSON

Generate the same report without a running window using `w11term-cli compare-ssh-logs BEFORE AFTER` or `w11term-cli compare-ssh-logs ARCHIVE`. Output goes to stdout by default. `--output-file PATH` saves a new file atomically and prints a JSON receipt. Exit code `1` reports errors on stderr.

```powershell
w11term-cli compare-ssh-logs before.txt after.txt --filter 'request .* failed' --regex --category all --sort change --output-file report.json
```

Use `--category all|new|missing|frequency|timing`, `--sort message|change|last`, and `--filter TEXT` with optional `--regex`, `--match-case` and `--whole-word` to select rows. A saved bundle supplies its grouping rule. `--group-regex PATTERN` applies a rule to either input form, and `--clear-grouping` clears an archive's rule. `--swap` exchanges Before and After before applying the category and reporting signed deltas.

Use `--sort last` to list changes from the bottom of the After file up. Messages absent from After follow in reverse order of their last Before line. Swapping the inputs reverses their roles. This order uses original line numbers even for grouped messages and ignores timestamps. The JSON view reports `order` as `last_occurrence`.

Select **JSON report** when exporting all changes or current results from the log comparison. The report has `kind` equal to `w11term-ssh-log-comparison` and an integer `version` of `1`. Its `metadata` contains the Before and After source names and capture coverage, totals for the comparison, the applied grouping regex if present, and the export scope, sort order, and filter.

Use `--filter 'job 2' --whole-word` to skip values such as `job 20`. Matching applies to the message after timestamp removal and any grouping. The same filter works with `--first-difference` and `check-ssh-logs`. The filter object includes `"whole_word": true` when enabled.

Each entry in `rows` contains `category`, `message`, numeric `before_count` and `after_count`, and a signed numeric `delta` equal to After minus Before. `before_line` and `after_line` give the first original line numbers. `before_last_line` and `after_last_line` give the final occurrence in each snapshot, in file order. Both numbers on a side are the same for a single match and `null` for no match. Grouped rows use the first and last entries that matched the group. Count-change category values are `new`, `missing`, and `frequency`. Time range endpoints use ISO 8601 timestamps with the viewing machine’s Windows offsets. **Export current results** includes every matching page in the displayed order.

For journal comparisons captured from saved watch rounds, the Before and After metadata include a `watch_round` object with `watch_name`, `watch_sha256`, `round`, and `completed_at`. The completion uses the viewing machine’s Windows time zone. The SHA-256 covers the watch JSON after removing leading and trailing whitespace. For a paired watch archive, each side fingerprints its own embedded watch.

Comparisons captured from Docker recording trends or regression peaks include a `docker_sample` object for each side. It contains the recording basename in `recording_name`, the selection `kind` of `trend` or `observed_peak`, scheduled `offset_seconds`, observed `sampled_at` in UTC RFC 3339, and the `metric` of `cpu`, `memory_used`, or `memory_limit`. The optional `value` is in bytes for memory used and hundredths of a percent for CPU and memory limit usage. The viewer displays the sample time in the Windows time zone.

Evidence captured from a budget verdict can also include `docker_sample.recorded_verdict` on both sides. Its `original_side` is `before` or `after`, and `binding_sha256` ties the decision to the two recorded samples. The nested `verdict` contains the selected container’s `maximum`, `observed_increase`, `outcome`, and optional `reason`. Increases and limits use bytes for memory used and hundredths of a percentage point for the two percentage metrics. Swapping changes the display order while each sample keeps its original role in the decision.

When both captured sides agree on the recorded verdict, `metadata.docker_peak_verdict` includes the `metric`, `verdict`, and `original_before`. The last field names the displayed side, `before` or `after`, that was the original baseline.

Use `--category timing` on two ranged captures for messages whose first captured occurrence moved, including messages with the same count. `--sort change` sorts this category by the absolute timing shift. Timing rows have category `timing`; `first_entry_timing` gives `before_ms` and `after_ms` measured from the start of their respective windows, and signed `delta_ms` equal to After minus Before. Both first entries must have recognized timestamps inside their windows. The default report keeps count changes in `rows` and includes a separate `timing_rows` array for two ranged inputs. Count-change rows also include `first_entry_timing` when both paired timestamps are available.

## Save an SSH log comparison bundle

Use `--archive --output-file PATH` to package two SSH log snapshots into a single `.w11log` file. The command checks both snapshot headers and copies the full files byte for byte. It keeps their names and Before and After order, saves atomically to a new path, and prints a JSON receipt.

```powershell
w11term-cli compare-ssh-logs before.txt after.txt --archive --output-file comparison.w11log
w11term --open-health-log-comparison comparison.w11log
```

Use `--group-regex` to save a message grouping rule and `--swap` to reverse the inputs. You can also use an existing bundle as input. Its grouping is preserved by default, and `--clear-grouping` removes it from the new bundle. Apply category, filter, and sort options when reading the bundle with `compare-ssh-logs`. The bundle also works with `check-ssh-logs`.

Run `w11term-cli unpack-ssh-logs comparison.w11log --output-dir recovered` to recover the two original files byte for byte. Choose a new directory inside an existing parent. w11term validates the bundle and both snapshot headers before publishing `before.txt` and `after.txt` together. The JSON result contains the directory `path`, `before` and `after` objects with each snapshot's original `name` and extracted `path`, and `grouping_regex` when present or `null` otherwise.

Watch provenance is stored in each captured snapshot and follows it when the bundle is swapped or unpacked. Open snapshots containing watch provenance with a w11term build that supports this metadata.

In a reopened comparison, choose **Open source watch…** on either capture. Select a saved watch or a paired watch comparison archive, including a copy that has moved or been renamed. w11term verifies the stored SHA-256, the round's completion time, and the captured SSH endpoint, then opens that round under its recorded policy with the captured host first. **Back to SSH log comparison** restores the comparison's displayed order and filters. This lookup uses local saved evidence.

## Verify the source watches from the CLI

```powershell
w11term-cli verify-ssh-watch-journals comparison.w11log --watch rollout-comparison.json
w11term-cli verify-ssh-watch-journals before.txt after.txt --before-watch old-watch.json --after-watch new-watch.json --output-file verification.json
```

Use `--watch` for one saved watch or paired watch archive that supplies both rounds. Use `--before-watch` and `--after-watch` to supply evidence separately. The command runs offline and reads the snapshot headers in their saved order. For each side it checks the source watch SHA-256, the round completion, and whether the recorded round identifies the captured SSH endpoint uniquely.

The versioned `w11term-ssh-watch-journal-verification` JSON report has an overall `verified` field and a `before` and `after` result with the snapshot name, SSH endpoint, evidence path, recorded watch round, and any error. A readable snapshot without watch provenance fails verification. Exit `0` means both sides verified, and exit `1` means verification failed or an input could not be read. With `--output-file`, the report is saved to a new file and stdout contains a JSON receipt.

## Share journals with their source watches

After comparing journals from one watch or a pair of saved watches in Windows, choose **Export log comparison → Save with source watches…**. The bundle uses the source watches held when the journals were captured and follows the displayed Before and After order.

```powershell
w11term-cli pack-ssh-watch-journals comparison.w11log --watch rollout-comparison.json --output-file incident.w11log
w11term-cli verify-ssh-watch-journals incident.w11log
w11term --open-health-log-comparison incident.w11log
```

Use `pack-ssh-watch-journals` with a comparison bundle or two exported snapshots. It verifies both sources before saving a new file with the original log snapshots and watch evidence. A shared source is stored once. Use `--before-watch` and `--after-watch` to attach separate sources. The new bundle preserves the saved order and any grouping rule.

Choose **Open attached source watch** on either side to inspect its recorded round and host without selecting another file. Running `verify-ssh-watch-journals` without watch options checks the attachments offline. An attached result sets `watch_attached` to `true` and uses the comparison file as `watch_path`. Swapping and saving a comparison keeps each attachment with its snapshot. Unpacking also recovers the original evidence and returns a `watch_path` for each snapshot. Open bundles with attachments using a build that supports version 3 of the log comparison format.

## Check SSH log limits

Use `w11term-cli check-ssh-logs BEFORE AFTER` or pass a `.w11log` bundle. Use `--max-new N` for the number of distinct matching messages that first appear in After and `--max-missing N` for those that disappear from After. Use `--max-increase N` or `--max-decrease N` for the largest change in occurrences of any one matching message in that direction. A message that disappears counts toward both the missing-message total and the largest decrease. Specify a limit or use `--require-same-order`. Each limit is inclusive and follows the same filter, grouping, swap, and output-file options as `compare-ssh-logs`.

```powershell
w11term-cli check-ssh-logs before.txt after.txt --filter '^ERROR' --regex --max-new 0 --max-increase 2 --output-file check.json
w11term-cli check-ssh-logs worker-runs.w11log --filter 'dependencies ready' --max-delay-ms 250 --max-missing 0
w11term-cli check-ssh-logs deploy.w11log --filter '^deployment ready' --regex --max-missing 0 --max-decrease 0
w11term-cli check-ssh-logs startup.w11log --filter '^(loaded|listening|ready)' --regex --require-same-order
w11term-cli check-ssh-logs before.txt after.txt --max-step-delay-ms 250 --require-same-order
```

Use `--require-same-order` alone or alongside the count and timing limits to catch reordered messages, repeated steps, and extra or missing entries. This check follows the same normalized sequence as [the first difference scan](#find-the-first-difference-in-ssh-log-order). The `order_mismatch` check reports 0 for equal sequences and 1 for a difference. Its maximum is 0.

The `message_order` section reports `status` and the count of `matched_pairs` for `equal` or `different` sequences. A difference includes the first mismatched `before_line` and `after_line`. A null line means that side ended. These are the original retained line numbers, including any dropped prefix. Use `compare-ssh-logs --first-difference` to see their contents.

If neither side has a match (`no_matches`) or either capture skipped a line over 64 KiB (`oversized_lines`), the order check is inconclusive even with `--allow-partial`. That flag allows comparison of retained sequences when earlier lines were dropped or entries were shortened.

Use `--max-step-delay-ms N` to limit the increase in elapsed time between consecutive matching entries, including repeated messages. A gap of 700 ms in Before and 950 ms in After passes a 250 ms limit. A 951 ms gap exceeds it. Use `--filter` to select the milestones to time. Each measurement uses only the timestamps from its own capture, so the two files can have different start times and clock offsets.

The check reports `largest_step_delay_ms` and includes `message_order` and `step_timing`. The observed value is zero if no measured gap grew. When a gap grew, `step_timing.largest_delay` gives its one-based step, `delay_ms` and both sets of line numbers and durations. The step check omits message text. Use [the comparison report](#compare-elapsed-time-between-matching-log-entries) to see the matching messages.

A difference in message order, missing timestamps or a clock moving backward makes the timing check inconclusive by default. With `--allow-partial`, the check uses measurable intervals up to the first difference. A skipped oversized line or no measurable interval always gives an inconclusive result. Add `--require-same-order` to check for sequence changes independently. If any requested check is inconclusive the overall exit code is 1.

The versioned `w11term-ssh-log-check` report records the outcome, each limit and observed value, source coverage, and the largest increase. When a missing-message or decrease limit is requested and a matching count went down, `largest_decrease` gives the message, counts, and decrease. Both `largest_increase` and `largest_decrease` include first and last line numbers using the same fields as comparison rows. Both After lines are `null` if the message disappeared. Exit code `0` passes, `2` means a limit was exceeded, and `1` means the check was inconclusive or an error occurred. If either snapshot reports dropped or shortened lines, or the comparison skips oversized entries, the default outcome is inconclusive. Use `--allow-partial` to apply the limits to the captured rows with the coverage details still present.

Use `--max-delay-ms N` to limit how much later a shared message first appears in After, measured from the start of each capture window. The limit is inclusive and accepts zero. Use `--max-missing` alongside it to catch messages that disappear. The timing check needs two ranged captures and at least one matching shared message with valid first-entry timestamps in both windows. It is inconclusive by default if a matching shared message has an unusable first-entry timestamp. `--allow-partial` applies the budget to the measurable messages when at least one remains. The JSON `first_entry_timing` object reports timing coverage and the largest positive delay with both original line numbers and their elapsed times. The observed value is zero if all measurable messages appeared at the same time or earlier in After, and `null` when timing could not be measured.

Add `--compare-with AFTER` to either command to compare two saved SSH logs offline. The comparison shows new and missing messages and frequency changes after removing valid leading timestamps.

Use `w11term-cli compare-ssh-health BEFORE AFTER` to compare saved snapshots from the command line. One self-contained comparison file is also accepted as input. The default output is Markdown. Add `--changes-only` to keep just changed readings and coverage changes, or use `--format json` to create a self-contained file for the viewer. Use `--output-file PATH` to save to a new file.
