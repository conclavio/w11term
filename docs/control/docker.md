# Inspect and check Docker usage

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture a Docker usage snapshot](#capture-a-docker-usage-snapshot)
- [Compare saved Docker usage](#compare-saved-docker-usage)
- [Record Docker usage over time](#record-docker-usage-over-time)
- [Compare peaks across Docker recordings](#compare-peaks-across-docker-recordings)
- [Extract a full Docker recording](#extract-a-full-docker-recording)
- [Check Docker usage budgets](#check-docker-usage-budgets)
- [Check peak Docker usage in a recording](#check-peak-docker-usage-in-a-recording)
- [Check peak regressions between Docker recordings](#check-peak-regressions-between-docker-recordings)
- [Repeat a Docker baseline and check its budget](#repeat-a-docker-baseline-and-check-its-budget)
- [Capture Docker peak evidence from a script](#capture-docker-peak-evidence-from-a-script)

## Capture a Docker usage snapshot

Use `ssh-docker-usage-snapshot` with an already connected SSH pane. The command reads the current container list and samples full container IDs on bounded SSH tool channels. It can use a background pane and leaves the active terminal and Health drawer alone.

```powershell
w11term-cli --pid 12345 ssh-docker-usage-snapshot --pane 7 --connection-generation 2 --compose-project edge --filter web --sort memory --output-file before.json
```

Use `--compose-project` to restrict the capture to an exact project, and `--compose-service` with a project to select the service replicas. The optional `--filter` uses the [Health inventory filters](diagnostics.md#view-ssh-health). Free text is case-insensitive. For example, `--filter "name:web state:running"` excludes `web-shadow`. The requested scope must match between 1 and 32 containers. Containers that return no stats are present with a missing usage reading. The default order is CPU usage, with `memory` and `memory-limit` also available through `--sort`.

Without `--output-file`, the reply includes `result.snapshot`. Saving writes the same JSON format as **Save Docker usage snapshot…** to a new file and returns `result.snapshot_path`. Both replies include the pane and its connection generation. Direct control clients use `"verb":"ssh-docker-usage-snapshot"` with `pane`, optional `connection_generation`, `sort`, an absolute `output_file`, and an optional `scope` object with `filter`, `compose_project`, and `compose_service`. The wire sort values are `cpu`, `memory_used`, and `memory_limit`.

## Compare saved Docker usage

Give `compare-docker-usage` two JSON snapshots from **Save Docker usage snapshot…** with the same recorded SSH endpoint. The command runs offline and matches rows by full container ID.

```powershell
w11term-cli compare-docker-usage before.json after.json --sort memory --filter worker --changes-only --output-file report.md
```

The default sort is largest absolute CPU change. Use `--sort memory` for bytes used or `--sort memory-limit` for percentage points of the memory limit. `--filter QUERY` requires every space-separated term to match the Before name, After name, or container ID, ignoring case. `--changes-only` keeps renames, one-sided rows, and changes in numeric readings or their availability. Missing readings are marked unavailable in the report.

The command writes Markdown to stdout by default. `--output-file PATH` saves a new file atomically and prints a JSON receipt with `result.path`. Exit code `1` reports an error on stderr.

Use `--archive` to produce the same portable JSON as **Save reopenable Docker usage comparison…**. Give `compare-docker-usage ARCHIVE` a single archive to render it after the source files move. The saved order, sort, filter, and changes-only setting are the defaults. Use `--all` to include unchanged rows and `--filter ""` to clear the saved filter.

## Record Docker usage over time

Use `ssh-docker-usage-record` on a connected pane with the same scope and sort options as a single snapshot. Specify a multiple of five seconds from 5 through 115. The recording schedules a sample at the start and every five seconds through the requested endpoint. It lists and matches the containers again at each sample, so replacements and disappearances remain visible as changes in full container IDs.

A filter such as `--filter "state:running health:unhealthy"` tracks the containers that meet those conditions at each sample. To follow the same container through changes in health, use its full `id:` alone. To follow a replacement with the same name, use `name:` instead.

```powershell
w11term-cli --pid 12345 ssh-docker-usage-record --pane 7 --seconds 30 --compose-project edge --output-file incident.json
w11term-cli summarize-docker-usage-recording incident.json
w11term-cli extract-docker-usage-sample incident.json --at-seconds 25 --output-file sample-25.json
```

Samples use the same SSH connection throughout and run one at a time. A later failed or missed sample leaves a gap. The last read can finish after its scheduled time. The recording is saved to a new file after the capture completes. A failed initial sample, a changed connection, or a canceled capture before completion prevents publication of a recording.

Direct control clients use `"verb":"ssh-docker-usage-record"` with the same fields as a live snapshot, plus `seconds` and a required absolute `output_file`. The reply includes `result.recording_path`, the connection generation, and the scheduled and captured sample counts.

The versioned summary reports captured and scheduled counts, gap reasons, and per-container sample coverage and peaks. Peak offsets identify scheduled sample positions, and each saved sample also records its actual Windows-local completion time. CPU and memory-limit values use hundredths of a percent, and memory used is in bytes. Extract a successful slot as a normal Docker snapshot for comparison or budget checks. Use `--output-file` with either offline command to save a new JSON file.

Open a recording with **Diagnostics → Open saved diagnostic…** or `w11term-cli open-diagnostic --window ID --kind docker-usage-recording --file incident.json`. Select a scheduled sample, jump to a container’s peak, or save the selected capture as a standard Docker usage snapshot. A gap shows its reason in the sample selector.

## Compare peaks across Docker recordings

Use `compare-docker-usage-recordings` with two saved recordings from the same SSH endpoint. The report compares each container’s peak CPU, memory used, and memory-limit usage across the two recordings and includes the offset and actual capture time of each peak.

```powershell
w11term-cli compare-docker-usage-recordings before.json after.json --sort memory --filter worker --output-file comparison.json
w11term-cli compare-docker-usage-recordings before.json after.json --match-replacements-by-name
```

Containers match by full ID, including across renames. With `--match-replacements-by-name`, an unmatched Before container can pair with an unmatched After container that has the same latest name and a different ID. The name must identify only one recorded ID on each side, including earlier aliases. The report identifies name matches explicitly and includes both IDs. Unpaired containers appear on their recorded side.

The versioned `w11term-docker-usage-recording-comparison` JSON reports observed change as a direction and an exact magnitude. CPU and memory-limit changes use hundredths of a percentage point. Memory changes use bytes. The `comparable` flag requires matching capture scopes and schedules, every scheduled sample captured, and readings for the metric whenever each paired container was present. Observed changes from partial evidence remain visible with that flag cleared. A metric lacking a measured peak on either side has no change.

The default sort ranks the largest absolute observed CPU changes first. `--sort memory` and `--sort memory-limit` rank the other metrics. Each term in `--filter` must occur in a recorded name or full ID on either side, ignoring case. The command writes JSON to stdout or saves it to a new file and prints a JSON receipt with `--output-file`.

Use `--archive` or **Save reopenable Docker recording comparison…** to embed both complete recordings alongside the filter, sort, and matching mode. Diagnostics can reopen the archive and navigate to either peak after the source files move. The CLI also accepts a single archive as input and restores its saved settings. Override them with `--sort`, `--filter`, or either matching flag, including `--match-by-id` to restore strict ID matching.

```powershell
w11term-cli compare-docker-usage-recordings before.json after.json --sort memory --archive --output-file portable.json
w11term-cli compare-docker-usage-recordings portable.json
w11term-cli open-diagnostic --window 1 --kind docker-usage-recording-archive --file portable.json
```

## Extract a full Docker recording

In **Export Docker recording comparison**, choose **Save Before recording…** or **Save After recording…**. Each action saves the complete recording with its original scope, samples, and gaps, including containers outside the comparison filter. It works with embedded recordings after the original files move.

```powershell
w11term-cli extract-docker-usage-recording portable.json --side after --output-file next-baseline.json
```

Choose `--side before` or `--side after` for a saved comparison archive, including a checked repeat archive. The command writes the recording JSON to stdout by default. Pass `--output-file` to save to a new path and print a JSON receipt. The extracted recording is ready for Diagnostics, offline checks, or a new baseline repeat.

## Check Docker usage budgets

Run `check-docker-usage` with two snapshots or one portable archive and at least one limit. Each limit applies to the increase of every selected, recorded container matched by full ID. Decreases count as zero. CPU and memory-limit increases are percentage points with up to two decimal places. CPU budgets can exceed 100 points on multicore hosts. Memory used is measured in bytes.

```powershell
w11term-cli check-docker-usage before.json after.json --filter worker --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864 --output-file verdict.json
w11term-cli check-docker-usage incident.json --max-memory-limit-increase-pp 10
```

The archive's saved filter is used by default, and `--filter ""` selects all recorded containers. Checks include unchanged containers. The versioned `w11term-docker-usage-check` JSON records the capture scopes and timestamps, measured coverage, IDs with missing readings, and the largest observed increase and IDs over each limit. Each limit is inclusive. The command writes JSON to stdout or saves a new file atomically with `--output-file` and prints a JSON receipt.

Exit code `0` means every selected container has readings for the requested metrics and meets every limit. Exit code `2` reports a measured breach across fresh captures with identical capture scopes. Exit code `1` covers errors or inconclusive results, including stale snapshots, differing capture scopes, an empty selection, or missing readings without a measured breach.

## Check peak Docker usage in a recording

Use `check-docker-usage-recording` with a saved recording and at least one peak limit. The check uses every captured sample. CPU and memory-limit ceilings are percentages with up to two decimal places. CPU ceilings can exceed 100% on multicore hosts. Memory used is measured in bytes. A reading equal to the ceiling passes.

The recording viewer exposes the same check under **Docker peak budgets**. It uses the current container filter and can jump from each metric to its peak sample. **Save Docker budget report…** exports the versioned verdict.

```powershell
w11term-cli check-docker-usage-recording incident.json --filter worker --max-cpu-percent 175.25 --max-memory-bytes 67108864 --output-file verdict.json
w11term-cli check-docker-usage-recording incident.json --max-memory-limit-percent 85
```

Each space-separated filter term must occur in the full ID or a recorded name, ignoring case. Readings stay grouped by full ID through renames, and replacements with new IDs are evaluated separately. A container absent from a successfully captured slot has no expected reading for that slot.

The versioned `w11term-docker-usage-recording-check` JSON includes the recording's scope and gaps and, for every selected container and metric, the number of present and measured samples and the observed peak. The peak includes its scheduled offset and actual recorded timestamp. The command writes JSON to stdout by default or saves it to a new file and prints a JSON receipt with `--output-file`.

Exit code `2` reports a measured breach, including when the recording has gaps. Exit code `0` requires at least one selected container, all slots captured, and each requested measurement present and within budget whenever a selected container appears. Exit code `1` covers inconclusive results and errors.

## Check peak regressions between Docker recordings

Run `check-docker-usage-recordings` with two saved recordings or one portable recording comparison archive. Set at least one inclusive limit on peak increase. CPU and memory-limit increases use percentage points with up to two decimals, and memory used is measured in bytes. Decreases count as zero.

```powershell
w11term-cli check-docker-usage-recordings before.json after.json --filter worker --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864
w11term-cli check-docker-usage-recordings portable.json --max-memory-limit-increase-pp 10 --output-file verdict.json
```

An archive supplies its saved filter, sort, and matching mode. Use `--filter`, `--sort`, `--match-replacements-by-name`, or `--match-by-id` to override them. The versioned JSON contains the comparison evidence and each container and metric outcome, with reasons for inconclusive results. Use `--output-file` to save the verdict to a new file and print a JSON receipt.

Exit code `0` requires matching scopes and schedules, at least one selected container, both recordings fully captured, and every requested metric measured and within its limit for each pair. An unpaired container makes that check inconclusive. Exit code `2` means at least one measured After peak exceeds the allowed increase from a complete Before baseline in matching captures. That breach remains decisive if the After capture has gaps or missing readings. Exit code `1` covers inconclusive results and errors, including an incomplete Before baseline.

In Diagnostics, expand **Docker peak increase budgets** in the recording comparison. Enter any of the limits and review the result for the filtered containers. **Save Docker regression verdict…** saves the versioned JSON with the comparison evidence.

## Repeat a Docker baseline and check its budget

Use `ssh-check-docker-usage-repeat` with a saved baseline recording, a verified SSH pane, and one or more peak increase limits. The new recording uses the baseline's Compose scope, container filter, sort, and sample schedule. Use `--connection-generation` to select a particular authenticated connection and `--match-replacements-by-name` to match unambiguous replacements.

```powershell
w11term-cli ssh-check-docker-usage-repeat baseline.json --pane 7 `
  --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864 `
  --output-file checked-deploy.json
w11term-cli check-docker-usage-recordings checked-deploy.json
```

The command atomically publishes a new comparison archive with both recordings, the limits, and the evaluated outcome. The receipt includes `outcome`, `budgets`, the scope and schedule, and the published `path`. Exit code `0` means passed, `2` means exceeded, and `1` means inconclusive or failed. A successfully evaluated inconclusive result includes the saved archive and receipt. A capture or validation failure returns an error.

Diagnostics restores the saved limits when opening the checked archive. The offline check uses them when given the archive without limit flags. Explicit limits take precedence. Saving a checked comparison again evaluates its limits with the comparison settings being saved.

The control verb is `ssh-check-docker-usage-repeat`. Send `pane`, optional `connection_generation`, absolute `baseline` and `output_file` paths, and a `budgets` array. Each entry has a `metric` of `cpu`, `memory_used`, or `memory_limit` and a `maximum` in bytes or hundredths of a percentage point. Set `match_replacements_by_name` to enable name matching.

## Capture Docker peak evidence from a script

Use `compare-ssh-docker-peak-evidence` with two saved Docker usage recordings or one recording comparison archive. Select a positive SSH pane ID, a full lowercase hexadecimal Before container ID, and one budget flag from the recording check. Choose `--logs` or `--events` and a new output file. Omit `--after-id` to use the same container ID on both sides. When the IDs differ, they must form an unambiguous replacement pair in the recordings.

```powershell
w11term-cli compare-ssh-docker-peak-evidence before.json after.json --pane 7 `
  --before-id $beforeId --after-id $afterId --events --max-cpu-increase-pp 20 `
  --output-file peak-events.w11log
w11term-cli compare-ssh-logs peak-events.w11log --category all
```

The selected pane must match the recorded SSH endpoint. Use `--connection-generation` to require a particular authenticated connection. Both reads use that connection's sibling tool channels and center separate five-minute windows on the two actual peak sample times. A successful capture exits zero and publishes the complete bundle, including any exceeded or inconclusive verdict. Use `check-docker-usage-recordings` when the verdict should determine the exit code.

The control verb is `compare-ssh-docker-peak-evidence`. Send `pane`, optional `connection_generation`, absolute `before` and optional `after` paths, `before_id`, optional `after_id`, `metric`, `maximum`, `source`, and absolute `output_file`. A single path is a comparison archive. The source is `logs` or `events` and the metric is `cpu`, `memory_used`, or `memory_limit`. The maximum is in bytes or hundredths of a percentage point, following the metric.

The receipt includes the verified `pane`, `connection_generation`, `endpoint` with `host`, `user`, and `port`, `source`, `metric`, recorded `verdict`, and published `path`. Each side gives `container_id`, `offset_seconds`, the UTC RFC 3339 `sampled_at`, and a `range` with inclusive `from` and exclusive `before` in Unix seconds. Open the bundle in Diagnostics or read it offline with `compare-ssh-logs`.
