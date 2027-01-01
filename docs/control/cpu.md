# Capture CPU profiles and explore flame graphs

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Capture a Linux CPU profile](#capture-a-linux-cpu-profile)
- [Profile a single Linux thread](#profile-a-single-linux-thread)
- [Capture commands from the CLI](#capture-commands-from-the-cli)
- [View and share the flame graph](#view-and-share-the-flame-graph)
- [Export and compare profiles](#export-and-compare-profiles)

## Capture a Linux CPU profile

The remote review allows up to 12 seconds for startup and access checks, including the first time the host starts `perf`. This time is separate from the recording duration you choose. If the check times out, the selected command has not been launched and the profiler has not attached to your PID.

After selecting a process in Health, triage or the process picker, you can switch tabs and choose **Return to source pane** to resume the draft. The link also brings you back to an already reviewed PID or command. It preserves capture options and sends no input to the shell. If the original session ended, select a new process or review the command on a connected pane.

In the Windows app, select a connected Linux SSH pane and open **More → Diagnostics → CPU flame graph → Capture from SSH**. Enter a PID or use the search icon next to it. **Find Linux process** takes one SSH Health sample. Search by name or PID, or page through six results at a time in descending resident memory order. Filtering and paging reuse the same sample. Selecting a process fills in its PID and binds review to its start time and SSH connection. Set the duration, frequency, and unwind mode. You can also choose a process under **Busy processes during triage** in the CPU findings. The list ranks processes by peak `pidstat` CPU usage. If `pidstat` is missing, [paired process readings](triage.md#when-a-linux-utility-is-missing) supply a single interval and a start time for review. An idle pair leaves the table empty. The table can also show a `top` snapshot if interval data is unavailable. Select a row to fill in its PID for review on the same SSH connection. Use the toolbar Back arrow to return to the same report and selected sample without running any probes again. [pidstat manual](https://github.com/sysstat/sysstat/blob/master/man/pidstat.in) · [Procps top manual](https://man7.org/linux/man-pages/man1/top.1.html)

**Review CPU profile** checks whether the SSH account can sample `cpu-clock:u` with your frequency and call graph settings. It runs a short `perf record` on `/bin/true` and discards the recording. The selected PID and command stay untouched. The same check runs in CLI previews. A successful check still leaves access to the specific PID to be verified at capture time.

If the host denies recording, ask the administrator about CPU sampling access for that account. w11term leaves host policy unchanged. If `perf` is missing or its version check fails, w11term checks the SSH host’s distribution and package manager. When it recognizes both, choose **Insert** to [place the command at the SSH prompt](diagnostics.md#check-diagnostic-tools) or use the copy icon. On [Ubuntu 26.04 and newer](https://packages.ubuntu.com/linux-perf) and Debian, the suggested package is `linux-perf`. Earlier Ubuntu releases use `linux-tools-common` and the `linux-tools` package for the running kernel.

Review the command and press Enter to run it. If the shell reports the inserted command and its result, choose **View install command in history** to inspect the output. If the distribution or package manager is unknown, install the appropriate package manually. Check `perf --version` and repeat the review.

The trace icon beside each live row opens a timed **Syscall trace** draft in the same drawer. It reads one SSH Health sample from the original connection and checks the PID, exact process name and start time against the beginning of the report. If the process started during collection or its identity is uncertain, use **SSH Health → Processes** to select a current process. Saved reports have no live targets.

Set **Time limit (seconds)** and choose **Review syscall capture**. Review checks the pinned process start time again. Confirm the executable and capture limits, then choose **Trace and save…** and a new file to start. The trace viewer opens after you choose a destination. The toolbar Back arrow returns from review to the draft and then to the report. After capture it can return from the viewer to the original connected report.

From **SSH Health**, select a row under **Top CPU processes** or **Top memory processes**, open a PID in **Processes**, or choose **Inspect main process** in a systemd service. Once the details load, choose **Profile this process** beside the process name or main PID. The draft locks the PID to the inspected process. Review refuses a changed start time, even if Linux has assigned the same PID to a new process.

Choose **Review CPU profile** to check the live process and verified SSH endpoint. The review appears above the form, with the recording controls fixed at the top. Choose **Record CPU profile** and a new local folded stacks file. Progress and **Stop and save profile** stay visible while recording. Changes to the settings require a fresh review. Recording stays tied to the pane, connection, and process start time from review. The resulting file opens in the flame graph with the unresolved frame count and **Perf output**, when available.

During review, select **Save JSON report alongside capture** to save a report such as `worker.folded.json` next to `worker.folded`. The checkbox starts off for each new review. **Keep raw perf recording** is a separate choice. When a report name is taken, w11term tries `worker.folded-2.json`, then `worker.folded-3.json`. After recording you can also choose **Save capture report…** to pick a destination.

The report records the reviewed SSH endpoint, PID and start ticks or resolved command and literal arguments, sampling settings, stop or command outcome, and sample totals. It includes the original filenames, byte counts, and SHA-256 digests of the folded profile and any saved raw recording. Review the endpoint and command metadata before sharing the report.

Choose **Verify capture report…** on a loaded flame graph to select the JSON and check it against the folded file. **Capture report** then shows the recorded target, sampling settings, outcome, and checksums alongside the graph. If the report includes a raw recording, choose **Verify raw perf recording…** to select it separately. Both checks work offline with renamed files. Reopen the folded file if it changed after the graph was loaded.

`verify-cpu-profile-report` checks a selected folded file against that report offline. Pass `--perf-data` to check both files in one command. Filenames may change. The JSON reply contains the report and the paths checked, and a mismatch returns a nonzero exit code. The digests verify file contents against the supplied report.

```powershell
& $ctl verify-cpu-profile-report '.\cpu.folded' '.\cpu.folded.json'
& $ctl verify-cpu-profile-report '.\cpu.folded' '.\cpu.folded.json' --perf-data '.\cpu.perf.data'
```

Choose **Repeat CPU profile…** on a completed capture to reuse its sampling settings, raw recording choice, and any command inputs. A recorded PID is filled in on its original SSH connection and checked against the original process start time at review. With another pane selected, enter a PID for that pane. Each repeat requires a fresh review and a new destination.

Choose **Repeat from report…** under a verified **Capture report** to reuse those settings after reopening a folded file. A command draft restores the original executable input, working directory, and literal arguments. For a process draft, enter a current PID on a connected Linux SSH pane. Review the target on that connection before recording. The reopened graph becomes **Before** when you compare it with the new run.

After recording a repeat, choose **Compare with original profile** to open the original stacks as **Before** and the repeated run as **After**. The comparison uses the loaded stacks. **Back to flame graph** returns to the repeated result.

Choose **Stop and save profile** during a recording to finish early and save the collected samples. For an attached PID, the target keeps running. For a profiled command, the remote wrapper stops the workload it started. The viewer and Diagnostics Activity show the stop reason. A requested raw `.perf.data` file uses the same verification and save path as a timed capture.

Select **Keep raw perf recording** during review to save a `.perf.data` file beside the `.folded` file, for either capture target. The PID capture CLI accepts `--perf-data PATH` for a separate destination. w11term streams the raw file over the same SSH channel, checks its byte count and SHA-256, and saves it without replacing an existing file. The raw recording is capped at 32 MiB and can add up to 60 seconds for transfer. A verified raw file is saved even when folded stacks are unavailable.

Open the raw file on Linux with `perf report --stdio -i my-profile.perf.data`. Symbol resolution is best on the recorded host or with its matching binaries and debug symbols. Raw recordings can include process metadata and captured stack data. [perf report](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-report.txt) · [Linux perf data collection](https://docs.kernel.org/admin-guide/perf-security.html)

To profile a fresh run, choose **Launch command** as the target. Enter a Linux executable, an optional absolute working directory, and arguments as a JSON array of strings such as `["--threads", "4", "input file"]`. Relative executable paths resolve from that directory. Bare names use the diagnostic PATH. The directory defaults to the SSH account's home. Review shows the resolved paths and literal arguments before launch.

The executable runs non-interactively in an SSH exec channel. Samples include its child processes, and the time limit stops processes in the workload's process group. The viewer reports the command's exit status or that it reached its time limit. It can open sampled stacks from a timed-out run. Command input and output are disconnected from the terminal, and perf diagnostics appear in **Perf output**. [perf record](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-record.txt) · [GNU timeout](https://www.gnu.org/software/coreutils/manual/html_node/timeout-invocation.html)

For CLI capture, choose a running PID on the remote Linux host. Preview the verified SSH endpoint, process name and start time, sampling options, and file and time limits. Use the same options and the returned connection generation and process start ticks when starting the capture.

```powershell
$sampling = @('--pane', $pane, '--target-pid', 4102, '--seconds', 10, '--frequency', 99, '--call-graph', 'fp')
$plan = (& $ctl --pid 12345 preview-cpu-profile @sampling | ConvertFrom-Json).result.plan
$plan
& $ctl --pid 12345 capture-cpu-profile @sampling --connection-generation $plan.connection_generation --process-start-ticks $plan.process_start_ticks --output-file '.\cpu.folded'
```

Add `--report-file PATH` to save the same capture report from the CLI. The reply returns `result.report_path` on success or `result.report_error` if the profile was saved and the report could not be written.

To make a PID capture stoppable, pass `--job-id HEX` to `capture-cpu-profile`. Use a fresh 32-character lowercase hex ID such as `[guid]::NewGuid().ToString('N')`. From a second invocation, use `stop-cpu-profile --pane ID --connection-generation N --job-id HEX` with the same control process, pane, connection generation, and job ID. The target process keeps running. The capture saves the samples and any requested artifacts collected so far when available, and its reply sets `result.summary.stopped_by_user`.

## Profile a single Linux thread

To isolate one worker, pass `--target-pid` and `--tid` together to `preview-cpu-profile`. The PID identifies the Linux process. The TID selects a thread within it. Omit `--tid` to profile the entire process.

This example uses `$scan` from [Find busy Linux threads](diagnostics.md#find-busy-linux-threads). Choose a TID from that scan. Check the connection and both start times before recording so that a replacement process or thread cannot silently become the target.

```powershell
$worker = $scan.threads | Where-Object tid -eq 4251
if (!$worker) { throw 'Choose a TID from the current sample' }
$target = @('--pane', $pane, '--target-pid', $scan.process_pid, '--tid', $worker.tid, '--seconds', 10)
$plan = (& $ctl --pid $instance preview-cpu-profile @target | ConvertFrom-Json).result.plan
if (!$plan -or $plan.connection_generation -ne $scan.connection_generation -or
    $plan.process_start_ticks -ne $scan.process_start_ticks -or
    $plan.options.thread_start_ticks -ne $worker.thread_start_ticks) {
    throw 'Refresh the thread list and review the target again'
}
$plan
$review = @('--connection-generation', $plan.connection_generation,
            '--process-start-ticks', $plan.process_start_ticks,
            '--thread-start-ticks', $plan.options.thread_start_ticks)
& $ctl --pid $instance capture-cpu-profile @target @review --output-file '.\worker.folded' --report-file '.\worker.folded.json'
```

Thread capture checks membership and both start times before and after recording. It samples only the selected thread. If the thread exits or its identity changes, refresh the scan and preview again. Saved sampling settings omit the PID and TID.

For a direct pipe request, include `options.target_tid` in the preview and capture alongside `options.target_pid`. Copy `plan.options.thread_start_ticks` into `options.thread_start_ticks` for capture. The process start time and connection generation remain top-level fields. The capture report keeps both thread fields under `reviewed.target.options`.

## Capture commands from the CLI

To script a command capture, use `preview-cpu-command` with its executable, literal arguments, directory, and sampling settings. The preview resolves the executable and directory and returns a review ID and connection generation. Use the same options for `capture-cpu-command`. It checks that review again before starting the workload, including the identity of the executable at the resolved path.

```powershell
$command = @('--pane', $pane, '--program', '/usr/bin/python3', '--arg', '-c', '--arg', 'sum(i*i for i in range(10000000))', '--seconds', 5)
$plan = (& $ctl --pid 12345 preview-cpu-command @command | ConvertFrom-Json).result.plan
$plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-cpu-command @command --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\command.folded' --perf-data '.\command.perf.data' --report-file '.\command.folded.json'
```

To finish early from a second CLI invocation, run `stop-cpu-command --pane ID --connection-generation N --job-id HEX` with the same pane, generation, and job ID. The capture invocation returns the folded profile and any requested artifacts when collected samples are available. Its `result.summary.workload` records the command exit status, time limit, or requested stop.

Use `save-cpu-capture-settings` to save portable inputs offline. Process settings record sampling duration, frequency, and unwind mode. Command settings also record the executable input, working directory, and literal arguments. Supply `--settings-file PATH` to the matching preview and capture commands in place of those input flags. Pass the current PID for a process capture, review the target on the current SSH connection, and choose new output paths for each capture.

In the Windows capture form, **Save settings…** writes the same JSON and **Load settings…** restores the draft for its capture mode. A loaded process draft asks for a current PID, and every loaded draft requires a new review. To recover the inputs from an earlier run, verify its capture report and choose **Save settings…** under **Capture report**.

```powershell
& $ctl save-cpu-capture-settings --mode process --seconds 5 --frequency 99 --call-graph fp --output-file '.\sampling.json'
& $ctl --pid 12345 preview-cpu-profile --pane $pane --target-pid 4102 --settings-file '.\sampling.json'
& $ctl save-cpu-capture-settings --mode command --program './worker' --directory '/opt/demo' --arg '--bench' --output-file '.\workload.json'
& $ctl --pid 12345 preview-cpu-command --pane $pane --settings-file '.\workload.json'
```

Use `verify-cpu-profile-report PROFILE REPORT --save-settings PATH` to recover the portable inputs from a verified report. The command writes a new settings file after checking the folded profile and any raw recording you supplied with `--perf-data`.

The defaults are 10 seconds, 99 Hz, and frame pointers. Choose 1–30 seconds, 1–199 Hz, or `dwarf` for DWARF unwinding with an 8 KiB stack snapshot. The remote Linux host needs `perf`, Bash, GNU coreutils, and permission to sample the process. w11term samples user-space CPU activity on the selected process and checks that its start time matches before and after recording. It runs under the signed-in SSH account. [perf record](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-record.txt) · [Linux perf permissions](https://docs.kernel.org/admin-guide/perf-security.html)

The capture uses a sibling SSH exec channel, with up to 32 MiB for the temporary recording and 4 MiB for the `perf script` output. The worker has a deadline and its private files are removed at completion. w11term folds the captured stacks into a new Windows file and reports the sample count, unresolved frames, and any diagnostics printed by perf, including lost-sample warnings when reported. [perf script](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-script.txt)

Captures use the flame graph viewer's limits of 16 MiB and 250,000 distinct call-tree frames. If folding exceeds either limit, w11term reports the error and preserves any requested, verified raw perf recording. The folded file and its capture report are only published for a completed fold.

## View and share the flame graph

With a terminal open, **CPU flame graph** docks below it and keeps the terminal at its current width. Drag the divider up or down to adjust the height for this window. Expand **Perf output** below a capture to read profiler messages. It stays open as you search or zoom within that profile.

Open **CPU flame graph** from **More** or the command palette, then choose **Open folded stacks**. The viewer reads local UTF-8 folded stacks from w11term and tools that use the same format. It works offline and accepts files up to 16 MiB.

Width represents samples. Callers are below their callees. Hover for the sample count and share of the full capture, or click a frame to zoom. Use **Up** to return to its caller and **Reset zoom** for the full capture. **Shallower** and **Deeper** move through stacks taller than the panel. Search highlights symbols and counts each matching sample once, even when multiple frames in that stack match. Use **Previous** and **Next** to zoom to matches by sample count. **Export SVG** saves the current branch at every depth to a new file. [CPU flame graphs](https://www.brendangregg.com/FlameGraphs/cpuflamegraphs.html)

Choose **Review flame graph with OpenRouter…** beside the file name to review one CPU profile. Click a frame first to focus on that call path, or use **Reset zoom** to start at the root. Moving the pointer or changing the graph after opening the draft leaves the draft unchanged. The background worker includes up to eight callers, six direct callees by inclusive samples and six descendants by self samples, with up to two additional parents per hotspot. Frame numbers distinguish recursive paths. Each row appears once, with percentages relative to the entire profile. This is a sample distribution, so it cannot establish elapsed time or a regression by itself.

Expand **Cited evidence** under the latest answer to zoom to a referenced call path. Up to eight distinct `[frame:N]` references appear in reply order. The number must belong to a row in the initial excerpt or a follow-up on this conversation branch, and still be present after your edits. This opens the local graph, including any symbol names you redacted. It preserves your question and sends nothing. The link works only with the same loaded profile. Reopening the file or restoring a saved transcript does not recreate the link.

To compare branches, zoom to another frame or choose **Reset zoom**, then **Attach CPU frame N to follow-up**. The attachment uses the same profile and full-profile percentages. It stays fixed as you navigate. Keep your question, or choose **Compare call paths** for an editable suggestion. Check the new preview and approve the request again. **Remove CPU call path** discards just the draft attachment.

After each completed exchange, w11term remembers which frame rows you changed or removed. Later attachments in this conversation show **[withheld here]** for those rows and for other frames with the same symbol name. This also applies if you trim a reply. Different symbol names can contain similar sensitive text, so check every attachment. Starting a separate review starts with the original local data.

Check the preview for sensitive symbol names and edit or redact them before sending. The excerpt omits the file name, SSH endpoint, launch command, raw recording and capture diagnostics. For a differential graph use **Review comparison with OpenRouter…** from the comparison view.

Choose **Hotspots** in the flame graph to rank symbols by self or inclusive samples. The view shows up to 100 symbols. Apply a literal symbol filter to narrow the results. **Show on flame graph** zooms to the selected symbol's call path with the most samples under the active ranking. **Back to flame graph** keeps the graph's prior zoom and search.

Choose **View call paths** to see every occurrence of the selected symbol, ranked by the same metric. Each row shows its distinct chain of callers and the self and inclusive counts for that occurrence. Recursive occurrences appear on separate rows. Use **Show call path on flame graph** to zoom to a specific row, or **Back to hotspots** to keep the hotspot filter and selection.

`inspect-cpu-profile` ranks symbols in a saved folded profile offline. Self samples end at the symbol. Inclusive samples also cover its callees and count each sample once per symbol, including recursive calls. Percentages use the total for the full capture. The default order is self samples. Use `--sort inclusive` to rank by inclusive samples. Equal counts are ordered by original symbol name.

The version-1 JSON includes the capture's total samples and distinct stacks. Use `--filter` for a case-insensitive literal symbol search. The report's `matching_samples` counts each sample once across all matching symbols, and `matching_symbols` reports the number of symbols before the row limit. Use `--limit` to show 1 to 500 rows, with 20 by default. Use `--output-file` to save the JSON to a new file and return its absolute path in the CLI reply.

```powershell
& $ctl inspect-cpu-profile '.\cpu.folded' --sort inclusive --filter 'parse' --limit 10
```

Use `--symbol NAME` to inspect one exact, case-sensitive symbol. The JSON includes its aggregate `symbol_samples`, `total_call_paths`, and a page of `paths` ranked the same way as the Windows call-path list. Each path has an array of original frame names and its own self and inclusive counts and shares. The aggregate counts recursive samples once per symbol. Use `--offset N` to skip the first N paths and `--limit` to select a page size. Join a path's `stack` with semicolons to use it with `export-cpu-flame-graph --stack`.

```powershell
& $ctl inspect-cpu-profile '.\cpu.folded' --symbol 'lookup' --sort inclusive --offset 20 --limit 20
```

## Export and compare profiles

`export-cpu-flame-graph` exports a single folded profile without launching w11term or opening an SSH connection. It sends SVG to stdout by default. With `--output-file`, it saves to a new file and returns its absolute path in `result.path`. Use `--stack` with the exact, case-sensitive path from the outermost caller to zoom in. Quote the path so the shell preserves its semicolons. Frame tooltips still show sample share of the entire capture.

```powershell
& $ctl export-cpu-flame-graph '.\cpu.folded' --output-file '.\cpu.svg'
& $ctl export-cpu-flame-graph '.\cpu.folded' --stack 'worker;main;parse' --output-file '.\parse.svg'
```

Choose **Compare profiles** to use the open recording as **Before** and pick a second folded file as **After**. The offline comparison ranks exact call stacks by their change in share of total samples. Each sample contributes to its full recorded stack once. The detail shows both counts, their shares, and the change in percentage points. Use recordings of comparable workloads and sampling configurations to interpret the result. Filter by any symbol in the call chain, or choose **Back to flame graph** to resume the original zoom and search. [Normalizing CPU profiles](https://www.brendangregg.com/blog/2014-11-09/differential-flame-graphs.html)

Choose **Swap profiles** to reverse Before and After in the stack, symbol, or caller-path view. The selected row, ranking, and filters stay in place. Capture reports follow their profiles. With the order reversed, **Back to flame graph** opens the new Before profile.

Expand **Capture settings** in the comparison to see each run's recorded endpoint, target, sampling inputs, and outcome. The comparison carries over capture details already available in memory. For saved profiles, **Verify Before report…** and **Verify After report…** check the selected JSON against the folded file and the loaded graph. With both reports available, the comparison flags any differences in event, duration, frequency, or unwind mode.

Choose **Compare by symbol** to aggregate changes across callers. Rank by self or inclusive sample share, then use a literal symbol filter to narrow the changes. Select a row to see both metrics. **Inspect before flame graph** and **Inspect after flame graph** open the strongest call path for the selected ranking in that recording. **Compare by call stack** restores the previous stack filter and selection. **Export comparison…** saves the current view, including the active symbol ranking and applied filter when comparing by symbol.

Choose **Compare caller paths** to compare the paths ending at the selected symbol. You can also enter an exact, case-sensitive symbol name to find changes when its aggregate share stayed the same. The list ranks each changed path by self or inclusive sample share. Select a path to see both metrics and inspect that exact branch in either recording where it exists. **Back to comparison** restores the path selection and page. **Back to symbols** restores the symbol filter and selection. **Export comparison…** saves all changed paths, including rows on other pages.

Select a change and choose **Inspect before flame graph** or **Inspect after flame graph** to open that recording at the selected call path. A graph shows inclusive samples for the frame and its callees. The comparison counts samples that ended at the exact stack. Browse or export the inspected graph, then choose **Back to comparison** to return to the same filtered list and selection.

Choose **Differential flame graph** to view both complete profiles. **After widths** shows the current recording, and **Before widths** reveals paths removed in the current recording. Width represents inclusive samples in the selected recording. Red, blue, and gray show an increase, decrease, or no change in exact-stack sample share from Before to After. Hover or zoom to read the signed change in percentage points. Each width view keeps its own zoom and search, and **Export SVG** preserves the active widths and differential colors.

Choose **Export comparison…** to save a new JSON file. Schema version 1 records both source file names and sample totals, the applied filter, and every matching change in the same order as the viewer across all pages. Each row includes its full stack as an array of original symbols, both sample counts and shares, and the signed change in percentage points.

When capture details are available, the JSON includes `before.capture_report` and/or `after.capture_report`. With both present, `sampling_differences` lists any differences in event, duration, frequency, and unwind mode. An empty list means those settings match. These embedded reports contain recorded SSH endpoints and may contain literal command arguments. Review them before sharing an export.

Scripts can use `compare-cpu-profiles` with the same Before/After order, file size limit, and case-insensitive literal filter. The command requires no running w11term instance or SSH connection. It writes the same JSON report to stdout by default. With `--output-file`, it saves the report to a new file and prints a CLI reply whose `result.path` is the absolute destination. Errors return a nonzero exit code and a JSON error reply on stderr.

```powershell
$report = & $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --filter 'worker' | ConvertFrom-Json
$report.changes
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --output-file '.\comparison.json'
```

Use `compare-cpu-symbols` to compare a symbol's total samples across callers. It pairs original symbol names and reports changes in self or inclusive sample share using each profile's own total. Recursive occurrences count once per symbol for inclusive samples. Version-1 JSON includes the Before and After counts and percentages and their signed difference in percentage points for both metrics. By default it ranks the largest absolute change in self share first. Use `--sort inclusive` to rank by inclusive share and `--filter` for a case-insensitive literal symbol search. It also accepts `--before-report`, `--after-report`, and `--output-file`.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --sort inclusive --filter 'worker'
```

Use `--symbol NAME` to compare the caller paths ending at one exact, case-sensitive symbol. The JSON includes the aggregate `symbol_samples` and the number of distinct paths across both captures in `total_call_paths`. The `changes` array contains paths where self or inclusive share changed, ranked by the absolute change in the selected metric. Added and removed paths have zero samples on the missing side. Recursive occurrences get separate rows, while each sample counts once toward the aggregate inclusive share.

Use `--offset N` and `--limit N` to page through `changed_call_paths` rows. The default page holds 20 rows, with a maximum of 500. A symbol present in either profile can be compared even if its aggregate share stayed the same. A symbol missing from both is an error. `--filter` and `--max-symbol-increase-pp` apply to the aggregate symbol report.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --symbol 'lookup' --sort inclusive --limit 10
```

Add `--max-symbol-increase-pp POINTS` to check the largest symbol increase in the metric selected by `--sort`. The default is self sample share. The inclusive limit accepts 0 to 100 percentage points with up to two decimal places. A nonempty filter must match a symbol in either profile. An unchanged symbol meets the limit.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --sort inclusive --filter 'worker' --max-symbol-increase-pp 2.50
```

The check returns exit code 0 when it meets the limit, 2 when it exceeds the limit, and 1 for an input or output error. Exit code 2 still writes the report to stdout or the requested file. The JSON includes `symbol_increase_check.passed` and `symbol_increase_check.largest_increase`, which is null when no selected symbol gained share in the chosen metric.

For an exact symbol, add `--max-call-path-increase-pp POINTS` to check the largest individual caller-path increase, including new paths. It uses the metric selected by `--sort` and checks every path, including those outside the requested page. The limit is inclusive and accepts 0 to 100 percentage points with up to two decimal places. It uses the same exit codes as the aggregate check and adds `call_path_increase_check` with the result and the full row for the largest increase, or null in `largest_increase` when no path gained share.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --symbol 'lookup' --sort inclusive --max-call-path-increase-pp 2.50
```

Use `--max-stack-increase-pp POINTS` to check a JSON comparison in CI. The check finds the largest increase in exact-stack sample share among the selected stacks, including new stacks. The limit is inclusive and accepts values from 0 to 100 with up to two decimal places. A nonempty `--filter` must match a stack in at least one profile, even if its sample share stayed the same.

```powershell
$json = & $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --filter 'worker' --max-stack-increase-pp 2.50
$comparisonExit = $LASTEXITCODE
($json | ConvertFrom-Json).stack_increase_check
```

Exit code 0 means the comparison met the limit, 2 means it exceeded the limit, and 1 means the command failed. When a comparison exceeds the limit, it still writes the report to stdout or to the requested file. The report includes `stack_increase_check.passed` and `stack_increase_check.largest_increase`, which is null when no selected stack gained share.

Use `--before-report PATH` or `--after-report PATH` to verify and embed either report in a CLI JSON comparison. The command rejects a report whose digest differs from its folded file.

```powershell
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --before-report '.\before.folded.json' --after-report '.\after.folded.json'
```

Use `--format svg` to draw a full differential flame graph offline. The graph defaults to After widths. Pass `--widths before` to see removed call paths. Both modes use the same colors and sample-share deltas as the Windows viewer. SVG goes to stdout unless you provide `--output-file`. The `--filter` option applies to JSON reports.

```powershell
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --format svg --output-file '.\after.svg'
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --format svg --widths before --output-file '.\before.svg'
```
