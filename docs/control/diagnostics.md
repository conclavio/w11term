# Open SSH Health and saved diagnostics

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [View SSH Health](#view-ssh-health)
- [Open SSH diagnostics](#open-ssh-diagnostics)
  - [Check diagnostic tools](#check-diagnostic-tools)
  - [List saved diagnostics](#list-saved-diagnostics)
- [Find busy Linux threads](#find-busy-linux-threads)
- [Capture and compare process memory](#capture-and-compare-process-memory)
- [Open process I/O, logs and reports](#open-process-io-logs-and-reports)

## View SSH Health

Open **More → SSH Health** or find **SSH Health** in the command palette while using a connected Linux SSH pane. The sidebar shows the verified endpoint, load averages, and uptime. Expand **CPU** for per-logical-CPU utilization, **Memory** for usage and swap, and **Disk** for the SSH session's mountpoints. CPU utilization appears after two readings. Local filesystem capacity appears when the host can report it.

Select a single numeric PID in a Linux SSH terminal and choose **Find selected PID in SSH Health** in the command palette. The **Processes** view filters the current sample to that exact number. Clear the filter to see other processes. A number can be reused after a process exits, so check the row before choosing **Inspect**. The lookup sends no terminal input and starts no trace.

To see what a supervisor started, select its numeric PID in the terminal and choose **Find children of selected PID in SSH Health**. You can also enter `ppid:42` in **Processes** to show the direct children of PID 42. Add words such as `ppid:42 worker` to narrow the results by name. The tree keeps ancestors visible for context and restores collapsed branches when you clear the filter. If a sample omits parent information, the filter shows the available coverage. Only a reported parent of zero matches `ppid:0`.

In **Services**, type `unit:worker@blue.service` to match a complete systemd unit name. In **Containers**, use `name:web` for an exact Docker name or `id:a1b2` for a full ID or prefix. Names are case-sensitive. An ID prefix shows every match. Combine these filters with ordinary search words, such as `name:web running`. Filtering runs locally on the current list and stays in effect when you refresh it.

If you use **Back** and reopen **Services**, Health fetches a fresh list and reapplies your search, status filter and sort order for that connection. Closing Health or reconnecting resets these choices. Searches in the journal and in Containers stay separate.

The following Docker filters work in **Containers**, including project and service views, and in live usage snapshots and recordings. Combine terms with spaces to require all of them. Type the field names in lowercase.

| Search | Matches |
| --- | --- |
| `state:running` | The exact lifecycle state, independent of the image or container name |
| `health:healthy` | Containers reporting healthy. Other values are `unhealthy`, `starting` and `none` (no health status shown) |
| `attention:true` | Dead, restarting or unhealthy containers. Use `attention:false` for the rest |
| `name:web id:A1B2` | The exact name and a case-insensitive hexadecimal ID prefix |
| `state:running health:unhealthy nginx` | Running containers reporting unhealthy whose inventory text contains nginx |

You can also select a service instance such as `worker@blue.service` or a 12- or 64-digit hexadecimal Docker ID on one visible terminal row. Choose **Find selected service in SSH Health** or **Find selected container in SSH Health** in the command palette. This opens the matching list with an editable filter. Service lookup includes stopped units and keeps your sort order. The selected text stays local. Opening logs, inspecting a row, and changing service state are separate actions.

Select any row under **Top CPU processes** or **Top memory processes** to see that live process’s executable, owner, working directory and arguments. The row stays bound to the SSH pane, connection, PID and process start time. A refresh can change the order without changing the target. **Back to Health** restores the expanded charts. Opening the same inspector from **Processes** still returns to the filtered list.

Use **Refresh process details** in the Health toolbar to take a new reading or retry a failed lookup. Health checks the original connection, PID and process start time on each read. If that PID now belongs to another process, return to the list to inspect it. Refresh keeps the same Back destination.

From process details, **Open process service journal** checks the process start time while resolving its owning systemd system service and opens that unit’s journal. **Back to process details** restores the inspector, including after a failed lookup. If you arrived through **Inspect main process** in a service, return to that service to see its journal.

Health refreshes every five seconds on a separate channel of the pane's existing SSH connection. **Refresh SSH Health** requests another sample. If a probe fails, the last good values remain marked stale. Switching between panes on the same verified SSH connection keeps polling and graph history intact. Independent connections have separate histories. While Health is open, it remembers up to three inactive connections and polls only the current one. [SSH Health navigation](../guide/health.md#read-ssh-health)

Expanding **CPU** or **Memory** also collects process details. Each ranking shows up to ten processes visible to the SSH account. CPU ranks activity between consecutive samples, where 100% is one logical CPU. Memory ranks reported resident memory, which can include pages shared by several processes. Closing both sections stops process collection. A limited scan labels its ranking as partial.

In **Disk**, select a mount to scan its allocated space and rank the immediate directories by size. Select a directory to drill down one level, use **Up** to return to its parent, or choose **Mounts** to switch filesystems. Scans use Bash, GNU coreutils, and `findmnt` on the host. They use the SSH account's read access, stay on the selected filesystem, and run only on request. **Stop disk scan** cancels the request. When a time, output, or access limit interrupts the scan, completed directory results remain visible with a **Partial disk scan** label.

After a complete or partial directory scan, **Largest files** runs a separate read-only check using GNU `find` and `stat`. It lists immediate regular files on the same device without following symlinks. Each name is shown separately, so hard links can refer to the same allocation. The check stops after three seconds, 1,025 entries or 512 KiB of file rows. At a limit, **Partial file scan** means a larger file may be missing. **Directories** returns to the previous results immediately.

After a complete or partial scan in **Disk** or **Disk I/O**, choose the folder icon **Open scanned directory in Files** to browse it over SFTP. Close Files to return to the same scan and continue navigating. This action is available when Files can use the exact remote path on the same SSH connection.

## Open SSH diagnostics

You can also drop a `.w11diff` onto **Diagnostics overview** or use
**Open saved diagnostic…** to [review a file or pane comparison](text.md#compare-pane-text).

**Recent files** in **Diagnostics overview** remembers the last 12 Linux triage reports, fleet batch summaries, folded CPU profiles, packet captures, or syscall trace sets opened or saved in the Windows app. The list survives app restarts. Use the file actions menu to **Pin** up to 12 entries in a separate section. **Unpin** moves an entry back to recent files. **Copy path** copies the full Windows path. For split syscall traces, **Copy paths** copies one path per line in the original selection order, and reopening loads the same set. Packet captures reopen in the capture panel, where you can choose **Open in Wireshark**. **Forget** removes the entry from the list and leaves the artifact on disk.

**Recent comparisons** remembers the last eight comparisons of saved sources across app restarts. Choose a comparison to reopen its original Before and After files or Working and Failing trace sets. The viewer verifies any associated capture reports when reopening. Open the row's **Comparison actions** and choose **Forget comparison** to remove it from the list and keep its files and their individual history entries.

You can also reopen a pair directly from **Find saved diagnostic…**. Type `^comparison$` to list recent pairs, then add terms from either side. For example, `^comparison$ january february` searches both file sets, their folders and associated capture reports. The arrow shows which side comes first. Press **Enter** to reopen the pair in that order, even if the individual files have fallen out of recent history.

Choose **Find saved diagnostic…** in the command palette to search pinned and recent files by name, path, artifact type, or pin state. Names support fuzzy abbreviations. The palette's search operators also apply, so `pinned .pcapng$` finds pinned captures or pairs with a matching member. Enter reopens the selected artifact with its saved report or comparison when available. Escape returns to the current view.

Choose **Compare from Diagnostics history…** in the command palette to select two saved files by search. Enter chooses the baseline, then the next search shows other files of that type. Enter opens the comparison and verifies any remembered reports. A split syscall trace stays together as one choice. Escape cancels either step.

When you save a syscall capture report in the viewer, verify a report, or launch with one, the trace's history entry remembers the report path. Reopening the trace or comparing it from history checks the report again. If a remembered report is missing or differs from the trace, the trace opens with a warning and the comparison export records it for that run. Restoring the report or verifying a new one makes its coverage available again.

Choose **Use as baseline** on a saved CPU profile, triage report, fleet batch summary, or syscall trace. Then choose **Compare with baseline** on another entry of the same kind to open the two files directly in their comparison viewer. The baseline is the Before or Working side. The selection stays in the current window until you replace it, choose **Clear baseline**, or remove the entry from the list.

Open **More → Diagnostics → Diagnostics overview** or search for **Diagnostics overview** in the command palette. The overview shows the connected SSH endpoint for the focused pane and updates when you switch panes. Use its entries to open Linux performance triage, CPU flame graph, packet capture, or the syscall trace viewer. The tools retain their direct command-palette entries.

Use **Back** in the triage, flame graph, or packet capture panel to return to the overview. Open saved reports, folded stacks, and syscall traces even when you have no active SSH connection. Each live capture still has its own target review and start action.

In **Diagnostics overview**, choose **Open saved diagnostic…** or drop files into the labelled area. The overview recognizes `.folded`, `.collapsed`, triage `.json`, `.pcap`, `.pcapng`, `.cap`, `.strace`, and split `name.PID` traces. Select one saved file or all the parts of a single split trace. Each viewer validates the file before adding it to recent diagnostics.

Choose **More diagnostic file actions → Compare saved diagnostics…** to browse for two CPU profiles, Linux triage reports, fleet batch summaries, packet captures, or syscall traces. Pick the baseline first. It becomes **Before** in a CPU, triage, or packet comparison and **Working** in a syscall comparison. For a split trace, select all the files for that run in its dialog. Cancel either dialog to return to the overview. For files already in **Recent files** or **Pinned files**, choose **Use as baseline** on one file, then **Compare with baseline** on another of the same type.

Recent and pinned CPU profiles remember capture reports you save or successfully verify, including reports verified from a comparison. Reopening a profile or comparing it from the list checks the report against the loaded folded stacks again. If the report is missing or no longer matches, the graph or comparison still opens and shows a warning for the affected recording. Use **Verify capture report…** or the corresponding comparison button to associate a replacement report.

Recent and pinned packet captures also remember saved or verified reports. Reopening or comparing entries rechecks each report against the capture before displaying the verified details. If verification fails, the viewer opens the capture and explains which report failed. Open the affected capture and choose **Verify capture report…** to remember a replacement.

Use `w11term.exe` to launch directly into the corresponding offline viewer. Paths can be relative to the working directory or absolute. Repeat `--open-syscall-trace` for all parts of a split trace. A diagnostics-only window uses the full width and starts without opening a terminal or applying the startup profile.

```powershell
.\w11term.exe --open-cpu-profile '.\worker profile.folded'
.\w11term.exe --open-triage-report '.\linux-triage.json'
.\w11term.exe --open-triage-report '.\linux-triage.json' --check pidstat --line 161
.\w11term.exe --open-triage-report '.\linux-triage.json' --check dmesg --stream stderr --line 1
.\w11term.exe --open-health-snapshot '.\ssh-health.json'
.\w11term.exe --open-packet-capture '.\capture.pcapng'
.\w11term.exe --open-syscall-trace '.\run.321' --open-syscall-trace '.\run.322'
```

To start in the comparison view, supply the Before or Working files with the `--open-*` option and the After or Failing files with `--compare-with`. For split syscall traces, repeat the option for each side independently. The viewer adds both sources to recent diagnostics. Use **Back to flame graph**, **Back to report**, **Back to capture**, or **Back to working trace** to return to the baseline.

```powershell
.\w11term.exe --open-cpu-profile '.\before.folded' --compare-with '.\after.folded'
.\w11term.exe --open-triage-report '.\before.json' --compare-with '.\after.json'
.\w11term.exe --open-triage-batch '.\before\summary.json' --compare-with '.\after\summary.json'
.\w11term.exe --open-packet-capture '.\before.pcap' --compare-with '.\after.pcapng'
.\w11term.exe --open-syscall-trace '.\working.321' --open-syscall-trace '.\working.322' --compare-with '.\failing.411' --compare-with '.\failing.412'
```

Use `open-diagnostic` to open files in a running instance. Get the target ID with `list-windows`. The control command preserves desktop focus and returns the window ID, artifact kind, and whether it loaded a comparison. A load error produces a failed reply. Repeat `--file` or `--compare-with` for the parts of a split syscall trace.

### Check diagnostic tools

Select a connected Linux SSH pane, open **Diagnostics overview** and choose **Check SSH tools** beside **Tools**. The check uses a separate channel on that pane’s authenticated SSH connection. Shells sharing that connection can see the same results. Opening the overview or switching shells sends no probe. Choose **Check again** after installing a package. A separate login to the same host needs its own check.

The check looks for `perf`, `tcpdump`, `strace`, `mpstat`, `pidstat`, `iostat`, `sar`, `vmstat`, `free`, `top`, `uptime` and `dmesg` on the diagnostic worker’s path. It also runs `perf --version` to catch a missing kernel-specific executable. It does not start a recording, test capture permissions or install software.

When several packages are missing, the overview shows one command to install them together. Expand **Individual packages** to pick just one. For example, on Debian the command `apt-get install strace sysstat` covers `strace` and four [sysstat](https://packages.debian.org/stable/sysstat) tools (`mpstat`, `pidstat`, `iostat` and `sar`). Tools without a known package stay on the missing list. A triage sample still offers only the package for that check.

Choose **Insert** to put the displayed command at the selected shell’s prompt without changing the clipboard. Review or edit it there and press Enter yourself when ready. This requires a fresh, empty prompt reported by [OSC 133 shell integration](../guide/integration.md) in that direct SSH shell. If the prompt is busy, the terminal is read-only, or broadcast typing is on, w11term explains why insertion is unavailable. Each pane keeps its own insertion messages and command results. You can also use the copy icon to take the command elsewhere.

If **Insert** cannot detect prompt markers, choose **Set up shell integration**. This opens the command history guide for the same SSH pane. You can review the script there before making any changes. Choose **Return to pane** to get back to the suggestion.

After you run the line, w11term waits for the shell to report completion. If the reported command matches the inserted line, the suggestion shows its exit code when available. Choose **View install command in history** to see that run’s output, even if you ran the same command again. An edited line or missing markers can prevent a match. No extra command runs on the server. Use **Check again** or repeat the capture review to verify that the tool is now usable.

To check from PowerShell, use an existing SSH pane ID.

```powershell
$reply = & $ctl --pid 12345 check-diagnostic-tools --pane 7 | ConvertFrom-Json
if (-not $reply.ok) { throw $reply.error }
$reply.result.missing
$reply.result.install_commands
```

The JSON result includes `pane`, `connection_generation`, `distribution`, `available`, `missing` and `install_commands`. A successful check can report missing tools. If the distribution and package manager cannot be matched, `distribution` is null and the command list is empty.

### List saved diagnostics

Closing a window leaves its queued history updates running. After the last window closes, w11term allows up to two seconds for those updates to finish. If another process keeps the history file locked, a recent item may be missing on restart. You can still open the saved file directly.

`w11term-cli list-saved-diagnostics` reads the current user's Diagnostics catalog while the app is open or closed. The JSON reply contains `result.entries` and `result.comparisons`. Each entry gives its `kind`, absolute `paths`, an optional `capture_report`, and `pinned: true` for a pin. Each comparison gives its `kind`, two sets of paths in `sides`, and the corresponding optional paths in `capture_reports`. Index 0 is Before or Working and index 1 is After or Failing. Split traces retain every member path.

Use `--section pinned`, `--section recent`, or `--section comparisons` to select one part of the catalog. Combine it with `--kind KIND` from `open-diagnostic --help` and `--path-contains TEXT` for a case-insensitive literal match on any source or associated capture report path. Each section retains the catalog order. A new or unmatched catalog returns empty arrays. Entries remain listed if their files moved. Opening or comparing the source files performs the normal verification.

```powershell
$reply = w11term-cli list-saved-diagnostics --kind deployment-evidence --section comparisons | ConvertFrom-Json
$comparison = $reply.result.comparisons | Select-Object -First 1
if ($comparison) {
    w11term-cli compare-sftp-deployment-evidence ($comparison.sides[0][0]) ($comparison.sides[1][0])
}
```

For saved SSH Health readings, use `open-diagnostic --window ID --kind health-snapshot --file PATH`. Add `--compare-with AFTER` to compare two snapshots offline. The viewer shows the recorded SSH endpoints and converts the sample times to the viewing machine's Windows time zone.

For a self-contained file from **Save reopenable SSH Health comparison…**, use `open-diagnostic --window ID --kind health-comparison --file PATH` or launch `w11term --open-health-comparison PATH`. The file contains both readings.

For a two-minute history from **Save SSH Health history…**, use `open-diagnostic --window ID --kind health-history --file PATH` or launch `w11term --open-health-history PATH`. The viewer restores the saved charts offline.

Add `--compare-with AFTER` to either command to open a Before and After comparison of two histories. Select a measurement to see local peak times, sample counts, gaps, and both series on a shared scale. Each series ends at its own latest recorded interval.

To open a self-contained comparison, use `open-diagnostic --window ID --kind health-history-comparison --file ARCHIVE` or launch `w11term --open-health-history-comparison ARCHIVE`.

Use `open-diagnostic --window ID --kind health-process-handles --file REPORT` or launch `w11term --open-health-handles REPORT` to inspect a saved open-handle snapshot or a report with an embedded baseline.

Add `--compare-with AFTER` to either command to compare two independently saved handle snapshots offline, with `REPORT` as Before. The recorded SSH endpoint, user, PID, and process start ticks must match. When both samples record a `boot_id`, it must match too. Missing boot IDs are accepted and flagged in the comparison view.

Use `open-diagnostic --window ID --kind health-process-memory --file REPORT` or launch `w11term --open-health-process-memory REPORT` to reopen a **Save process memory report…** file offline. The version 1 `w11term-ssh-process-memory` JSON contains the verified SSH endpoint, PID, Linux start tick, original sample timestamp with its Windows offset, and a `stale` flag. The `reading` field embeds the versioned probe response, preserving its units, unavailable counters, exact cgroup path bytes, and measured zero values.

## Find busy Linux threads

Use `ssh-process-threads` to get the same one-second CPU sample as [Inspect process threads](../guide/processes.md#threads-and-storage-io). This uses a separate SSH channel and leaves the shell and keyboard focus alone. Start with `ssh-health-snapshot --processes` so a reconnect or a reused process ID stops the request.

```powershell
$ctl = '.\w11term-cli.exe'
$instance = 12345  # Windows w11term PID
$pane = 1
$health = (& $ctl --pid $instance ssh-health-snapshot --pane $pane --processes | ConvertFrom-Json).result
$proc = $health.snapshot.processes.entries | Where-Object pid -eq 4242
if (!$proc) { throw 'Select a PID from the current snapshot' }
$scan = (& $ctl --pid $instance ssh-process-threads --pane $pane --connection-generation $health.connection_generation --process-pid $proc.pid --process-start-ticks $proc.start_ticks | ConvertFrom-Json).result
if (!$scan) { throw 'Refresh the process list and check the connection' }
$scan.threads | Format-Table tid, name, state, cpu_tenths_percent, last_cpu, thread_start_ticks
```

The pipe request takes `pane`, `connection_generation`, `process_pid` and `process_start_ticks`. The reply includes the same fields, `interval_ms`, `partial` and up to 256 threads sorted by CPU usage. A value of 1000 means one logical CPU. A null value means there was no comparable reading, as can happen when a TID is reused. A partial scan can miss a busy worker.

To [profile a single worker](cpu.md#profile-a-single-linux-thread), use the same scan to select the thread and check both start times before recording a CPU flame graph.

To [trace a worker](syscalls.md#capture-linux-syscalls), pass the SSH generation and both start times from the same sample. The preview refuses to issue a review ID if the pane has reconnected, the process has changed or the worker has been replaced. A successful preview leaves the process running without attaching.

```powershell
$worker = $scan.threads | Where-Object tid -eq 4251
if (!$worker) { throw 'Choose a thread from this sample' }
$target = @('--pane', $pane, '--attach-pid', $scan.process_pid, '--attach-tid', $worker.tid, '--seconds', 10)
$sample = @('--connection-generation', $scan.connection_generation,
            '--process-start-ticks', $scan.process_start_ticks, '--thread-start-ticks', $worker.thread_start_ticks)
$plan = (& $ctl --pid $instance preview-syscall-capture @target @sample | ConvertFrom-Json).result.plan
if (!$plan.review_id) { throw 'Check the preview error and refresh the thread list before tracing' }
$plan.strace_arguments
```

## Capture and compare process memory

To capture the same report from a connected Linux pane, run `w11term-cli ssh-process-memory-snapshot --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS [--output-file PATH]`. Get the generation, PID and `start_ticks` from `ssh-health-snapshot --pane ID --processes`. The capture uses the SSH tool channel and leaves the interactive shell and pane focus alone. A changed SSH connection or reused PID fails the capture.

The direct request uses `verb: "ssh-process-memory-snapshot"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, and an optional absolute `output_file`. The reply identifies the pane and connection generation. It includes `report` when no destination is supplied, or `report_path` when it writes a new file. The capture refuses an existing destination.

Use `w11term-cli ssh-process-memory-record` with the same arguments plus `--seconds N` for a history. The direct request uses `verb: "ssh-process-memory-record"` and adds `seconds`. Durations are multiples of five from 5 through 115 seconds. The recording starts immediately and includes a slot at the requested end time. A slot that passes its five-second deadline is saved as `null`. If the process disappears or its PID is reused after a reading, earlier samples are saved and the remaining slots are empty. The report and CLI reply include `termination` with the zero-based `sample_index` and `reason`. Other probe failures and changes to the SSH connection abort the recording before publication. Only one timed Health recording can run per SSH transport. The reply reserves a new file when `output_file` is supplied.

Run `w11term-cli summarize-ssh-process-memory-history FILE [--format json|markdown] [--output-file PATH]` offline. The summary reports the first, peak, and last measured values with scheduled offsets and counts of available readings. Group memory and swap are summarized separately for each exact cgroup path. JSON preserves the offsets in the capture, and Markdown displays the sample times in the viewing machine’s Windows time zone.

Open the same recording in the GUI with `open-diagnostic --window ID --kind health-process-memory-history --file FILE` or launch `w11term --open-health-process-memory-history FILE`. The control reply has `comparison: false`. The viewer shows coverage, first, peak, and last values, and the original counters for a selected sample.

Add `--compare-with AFTER` to either GUI command to compare two saved histories. The control reply has `comparison: true`. Use `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER [--format json|markdown] [--output-file PATH]` for the same comparison offline in a script. Changes use the first, peak, or last measured value on each side. A missing measurement leaves the change unavailable. Group deltas require an exact path and matching SSH endpoints.

To save both histories in one file, choose **Save reopenable memory history comparison…** or run `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER --archive --output-file FILE`. The version 1 archive embeds the two histories, their file names, and the displayed Before/After order. Open it with `open-diagnostic --window ID --kind health-process-memory-history-comparison --file FILE`, launch `w11term --open-health-process-memory-history-comparison FILE`, or supply it as the sole input to the CLI comparison. The control reply has `comparison: true`.

**Export memory history comparison as Markdown…** writes the same report as `compare-ssh-process-memory-histories ARCHIVE --format markdown --output-file FILE`. It includes Before and After source names, recorded endpoint and process identity, sample coverage, and all metric and cgroup sections in the displayed order.

Run `w11term-cli check-ssh-process-memory-histories (BEFORE AFTER | ARCHIVE)` to enforce a maximum increase in peak or ending RSS, PSS, or private swap. Supply at least one whole-byte limit with `--max-rss-peak-increase-bytes` or `--max-rss-last-increase-bytes`. Substitute `pss` or `private-swap` for `rss` to check those measurements. An increase exactly at the limit passes, and a decrease counts as zero increase.

Peak checks use each recording’s maximum measured value. The default requires the selected metric in every scheduled bucket on each side. Use `--min-peak-samples N` with a count from 1 to 24 to compare observed peaks with partial coverage. Ending checks require the metric in the final scheduled bucket on both sides. Earlier gaps are allowed for ending checks.

The versioned `w11term-ssh-process-memory-history-check` JSON includes the readings, source identities, coverage, original sample offsets, and per-limit outcome. Use `--output-file PATH` to save it. Exit **0** means all checks passed, **2** means a sufficiently measured increase exceeded a limit, and **1** means the result was inconclusive or the command failed. A measured breach takes precedence over other inconclusive limits.

In a process memory history comparison, expand **Memory budgets** to enter peak and ending limits in bytes. Leave **Minimum peak samples per recording** blank to require every scheduled sample. Swapping Before and After recalculates the results with the same limits. Each reopened comparison starts with empty fields. **Save memory budget report…** writes the same JSON for passed, exceeded, and inconclusive results.

To compare two readings in a completed or saved recording, choose **Use memory sample as baseline**, select a different measured reading, then choose **Compare memory samples**. The pinned reading is Before, even if it happened later. Gaps cannot be compared. The comparison labels show the scheduled slot number and offset. Swap, filter, or save the displayed pair as a process memory comparison archive. **Back to memory samples** restores the original pin and selection.

**Journal around selected memory sample** opens a five-minute window centered on the selected reading’s recorded timestamp. The action requires a matching active SSH pane and a recorded sample. Changing the selection invalidates the previous menu. A pinned baseline stays in place.

With an active SSH pane matching the recording’s host, account and port, **Journal between memory samples…** opens the system, kernel or service journal for the two observation times. The query includes both boundary seconds. It follows the recording order even if you reverse the comparison. The option stays hidden if the clock went backward between those samples, the range exceeds five minutes, or the reports were opened separately. **Back to memory history** returns to the comparison.

In a process memory recording or comparison, **Journal around memory peak…** opens a five-minute system, kernel or service journal window centered on the recorded RSS, PSS, or private swap peak. A comparison lists the matching Before and After peaks separately. The menu requires an active SSH pane with the recorded host, account, and port. **Back to memory history** returns to the same recording or comparison.

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

Add `--compare-with AFTER` to either command to compare two reports with `REPORT` as Before. A successful control reply includes `comparison: true`. Process bytes can be compared across different recorded identities. A cgroup delta requires the same recorded endpoint and the same cgroup or parent path. Unavailable readings and unlimited settings keep their own labels. Local memory events and reclaim counts remain cumulative totals.

Run `w11term-cli compare-ssh-process-memory (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only] [--output-file PATH]` to compare the reports offline. JSON is the default. `--changes-only` hides unchanged rows in either format. `--output-file` writes a new file and returns its path. Markdown uses the viewing machine’s Windows time zone. JSON keeps the original sample offsets.

The JSON kind is `w11term-ssh-process-memory-comparison`, schema version 1. Each section has a stable `id`. Row `metric` values use kernel counter names where available. For example, section `resident` uses `VmRSS` for resident memory, and `cgroup-pressure` uses `some.avg10` for the ten-second stall average. Row observations carry a `kind`, such as `bytes`, `count`, `percent`, or `unlimited`. Missing observations and unavailable deltas are JSON `null`. Byte deltas use an exact integer `magnitude` and a `negative` flag. Pressure deltas use the `percentage-points` unit with a signed `value`. Parent rows include `cgroup_path.base64` to identify the group even when multiple rows share a metric or a path contains non-UTF-8 bytes.

Run `w11term-cli check-ssh-process-memory BEFORE AFTER` or `w11term-cli check-ssh-process-memory ARCHIVE` with one or more limits to check for regressions offline. An increase exactly at a limit passes. If the After value falls, the observed increase is zero.

- `--max-rss-increase-bytes N` and `--max-pss-increase-bytes N` check resident and proportional memory, including samples from different process instances.
- `--max-cgroup-memory-increase-bytes N` and `--max-cgroup-swap-increase-bytes N` check cgroup usage. Both readings must use the same recorded SSH endpoint and exact cgroup path.
- `--max-cgroup-full-increase-pp N` checks the ten-second full memory stall average for the same cgroup scope. It accepts 0 through 100 percentage points with up to two decimal places. The JSON records these check values in hundredths of a percentage point.

The JSON kind is `w11term-ssh-process-memory-check`, schema version 1. It includes both reports’ metadata, their cgroup paths if available, and each check’s limit, readings, observed increase, and outcome. A stale report makes every check inconclusive. An unavailable measurement or a different cgroup scope makes the affected check inconclusive. Exit 0 means all checks passed, exit 2 means an observed increase exceeded a limit, and exit 1 means the result was inconclusive or the command could not read the inputs or write the result. An observed breach takes precedence over other inconclusive checks. Use `--output-file PATH` to write the same JSON to a new file and return its path.

Use **Save reopenable process memory comparison…** in Diagnostics or `w11term-cli compare-ssh-process-memory BEFORE AFTER --archive --output-file PATH` to keep both reports in one file. The `w11term-ssh-process-memory-comparison-archive` JSON (schema version 1) has `before` and `after` entries with a display `name` and a complete validated `report`. The GUI saves the displayed order and includes the full reading even when **Changes only** is active.

Open the archive in Diagnostics, use `open-diagnostic --window ID --kind health-process-memory-comparison --file ARCHIVE`, or launch `w11term --open-health-process-memory-comparison ARCHIVE`. The control reply includes `comparison: true`. Both CLI comparison and budget checks accept the archive in place of the original files.

## Open process I/O, logs and reports

Use `open-diagnostic --window ID --kind health-process-storage-history --file REPORT` or launch `w11term --open-health-process-storage-history REPORT` to reopen a **Save storage history…** report. It contains the verified SSH endpoint, PID and Linux start time, and 24 five-second buckets. Each observed bucket records the Windows-local sample timestamp, actual elapsed Linux seconds, and separate read and write rates in bytes per second. JSON `null` preserves gaps and unavailable rates. The viewer restores both charts and displays the sample times using the viewing machine’s Windows time zone.

Add `--compare-with AFTER` to either command to show Before and After on a common chart scale. The comparison keeps each report’s process identity, displays the number of measured buckets for each direction, and shows the change between the observed peaks when both exist. Interval rows align by age within each report and keep their individual sample times.

Choose **Save reopenable process storage comparison…** on either comparison view to write both histories in order in one `w11term-ssh-process-storage-comparison-archive` JSON file. The archive embeds the histories and their display names, so it opens after the original files move. Open it from Diagnostics, use `open-diagnostic --window ID --kind health-process-storage-comparison --file ARCHIVE`, or launch `w11term --open-health-process-storage-comparison ARCHIVE`. The control reply includes `comparison: true`.

For a text report from **Save log snapshot**, use `open-diagnostic --window ID --kind health-log --file PATH` or launch `w11term --open-health-log PATH`. The read-only viewer restores the saved scope, pages through the captured log offline, and supports literal or regex search.

Add `--line N` to either command to open one SSH log snapshot at a specific original line. Numbering includes any earlier entries dropped from retained live output. The control request uses a positive integer `line` and echoes the resolved line in a successful reply. If the requested line is unavailable, the command fails with the available range. Open a single snapshot when specifying a line.

Use `--at-time TIME` with either command to open the earliest captured timestamp at or after that instant. The lookup uses absolute timestamps, even when entries are out of order. Equal timestamps select the first entry in file order. Use RFC 3339 or Windows-local `YYYY-MM-DD HH:MM[:SS]`. Include an offset when the local hour repeats. The command skips entries without a recognized leading timestamp and offset, and fails if the snapshot has no qualifying entry.

Send the time as the optional `at_time` string on a direct control request. Specify one snapshot and choose between `line` and `at_time`. A successful timed open returns the resolved original `line` and its `timestamp` in RFC 3339 with the Windows client's offset at that instant.

For a reopenable SSH log comparison saved as one `.w11log` file, use `open-diagnostic --window ID --kind health-log-comparison --file PATH` or launch `w11term --open-health-log-comparison PATH`. The control reply reports `comparison: true`. The file includes both original snapshots in the saved Before and After order.

To open a source directly, launch `w11term --open-health-log-comparison pair.w11log --side after --line 42`. Choose `before` or `after` from the saved order. Use the original line number returned by `search-ssh-log`, substitute `--at-time TIME` for a timestamp, or omit both to browse the complete source. **Return to SSH log comparison** restores the pair. Recent diagnostics keeps the archive path.

In an existing window, use `w11term-cli open-diagnostic --window ID --kind health-log-comparison --file pair.w11log --side after --line 42`. A successful reply includes `side` and, for a targeted entry, the resolved original `line`. With `--at-time TIME` the reply also includes the resolved `timestamp` with the Windows client's UTC offset at that instant. Pass an explicit offset to select a repeated local hour.

For a Linux triage comparison bundle, use `open-diagnostic --window ID --kind triage-comparison-bundle --file PATH` or launch `w11term --open-triage-comparison PATH`. The control reply reports `comparison: true`.
