# Capture and compare syscall traces

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture Linux syscalls](#capture-linux-syscalls)
- [Inspect saved traces](#inspect-saved-traces)
- [Compare summaries](#compare-summaries)
- [Follow descriptors and compare individual calls](#follow-descriptors-and-compare-individual-calls)

## Capture Linux syscalls

From **SSH Health → Processes → Inspect process I/O**, choose **Trace file I/O** to investigate a busy process. The draft selects **Files and descriptors**, which includes file paths, descriptor operations and process events. It follows the selected process, its threads and children. You can change the preset before review. Only **Trace and save…** and your choice of destination start tracing.

If review finds that `strace` is missing, choose **Insert** to [place the suggested command at the selected SSH prompt](diagnostics.md#check-diagnostic-tools) or use the copy icon. Review and run it in your shell, then choose **Review syscall capture** again. This works for both new commands and running processes. On an unrecognized distribution, install `strace` using the host’s package manager. Installation alone does not grant permission to trace a process.

In **More → Diagnostics → Syscall trace viewer → Capture over SSH…**, choose a connected Linux SSH pane and a trace target. Review stays at the top as you scroll. The reviewed target and limits appear first, with **Trace and save…** beside Review. While tracing, the progress bar and **Stop syscall capture** stay in view.

- **Attach to PID** traces a running process for 1–60 seconds. Enter its Linux process ID or use **Find Linux process** beside the PID field to search the selected SSH pane by name or number. A selection also checks the process start time at review. Select a preset and limits, then choose **Review syscall capture**. Review reads the process identity without attaching. **Trace and save…** rechecks the executable and start time before attaching. Stop, timeout, the byte limit and disconnect detach the tracer. Tracing can slow the application and record sensitive data. Linux must permit tracing the target.
- **Launch program** starts a new command with your executable, a JSON array of arguments and an optional working directory. Stop or a capture limit ends the launched workload.

Both modes show the reviewed endpoint, executable and strace arguments before you choose a new Windows file. The viewer opens the verified trace automatically. **Repeat capture** keeps the preset and limits and asks for a fresh PID. Portable settings files apply to launched commands only.

From a live SSH Health process or service Main PID, choose **Trace this process** to set up a trace in the Health sidebar. The draft keeps the original connection and PID fixed. Review checks the process start time against the Health reading. Select the process again after reconnecting or if the PID was reused. Adjust duration and filters, review, then choose **Trace and save…** and choose a destination. Cancel keeps the reviewed draft in Health. Confirming the destination opens a viewer tab with the running trace and Stop control. Back from results returns to the original process in Health.

On the CLI, use `--attach-pid 4242 --seconds 10` in place of `--program`, `--arg` and `--directory` for both preview and capture. This traces the process and follows its threads and children. The global `--pid` selects the Windows w11term instance. A natural detach reports `detached` without a command exit status.

If you picked the PID from an SSH Health snapshot, pass `--connection-generation` and `--process-start-ticks` together at preview time. For a sampled thread, also pass `--thread-start-ticks`. The [thread discovery example](diagnostics.md#find-busy-linux-threads) shows how to use these checks. For a direct pipe request, put `connection_generation`, `process_start_ticks` and, for a thread, `thread_start_ticks` in a `selection` object alongside `pane` and `options`. Omit `selection` for a fresh lookup by ID.

The start-time flags are only for preview. The subsequent `capture-syscalls` request uses the reviewed options, connection generation and review ID as usual. It checks the target again before attaching.

To isolate one busy Linux thread, choose **Trace only TID** in the [Health thread list](../guide/processes.md#threads-and-storage-io) or add `--attach-tid` to both CLI commands. Use [ssh-process-threads](diagnostics.md#find-busy-linux-threads) to find the owning process ID and thread ID, each from 1 to 4194304. For example, to trace TID 4251 in process 4242 for ten seconds, first review the target.

```powershell
$plan = (& $ctl --pid 12345 preview-syscall-capture --pane 1 --attach-pid 4242 --attach-tid 4251 --seconds 10 | ConvertFrom-Json).result.plan
$plan.options | Select-Object target_pid, target_tid
$plan | Select-Object process_start_ticks, thread_start_ticks, strace_arguments
```

Check that `options.target_tid` is 4251. The plan records both start times in kernel ticks and rechecks them before attaching. The `strace_arguments` list includes `-p 4251` and omits `-f`, [limiting the trace to that thread](https://man7.org/linux/man-pages/man1/strace.1.html). After reviewing the plan, use the same IDs and limits to capture.

```powershell
$job = [guid]::NewGuid().ToString('N')
$threadTrace = ".\thread-4251-$job.strace"
$threadReport = ".\thread-4251-$job.json"
& $ctl --pid 12345 capture-syscalls --pane 1 --attach-pid 4242 --attach-tid 4251 --seconds 10 --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file $threadTrace --report-file $threadReport
```

Use **Save settings…** to export the capture inputs to JSON. **Load settings…** restores those inputs from either a Windows export or a CLI settings file. Review the loaded setup on the selected SSH pane before starting a new trace.

Use a connected Linux SSH pane with SFTP and strace. The per-account lock needs `flock`, `getent` and a home directory owned by the account without group or world write access. Symlinked homes are unsupported. The first capture needs permission to create the lock directory. Launch mode additionally requires `--kill-on-exit`. Review the working directory, executable identity, exact arguments, and capture bounds first. `--arg` can be repeated and each value is passed literally. The command runs as the remote SSH account with stdin, stdout, and stderr disconnected from the terminal.

```powershell
$traceOptions = @('--pane','1','--program','/usr/bin/ls','--arg','-l','--arg','/tmp','--directory','/tmp','--filter','files','--seconds','15','--max-mib','4')
$plan = (& $ctl --pid 12345 preview-syscall-capture @traceOptions | ConvertFrom-Json).result.plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-syscalls @traceOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\example.strace'
```

From a separate prompt, `stop-syscall-capture --pane 1 --connection-generation GENERATION --job-id JOB` requests an early stop on the matching job. Choose a fresh job ID for each run. Stop, the deadline, and the byte limit terminate the launched command and traced descendants. The result gives the stop reason and reports the command's exit status when it completes on its own. A file that reaches the byte limit can end partway through a record.

For comparable runs, save the Linux program, literal arguments, working directory, preset, and limits with `save-syscall-capture-settings`. Pass `--settings-file` to both preview and capture in place of those flags. Each run still selects its own pane, uses its fresh review and job ID, and saves to a new output file.

```powershell
& $ctl save-syscall-capture-settings --program /usr/bin/ls --arg -l --arg /tmp --directory /tmp --filter files --seconds 15 --max-mib 4 --output-file '.\working settings.json'
$traceOptions = @('--pane','1','--settings-file','.\working settings.json')
$plan = (& $ctl --pid 12345 preview-syscall-capture @traceOptions | ConvertFrom-Json).result.plan
& $ctl --pid 12345 capture-syscalls @traceOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id ([guid]::NewGuid().ToString('N')) --output-file '.\working.strace'
```

The trace includes per-call timing and decoded descriptor details. When following descendants, one byte budget covers the full stream. w11term checks the SFTP download's size and SHA-256 before acknowledging remote cleanup and saving a new local file. [strace manual](https://github.com/strace/strace/blob/master/doc/strace.1.in)

In the Windows app, select **Save JSON report alongside capture** during review to save a report such as `worker.strace.json` next to `worker.strace`. The checkbox starts off for each new review. Check the endpoint, paths and arguments before sharing a report. Existing reports are preserved, with later files named `worker.strace-2.json`, `worker.strace-3.json` and so on. A report error leaves the saved trace available.

Add `--report-file '.\working report.json'` to `capture-syscalls` to save a JSON report alongside the trace. It records the reviewed SSH endpoint, the resolved executable and working directory, the literal strace arguments, the stop reason, and the trace's byte count and SHA-256. The reply gives `result.report_path` on success. If the report cannot be written after capture, the trace is still available and `result.report_error` explains the report failure.

```powershell
& $ctl verify-syscall-capture-report '.\working.strace' '.\working report.json' --save-settings '.\syscall settings.json'
```

Verification works offline and accepts a renamed trace with matching bytes. The verified JSON includes the saved capture details at `result.report`.

For a launched command, use `--save-settings PATH` to write the original capture options to a new settings file and get its absolute path in `result.settings_path`. Load that file in the viewer or pass it to `preview-syscall-capture --settings-file PATH` for a fresh review. Process and thread attachments cannot be saved or restored as portable settings. Select live IDs and review them again.

In the Windows syscall viewer, expand **Capture report** after a capture to save its report. Open a single trace file and choose **Verify capture report…** to check the file on disk and view the recorded command, limits, SSH endpoint, and outcome. The viewer accepts the same reports as the CLI.

The viewer shows whether the command ran to completion or the capture stopped early. When comparing saved runs, expand **Capture reports** to verify a report for either side. The report must match the file on disk and the loaded trace. Coverage follows each run when you swap sides, compare summaries, or export the comparison. A just-completed capture carries its outcome automatically.

Choose **Repeat capture…** on a completed process or command capture or its verified report to prefill a new capture tab with the original inputs. The original trace stays open. Select a live SSH pane and review the command and limits again. w11term resolves the executable and working directory on the selected host before you choose a new output file and start the capture. For a single-thread trace, select a current PID and TID for a fresh review.

After the repeated capture finishes, **Compare with original trace** opens both runs in a comparison tab. The original appears under **Working** and the repeat under **Failing**. The comparison uses the records already loaded in the viewer, and both trace tabs stay open.

## Inspect saved traces

A single-thread trace can omit the task ID at the start of each line. In a live capture or after **Verify capture report…**, w11term uses the recorded thread ID for those calls. For a row labeled **PID 42 · TID 43**, use **43** in the timing summary, group search, descriptor filters and CLI task filters (`--pid`, `--working-pid`, `--failing-pid`). The first number identifies the owning process.

Attaching a matching report to an open trace rebuilds the affected call groups, descriptor lifetimes and comparisons. Explicit IDs in individual records take precedence. The original trace bytes stay unchanged. A missing or mismatched report cannot supply an ID.

Open **More → Diagnostics → Syscall trace viewer** to inspect a saved trace offline. Open one combined log or select the files from the same `strace -ff` run together. Names ending in `.PID` identify the process for those split logs. w11term merges files with epoch timestamps. It also merges short runs with ordered time-of-day timestamps that fit in a window under 12 hours. A merge across midnight requires at least one file to show the rollover in its record order. When timestamps are ambiguous or incomplete, the viewer keeps the files in their input order. Capture with `-ttt` to retain dates in longer runs. The viewer shows the date, time, and Windows offset in effect at each epoch-timestamped record alongside its original text. [strace timestamp formats](https://github.com/strace/strace/blob/master/doc/strace-log-merge.1.in)

For a combined `strace -r` log, the viewer adds up the record deltas to show elapsed time from the first timed record. Resumed calls keep their entry time and contribute their resume delta to subsequent records. A missing delta on a trace event makes subsequent elapsed times unavailable. The viewer uses the absolute clock when both absolute and relative timestamps are present. Split files with relative timestamps alone keep their file order. [strace relative timestamps](https://github.com/strace/strace/blob/master/doc/strace.1.in)

The viewer groups adjacent calls with the same process, syscall, resource, and outcome. Each group shows its count and available call duration. Select a group to review its original records, including the two lines for an unfinished and resumed call. Search by PID, name, resource, or errno, choose a filter, and select **Apply filters**. A missing absolute path is marked when the same process later succeeds on that path with the same syscall. The original error stays visible. w11term reads up to 64 MiB or one million records per selection. Very long lines are clipped in the preview and remain available in the source file. [strace manual](https://github.com/strace/strace/blob/master/doc/strace.1.in)

Choose **Syscall timing summary** to rank syscalls by total recorded duration, slowest single call, 95th percentile, call count, or error count. The summary starts with all processes. Enter a PID and choose **Apply summary PID** to inspect one process. Select a row for the slowest call's original records. The counts show how many calls had a duration and how many were incomplete. An unfinished call matched to a resume counts once. Recorded durations come from `strace -T` and can overlap across threads or processes.

Select a syscall to see **p50**, **p95** and **p99** beside the slowest call. These values show how long the fastest 50%, 95% and 99% of timed calls took, respectively. For example, if 99 of 100 reads take 1 ms and one takes a second, p99 is 1 ms and the maximum is 1,000 ms. With fewer than 20 timed calls, p95 is always the maximum.

Each percentile is the observed duration at the nearest rank, counting up from the shortest call and rounding the rank up. This includes timed errors. Unfinished and untimed calls stay in the call counts and are excluded from percentiles. Check the number of timed calls before comparing traces. Both summary commands include `p50_duration_ns`, `p95_duration_ns` and `p99_duration_ns` per syscall as decimal strings in nanoseconds, or `null` if no call was timed.

Choose **Calls at or above p95** to inspect individual calls in trace order. This uses the PID you last applied to the summary and includes every call tied at the cutoff. Each row shows the recorded duration and result. Selecting a resumed call reveals both original records. **Back to timing summary** keeps the selected syscall, sort and page. **Back to syscall groups** returns to your earlier group selection.

Choose **Review timing summary…** to open an editable model draft for one trace. The preview marks the selected syscall and includes the current page of up to 48 rows in rank order, plus totals for the applied scope. Change the sort or apply a PID before opening the draft to narrow the question. Process IDs, trace filenames, paths, commands and original records stay local. Check the syscall names and edit or redact the preview before sending. **Back to syscall viewer** returns to your selection.

When a reply cites a row such as `[syscall:2]`, expand **Cited evidence** to select that syscall in the local timing summary. The viewer restores the reviewed sort and page. Only unique, unchanged rows in the approved draft can produce links. Applying a different PID or replacing the trace retires those links. Saved copies keep the text without access to the original records.

For any syscall kept in the approved summary, open **Calls at or above p95** and choose **Attach slow calls to follow-up**. Review the current page of individual durations, relative start times when available, and outcomes. The selected call is marked. The attachment keeps the original citation number even after sorting. Process IDs, paths, arguments and raw results stay local. You can edit the attachment and question before approving a separate request.

Use `inspect-syscall-trace` for the same summary offline. Repeat `--trace` for the files of a split run. In the JSON, durations are decimal strings in nanoseconds or `null` when unavailable. The slowest call includes one-based file positions in argument order and original line numbers. Add `--output-file` to save the report to a new file.

```powershell
& $ctl inspect-syscall-trace --trace '.\trace.42' --trace '.\trace.43' --pid 42 --sort slowest
```

For a single trace, pass its capture report with `--report PATH` to verify the file size and SHA-256 before summarizing. For a thread capture, the summary’s `capture_outcome.thread_only` object identifies the Linux `pid`, `tid`, `process_start_ticks` and `thread_start_ticks`. The trace alone cannot identify which thread was selected. To inspect the thread capture above, run the following command.

```powershell
& $ctl inspect-syscall-trace --trace $threadTrace --report $threadReport --sort slowest
```

## Compare summaries

Run `compare-syscall-summaries` to compare aggregate counts and recorded durations by syscall. Each row shows the two summaries and signed deltas from working to failing. It ranks by the absolute change in total recorded duration by default. Choose `--sort slowest|calls|errors` to rank by the change in maximum duration, call count, or error count. Use `--filter NAME` for a case-insensitive substring. Repeat `--working` or `--failing` for split traces and use `--working-pid` and `--failing-pid` to scope runs with different PIDs.

In the Windows syscall comparison, choose **Compare summaries** for the same view. Enter either PID or a syscall name, then choose **Apply summary filters**. Select a syscall to see counts, timing coverage, and deltas. **Open working slowest call** and **Open failing slowest call** open the original records in a separate tab. Close the evidence tab to return to the selected summary row. **Export summary comparison…** saves the same JSON as the CLI. **Back to call comparison** restores the detailed comparison.

Choose **95th percentile** in the single trace or **Change in 95th percentile** in the comparison. Both CLI commands accept `--sort p95`. The single trace orders measured p95 from high to low. The comparison ranks by the size of the change and keeps its sign. A positive `p95_duration_delta_ns` means the failing run was slower at p95. If either side has no calls or any calls without timings, the delta is `null` and the row sorts after measured changes.

Duration deltas use decimal nanosecond strings and are null when any recorded call in the row lacks timing. A syscall absent from one side has zero recorded total duration for that comparison and no maximum. Each side retains the timed-call count and original file and line positions for its slowest recorded call. Total duration can overlap across threads. The command runs offline and accepts `--output-file` to save a new JSON report.

Syscalls with recorded error codes include `errno_changes`, ranked by the absolute count change for each errno. Each side gives the count and the file and line positions for the first record with that code. The `later_successes` count shows how many missing-path errors had a later matching success for the same syscall, absolute path, and process. The Windows **Errno breakdown** lets you select an error code and open its first original record on either side where it occurred. The aggregate `--max-error-increase` limit still checks the total error count per syscall.

```powershell
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'read' --sort total
```

Add `--max-total-increase-ms`, `--max-slowest-increase-ms`, `--max-p95-increase-ms`, `--max-call-increase`, or `--max-error-increase` to check per-syscall increases in CI. Each limit is inclusive and applies to every selected syscall. Duration limits accept nonnegative milliseconds with up to six decimal places. Call and error limits accept nonnegative whole counts.

For example, `--max-p95-increase-ms read=3` allows a rise of up to 3 ms in the 95th percentile of reads. A faster maximum can still accompany a slower p95. An unavailable p95 delta makes this check inconclusive.

Use `--max-errno-increase ERRNO=N` to check one error code per syscall. Repeat the option for different uppercase error codes. A selected syscall with no occurrences of that code on one side has a count of zero for that side. The report identifies each limit with `metric: "errno"` and its `errno` field. Combine these limits with the aggregate error limit and the same syscall and PID filters.

Set individual limits in the same run with `SYSCALL=N` or `SYSCALL=MS` for count or timing options, and `SYSCALL:ERRNO=N` for errno limits. The name matches the recorded syscall exactly within the active PID and text filters. You can combine a broad limit with limits for specific syscalls. Each scoped JSON entry includes `syscall` and `matched_syscalls`. A limit is inconclusive when its syscall is absent on both sides or excluded by the filters.

The command writes its report for every outcome. A verified partial capture or different recorded capture presets make the check inconclusive with exit code 1. Otherwise, an observed increase over any limit exits with code 2. If no limit is exceeded, missing matched syscalls, unavailable timing for a checked metric, or incomplete records in the selected process scope also make the check inconclusive. Otherwise the check exits with code 0. `budget_check` includes the outcome for each limit and the syscall with the largest increase. Duration limits and increases are decimal nanosecond strings in JSON.

Both `compare-syscall-summaries` and `compare-syscall-traces` accept `--working-report PATH` and `--failing-report PATH` for [saved syscall capture reports](#capture-linux-syscalls). Each supplied report must match the byte count and SHA-256 of the single trace file on that side. The JSON includes the verified `capture_outcome` for each supplied report. A user stop, time limit, or byte budget on either side makes a checked comparison inconclusive with exit code 1, even when all available records parse cleanly. The report still includes the observed changes and increases. A traced command that exits with a nonzero status is a completed capture and can still be compared.

`capture_outcome.preset` records the syscall filter used during capture. When both recorded presets are available and differ, the JSON includes `capture_preset_mismatch` with the working and failing values. Both Windows comparison views show the mismatch. Checked comparisons exit with code 1 because the presets can omit different calls. Observed rows and their evidence remain available.

```powershell
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'read' --max-total-increase-ms 1.25 --max-error-increase 0
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'openat' --max-errno-increase EACCES=0 --max-errno-increase EIO=1
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --max-error-increase openat=0 --max-errno-increase connect:ETIMEDOUT=0 --max-total-increase-ms read=3.5
& $ctl compare-syscall-summaries --working '.\working.strace' --working-report '.\working.json' --failing '.\failing.strace' --failing-report '.\failing.json' --max-errno-increase EACCES=0
```

## Follow descriptors and compare individual calls

Choose **File descriptors** to follow open files, sockets and pipes. Search by path, `PID 123`, or `FD 4`. Reuse of the same descriptor number produces separate lifetimes. **Show related lifetimes** follows duplicates and inherited copies of the same open file description. Select a lifetime for the original calls that established, used, or closed it, including observed sharing of a descriptor table and close-on-exec. A lifetime first seen after open or still active when the available records end is labelled with the evidence available. Use the all-calls capture preset and retain timestamps when tracing several processes to capture more of these transitions. [Linux clone(2)](https://man7.org/linux/man-pages/man2/clone.2.html) · [Linux close(2)](https://man7.org/linux/man-pages/man2/close.2.html)

Open the working capture and choose **Compare with failing trace…**. The comparison pairs processes by the executable and observed ancestry, then aligns syscall sequences by name and resource. It uses recorded descriptor lifetimes and process relationships to interpret numbers that differ between runs. Select a change to see both original records, the result or count delta, and available timing relative to each run's start. Turn on **Include timing-only changes** to include calls that differ by at least 1 ms and by at least a quarter of the slower duration. Some alignments are marked uncertain when evidence is incomplete or several sequences could match. Use the evidence arrows to see each record inside a repeated group.

With timing-only changes enabled, edit **Minimum timing change (ms)** and **Minimum share of slower call (%)**, then choose **Apply timing thresholds**. A matched call must meet both minima. Leave either field blank to use its default. Changing these values keeps the applied filter and any timing reference that still resolves. Added calls, missing calls, changed counts, and changed results are independent of these cutoffs.

The comparison keeps up to 20,000 change rows. It gives added, missing, result, count, and uncertain rows priority over timing-only rows so that many small timing changes leave room for later differences in behavior. The viewer reports when it omitted timing evidence and timing-only changes are visible.

Choose **Open working evidence** or **Open failing evidence** to open that run in a separate trace tab at the group and raw-record page containing the selected call. The viewer marks the call in its original records. Close the source tab to return to the comparison with its filter, timing reference, and selected evidence in place.

Choose **Swap runs** to make the other trace the working baseline. The viewer realigns the loaded records, recalculates the deltas, and reapplies the active filter. It selects the first visible divergence and keeps your timing reference when the same calls still align. **Choose another failing trace…** and **Back to working trace** use the new baseline.

Choose **Use selected pair as time zero** to measure from the selected calls. Earlier calls show negative offsets and later calls show positive offsets in their respective runs. A pair needs a reliable match, equal group counts, and usable times on both sides. For example, two epoch-timestamped calls in a run can be compared when its first record has no timestamp. The reference stays fixed while you change the selection, filter, or page. Choose **Use run starts** to reset it.

Choose **Find timing reference…** to search all reliably aligned call pairs with usable clocks, including unchanged calls and changes hidden by the current filters. Search by syscall, resource, or a one-based source position such as `1:25`. The source number follows the order in which you opened that run’s files. Select a pair and choose **Use timing reference** to reapply the current window around that pair. If the results show only the first 240 matches, narrow the search by name, resource, or source line.

Enter terms such as `openat ENOENT /tmp/settings` and choose **Apply change filter** to narrow the comparison by syscall, resource, executable, change type, or errno. Searches ignore case. All terms must match the change or its paired evidence. If an errno matches a call inside a repeated group, the viewer opens that pair of original records. Clear the field and apply again to remove the text filter.

Use **Change type** to show one exact category, such as **Added call**, **Missing call**, or **Changed result**. It applies alongside the text filter and stays selected when you swap runs. Choose **Changed timing** to enable timing-only changes and show just that category. **All change types** clears the category restriction.

Use **Alignment confidence** to show reliable or uncertain matches across any change type. It combines with the other filters and stays selected when you swap runs. **All alignments** shows either confidence level.

Expand **Filter by process** above the change list to enter the working PID, the failing PID, or both. Apply the filter to show changes for that process pair, including calls added or removed on either side. The list shows the recorded PIDs alongside the syscall and resource. Missing PIDs and combinations that do not form a process pair are reported when you apply the filter. Swapping the runs swaps the two PID filters.

Expand **Time window**, enter either or both inclusive bounds in milliseconds, and select **Apply time window**. Clear both fields and apply to show every time again. The window uses each run's start or the current timing reference and updates when you change that reference or swap runs. It combines with the applied text, change type, and alignment filters. You can still inspect other pairs in a repeated group. If the selected pair falls outside the applied filters, the export uses the pair that matched.

Choose **Export comparison…**, then choose Text or JSON under **Save as type**. Both formats include all changes that pass the applied filter and timing setting across every results page, with counts, available duration deltas, and source file and line references. If you set a timing reference, both formats include it and the available offsets. Text includes the original lines within the viewer's preview limits. JSON uses the CLI schema below.

To restore settings from a viewer or CLI JSON export, choose the folder button next to **Export comparison…** and open the report. This reapplies the saved text, process and alignment filters, change type, timing thresholds, window, and reference to the two traces already open. Source positions use the current working and failing file order. If a saved PID or reference cannot be matched, the viewer keeps the previous settings.

Use `compare-syscall-traces` to compare saved runs from a script without a GUI or SSH connection. Repeat `--working` or `--failing` to supply each side's `strace -ff` files. The command uses the viewer's normalization and matching, including errno filters and the default of hiding timing-only rows. Add `--include-timing` to include those rows. Use `--anchor WORKING_FILE:LINE,FAILING_FILE:LINE` to choose a reliably aligned pair, including an unchanged call. File positions and line numbers start at 1. File positions follow the order of the arguments for each side. An unfinished and resumed call uses its entry time.

Use `--change-kind result|added|missing|count|unaligned|timing` to select one exact category. `--change-kind timing` also enables the timing thresholds. When a category is selected, viewer and CLI JSON reports include `change_kind`. A CLI `--fail-on-change` check uses the same category and text filters.

Use `--alignment reliable|uncertain` to select rows by alignment confidence. Viewer and CLI JSON exports record the selection in `alignment_filter`. In a reliable-only `--fail-on-change` check, uncertain rows that pass the other filters are counted in `excluded_uncertain_changes` when present. If the check finds only those uncertain matches, it exits inconclusive even though the displayed results are empty.

Use `--working-pid PID` and `--failing-pid PID` to apply the same process filter in the CLI. JSON records the active filters in `working_pid_filter` and `failing_pid_filter`, and the recorded process pair for each row in `working_pid` and `failing_pid` when available. Replaying a comparison report restores its applied PID filters.

Use `--time-from-ms` and `--time-through-ms` to select changes by when the calls started. Both bounds are inclusive and either can be omitted. Values are signed milliseconds with up to six decimal places, relative to the start of each run or to the selected `--anchor`. A pair qualifies if its working or failing start is inside the window. In a repeated group, one changed pair must satisfy both the time window and any errno search. The report gives that pair's source lines, while group counts and representative values still describe the whole group.

JSON records the bounds in `time_window.from_ns` and `time_window.through_ns`. When a change has no qualifying pair with a known time but a missing timestamp could put it inside the window, the report counts it in `unplaced_time_changes`. These changes make `--fail-on-change` inconclusive if the check otherwise finds no reliable match.

Use `--min-timing-ms` and `--min-timing-percent` with `--include-timing`. Milliseconds can have up to six decimal places. The percentage is a whole number from 0 to 100. A zero disables that minimum, and identical durations stay out of timing-only results. Custom minima appear in the JSON `timing_thresholds` object as nanoseconds and percent.

Use `--options-from-report PATH` to repeat the applied settings from a JSON syscall comparison exported by the viewer or CLI. It restores the text filter, change type, alignment confidence, timing thresholds, time window, and timing reference. Supply the working and failing files explicitly and in the original order for split traces. Any saved timing reference must still resolve to a reliably aligned pair at those source positions. You can add verified capture reports, `--fail-on-change`, and `--output-file` to the new run. The command computes fresh results from the supplied traces.

Comparison reports use a 256 MiB limit for both export and import. Import reads the settings from a regular file and skips the saved change rows. Narrow the filter or split the source traces to produce a smaller report if an older export exceeds the limit.

```powershell
$report = & $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --filter 'openat ENOENT' | ConvertFrom-Json
$report.changes
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --anchor '1:12,1:15'
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --anchor '1:12,1:15' --time-from-ms -2 --time-through-ms 8.75
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --include-timing --min-timing-ms 0.2 --min-timing-percent 15
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --options-from-report '.\reviewed-comparison.json' --fail-on-change
& $ctl compare-syscall-traces --working '.\working.21' --working '.\working.22' --failing '.\failing.77' --failing '.\failing.78' --include-timing --output-file '.\syscall-comparison.json'
```

The schema-version-1 JSON includes the source file names, merge order, comparison limit status, and all matching changes. Each change contains counts, timing when available, alignment confidence, and the file and line references for the representative evidence pair or the pair matched by the filter. The `representative_working_result` and `representative_failing_result` fields describe the group. Read `working_evidence` and `failing_evidence` for the exact call that matched an errno filter and its `elapsed_ns` from the start of that run. A timing reference adds a top-level `timing_anchor` with the source of each call and a signed `offset_from_anchor_ns` to evidence with usable times. With `--output-file`, the command writes a new report file and returns its path at `result.path`. Errors return a nonzero exit code and a JSON reply on stderr.

Add `--fail-on-change` to check the rows selected by the applied filter and timing setting in CI. The command writes the full comparison report even when the check fails. A verified partial capture or a recorded preset mismatch makes `change_check.status` `inconclusive` (exit 1). Otherwise, the status is `changed` (exit 2) when at least one matching change has a reliable alignment. Without a reliable matching change, matching uncertain rows, incomplete or unrecognized records, or a comparison limit make it `inconclusive`. The remaining outcome is `unchanged` (exit 0). The check includes counts for reliable and uncertain changes and incomplete records on each side.

JSON includes `timing_limited: true` when the row limit omitted timing-only changes. That omission affects `limited` and the CI check when `--include-timing` is active. Descriptor and behavioral limits affect both modes.

```powershell
$json = & $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --filter 'openat EACCES' --fail-on-change
$comparisonExit = $LASTEXITCODE
($json | ConvertFrom-Json).change_check
```
