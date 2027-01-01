# Inspect Linux processes

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Find Linux processes](#find-linux-processes)
- [Memory and cgroup limits](#memory-and-cgroup-limits)
- [Record and compare memory usage](#record-and-compare-memory-usage)
- [Threads and storage I/O](#threads-and-storage-io)
- [Descriptors and sockets](#descriptors-and-sockets)

## Find Linux processes

When you inspect a row in **Processes**, **Back to processes** brings that row into view in the filtered list or process tree. This also works when you jump back past several parents or children. If the process moved, Health finds its current page. If it disappeared or Linux reused its PID, Health leaves the page alone.

Select a row in **Top CPU processes** or **Top memory processes** to inspect it. After a trip to the working directory, **Back** in the window toolbar returns from Files to the inspector. Press **Back** again to bring the process into view in the original ranking. If it has dropped out of the sample or Linux has reused its PID, Health shows the table heading.

Open **Quick process filters** beside the search box to add a condition such as **Blocked** or **RSS grew by at least 64 MiB**. The editable query shows the exact condition. Change the number there to adjust the threshold. Picking another condition for the same field replaces it and leaves the other terms alone. Pick a checked item to remove it, or choose **Clear process filter** to start again.

To catch a spike, enter a filter such as `cpu:>=80%`, `state:blocked` or `worker rss:>=512MiB`. Choose **Pause on next process match** beside the count. The first new sample with a match pauses SSH Health on that reading, even if a row already matched when you started. The match count excludes parents shown for context.

To keep working elsewhere, select **Keep watching across tabs** before switching tabs. Leave **Processes** open. You can switch to PowerShell or another host while the original SSH connection keeps sampling. Its watch row lets you return or cancel. A match freezes the list without changing focus. Select the alert to see the result even if the process has exited.

This also works for **Pause on next earlier process match**. Each watched host continues collecting process data, including I/O counters when requested. Up to three inactive SSH connections can be watched. A split on the same connection can take over if you close the original pane. A new login never inherits the watch.

Choose **Resume SSH Health sampling** to continue. The watch runs once. Editing the filter, opening process details, leaving the list or pausing manually cancels a pending watch. It uses the normal sampling interval and can miss a process that starts and exits between readings. A partial scan can trigger on a process it saw.

After a match, the [Attention inbox](alerts.md) gets one alert. Select it to return to the pane. The [event journal](../control/events.md) records the connection generation and match count. The filter, process names and PIDs stay out of the event.

Pause sampling yourself or wait for a match, then choose **Review process page with OpenRouter…** beside the count. The editable preview covers the current page only (up to 20 rows). It shows the scan coverage, active measurements and units. A question mark marks an unavailable value. Parent rows in a filtered tree provide context.

Open **Local process key** to look up the original PID and name for each row tag. The generated draft omits identities, host details and filter text. The key stays in the local analysis tab and its recent entries and is excluded from saved conversations. Check any edits before sending. Opening the preview makes no model request and gives the analysis no command access to the SSH session.

To investigate a row, select the magnifier beside it in **Local process key**. This requests current details over the original SSH connection and checks the process start time in case Linux reused its PID. Only the local key supplies inspection targets. Editing a row tag or receiving a suggestion from the model cannot change the target. The live details stay out of the draft. Use **Back** to return to the paused list.

Use the toolbar **Back** arrow in the review to return to the paused page on its original SSH pane. This also works for a manual pause. Choose **Return to process review** beside the count to reopen the same draft or conversation with your edits intact. Changing the page, filter or sort, refreshing or resuming sampling, closing Health or losing the login retires the link. You can still read the original key.

You can check PowerShell or another SSH tab and return to the same paused rows. Leave **Processes** selected. The filter, sort order and pinned memory baseline come back with the sample. Health keeps results for up to three inactive SSH connections. Closing Health, disconnecting the last shell on that connection or leaving the list discards the result. A separate login to the same host starts fresh.

Choose **Copy process table** beside the count to paste the filtered list into a spreadsheet or text editor. The tab-separated text includes every page in the current order and the local sample time with its UTC offset. In tree view, collapsed descendants stay out of the copy. A **Row** column distinguishes matching processes from parents shown for context.

CPU is a percentage and resident memory is in bytes. The RSS change, storage I/O and major page fault views add their own measurements. Blank values mean unavailable. If the list changes before the copy completes, pause sampling and try again. Narrow the filter if the text exceeds the 1 MiB clipboard limit.

Enter a PID alone to find one process, or use `pid:42 threads:>=8` to catch a specific worker reaching eight threads. The filter checks the PID in each sample. If Linux reuses the number, the replacement can also match. Include a name such as `worker pid:42` to narrow the search.

Combine terms with spaces, for example `worker cpu:>=25% rss:>512MiB threads:>=8`. Each term must match. Use each field once. The resource and age thresholds below accept `>`, `>=`, `<`, `<=` or `=`. Omitting the comparison means an exact match.

| Filter | Example | Meaning |
| --- | --- | --- |
| CPU usage | `cpu:>100%` | More than one logical CPU over the sample interval. Percentages accept one decimal place. The percent sign is optional. |
| Resident memory | `rss:>=2GiB` | At least 2 GiB resident. Use whole bytes or a whole number with KB through TB or KiB through TiB. |
| RSS change | `rss-change:>=8MiB` | Resident memory grew by at least 8 MiB. Use `rss-change:<=-8MiB` for a drop or `rss-change:0` for no change. |
| Storage reads | `read:>=1MiB/s` | At least 1 MiB per second read from storage. |
| Storage writes | `write:>512KiB/s` | More than 512 KiB per second in accounted writes. |
| Combined storage | `io:0` | Both measured rates were zero. Use `io:>=4MiB/s` for the sum of reads and writes. |
| Threads | `threads:>=32` | At least 32 threads, including idle workers. |
| New since baseline | `change:new` | Newly listed processes and replacements using an earlier PID. |
| PID reused | `change:reused` | Same PID, different Linux start time. |
| Continuing | `change:same` | PID and start time matched the earlier sample, even if the name changed. |
| Age | `age:<5m` | Started less than five minutes ago. Use whole seconds (`s`), minutes (`m`), hours (`h`) or days (`d`). |

Choose **Process changes** to rank reused PIDs first, followed by newly listed and continuing processes. The summary covers the whole scan. By default the list compares two recent samples. Choose **Pin current process baseline** before starting a job to keep the same comparison point across refreshes. You can also pause first and use **Refresh processes** to take a single later sample.

Expand **No longer listed** to see the earlier names, PIDs and resident memory in descending order of earlier memory use. These rows have no live process actions. **PID reused** means another process now occupies that PID. **Absent** means the later scan did not see it. A partial later scan shows only confirmed replacements. The earlier list has its own name or exact PID filter. **Copy earlier processes** copies all its filtered pages, separate from the current table.

To catch a process leaving the list, pin a sample that includes it. Expand **No longer listed**, enter its PID or name and choose **Pause on next earlier process match** while sampling is live. The next comparison showing a match pauses Health, even if a matching row was already absent. A partial scan can trigger only on confirmed PID reuse. With no pin, only consecutive comparable readings count.

You can arm one process filter at a time. Changing either filter, collapsing the earlier list, changing the baseline or leaving the comparison cancels a pending earlier watch. It uses the same alert and event as a live process match.

To catch new children of a supervisor, enter `ppid:42 change:new` and choose **Pause on next process match**. A partial baseline can confirm an earlier PID it saw. A PID missing from that partial scan stays **Unknown** and cannot trigger a change filter. A newly listed process might have become visible between scans. PID reuse alone does not establish a service restart.

To look for a recent restart, choose **Newest first** and type a name such as `worker age:<5m`. **Oldest first** puts long-running processes first. Tree view orders siblings within each branch. Ages update with each sample and use the host’s [uptime](https://man7.org/linux/man-pages/man5/proc_uptime.5.html) and [process start time](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html). If a process starts during a scan, its age may be unavailable until the next sample.

Unknown readings cannot satisfy a threshold, including `cpu:0`. Wait for two comparable samples before filtering by CPU. Filtering uses the latest sample and keeps the selected sort order.

To catch a busy reader, type `read:>=1MiB/s write:0` and choose **Pause on next process match**. A valid storage filter requests I/O counters under any sort order and adds both rates to the list and copied table. Rates accept the same units as RSS with an optional `/s`. Wait for two comparable readings. Unreadable counters and reused PIDs cannot match `io:0`. To stop collecting these counters, remove the storage filters and choose a sort other than **Storage I/O**.

The letter beside each PID shows the [Linux process state](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html) at the instant of the sample. Try `state:blocked` for tasks in uninterruptible sleep (`D`), `state:zombie` for exited children waiting to be reaped (`Z`), or `state:running` for runnable tasks (`R`). A single blocked sample can be brief. Check successive readings before investigating a stall.

Combine terms to narrow the list, for example `ppid:42 state:blocked worker`. Names and state labels ignore case. Single-letter codes are exact because `T` means stopped and `t` means a tracing stop. A process without a reported state can still appear in an unfiltered list or as an ancestor in the tree.

Open **Processes** in SSH Health to browse the latest process sample. Filter by name or enter a PID for an exact match. Sort by CPU usage, resident memory, storage I/O, major page faults, threads, start time, PID, or name. The view keeps your filter and sort order as samples refresh. A dash means a process still needs two comparable CPU readings. A partial reading can omit processes when the scan reaches its time or output bounds. Open **Capture for PID** on a row to choose **CPU profile…** or **Syscall trace…**. Both open a draft tied to the sampled process. Back returns to the filtered process list. You can also choose **Profile this process** beside the name in process details or beside the verified main PID of a systemd service. Review checks its PID and start time on the selected SSH connection. Recording starts after you approve the review and choose a destination.

In process details, use the information icon **Inspect owning service** to check the unit’s configuration, resource limits and last exit without loading its journal. **From PID** identifies the process you came from, which may be a worker with a different PID from the unit’s main process. **Back** returns to that worker. The shortcut is available from the process list and both CPU and memory rankings.

Use a row’s journal icon to open its owning systemd system service’s journal. w11term checks the process start time around the systemd lookup so a reused PID cannot open an unrelated journal. From a process opened in either ranked table or **Processes**, choose **Open process service journal** next to the process name. **Back to process details** restores the inspector. The viewer supports the usual search, history, and live follow. **Back to processes** restores the process filter and sort. The remote system manager must be reachable through `busctl`. [systemd unit lookup](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html)

Process details and systemd main-process details group their tools in one row below the process identity. Hover over an icon for its action name. The folder icon opens the working directory in SSH Files when the action is available. The window’s **Back** arrow retraces folders you opened on this visit, then returns to the same process. Press **Back** again to return to the expanded Health graph or the original process list and filter. **Close files** goes straight to the process. The arrows inside Files still navigate the full folder history.

To work in that directory while keeping the full terminal width, choose the arrow next to **Open shell in working directory** and select **New tab** or **Split below source pane**. The main button still splits right. The new shell [shares your SSH connection](health.md) and keeps the current process in view.

From **Processes** or a CPU or memory ranking, choose the link under **Parent PID** to inspect the process that started a worker or currently supervises it. The parent can be outside your filter. The link appears when the loaded details and the latest SSH sample agree on the parent, and the parent is in that sample. w11term checks its start time again on SSH. You can follow up to 32 levels. **Back to PID** restores each earlier snapshot without fetching it again. Use **Refresh process details** to check the current state.

Expand **Child processes** to see the direct children found in that sample, even if the original list filter hid them. Search by name or exact PID and choose a row to inspect the live child. The PID and start time must still match. The parent relationship can change after the sample. A process already in your Back history cannot be opened again from the same path. Back restores each parent’s expanded list, filter and page. The section only appears when the sample contains the same parent and at least one child.

Open **Jump back to process** beside **Back to PID** to choose an earlier PID by name or skip straight to the process list, Health overview or triage report you started from. Returning to a live list resumes its usual sampling.

After going back to a parent or child, choose the **Forward** arrow beside the Back controls or press the mouse Forward button to revisit the next snapshot. A jump across several processes keeps the intervening snapshots in order. Back and Forward reuse the captured details without a new SSH lookup. Refreshing or opening another process clears the forward steps. Leaving the inspector clears both directions.

When you open a process from **Processes**, a CPU or memory ranking, or a [systemd service](services.md), you can switch between shells sharing that SSH connection and keep the same process on screen. Completed memory, thread, I/O and open-file readings stay in place, including filters and pinned handle comparisons. Running watches continue on their usual schedule and paused charts stay paused. An interrupted sample can leave a gap. A separate login starts with its own list, even on the same host.

## Memory and cgroup limits

To find which process is gaining memory, open **Processes** and choose **RSS change**. The largest increases appear first, followed by unchanged processes and decreases. Each row still shows its current resident size. The comparison uses the previous reading and shows the elapsed time. If the gap exceeds 30 seconds, wait for another sample.

To catch gradual growth in one worker, enter `pid:42 rss-change:>=8MiB`, choose **Pin current RSS baseline**, then **Pause on next process match**. The list will pause when that worker has grown by at least 8 MiB since the pin. Without a pin it measures the change between consecutive readings. A missing baseline or a reused PID cannot match, even at zero.

The change, baseline and interval stay visible and copy with the table under any sort order while the filter is active. Editing the filter preserves the pin. Changing the sort without an RSS change filter or leaving the list releases it. **Clear RSS baseline** returns to comparing consecutive readings. Changing the baseline cancels a pending RSS change watch.

Only the same PID with the same start time counts as a match. New processes, reused PIDs and processes missing from the earlier scan sort last with **RSS change unavailable**. The count above the list covers the full sample. Partial scans may miss processes. A rise in RSS can include shared pages. Open a growing process to inspect its memory breakdown.

From process details or a service’s main process, choose **Inspect process memory** for resident memory, its anonymous, file-backed, and shared-memory parts, peak RSS, and private anonymous swap. When Linux allows access to `smaps_rollup`, the view also shows proportional memory (PSS), which apportions shared pages among processes, plus private clean and dirty memory and proportional swap when available. Choose **Refresh process memory** for a new sample. The view shows the sample time in Windows local time and keeps the previous reading if a refresh fails. [Linux procfs memory counters](https://docs.kernel.org/filesystems/proc.html)

Choose **Watch process memory** in the memory inspector for a rolling two-minute view. Each five-second sample updates the counters and open cgroup sections. RSS and PSS share a scale. Private swap uses its own scale. Dots mark missing measurements, including intervals when Linux no longer exposes PSS.

If you spot a spike, choose **Inspect memory history** beside the chart heading. It becomes available after two measured intervals. The watch pauses and opens the retained readings at peak RSS. Choose a sample to see its full counters, compare it with another sample, or review the history with your configured model. **Save process memory recording…** saves the displayed history with its original timestamps and gaps. You can review these readings even while a separate timed recording runs.

Choose **Return to SSH Health** to get back to the paused watch. The sample viewer and saved file cover only the intervals since the watch began, up to the most recent 24 slots.

**Pause memory history** keeps the current view. **Resume memory history** takes a fresh reading. Starting a timed memory recording pauses the watch so the two readers do not compete. Resume it after the recording ends. Leaving the inspector ends the watch.

The watch stops after three consecutive timeouts or a probe error, including a change of process identity. A failed reading leaves the previous snapshot on screen and marks it as stale in saved reports and review requests.

Choose **Review process memory with OpenRouter…** beside the sample time or in a saved report’s header. The editable preview separates process memory from shared cgroup limits, pressure and event counts. It leaves out identifiers, paths, the command line and the time. Ask a question and review the request before sending.

Expand **Cgroup v2 memory** to see the selected process’s group, current and peak group usage, configured memory and swap limits, and local limit and OOM event counts when Linux exposes them. The usage covers the group and its descendants. An **Unlimited** setting applies at the displayed group, and ancestors can still impose limits. [Linux cgroup v2 memory controller](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory)

Expand **Parent cgroup limits** to see each visible parent’s usage and configured memory and swap limits. The header identifies the tightest visible parent hard limit. The read walks at most 32 parents and reports whether it reached the verified mount root. Parent usage includes sibling groups that share the same cap. [Linux cgroup hierarchy](https://docs.kernel.org/admin-guide/cgroup-v2.html#top-down-constraint)

**Tightest measured limit margins** shows how far usage is below or above the most constrained observed memory high threshold, memory hard limit, and swap hard limit. Each margin uses the usage at the same group as the limit, including shared usage at a parent. **Cgroup memory pressure** shows how often some tasks or all non-idle tasks in the selected group stalled over 10 seconds, one minute, and five minutes. [Linux pressure stall information](https://docs.kernel.org/accounting/psi.html)

Expand **Group memory breakdown** to see the selected group’s anonymous, file, and kernel memory in bytes, along with cumulative reclaim and page fault counts. The file cache total includes shared memory and tmpfs. Linux also reports details such as page tables and reclaimable slab within kernel memory. [Linux cgroup memory statistics](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory)

## Record and compare memory usage

Choose **Save process memory report…** in the Memory header to keep the displayed reading, including its SSH endpoint, PID, Linux start tick, and any cgroup observations. A report saved after a failed refresh marks the previous reading as stale. Reopen it offline from **Diagnostics overview → Open saved diagnostic…**, Recent diagnostics, or `w11term --open-health-process-memory PATH`. The viewer shows the sample time in the viewing machine’s Windows time zone.

Use **Record process memory** in the same header to sample every five seconds for 5, 15, 30, 60, or 115 seconds. The status shows progress and lets you cancel. You can keep using the SSH shell during the capture. If the process disappears after a reading, the recording keeps the earlier samples and shows when it ended. Choose **Inspect process memory recording** to see the peak and original readings, or **Save process memory recording…** to keep the history for later.

To see what else happened at a particular reading, select it and choose **Journal around selected memory sample** beside the timestamp. Pick the system, kernel or service journal for the five minutes centered on that reading. **Back to memory history** keeps the selection and any pinned baseline. The icon appears for recorded readings when the active SSH pane matches the recording.

To see what changed during a spike, pin a reading with **Use memory sample as baseline**. Select the peak and choose **Compare memory samples**. You can filter for changes, swap the readings, or save a comparison containing just those two samples. The window’s **Back** arrow or **Back to memory samples** restores the selected reading and pinned baseline. This works offline, too.

To check for related events, open **Journal between memory samples…** in that comparison. Choose the system, kernel or service journal. This uses the matching active SSH session and keeps the terminal available.

Pick a measured sample and choose **Review memory recording with OpenRouter…** beside its timestamp. The draft includes all scheduled readings and the selected sample’s detailed counters. Try asking “Did memory return to its earlier level after the spike?” Missing samples and early stops are marked. When a reply cites a reading, expand **Cited evidence** to select the original sample in Health without losing an unfinished question.

Want to compare the full counters? Select another measured row and choose **Attach memory sample** under the answer. Edit the preview, then ask a follow-up. Only the chosen sample’s details are added.

While inspecting a completed recording, choose **Compare with saved process memory history…** to use a saved recording as Before and the current recording as After. You can check budgets, swap the histories, or save a comparison that embeds both recordings. Use the window’s **Back** arrow once to return to the sample you were inspecting and again to return to SSH Health.

Scripts can capture the same report from an authenticated SSH pane with `w11term-cli ssh-process-memory-snapshot` and the connection generation, PID, and Linux start ticks from `ssh-health-snapshot --processes`.

Use `w11term-cli ssh-process-memory-record` with the same process identity and `--seconds 30 --output-file memory-history.json` to record every five seconds on the SSH tool channel. Run `w11term-cli summarize-ssh-process-memory-history memory-history.json --format markdown` to see first, peak, and last RSS, PSS, private swap, and usage by cgroup path. The summary shows gaps and offers JSON for scripts.

Open a recording via **Diagnostics overview → Open saved diagnostic…**, Recent diagnostics, or `w11term --open-health-process-memory-history PATH`. The charts show RSS, PSS, and private swap. The viewer opens at the peak RSS sample and lets you inspect other samples, see gaps, and expand the usage summaries for each recorded cgroup path. Sample times use the viewing machine’s Windows time zone.

Use **Compare saved diagnostics…** to compare two memory recordings offline. The charts align by elapsed time and share a scale for each metric. The comparison shows first, peak, and last values, their changes, and how many samples contributed on each side. Cgroup changes require the same SSH endpoint and exact group path. For automation, use `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER` with JSON or `--format markdown`.

Choose **Save reopenable memory history comparison…** to put both recordings in one file in the displayed order. Reopen it from Diagnostics, Recent files, or `w11term --open-health-process-memory-history-comparison PATH`. The original recordings can move independently.

Choose **Export memory history comparison as Markdown…** to share the displayed Before and After order, source names, sample coverage, and memory and cgroup changes. The export includes collapsed sections and can also be made from a reopened archive.

Use `w11term-cli check-ssh-process-memory-histories BEFORE AFTER --max-rss-peak-increase-bytes 16777216 --max-rss-last-increase-bytes 4194304` to enforce separate limits for peak and ending RSS. You can also set limits for PSS and private swap. The command accepts comparison archives and reports insufficient coverage as inconclusive.

Expand **Memory budgets** in Diagnostics to enter those limits beside the comparison. The result updates as you edit or swap the recordings. **Save memory budget report…** exports the same JSON as the CLI.

Choose **Journal around memory peak…** on a memory recording or comparison to see the system, kernel or service journal around an RSS, PSS, or private swap peak. The menu offers peaks from recordings that match the active SSH pane. **Back to memory history** restores the selected sample or comparison and its budget inputs.

In **Diagnostics overview**, choose **Compare saved diagnostics…** and select two process memory reports. Expand a group of counters for the Before and After values. **Changes only** hides unchanged rows, and **Swap Before and After memory reports** reverses the comparison. Both samples show their own endpoint, PID, start tick, and time, so you can compare across a restart. Cgroup byte and pressure deltas require matching endpoints and group paths. Local event and reclaim counters are shown as recorded totals.

Choose **Review memory comparison with OpenRouter…** beside **Changes only** to prepare an editable comparison. It follows the current order and filter, labels different processes and stale samples, and replaces cgroup paths with local aliases. Check the preview before sending.

Run `w11term-cli compare-ssh-process-memory BEFORE AFTER` for the same comparison in JSON. Use `--format markdown` for a readable report or `--changes-only` to skip unchanged counters.

Use `w11term-cli check-ssh-process-memory BEFORE AFTER --max-rss-increase-bytes 16777216` to allow up to 16 MiB of RSS growth in a script. The command also accepts limits for PSS, cgroup memory and swap, and cgroup memory pressure.

Choose **Save reopenable process memory comparison…** to keep both reports in one file in the displayed order. Reopen it in Diagnostics or pass it to the CLI comparison and budget commands after the source files move.

## Threads and storage I/O

To find processes with many threads, set **Process order** to **Threads**. The list shows the thread count from the latest sample, with the largest counts first. In tree view it ranks siblings within each branch. Missing counts sort last. A high count can include sleeping threads. Open a process and inspect individual threads to check which ones are using CPU.

Choose **Inspect process threads** to rank up to 256 sampled threads by CPU usage. Two reads about a second apart measure each thread’s CPU use, where 100% represents one logical CPU. Each row shows the thread name, TID, state and last CPU when available. New or reused TIDs show CPU as unavailable. Filter by name or exact TID and use **Refresh process threads** to measure another interval. The view marks partial scans and keeps the previous reading on failure. [Linux thread files](https://man7.org/linux/man-pages/man5/proc_pid_task.5.html) · [Linux thread counters](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)

Choose **Watch thread CPU** to see two minutes of CPU history beside each thread. The watch measures about one second of activity every five seconds on a separate SSH channel. The charts share a 0–100% scale. Filtering hides rows without discarding their history. A missing reading leaves a gap, and a reused TID starts a new chart.

Use **Sort process threads** beside the thread count to find a burst that has already passed. **Peak CPU** ranks current threads by their highest measured usage in the chart. **Mean CPU** ranks them by the average of their readings, including zeros and skipping gaps. Hover over the percentage below a chart for the sample count. **Thread ID** keeps a stable order as CPU usage changes. **Latest CPU** restores the default ranking. You can change the order or filter while paused without running another probe.

Choose **Inspect peak thread CPU** beside the sample time to pause at the busiest individual thread reading. The search uses your name or TID filter across the last two minutes, including workers that have since exited. A reused TID can match both workers, each with its own chart. A tie opens the most recent peak.

Use the arrows to step through measured samples in time order, skipping missed probes. Each list shows the names, states and CPU usage recorded at that time, ranked by that sample’s CPU usage. **Return to latest threads** restores the latest list and sort order while keeping the watch paused. Browsing the readings sends no SSH requests.

**Pause thread CPU history** freezes the charts. **Resume thread CPU history** continues with a fresh measurement. A probe error or three consecutive timeouts stop the watch and leave the last reading visible. Returning to process details ends the watch. Opening a capture draft suspends sampling until you return.

To investigate what a busy worker is doing, choose **Trace only TID** beside its current reading. If you’re looking at an older spike, choose **Return to latest threads** first. The draft fixes the SSH connection, process ID and thread ID. Choose the duration and limits, then **Review syscall capture**. A changed process or thread needs a fresh selection.

Choose **Profile only TID** beside a current thread to record just that worker. Check the PID and TID, choose a duration and select **Review CPU profile**. If either ID has been reused, return to the latest thread list and select it again. The saved flame graph names the TID, and the optional capture report records both start times. Choose a fresh thread in Health for another recording.

To see where the whole process spends CPU time, choose **Profile this process** beside the PID on the latest thread sample. The flame graph draft targets the process ID, even if you filtered the list to one thread. Review the capture before recording. Use **Back** to return to the same thread filter and CPU history.

**Trace and save…** starts [a single-thread trace](../control/syscalls.md) after you accept the destination. Other threads and child processes stay out of the trace. Use **Back** in the viewer to return to the chart and its filter. A paused watch stays paused. To trace the worker again, select it from the current list.

You can switch to a shell while the trace viewer is open. Select the viewer tab again or use **Diagnostics overview → Open Syscall capture activity**. **Back** restores the Health inspection as long as the viewer and original SSH session are still open. Opening a new Health view replaces the paused inspection.

Choose **Inspect process I/O** to see storage reads, accounted writes, cancelled writeback, bytes transferred by read and write calls, and call counts. Each row pairs the kernel’s cumulative count with a rate measured over roughly one second. Linux accounts storage writes when pages are dirtied and includes I/O from children the process has waited for. The view leaves rates unavailable when a counter is new or has decreased. **Refresh process I/O** measures a new interval and keeps the previous reading if the probe fails. [Linux I/O accounting](https://docs.kernel.org/filesystems/proc.html#proc-pid-io-display-the-io-accounting-fields) · [Process I/O counters](https://man7.org/linux/man-pages/man5/proc_pid_io.5.html)

To see which files a process is touching, choose **Trace file I/O** beside the PID in the live I/O inspector. The [syscall trace draft](../control/syscalls.md#capture-linux-syscalls) starts with **Files and descriptors** and keeps the original SSH connection and process identity. Review the duration and limits before tracing. **Back** restores your readings and keeps a paused watch paused.

Choose **Watch storage I/O** in that inspector to chart read and write rates on a shared scale for the last two minutes. It samples the same process about every five seconds on a sibling SSH channel and computes rates over the elapsed Linux interval. Missing readings and counter resets leave gaps. After a timeout or a pause, the watch needs two fresh readings to plot a rate. Three consecutive timeouts stop the watch. Other probe errors, leaving the inspector, or switching connections stop it immediately. The manual snapshot remains available for comparison.

After the first measured rate, choose **Inspect storage history** beside the chart heading to pause the watch and read each interval. **Journal around storage peak…** opens a five-minute window around the highest read or write rate on the original SSH connection. Choose **Back to storage history**, then **Return to SSH Health** to resume from the paused chart.

Choose **Save storage history…** beside the watch control or in the inspection to save the displayed history as JSON. The report includes the SSH endpoint, PID and start time, sample timestamps, gaps, and measured rates. Reopen it from **Diagnostics → Open saved diagnostic…** to see both charts and the individual intervals in the viewing machine’s Windows time zone. [Open saved process storage history](../control/diagnostics.md#open-ssh-diagnostics)

Use **Compare saved diagnostics…** to put two process storage histories side by side. Both use the same chart scale. The comparison shows observed peak changes and measured bucket counts, and lines up intervals by their age within each history.

Choose **Review storage history with OpenRouter…** on an inspected watch, recording or saved report, or **Review storage comparison with OpenRouter…** on a pair. The [editable preview](../control/evidence.md#process-storage-io) keeps the measured rates and missing intervals. You can ask whether a peak was isolated or sustained before sending.

Choose **Record process storage I/O** in the process inspector and pick a duration. The timed capture stays with the original process while you use the terminal, switch panes, or close Health. Return to Health to cancel an active capture, or to inspect, save, or dismiss a completed one. [Timed process storage recordings](../control/health.md#record-process-storage-io-for-a-fixed-duration)

While inspecting a completed capture, choose **Compare with saved process storage history…** to use an earlier file as Before and the current capture as After. You can save the recording from the comparison. Use the window’s **Back** arrow once to return to the recording and again to return to SSH Health.

Choose **Save reopenable process storage comparison…** to keep both histories in one JSON file. Open it from Diagnostics or use it directly with the offline budget checker after the original files move. [Process storage archives](../control/health.md#check-saved-process-storage-history-budgets)

Expand **Peak budgets** in the comparison to enter read or write increase limits. The viewer shows each result and how many buckets were measured in Before and After. Choose **Save budget report…** to export the result in the CLI's JSON format. [Process storage history budgets](../control/health.md#check-saved-process-storage-history-budgets)

Choose **Journal around storage peak…** to read the system, kernel or service journal around the recorded read or write peak. The menu offers peaks from the captures that match the active SSH pane. **Back to storage history** restores the recording or comparison with its budget inputs. [Process storage peak logs](../control/health.md#read-the-journal-around-a-process-storage-peak)

To investigate another moment, use the journal icon beside a measured interval. Choose the system, kernel or service journal. A comparison offers **Before** or **After** for each side that matches the active SSH connection. The five-minute window centers on that reading’s recorded time. A measured zero is selectable. Gaps have no journal icon.

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

Use `w11term-cli ssh-process-storage-record` to capture a process’s I/O rates for a fixed duration from a script. It samples over the pane’s existing SSH connection with the sidebar closed and writes the same history format as the toolbar. [Timed process storage recordings](../control/health.md#record-process-storage-io-for-a-fixed-duration)

Use `w11term-cli check-ssh-process-storage-history BEFORE AFTER --max-read-peak-increase-bps 4096` to check a read peak regression offline. You can set a separate write budget and require a minimum number of measured buckets in each capture. [Process storage history budgets](../control/health.md#check-saved-process-storage-history-budgets)

## Descriptors and sockets

From process details or a systemd service’s main process, choose **Open files and handles**. Filter the snapshot by descriptor number, path, or type. The view shows paths, pipes, sockets by inode, and available file offsets, octal flags, mount IDs, and inode numbers. It reads up to 256 descriptors visible to the SSH account and marks unreadable targets. **Refresh open files and handles** checks the process’s original start time again and keeps the previous snapshot if the read fails. [Linux descriptor links](https://man7.org/linux/man-pages/man5/proc_pid_fd.5.html) · [Linux descriptor metadata](https://man7.org/linux/man-pages/man5/proc_pid_fdinfo.5.html)

Use the folder icon beside a live descriptor with an absolute path to show it in SSH Files. The client rechecks the process and descriptor against the current Linux path before opening the directory or selecting the regular file in its containing folder. If the path is gone or resolves to a different object, Health keeps the snapshot visible and shows the reason.

To watch an open text log, choose the play icon beside the folder. **Follow FD** checks the process and file identity again, then opens the [log viewer](logs.md) at the end of the file. After that it follows the path over SFTP. When a log rotates, the viewer picks up the new file at that path. Choose **Pause follow** to read earlier lines. Directories can only be browsed.

Close Files to return to the same snapshot, filter and comparison baseline. A running descriptor watch resumes sampling when you return. Choose **Refresh open files and handles** to check for changes since you opened Files.

Choose **Trace this process** beside the PID to prepare a syscall trace. It covers the entire process, including descriptors outside the current filter. Review the duration and limits before starting. **Back** restores the filter, baseline and descriptor count history. Saved snapshots have no capture action.

**Open descriptors** counts the visible descriptors independently of the 256 detail rows. The count is a lower bound when the scan reaches its 65,536-descriptor limit or enumeration ends early. **Open-file limits** shows the process's soft and hard Linux limits when available. Comparisons show the change in count when both counts are complete. The JSON report preserves the count, its coverage, and both limits for each sample.

Choose **Watch descriptor count** to chart the live count at five-second intervals for the last two minutes. Partial counts appear as lower bounds in the latest reading and leave gaps in the chart. A missed deadline keeps the previous reading visible and leaves a gap when sampling resumes. Three consecutive timeouts stop the watch. Other errors, including a changed process or connection, stop it immediately. Pause and resume keep the recent history. The watch leaves the descriptor snapshot and comparison baseline intact and stops when you return to process details.

While watching, turn on **Pause at 90% of soft limit** to catch a process nearing its open-file limit. The next complete count at or above 90% of that sample’s soft limit freezes the chart and sends one [inbox alert](alerts.md). The snapshot and pinned baseline stay in place. Missing readings, partial counts and unavailable, unlimited or zero soft limits cannot trigger a pause. **Resume descriptor history** continues without repeating the alert. Check the box again to rearm it.

For TCP and UDP sockets, the view looks up local and peer addresses in the process’s network namespace. It shows TCP state when available. The same filter accepts addresses, ports, and protocol or state names. Sockets without a matching entry keep their inode. The view reports when a network table scan reaches its limit. [Linux process network tables](https://man7.org/linux/man-pages/man5/proc_pid_net.5.html)

Choose **Prepare packet capture** on a connected socket to fill in the packet capture form with both directions of the observed address and port pair. The draft starts with the Linux `any` interface and is tied to the SSH pane and network namespace where it was prepared. **Review packet capture** checks that scope before you can capture. The shortcut is available when the socket and capture worker use the same network namespace. [Packet filter syntax](https://github.com/the-tcpdump-group/libpcap/blob/master/pcap-filter.manmisc.in)

For a **Listening** TCP socket bound to a specific address, you can prepare the capture before the client connects. The filter covers **all peers** sending to or receiving from that address and port, including traffic from other processes sharing the endpoint. Wildcard listeners such as `0.0.0.0` and `::` have no shortcut. Review the interface and filter before starting.

For a live TCP listener on `127.0.0.1` in the SSH host's network namespace, the forwarding icon opens [Local port forwards](remote-sessions.md#forward-a-local-port) with that port filled in. The forward targets whichever service owns the address and port when you connect. Refresh the handles if the service has restarted. Nothing starts until you choose **Start forwarding**.

Choose **Set baseline** before refreshing to compare each later snapshot with that point in time. **Changes only** shows added and removed descriptor numbers and visible target changes. You can search both the old and new targets. A capped snapshot or an unavailable target or endpoint can leave a comparison incomplete. The comparison only covers what was observed at the two sample times, so a descriptor closed and reopened between them can go undetected. [Linux descriptor reuse](https://man7.org/linux/man-pages/man2/dup.2.html)

Open **Save open files and handles** in the sidebar header to save the current snapshot or its comparison with the pinned baseline as JSON. The file includes all sampled descriptors, the SSH endpoint, capture limits, and Windows-local sample times with their offsets. Targets with invalid UTF-8 also include their original bytes in base64. The current report includes the watch history available when you choose Save, and the baseline keeps the history available when you pinned it. Each of the 24 five-second buckets contains its sample time, count, coverage, and available limits, or is empty if no sample was taken.

Reopen either report from **Diagnostics overview → Open saved diagnostic…**, recent diagnostics, or with `w11term --open-health-handles PATH`. You can filter descriptors, page through results, and use **Changes only** on a saved comparison. The viewer works offline and shows descriptor history when present, using the same scale for the Before and After charts. Sample dates and offsets appear in the viewing machine’s Windows time zone.

Choose **Compare saved diagnostics…** to compare two separately saved handle snapshots. The viewer checks the recorded SSH endpoint, login, PID, and process start ticks. New snapshots record the Linux boot ID when the host exposes it, and the viewer rejects a known boot mismatch. When a sample lacks a boot ID, the viewer shows that limitation. **Swap Before and After handle snapshots** reverses the comparison. **Save reopenable SSH process handle comparison…** keeps both samples in the displayed order in one JSON file.

Choose a process’s name to see its parent PID, real UID, executable, working directory, and command arguments. The lookup checks the sampled process start time before and after reading `/proc`. Arguments are selectable and limited to complete entries within the first 16 KiB. **Open working directory in Files** opens the captured path on the same SSH connection when it resolves to the process’s directory in the remote shell’s filesystem view. [Linux process files](https://docs.kernel.org/filesystems/proc.html)

**Command arguments** shows up to eight numbered values per page, starting with argument 0. The same list appears under a service’s **Main PID**. Open the copy menu on one row and choose **Copy value** for the literal text or **Copy for shell** to paste it as a single POSIX shell argument. The latter also preserves an empty argument as `''`. Neither choice sends input to the terminal. Check for secrets before sharing an argument.

When there are more than eight arguments, **Filter command arguments** searches every captured page. Type `cfg` to match `--config`, `^--config !old` to exclude an old option, or `#11` to see argument 11. Filtering preserves the original order and indices. Clear the field to return to the first page. Searches use the current snapshot and stay local.

The copy icon beside **Command arguments** copies all captured arguments across pages, including argument 0. Each value is quoted separately for a POSIX shell. This preserves spaces, quotes and empty arguments. It copies what the process reported, so the result may differ from the command you originally typed. Check every page for secrets before copying. The button is disabled while filtering, when the list is missing, empty or truncated, or if any value contains escaped bytes.

Choose the pencil **Compose from process arguments** to put the complete, quoted list in the [command editor](controls.md#compose-a-command) on the original SSH pane. You can edit it while the shell is busy. **Esc** keeps the draft and returns to the inspector. Nothing goes to the clipboard or the shell. To insert it, return to an empty prompt and review the line before pressing Enter in the terminal.

The process can change its reported arguments, including the program name. Check the executable, secrets and options before using them. The draft uses your shell’s directory and environment. It requires an empty draft, a nonempty argument 0 and a complete line of at most 4,096 UTF-8 bytes after quoting. Clear the argument filter first.

Each snapshot remembers its own search and page. You can filter a worker’s arguments, browse its parent’s second page, then use **Back** and **Forward** to return to either view. Switching shells on the same SSH connection also keeps your place. Refreshing the details or starting a new inspection clears the search and returns to page one.

Rows containing control characters, invisible formatting or invalid UTF-8 show escaped bytes and disable the copy menu. Refreshing the process returns to the first page.

For a path such as `/srv/app/worker.py` or `--config=./settings.json`, choose **… → Show path in SSH Files**. Files lists the containing directory and selects the name when present. A trailing slash opens the directory itself. Use **Back** to return to the same process and argument page. Health scrolls the argument into view. It also brings the original control back into view when you opened the executable or working directory from a process or service.

Choose **… → Add path to command draft** to use just that path, even with an argument filter active. For example, start a draft with `tail -f --`, press **Esc**, then choose this action on `--log=/var/log/my worker.log`. The [editor](controls.md#compose-a-command) reopens with `tail -f -- '/var/log/my worker.log'`. Relative paths use the process’s accessible working directory. An empty draft starts with `ls -ld --`. **Undo paths** removes the addition. This uses the captured name without reading the file or sending input.

To read a configuration file, choose **Preview file** in the same menu. For a path like `--log=/var/log/app.log`, choose **Open as log** to see the newest page. Choose **Follow log** if you want live updates. Close the viewer and use **Back** in Files to return to the same argument filter and page.

For a file argument like `--config=/etc/app/settings.toml`, choose **… → Shell in containing folder → New tab** to start a shell in `/etc/app`. A trailing slash offers **Shell in this folder** instead. You can also split right or below. The inspector keeps the current argument filter and page. The new shell uses your existing SSH login and starts in the literal directory, even when that directory differs from the process’s working directory.

These actions use the spelling in the snapshot and your SSH login. Relative paths require a working directory accessible from that login. Files can change, and containers can use different filesystem views. w11term never runs the argument or expands shell variables. Only the preview and log actions request file contents.

Choose **Show executable in Files** beside **Executable** to select the binary in its containing directory. For a script this can be the interpreter. w11term checks the PID and start time again, compares the path with the one on screen and checks that the process executable and the file in the SSH shell’s filesystem are the same file. If a deployment replaced the binary or the host cannot see a container’s executable, the inspector stays open and explains the failure. Files lists the directory over SFTP without opening or downloading the binary. Back returns to the same process. A later action in Files uses the current contents at that path.

Turn on **Process tree** to group sampled children under their parents. The selected sort applies to siblings and the CPU, resident memory, and process actions stay available. Collapse a branch to hide its descendants. Search shows matching processes with their ancestor rows and restores your collapsed branches when cleared. Processes whose parents are missing from the sample appear at the top level. New SSH Health snapshots include `parent_pid` for readings that report it.

While Health stays open, you can leave **Processes**, switch to a pane on the same SSH connection and return to your filter, sort order, tree setting and page. Looking up a PID from selected terminal text or opening a ranking from a chart leaves your regular list settings intact. A separate login starts in the flat CPU usage view.
