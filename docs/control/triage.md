# Collect and compare Linux performance reports

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Collect Linux performance triage](#collect-linux-performance-triage)
- [Compare two reports](#compare-two-reports)
- [Check regression budgets](#check-regression-budgets)
- [Search a Linux performance report](#search-a-linux-performance-report)
- [Collect Linux triage across SSH panes](#collect-linux-triage-across-ssh-panes)
  - [Summarize a single saved batch](#summarize-a-single-saved-batch)
  - [Compare saved batches from a script](#compare-saved-batches-from-a-script)
  - [Check fleet regression budgets](#check-fleet-regression-budgets)

## Collect Linux performance triage

If you switch panes during review, **Return to source pane** takes you back to the SSH session selected for this run. It keeps the stream limit and any comparison baseline. If you started from SSH Health, **Back** on the original pane restores your graphs and expanded sections. Collection still requires **Run triage** or **Run and compare**. If the original session ended, start a new review.

In the Windows app, open **More → Diagnostics → Linux performance triage** or find it in the command palette. Select a connected SSH pane to review the endpoint and checks, then choose **Run triage**. Choose a resource under **Findings by resource**, then select a finding to see its source sample and output line when available. **Save report** writes a new JSON file. **Open report** reopens that format from the app, including reports collected by the CLI.

From an open report, focus a connected SSH pane for the same verified endpoint and choose **Repeat and compare**. Review the baseline, verified endpoint, and current collection commands, then choose **Run and compare**. The open report is **Before** and the new capture is **After**. Running on a different connection requires a fresh review. **Cancel repeat** returns to the baseline, and **Stop and keep report** compares the partial capture with its coverage shown. Choose **Save bundle…** to keep both runs in one file.

Findings summarize observed CPU activity and runnable tasks, available memory and swapping, disk activity and queueing, network traffic and TCP errors, and kernel-log evidence. Peaks use the collected interval rows and exclude the first vmstat row and sar averages. Missing or denied samples appear under their resource. The same findings are saved in the JSON report and can be derived when opening an earlier capture. [Linux performance checklist](https://www.brendangregg.com/Articles/Netflix_Linux_Perf_Analysis_60s.pdf) · [iostat metrics](https://github.com/sysstat/sysstat/blob/master/man/iostat.in) · [sar metrics](https://github.com/sysstat/sysstat/blob/master/man/sar.in)

In **Findings by resource**, each row shows the measurement, its value and its source. Choose a row to highlight it and open the evidence below. A single pair lists both output lines. When a reading combines several pairs of counters, the source shows how many pairs you can inspect. A check without a relevant output line shows just the check name.

Select a peak in a single report to see its interval chart above the evidence. The lighter bar marks the peak. For a per-CPU, disk or interface finding, the chart follows the same resource throughout. A gap means there was no valid reading for that interval. A short line at the bottom represents a measured zero. The `vmstat` chart starts after the since-boot row.

When several resources report a measurement, expand **Peaks by CPU**, **Peaks by device** or **Peaks by interface**. The table ranks each resource by its own highest reading of that metric. The interval column shows when it happened. Select a row to open that resource’s peak, column headings and recorded history. **Jump to peak** stays on the chosen resource. **Back to triage finding** returns to the same page of results. The ranking uses only the open capture, including when it came from a saved file.

To see which resources were busy **at the same time**, choose a chart reading and expand **CPUs at this interval**, **Devices at this interval** or **Interfaces at this interval**. The rows show only resources recorded at that interval, highest value first. The count tells you how many had a reading. Select a row to switch charts without changing the interval.

On hosts with more than eight resources, filter either table before paging. Use exact CPU numbers or ranges such as `1, 4-7` (up to 64 entries), or type part of a device or interface name in any letter case. The two filters are independent. The interval filter stays in place as you step through readings or switch resources. Clear the field to see the full ranking again.

With a baseline pinned, the last column shows each resource’s own change since that interval. Select **Largest changes first** to rank both increases and decreases by magnitude. Equal changes keep their current-value order. Clear it to return to highest current value first. A dash sorts last in change order and means the resource had no reading at the pinned interval. Selecting it clears the pin and explains why. Otherwise the selected resource keeps both interval numbers. These tables are local and add nothing to an analysis draft.

Use the Copy icon in either ranking to copy all matching rows across pages in the current order as a plain-text Markdown table. It includes the measurement, intervals and original output line numbers. With a pin, each row includes both readings and the signed change. Device and interface names are included. The SSH account, host address, filter text and unrelated output stay out of the table. If the result exceeds 1 MiB, narrow the filter and copy again.

Choose **Review resource ranking** beside Copy to open an editable Analysis draft with just the matching rows, their names and line references. The draft explains whether the peaks can come from different intervals or the rows cover a shared interval. Inspect device and interface names before sharing. Once you have a reply, change the filter or the interval and use **Attach resource ranking to follow-up**. Review and confirm the new request. Filtering or paging the report leaves the draft unchanged.

After you leave a reviewed ranking, use **Show reviewed ranking** in the Analysis heading to return. It restores the page, filter, sort order and the original chart selection, including any pin. **Back to triage finding** also remembers your earlier peak filter. The shortcut follows the most recent ranking or pinned comparison in the conversation. It requires the original open report and the intact table you confirmed. Filter text and navigation state stay local and are omitted from exported transcripts.

When a reply cites a **Peak** or **Current** line from that ranking, select it under **Cited evidence** to see the resource’s chart at that reading. A Current link uses that resource’s own pinned value when available. A missing baseline clears the pin and shows the gap. A link to a baseline alone opens the original numbered output. **Show reviewed ranking** returns to the resource you had selected when you prepared the table.

Choose a bar to inspect its numbered output and column headings. The chart stays above the reading controls. Click another bar to move within the same series. The lighter bar now follows the selected reading, and a gold stripe marks the pinned baseline. **Back to triage finding** returns to the same finding.

Use **Previous reading** and **Next reading** to follow the same CPU, disk or interface. They skip gaps and keep the interval numbers from the report. The picker lists each observed interval and value. Above 256 readings, enter a reading number and press **Enter**. **Jump to peak** returns to the reading behind the finding.

Long captures group intervals into at most 40 bars. Each bar opens its highest reading. The tooltip identifies the exact selected and pinned interval numbers, even when both are in the same group. Snapshots and checks with only one interval keep the single evidence row.

To compare two intervals in **one** report, open a chart reading and choose **Pin interval as baseline**. Pick another reading or jump to the peak. The table shows both interval numbers, original line numbers and named fields. **Change** is Current minus Pinned, even when you go backwards. Use the copy icon to copy just the table and its caption. **Clear pinned interval** leaves the current reading selected. The pin stays with this chart visit. Raw lines for other resources hide the table, and Back clears the pin. Pinning makes no SSH request and adds nothing to an analysis draft.

Use **Review pinned intervals** beside the table’s copy icon to compare just those two readings in Analysis. After a reply, the paperclip in the same place attaches a pair from this report to a follow-up. The preview includes both interval numbers, numbered source references, the calculation where available, and every recognized measurement with a numeric change. It excludes identities, process names, neighboring lines and other checks. The action appears only for a pair with comparable numeric fields.

If your most recent reviewed table was a pinned comparison, **Show pinned comparison** in the Analysis heading restores the last reviewed pair, even if you cleared the pin or the reply has no citations. The button appears when you leave the pair. A citation to its **Current** line also restores the table. A citation to the **Pinned** line opens that exact source line. Restoring requires the original report and an unedited pair in the request. The link stays local and is omitted from saved transcripts.

The review icon above the chart still quotes the surrounding lines. Both actions open editable drafts. Review and confirm before sending.

The up and down arrows still move by source line, including headings and other devices. The interval label and reading controls return when you move back to the selected row.

**Look up the journal for a reading.** Select a finding or open a numbered source line, including the Before or After side of a comparison. The clock menu offers the system and kernel journals when the active SSH session matches that report’s account, host, port and verified host key. For a live single report, use the original connected pane. Opening a saved report makes no connection.

- **At reading** opens five minutes around the recorded timestamp and selects the nearest available entry. The tooltip shows the time on your Windows clock.
- **During check** covers both boundary seconds of the recorded check. This is useful for untimed rows such as `vmstat` and `iostat`. The interval number alone cannot identify an exact second.

Only choosing a journal starts a read over SSH. **Back to Linux triage** restores the selected line, comparison side and any pinned interval.

In **Compare columns**, choose the clock (**Compare triage journals**) to compare system or kernel messages for both readings. This also works when you pin a timed interval and select another in the same report. Both sides must match the connected SSH account, host and host key. Hover over the clock to see the exact Windows local time ranges before you run the comparison.

Timed readings use equal windows of up to five minutes each. Nearby readings shorten both windows so a message cannot count twice. Untimed readings use the recorded check windows. The clock is unavailable if the windows overlap, the times are ambiguous or either side is missing. **Back to Linux triage** returns to the selected comparison.

In a single report, **CPU** shows the peak busy time, I/O wait, and steal time observed across logical CPUs. Select a peak to see its original `mpstat` row. Each peak can occur on a different CPU or in a different interval. Busy time excludes idle, I/O wait, and steal time. The analysis preview prioritizes these rows when space is limited.

On an `mpstat` chart, select a reading and expand **Processes at this second**. The table shows up to five busy processes from `pidstat` across the host. The two tools sample independently. A matching second helps you investigate a spike but cannot tell you which process ran on the selected core. A process can use more than 100% of one CPU.

Choose a process to see its original row with column headings and, when available, its CPU history. **Jump to peak** finds that process’s own busiest reading. **Back to CPU reading** restores the core, interval, pin and filters. This also works offline. The viewer matches clocks inside both recorded check windows, marks incomplete output and leaves gaps when the time or rows are missing.

**Load average (1 min)**, **Load average (5 min)** and **Load average (15 min)** show the three windows from the same `uptime` reading. Choose one to highlight its column and inspect the other two. A high short-term reading alongside a lower long-term reading can help you spot a recent rise. Linux load counts runnable tasks and tasks in uninterruptible sleep, including some waiting for I/O. Interpret it alongside the number of CPUs, CPU busy time and I/O wait. [Linux uptime manual](https://man7.org/linux/man-pages/man1/uptime.1.html)

**Busy processes during triage** lists up to five PIDs. **Peak CPU** shows the highest recorded `pidstat` reading for each process. If `pidstat` is missing, **Interval CPU** uses a pair of kernel readings. **top CPU** identifies the single snapshot used when interval data is unavailable. An idle pair of kernel readings leaves the table empty.

Choose **Show recorded CPU** beside a PID, or select its row in a saved report. The chart opens at its peak and follows only rows with the same PID, UID and command. It reads the existing capture, even after you switch panes or the process exits. A matching PID and name alone cannot establish that a process survived between samples.

Select a bar for its original `pidstat` row with column headings. **Previous reading** and **Next reading** skip intervals in which the process was absent. A line at zero means the process was observed at 0% CPU. In long captures each bar opens the first highest reading in its group. **Jump to peak** returns to the first maximum across the report. A single interval, kernel counter pair or `top` snapshot opens directly at the recorded row.

The `top` snapshot uses the recorded column order. The ranking and the inspector read the same `PID`, `%CPU` and `COMMAND` fields, including process names with spaces. An idle row can still be inspected in the original output. If a row is incomplete or the layout is unrecognized, the source viewer keeps the original line without guessing its labels.

On the original SSH connection, select the process row to profile CPU, the information icon to [inspect the live process in SSH Health](../guide/processes.md), or the trace icon to review a syscall capture. Before inspection, w11term checks that the name matches and the process was already running when triage began. It also checks the recorded start time when available. If the process has exited or its identity cannot be verified, the report stays open.

Choose **Back to Linux triage** in the inspector to return to the same report and sample without repeating the checks. In a saved report, selecting a process opens its recorded evidence. Live actions are unavailable.

If **Disk** shows only device headers, select the finding to inspect the first table. The standard `iostat -z` option can omit inactive devices. A table without readings supplies no utilization measurement. The report distinguishes that case from an unrecognized format or a capture that reached its limit before recording a usable reading.

Under **Network**, `sar -n TCP,ETCP` supplies **Peak TCP retransmits** from `retrseg/s` or `retrans/s` and **Peak TCP input errors** from `isegerr/s`. The readings keep the original column names. Reopen a saved report to recalculate the peaks from captured output without reconnecting.

### When a Linux utility is missing

If a command is absent, triage can still read the corresponding Linux kernel data. Select the **/proc** finding to inspect the original rows and the missing-command error.

For a missing `uptime`, one `/proc/loadavg` snapshot gives the 1-, 5- and 15-minute load averages. It cannot supply time since boot or the number of logged-in users. For a missing `free`, one `/proc/meminfo` snapshot shows available and total memory and, when reported, swap usage. The finding uses `MemAvailable`. If that field is absent, inspect the raw counters directly. The analysis draft identifies single snapshots separately from interval readings.

For the checks below, the collector reads counters twice, about two seconds apart. The reads share the check’s output limit.

| Missing check | Counter source | What the pair shows |
| --- | --- | --- |
| `mpstat` | `/proc/stat` | CPU busy time, I/O wait and steal time |
| `pidstat` | `/proc/PID/stat` | CPU usage by process over one measured interval |
| `vmstat` | `/proc/vmstat` | Paging, swap activity and major faults |
| `iostat` | `/proc/diskstats` | Activity on the busiest observed device |
| `sar -n DEV` | `/proc/net/dev` | Bytes received and sent, errors and drops on the busiest non-loopback interface |
| `sar -n TCP,ETCP` | `/proc/net/snmp` | TCP segment, retransmit and error counters |

Reports and comparisons pair each recognized fallback row with its column names. For example, the [CPU counters](https://man7.org/linux/man-pages/man5/proc_stat.5.html) are ticks and the [disk counters](https://docs.kernel.org/admin-guide/iostats.html) distinguish sectors from milliseconds. In process rows, **User_1** and **System_1** are CPU ticks at the first reading, **User_2** and **System_2** at the second. Network columns use **RX** for received traffic and **TX** for sent traffic. Inspect a reading to see the original numbered lines.

The original check still counts as **Utility missing** for coverage and regression budgets. A permission error or a failure inside an installed utility keeps its original output. Interrupted or oversized reads are discarded. If the counters reset or the snapshots cannot be compared, the report shows **No comparable counter pair**. The collector never installs packages.

The `/proc/net/dev` finding matches interfaces by name across readings and cites both rows. A live report can [prepare a packet capture](../guide/health.md) for the interface with the largest positive increase in combined RX and TX bytes, excluding `lo`. These byte counts do not supply the KiB/s rates used by interface comparisons and budgets.

For **Interval CPU**, 100% represents one logical CPU. A multithreaded process can exceed 100%. The collector matches the PID, kernel start time and process name across both reads. It skips processes that exit, change identity, lose counter values or cannot be read. The scan requires `awk`, `getconf` and at most 4,096 visible process entries. A report with no valid matches or a full output buffer falls back to the existing `top` snapshot when available. The process comparison and budgets still require `pidstat` for UID and interval data.

The `proc-cpu-v1` header in the saved stdout gives ticks per second, the start and end uptime in seconds, and the count of matched processes including idle ones. Each active row records PID, start ticks, user and system ticks before and after, and the process name. The collector omits command arguments. Profile review and syscall trace selection check the recorded start time to catch PID reuse.

In a live report, select a missing utility and choose **Check installation options**. w11term checks the original SSH connection on demand and offers a command for just that package when it recognizes the distribution. Shells sharing the connection can see the results and use **Check again** to refresh availability without changing the recorded samples. Reopened files and separate logins have no installation action.

Choose **Insert** to [place the command at the selected shell’s prompt](diagnostics.md#check-diagnostic-tools) for review or use the copy icon. The command result stays with that shell.

To inspect, trace or profile a process after switching panes, choose **Return to source pane** above the report. This selects the original SSH shell and keeps the report and selected sample in place. If the shell closed or reconnected, the report stays readable. Run a new collection to use live process actions on a new connection.

## Compare two reports

Choose **Compare reports** to use the displayed report as **Before** and open a saved JSON report as **After**. The offline view shows changes in check status, sampling commands, and reported observations. Choose a change to see the two values and their source output lines or excerpts. Numeric deltas require matching sampling commands and complete output on both sides. Disk and interface deltas also require the same recorded endpoint and device name. Returning to the original report restores its sample selection.

The comparison toolbar stays visible as you scroll. Use **Back** to return to the report or batch comparison, or **Home** for the diagnostics overview. Clear **Local time** to see the original sample clocks. Use the toolbar to swap reports, check or edit limits, export a comparison, save a bundle or start an OpenRouter review. Hover over an icon for its name.

When the SSH account, host, port and host key match, the comparison shows them once above both reports. Otherwise both identities stay visible with a warning. Comparison times share the date and UTC offset only when both are the same at the start and finish. Widen the panel to fit the view picker, search and **Changes only** on one row.

The `vmstat` findings under **CPU** distinguish **runnable tasks** (`r`) from **blocked tasks** (`b`) waiting for I/O. Each sample reports a whole count. A fractional task count in imported output leaves a gap for that field. The mean across samples can be fractional. **System I/O wait** (`wa`) and **system steal time** (`st`) are system-wide percentages. Compare them with the per-CPU peaks in `mpstat` to see whether a spike was concentrated on one CPU. A missing field has no reading. [Linux vmstat manual](https://man7.org/linux/man-pages/man8/vmstat.8.html)

For the same command, **Before** and **After** line up readings by column name. The Before headings come first, followed by any new fields from After. A dash (—) marks a field the utility did not print. A measured zero stays visible as `0`. Inspect the source line for the original order. If the names repeat or the layout changes several times, each reading keeps its own headings.

Expand **Compare columns** below the readings to see their meanings, units and differences. The highlighted rows feed the selected measurement. **Change** is After minus Before, with **pp** for percentage points. Select an interval in the chart to compare that sample on both sides. Clear the selection or close the chart to return to the summary rows. The caption gives the original line numbers. A dash means a value or calculation is unavailable. Different targets, resources or sampling settings, incomplete checks and missing readings suppress changes.

Choose **Review compared columns** beside Copy for just this pair of rows. The draft contains recognized numeric measurements, differences, units, calculation notes and original line numbers. It leaves out identities, raw text and other readings. Check **Interval** or **Summary rows** at the start of the draft to confirm the selection. The toolbar’s full comparison review remains available separately.

After a reply, select another comparable pair in the same report order. The paperclip beside Copy attaches that table for a follow-up. The action is available when the table has numeric changes, including measured zeros. Review before sending. A citation to an unedited table opens the original comparison row and interval, even if you have since collapsed the table or changed the filter.

**Meaning** explains recognized fields and their units. Narrow panels put the explanation below each row. The same text travels with the copied table. For instance, [pidstat](https://man7.org/linux/man-pages/man1/pidstat.1.html) reports time waiting to run as `%wait`, while [mpstat](https://man7.org/linux/man-pages/man1/mpstat.1.html) reports CPU I/O wait as `%iowait`. The definitions follow the recorded tool and heading. The [iostat](https://man7.org/linux/man-pages/man1/iostat.1.html) fields `areq-sz` and `avgrq-sz` use different units and stay separate. Memory units depend on the recorded [vmstat](https://man7.org/linux/man-pages/man8/vmstat.8.html) and [free](https://man7.org/linux/man-pages/man1/free.1.html) commands. Unknown headings keep their original values without a guessed calculation. See also the [sar network counters](https://man7.org/linux/man-pages/man1/sar.1.html) and [uptime load averages](https://man7.org/linux/man-pages/man1/uptime.1.html).

Use the copy icon next to the line numbers to copy the visible table as plain text, including missing values, comparison warnings and units. For process comparisons this can include the command name, UID and PID displayed in the table. Review those fields before sharing. The copy omits the report paths, SSH target details and other checks.

For the same table offline, use `--columns` with a query that selects one measured finding. The first example prints each field with its meaning and the two peak readings. The second compares the first live interval and returns JSON for a script.

```powershell
w11term-cli compare-linux-triage before.json after.json --scope overview --query "vmstat cpu busy" --columns --format text
w11term-cli compare-linux-triage before.json after.json --scope overview --query "vmstat cpu busy" --columns --interval 1
```

If several rows match, narrow the query or use `--row N` to pick a row in the filtered list, starting at 1. Omit `--columns`, `--row` and `--interval` to see that list first. These options also work with a saved comparison bundle or with `compare-linux-triage-batches --endpoint USER@HOST:PORT`. Use `--output-file PATH` to write a new file.

The JSON includes the original `before_line` and `after_line`, the selected `interval` (null for summary rows), and `fields` with each heading, meaning, original values and formatted delta. Field values are strings to preserve precision. Missing values and unavailable deltas are null. Check `issue` for a comparison warning. A missing side stays blank. An out-of-range interval or a row with no usable headings returns an error. Column exports omit other checks, report paths and SSH connection details. Process names and identifiers can still appear in the selected fields.

Expand the interval chart under a `vmstat` finding to see whether a peak lasted. This works for CPU busy, runnable or blocked tasks, system I/O wait, system steal time, swap in and swap out. Both charts use the same scale. Interval 1 is the first live reading after the since-boot row. The charts align by sample number, even when the captures started at different times. **Mean** uses only valid readings. A blank bar means a reading was unavailable, while a bottom marker indicates a measured zero. Choose an interval for its original rows and column headers. **Peak** marks the row used by the summary.

Click a column in either chart to compare that interval on both sides. The entire column responds, including a zero marker or an empty slot. Click the same column again or choose **All intervals** to clear the selection. For a grouped column, the tooltip shows which interval will open. Each side uses its own peak. Ties follow the report summary, which uses the first peak for processes and the last for other measurements. An empty group opens its first interval.

Selecting an interval shows the two readings and their difference directly above the tables. For example, if CPU 2 rose from 20% to 70% in interval 2, the chart shows **Interval 2 · 20.0% → 70.0% · +50.0 pp**. The summary still compares the highest readings in each report. **pp** means percentage points. Swapping reports reverses the change.

An interval needs two observed readings from the same SSH target, sampling settings and resource, with both checks complete. Otherwise the chart explains why there is no difference to show. A missing reading never counts as zero. Process comparisons use the same command and user grouping as the process list. The PIDs can differ.

Choose **Largest increase** or **Largest decrease** next to the chart scale to jump to the interval with the biggest change in that direction. These shortcuts compare paired readings, including those inside grouped bars. They skip gaps and changes too small to display. Ties open the earliest interval. A shortcut appears only when a matching change exists.

With one interval selected, use the inspect icon beside a reading to see its original numbered output. The heading shows the side and interval on the selected line. **Back to triage comparison** returns to the same chart and interval. Missing readings have no source action.

The same charts are available for logical CPU, disk, interface and TCP peaks. Each summary chart follows the CPU, disk or interface that contributed its peak and labels it above the mean. The two sides may name different resources. Use **Logical CPUs**, **Disk devices** or **Network interfaces** to follow a specific resource on both sides. With `mpstat` and `sar`, each new sample clock starts an interval. Aggregate CPU rows and final averages contribute no readings. With `iostat -z`, a device may be omitted from a sample. The chart keeps its place and leaves the value blank.

For more than 256 intervals, the Windows viewer starts with a chart overview. Click a column or enter an interval number and press **Enter**. The arrows move one interval at a time, including gaps. **Clear interval selection** returns to the overview. The chart keeps the full time range. The viewer loads just the selected pair of rows. Analysis includes interval details only for that selection. Use the text or JSON export for every reading.

Text and JSON comparisons also include the series. Each side’s `intervals` object records the metric, unit, interval count, probe completeness, mean and observations with their original line numbers.

Choose **All checks and findings** to inspect a high reading that stayed high or a check whose status stayed the same. Changes appear first, followed by matching findings and check statuses. **Both** shows the value shared by the reports. Select it to see each side’s own evidence. For example, the same CPU busy percentage can come from a different mix of user and system time. **Changes only** narrows this view to the same rows as **Summary changes**.

Use `--scope overview` in `compare-linux-triage` or with `--endpoint` in `compare-linux-triage-batches`. For example, `--scope overview --query "vmstat busy"` finds peak CPU even if it stayed the same. JSON keeps matching rows in `changes` and their source checks in `changed_checks`. Each overview row has a `changed` flag. The default `summary` scope still omits matching values.

For a kernel counter change, **Before** and **After** identify the reports. Inside each report, **Reading 1** and **Reading 2** show the source lines used to calculate the change during that capture. For example, the two `/proc/diskstats` lines follow the same device even when the kernel lists devices in a different order. Swapping reports keeps each pair in capture order. The comparison review draft includes the selected pairs and leaves out unrelated rows. A side without a matching pair is marked as missing.

Linux triage shows collection and probe times in the viewing machine’s Windows time zone. **Windows local timestamps** also converts dated `dmesg` messages and clock times in `uptime`, `top`, `mpstat`, `pidstat`, and `sar` output when the date is known. Clear the checkbox to see the original probe output. Text comparison exports show local collection times and recognized observation times alongside the original, numbered evidence. Saved reports and JSON exports retain the recorded Unix times and source text. [dmesg timestamp formats](https://kernel.googlesource.com/pub/scm/utils/util-linux/util-linux/+/refs/tags/v2.41.1/sys-utils/dmesg.1.adoc)

Choose **Swap reports** to reverse Before and After and recalculate the differences. The selected change and its source evidence stay in view. With the order reversed, **Back to report** opens the new Before report.

Both columns show the field names captured with the selected reading. This works for `vmstat`, `mpstat`, `pidstat`, `iostat`, `free` and `sar`, even if the two reports use different column orders. When the headings match in the same order, Before and After use the same column widths and wrap at the same fields. The tables adjust as you resize the window. Each additional row of values has its own headings. If the report has no matching header, w11term shows the original line.

For a measured finding, the explanation above each table identifies the highlighted columns. For example, `vmstat` CPU busy adds user time (`us`) and system time (`sy`). A logical CPU in `mpstat` subtracts idle, I/O wait and steal time from 100%. Selecting a different metric updates the explanation even when both peaks came from the same row. The sample and comparison Analysis previews include the same field explanation for selected readings.

Choose the inspect icon beside a reading in either column to see that report’s original output with numbered lines. The header identifies the side, check and line. Use the up and down arrows to move through the captured stream. Above the numbered lines, recognized data rows show their own column names and time. **Local time** follows the Windows time setting from the report or comparison. Toggle it here to change both views. For a dated kernel message or a timed `top` summary, the local date, time and offset appear above the original text. Numbered lines always keep their recorded clocks. The highlighted calculation follows the original comparison line only. Moving to a neighboring sample updates the columns and values. Header lines, errors and unrecognized text stay in their original form. Both the toolbar Back arrow and **Back to triage comparison** return to the selected change with the filter and report order intact. Inspecting adjacent lines leaves them out of the selected reading sent for review.

Use **Filter comparisons** to find rows by name, probe, PID, UID, status, or displayed value. All words must match somewhere in the row, regardless of case or word order. **Changes only** keeps summary changes, one-sided observations, and paired observations with a reported delta. The selection stays in place while it still matches. Swapping reports keeps the filters. Text and JSON exports use the matching rows and include their source probe output. Use `--query TEXT` and `--changes-only` for the same filters in `compare-linux-triage`.

When more than 50 rows match, use the arrows above the list to page through them. Changing pages selects the first row on the new page. Following a citation opens the page containing its source. Search and export cover all matching rows. The analysis preview starts with the selected row and can include matches from other pages within the preview limit.

Choose **Disk devices** in the comparison view selector to see peak busy time, average queue depth, latency and throughput for each device with recorded `iostat` measurements. Select a measurement to see its paired source rows. The view includes unchanged readings and devices observed on one side only. Numeric deltas require a matching device name, endpoint, sampling recipe, and complete probes. Exports use the active view. Use `compare-linux-triage BEFORE AFTER --scope disks` to produce the same text or JSON offline. JSON adds `scope: "disks"` and each row names its device, metric, and whether the readings could be compared.

For example, select **Peak disk throughput** under **Disk** and expand **Peaks by device**. Inspect a device to see when it transferred the most data. The chart adds read and write rates from one row, so a read spike and a later write spike stay separate. The read and write findings have their own peak times. A missing direction leaves a gap in the combined rate, while a measured zero remains visible.

The JSON metrics `disk_read`, `disk_write` and `disk_throughput` use KiB/s. The viewer reads `rkB/s` and `wkB/s` directly and multiplies `rMB/s` and `wMB/s` by 1024. The evidence keeps the original units. Discards, sector counts and unrecognized columns do not contribute. Reopen an existing report to use these readings without another SSH connection.

Choose **Peak disk IOPS** to see when a device completed the most read and write operations per second. Compare this with throughput to distinguish many small requests from fewer large transfers. Select **Peak read IOPS** or **Peak write IOPS** for one direction. A device can peak at a different interval on each chart.

The JSON metrics `disk_read_iops`, `disk_write_iops` and `disk_iops` use operations per second. The combined rate adds `r/s` and `w/s` from the same device row. It excludes merged requests, discards and flushes. A row with just one direction contributes only to that direction’s chart.

Choose **Network interfaces** to compare peak receive, transmit, and combined traffic for each interface in `sar -n DEV`. Combined traffic uses receive and transmit from the same interval. The comparison uses interval rows and skips the summary averages. Unchanged and one-sided interface measurements remain available with their original rows. Numeric deltas require the same recorded endpoint, interface name, sampling recipe, and complete probes. Use `compare-linux-triage BEFORE AFTER --scope interfaces` for the same report offline. Each JSON row has an `interface` object with the name, metric, and comparability.

Choose **Logical CPUs** to compare peak busy time, I/O wait, and steal time for each logical CPU in `mpstat -P ALL`. Busy time is 100% minus idle, I/O wait, and steal time in the same interval. Each peak links to the row where it occurred. The comparison skips aggregate and average rows. Numeric deltas require the same recorded endpoint, logical CPU number, sampling recipe, and complete probes. Use `compare-linux-triage BEFORE AFTER --scope cpus` for the same report offline. Each JSON row has a `cpu` object with the numeric ID, metric, and comparability. [mpstat manual](https://github.com/sysstat/sysstat/blob/master/man/mpstat.1)

Choose **Processes** to compare the highest interval CPU usage for each recorded command name and numeric UID in `pidstat`. Each peak belongs to a single process instance and can exceed 100% when it uses multiple CPUs. The list starts with the highest observed peaks, and each side shows the contributing PID and source row. Numeric deltas require both observations, the same recorded endpoint and sampling recipe, and complete `pidstat` probes. One-sided observations remain available. Use `compare-linux-triage BEFORE AFTER --scope processes` for text or JSON. JSON includes `process.command`, `process.uid`, `process.comparable`, and the observed `pid` on each side. [pidstat manual](https://github.com/sysstat/sysstat/blob/master/man/pidstat.1)

Expand **Process CPU by interval** for the selected process to see the busiest instance in each interval that recorded it. Each side shows how many reported intervals contain that process, flags incomplete probes, and keeps the contributing PID and exact source line. Skipped interval numbers indicate that the process was unobserved in those `pidstat` intervals. Use **Windows local timestamps** to switch the displayed clock. Text exports include the interval readings and source line numbers. JSON adds `intervals` to each process side with coverage, recorded clocks, and original evidence.

The two CPU charts share a scale and align by reported interval number. Each bar shows the CPU reading for its interval, with a bottom marker for a measured zero. Hover over an empty column to see whether the process was unobserved or the capture had already ended. Dense captures group adjacent intervals and show the peak of each group, with the exact readings underneath.

Click a column or use the interval picker beneath the charts to highlight the same reported interval on both sides and show its exact readings or explain missing data. In a dense chart, the highlight marks the group that contains that interval. The selected interval stays in place when you swap reports. Choose **All intervals** to see every reading again.

Choose **Export comparison…**, then choose Text or JSON under **Save as type**. Both formats include all changes, both source names and coverage summaries, and the stored stdout and stderr text for each changed check. Output keeps its source line numbers so you can trace an observation back to either report. The file records whether the SSH endpoints match and uses only the report filenames from disk. JSON uses the same schema as the CLI.

Choose **Save bundle…** to share or reopen a comparison as one `.w11triage` file. It embeds both reports in the displayed order and restores the comparison scope, search, and **Changes only** setting. Windows also remembers the selected row, the chart’s expanded or collapsed state, and the chosen interval. It opens the page containing that row, even when the row order changes. Older bundles or a selection that no longer matches the filter open on the first available row. An interval outside both reports falls back to the chart overview. A search can use up to 4,096 UTF-8 bytes in a bundle. If an older bundle has a longer one, it opens with the search cleared.

Open it from **Open saved diagnostic…**, Recent files, or `w11term --open-triage-comparison PATH`. To create one from two files, run `w11term-cli compare-linux-triage BEFORE AFTER --format bundle --output-file comparison.w11triage`. Both `compare-linux-triage` and `check-linux-triage` also accept a single bundle path. The comparison command uses the saved view unless you override it with `--scope`, `--query`, `--all-rows`, or `--changes-only`. Budget checks use the embedded reports regardless of the saved filter.

To keep the current limits with the reports, choose **Save bundle with limits…** beside the verdict. This includes edits you have applied, even before you save a new settings file. Reopening the bundle validates the limits and repeats the check locally. **Save bundle…** always leaves out the limits, even if you opened a bundle that included them.

Both versions contain complete reports. The optional `budget_settings` field can also identify devices, interfaces, processes and user IDs. The bundle omits the settings file path, computed verdict and analysis conversations.

From the CLI, add `--settings-file` when exporting a bundle. The same option works for a single host selected with `compare-linux-triage-batches --endpoint`.

```powershell
& $ctl compare-linux-triage before.json after.json --format bundle --settings-file limits.json --output-file checked.w11triage
& $ctl check-linux-triage checked.w11triage
```

Supplying a different settings file or limit flags to `check-linux-triage` replaces the complete embedded set for that check. Older bundles still need explicit limits. An invalid embedded policy fails validation even if you supply an override.

Run `compare-linux-triage` with the before and after report paths to compare offline from a script. The default schema-version-1 JSON includes coverage, check and observation changes, signed numeric deltas with units when the inputs support them, and both source outputs for each changed check. Use `--format text` for the same report the viewer exports.

For findings calculated from two kernel readings, `changes[].before.evidence_pairs` and `changes[].after.evidence_pairs` each list the matching rows available on that side. Each pair has `first` and `second` objects with `stdout_line` (one-based) and `text`. The array is omitted when there are no pairs. The existing single-line `evidence` field retains its original meaning. Text exports cite the paired line numbers above the numbered output.

```powershell
$comparison = & $ctl compare-linux-triage '.\before.json' '.\after.json' | ConvertFrom-Json
$comparison.changes
& $ctl compare-linux-triage '.\before.json' '.\after.json' --format text --output-file '.\comparison.txt'
```

With `--output-file`, the command saves a new file and returns its path at `result.path`. Errors return a nonzero exit code and a JSON reply on stderr. The command requires no GUI or SSH connection.

## Check regression budgets

To build a budget in Windows, select a measurement and choose **Set budget for selected measurement** (+). Enter the maximum allowed change in the displayed units and choose **Apply limit**. Equality passes. For example, if peak CPU busy rises from 20% to 32%, a 12 percentage point limit passes and 11.99 fails. The back arrow cancels an edit.

**Use observed change** fills in the smallest passing limit for this pair, using the same hundredths as the check. A change in the opposite direction counts as zero. Use this with two captures you consider acceptable. The editor previews whether this one limit would pass. You can still adjust it or cancel before applying anything. If a reading is missing or the reports cannot be compared, the editor explains why and leaves manual entry available.

Select another measurement to add a limit or return to the same target to change its limit. A summary disk peak covers the busiest device for that metric. Use **Disk devices** to pin a named disk. CPU, interface and process rules follow the indicated CPU number, interface name or UID and command. The button is disabled for unsupported measurements or ambiguous targets.

**Save budget settings…** creates a reusable JSON file for this window or the CLI. Applying changes only updates the current comparison. Save before dismissing results, opening other settings, swapping reports or leaving the comparison. Existing files are never overwritten.

In a Linux triage comparison, choose **Check comparison budgets…** and open a saved settings JSON file. The check covers both reports in their displayed order, including measurements hidden by the current filter or **Changes only**. It works offline with two reports or a saved comparison bundle.

The verdict shows each measured change and its limit in settings order. **Inconclusive** explains which evidence is missing. Use the document icon on a limit to inspect its source readings. For example, a throughput limit for `sda` opens **Disk devices** at that disk’s peak on each side. The two peaks can be in different intervals. **Back to budget results** restores your previous view, filter and selection.

Choose **Review budget verdict with OpenRouter…** to preview the entire check, including limits on other pages and outside the current filter. Each row includes the available before and after measurements, direction, observed change or coverage gap, limit and local result. Numbered aliases replace resource names and IDs. Host details, file paths and raw output stay local. You can edit the evidence and question before sending.

Choose **Inspect budget limit** on a cited result to open its readings. Only unchanged, uniquely numbered rows with local evidence can open. Replacing or dismissing the verdict, swapping reports or leaving the comparison retires those links.

Use the pencil on a verdict row to edit its limit, even if the current filter hides it or the device has disappeared. **Remove limit** rechecks the remaining rules in their original order. Removing the last rule clears the verdict. Edits and removals leave the original settings file intact. Save a new settings file to keep your changes.

Choose **Save budget verdict…** for the JSON report produced by `check-linux-triage`. It includes the original evidence rows, which may contain host-specific names. **Swap reports** clears the verdict because the direction of each change reverses. Run the check again to compare in the new order.

Run `check-linux-triage BEFORE AFTER` to set inclusive limits for a baseline and a new saved report from the same SSH endpoint. Use one or more of the following flags.

- `--max-cpu-busy-increase-pp` measures peak user plus system CPU busy time, in percentage points.
- `--max-load-1m-increase`, `--max-load-5m-increase` and `--max-load-15m-increase` limit the increase in the corresponding load average. For example, `--max-load-5m-increase 0.50` permits an increase of half a task on average. These limits need two recognized `uptime` readings. A fallback snapshot alone leaves the check inconclusive.
- `--max-process-cpu-increase-pp UID:COMMAND=N` limits the increase in peak CPU for a recorded command and numeric UID, in percentage points.
- `--max-logical-cpu-busy-increase-pp CPU=N`, `--max-logical-cpu-io-wait-increase-pp CPU=N`, and `--max-logical-cpu-steal-increase-pp CPU=N` limit changes in the corresponding peak for one numeric logical CPU ID, in percentage points.
- `--max-available-memory-drop-mib` measures a drop in available memory, in MiB.
- `--max-device-busy-increase-pp` measures peak device busy time, in percentage points.
- `--max-io-latency-increase-ms` measures peak average device I/O latency, in milliseconds.
- `--max-disk-queue-increase` limits the increase in peak average queue depth, in requests.
- `--max-disk-read-increase-kib-per-second`, `--max-disk-write-increase-kib-per-second` and `--max-disk-throughput-increase-kib-per-second` limit increases in peak read, write and combined throughput, in KiB/s.
- `--max-disk-read-iops-increase`, `--max-disk-write-iops-increase` and `--max-disk-iops-increase` apply to the corresponding operation rates, in operations per second.
- `--max-interface-receive-increase-kib-per-second INTERFACE=N`, `--max-interface-transmit-increase-kib-per-second INTERFACE=N`, and `--max-interface-traffic-increase-kib-per-second INTERFACE=N` limit increases in peak receive, transmit, and combined traffic for a named interface, in KiB/s.
- `--max-tcp-retransmits-increase-per-second` measures the peak TCP retransmission rate, in events per second.

```powershell
& $ctl check-linux-triage '.\before.json' '.\after.json' --max-cpu-busy-increase-pp 10 --max-available-memory-drop-mib 256 --max-tcp-retransmits-increase-per-second 0.25 --output-file '.\triage-check.json'
```

Limits accept up to two decimal places. The check rounds readings to hundredths before calculating the signed delta. A change in the opposite direction counts as zero against the limit. Each JSON result records the before and after readings and their source lines, the signed delta, the value checked against the limit, and any reason it was inconclusive.

The selected probe must finish successfully on both sides with the same sampling recipe and complete output. A stopped or failed collection, a different endpoint, or an unavailable measurement makes the affected result inconclusive. Disk limits also require both peaks to come from the same device. An unrelated missing or denied probe can coexist with a passing limit. Exit code `2` means at least one qualified limit was exceeded. Otherwise exit code `1` means a limit was inconclusive or an error occurred, and `0` means every limit passed. Use `--output-file` to save the check report to a new file for any outcome.

For any disk limit, use `DEVICE=N` to compare the peaks for one exact `iostat` device name. For example, `--max-device-busy-increase-pp sda=10 --max-io-latency-increase-ms nvme0n1=2.5` checks two separate disks. You can repeat a limit for different devices and include an overall peak limit in the same run. If `iostat` omits the selected device on either side, the result is inconclusive and reports `device_not_observed`. Each named result includes the requested device and its source rows.

For example, check whether a deployment added more than 20 MiB/s of peak throughput or 100 read and write operations per second on `sda`. The two peaks can occur in different intervals. Each uses only rows that report both directions. An increase can reflect a change in workload, so check latency and queue depth alongside these rates.

```powershell
& $ctl check-linux-triage before.json after.json --max-disk-throughput-increase-kib-per-second sda=20480 --max-disk-iops-increase sda=100
```

For example, `--max-logical-cpu-busy-increase-pp 2=10 --max-logical-cpu-io-wait-increase-pp 2=2.5` checks CPU 2 using the same `mpstat` peaks as the **Logical CPUs** view. Repeat a flag to check another CPU. If a complete probe omits a selected CPU on either side, the result is inconclusive with `cpu_not_observed`. Each result includes the numeric `cpu` and the available source rows.

For example, `--max-interface-traffic-increase-kib-per-second eth0=128` checks the peak combined rate on `eth0`. Each combined rate adds receive and transmit from the same `sar -n DEV` interval. Repeat a flag to check another interface. If a complete probe has no row for the selected interface on either side, the result is inconclusive with `interface_not_observed`. Each result includes the interface name and available source rows.

For example, `--max-process-cpu-increase-pp '1000:render worker=25'` checks the busiest observed process named `render worker` under UID 1000 in each capture. Use the exact command name from the **Processes** view. The two peaks may come from different PIDs, and the limit can exceed 100 percentage points for a multicore workload. If a complete `pidstat` probe has no matching process on either side, the result is inconclusive with `process_not_observed`. Each available reading includes its PID and original sample row.

Use `save-linux-triage-budget-settings` to save the same limit flags as JSON for review and reuse. Pass the file with `--settings-file` in place of the inline limit flags. Supply the Before and After report paths on each run. Saving settings without `--output-file` prints the JSON.

```powershell
& $ctl save-linux-triage-budget-settings --max-cpu-busy-increase-pp 10 --max-available-memory-drop-mib 256 --output-file '.\triage-budgets.json'
& $ctl check-linux-triage '.\before.json' '.\after.json' --settings-file '.\triage-budgets.json' --output-file '.\triage-check.json'
```

The settings file uses `schema_version: 1` and an `options.limits` array. Each entry has a `metric` and a decimal `maximum` string in the units of its limit flag. A `process_cpu` entry requires a `process` object with `uid` and `command`. The `logical_cpu_busy`, `logical_cpu_io_wait`, and `logical_cpu_steal` entries require a numeric `cpu` ID. The `interface_receive`, `interface_transmit`, and `interface_traffic` entries require an `interface` string. The disk metrics `device_busy`, `io_latency`, `disk_queue`, `disk_read`, `disk_write`, `disk_throughput`, `disk_read_iops`, `disk_write_iops` and `disk_iops` can include a `device` string. The remaining metrics are `load_1m`, `load_5m`, `load_15m`, `cpu_busy`, `available_memory`, and `tcp_retransmits`. Set each metric once per target. Loading the file preserves the order, limits, JSON results, and exit codes of the equivalent flags.

Review the verified SSH endpoint, fixed sample commands and limits, then pass the reviewed connection generation when collecting. Choose a new Windows file for the report.

```powershell
$plan = (& $ctl --pid 12345 preview-linux-triage --pane $pane --stream-kib 64 | ConvertFrom-Json).result.plan
$plan
& $ctl --pid 12345 linux-triage --pane $pane --connection-generation $plan.connection_generation --stream-kib ($plan.max_bytes_per_stream / 1024) --output-file '.\linux-triage.json'
$report = Get-Content -Raw '.\linux-triage.json' | ConvertFrom-Json
$report.collection.samples | Select-Object id, status, exit_status, fallback_source
```

In a preview, `plan.probes[].fallback_source` identifies a possible kernel data source. In a saved report, `collection.samples[].fallback_source` is present only when all required reads succeeded. The sample retains `status: "missing"`, `exit_status: 127` and the original stderr. Its stdout contains the single snapshot or paired counters. Older reports without these optional fields still open.

Use the same `--stream-kib` value on both commands. A preview makes no change to the pane. Each invocation defaults to 16 KiB. The supported values are `16`, `64` and `256`. The named pipe accepts the optional integer `stream_kib` on `linux-triage` and returns the plan's `max_bytes_per_stream` in bytes. Larger captures require a GUI version that supports this option.

In the app, each new single-host review, including **Repeat and compare**, starts at **256 KiB** so a large process list has room to finish. Choose **16 KiB** or **64 KiB** before running to reduce the allowance for this capture. Each check has separate limits for standard output and standard error. Across all ten checks the maximum is 5 MiB at the default, 320 KiB at 16 KiB, or 1,280 KiB at 64 KiB. Fleet runs use 16 KiB per stream.

When the initial draft needs shorter excerpts, a local hint gives the smallest **Input limit for this analysis** that can fit all captured nonblank rows, including line numbers and escaped text. If even 1024 KiB would be too small, the hint says so. A separate notice lists streams that reached the SSH capture limit. These hints stay outside the editable text and the provider request.

The analysis input limit controls how much captured text fits in the draft. Raising it can include more of the recorded output. If a check reached its capture limit, only a fresh reading can supply missing data.

Long samples have previous and next arrows above each stream. Each page displays up to 150 lines or 16 KiB of captured text. Switching samples starts at the first page. Saving a report, comparing captures and preparing an analysis all use the underlying sample, independent of the page on screen.

The collector uses a sibling SSH channel with a 60-second client deadline and a 50-second remote collection deadline. It runs the ten checklist probes in parallel with Bash and GNU coreutils in a private temporary directory. The report keeps the verified endpoint, commands, timing, output, and individual outcomes such as missing utilities or denied kernel logs. It marks streams that reached their byte limit and keeps the original bytes in base64 when they contain invalid UTF-8. Saved JSON can be larger than the captured bytes. Use a matching or newer build to reopen large reports and comparisons. [Linux Performance Analysis in 60,000 Milliseconds](https://www.brendangregg.com/Articles/Netflix_Linux_Perf_Analysis_60s.pdf)

## Search a Linux performance report

In a live or reopened report, choose **Find in triage report** beside **Triage samples**. Type part of a process name, PID or message. The arrows move through matching lines across all checks and wrap at each end. Each match shows its check, stream and original line number. The sample and page change automatically. The highlighted excerpt uses original output, even when the surrounding sample shows local timestamps.

With the search field focused, use **Enter** for the next matching line and **Shift+Enter** for the previous one. The terminal’s next and previous match shortcuts also work here, including remapped shortcuts. The defaults are **F3** and **Shift+F3**. Press **Esc** to close search and keep the current page.

While searching, narrow **All checks** to one check such as **pidstat** and **All output** to **stdout** or **stderr**. Both filters apply together and remain in place as you edit the query or inspect a result. Closing search resets them.

Choose **Inspect triage match** beside a result to see the numbered line and up to two neighbors on each side. The preview keeps even a late match on a long row in view. Step through that stream with the arrows. **Back to triage search** returns to your query, match number and original page.

Use **Pin triage match** to keep up to 12 displayed excerpts across searches, checks and streams. Expand **Pinned matches** to compare them in the order you picked them or remove a row. **Copy pinned matches** copies the excerpts with their check status, stream and line numbers. Two searches that show the same excerpt on the same line share one pin. Different parts of a long line can be pinned separately. Pins stay local to this search. Closing search clears them.

Select the check and line number in **Pinned matches** to see that excerpt in context. **Back to triage search** restores your query, filters, match and page. You can also open a pin when your current query has no results.

Selecting another sample or paging manually also ends the search. Search stays local and does not filter the report saved to disk or the evidence prepared by **Review report with OpenRouter…**.

Choose **Review triage search excerpt** beside the match count to start a new analysis with only the displayed excerpt, check status, stream and original line number. Adjacent lines stay out of the request. The app doesn’t add your search query as a separate field. A long match stays shortened even if you increase the input limit. You can edit or redact the excerpt and add a question before reviewing and sending.

For a question about several checks, pin each excerpt and choose **Review pinned matches** beside the list. After a reply about this report, choose **Attach pinned matches to follow-up** instead. Only the pinned excerpts and their source labels enter the new draft, even when your current query has no matches. Check or redact the text before sending. Later changes to the pins leave the draft unchanged.

After a reply about this report, use the paperclip in the same place to attach just the highlighted excerpt to your follow-up. The paperclip beside **Triage samples** still attaches a broader sample. The shorter attachment includes the check, status, stream, original line number and displayed text. Changing the search leaves your draft intact. Edit or redact it before reviewing and sending. The conversation can still include evidence shared in previous requests.

To start a new analysis with only the rows in the inspection view, choose **Review visible triage lines**. The editable draft includes the numbered excerpt and its check, stream and status. Changing the input limit cannot expand the excerpt into a full report. Add your question and review the text before sending. After a reply, use the paperclip to add another excerpt.

For a chart reading, the draft or follow-up also identifies the interval and labels the highlighted values. For example, `Interval 3 · CPU busy = us (user) + sy (system) · us=25 · sy=2` explains a row even when its header is outside the excerpt. Moving to a different source line drops that explanation. A shortened row or ambiguous layout keeps the plain excerpt.

For more context, choose **Inspect triage match**. In that view the paperclip attaches just the numbered rows on screen, including up to two lines on each side of the active row from that stream. Long rows keep the same visible excerpts. Moving to another row or going back leaves the staged text unchanged. The original local output may include values redacted from an earlier request. Check the new attachment before sending.

Use `search-linux-triage` to search the captured output of all ten checks on Windows, with the GUI closed and no SSH connection. The search treats the query as literal text, ignores case and uses the original timestamps. Supply one nonblank line of up to 256 UTF-8 bytes. Each matching line appears once, in check order with standard output before standard error.

```powershell
$found = & $ctl search-linux-triage .\linux-triage.json --query 'permission denied' | ConvertFrom-Json
$found.rows | Format-Table id, stream, line, excerpt, at_byte_limit
```

The JSON object contains `version`, `total`, `offset`, `limit` and `rows`. Use `--offset` to skip matching lines and `--limit` to request 1–500 rows at a time. The defaults are 0 and 50. An empty page succeeds. Line numbers start at 1 in each stream. Long lines show an excerpt around the first match. An ellipsis marks omitted text. Check `at_byte_limit` before assuming the whole stream was captured. Excerpts can contain private data.

To narrow a search to one check or stream, use `--check ID` or `--stream stdout|stderr`. Both filters apply before counting and paging. Use `--query=TEXT` when the text begins with two dashes.

```powershell
& $ctl search-linux-triage .\linux-triage.json --check pidstat --stream stdout --query=--config
```

Open a specific match in its own Windows viewer using the same file. This reads the local report without starting a shell or reconnecting to the host.

```powershell
$row = $found.rows | Select-Object -First 1
if ($row) {
    .\w11term.exe --open-triage-report .\linux-triage.json --check $row.id --stream $row.stream --line $row.line
}
```

Use `--check` alone to select an entire check. Adding `--line` highlights a one-based source line with its neighboring rows. The default stream is `stdout`. Use **Back to triage report** to return to the page containing that line. An absent line produces an error. These positions refer to the file as it exists when opened, so use the same unmodified report that you searched.

In the source viewer, use **Previous source line** and **Next source line** to step through the same stream, including from a model citation. **Back to triage report** opens the page containing the selected row. The five-line preview shortens rows longer than 2,048 characters. The report retains all captured text.

To show the match in a running window, pass the same fields to `open-diagnostic`. Use a window ID from `list-windows`.

```powershell
if ($row) {
    & $ctl --pid 12345 open-diagnostic --window 1 --kind triage-report --file .\linux-triage.json --check $row.id --stream $row.stream --line $row.line
}
```

The reply confirms the check, and includes the stream and line when a specific row was requested. An out-of-range line fails before replacing the report. The named pipe accepts `check`, `stream` and `line` on a single `triage-report` artifact.

## Collect Linux triage across SSH panes

In an SSH group, check two to four connected hosts shown by the current roster filter and choose **Roster actions → Collect Linux triage…**. Review the endpoints and host keys in roster order, select an existing parent, and enter a name for the new batch folder. **Run triage** rechecks the reviewed hosts before opening separate SSH channels. You can switch back to a shell while the collection runs. Choose **Open saved batch** when it finishes to see reports and failures in Diagnostics.

Use `preview-linux-triage` on each of two to four authenticated SSH panes to review the endpoint and get its connection generation. Pass each selection as `--target PANE:GENERATION` and choose a new local directory under an existing parent.

```powershell
$first = (& $ctl --pid 12345 preview-linux-triage --pane 3 | ConvertFrom-Json).result.plan
$second = (& $ctl --pid 12345 preview-linux-triage --pane 11 | ConvertFrom-Json).result.plan
& $ctl --pid 12345 linux-triage-many --target "3:$($first.connection_generation)" `
    --target "11:$($second.connection_generation)" --output-directory '.\fleet-triage'
```

Every selection must still match its reviewed generation and represent a distinct SSH endpoint. w11term checks the selections and destination before starting the collectors. Each collector runs the existing read-only probes on a separate SSH channel. The interactive shells and window focus stay available during collection.

The new directory contains `summary.json` and a standard Linux triage report for each successful target, named by selection order as `host-01.json`, `host-02.json`, and so on. A failed target has an error in the summary and leaves a gap in the report numbering. A collected report can include individual probe failures, such as permission denied reading the kernel log.

Keep the summary and its reports together in a local Windows folder. Opening a sibling report from the batch requires a regular file with no symbolic links or junctions in its path. The saved batch summary remains available when a report is missing.

In **Diagnostics → Open saved diagnostic**, choose `summary.json` to see every target in selection order. Choose **Open report** beside a collected host, then **Back** to return to the batch. Keep the report files beside the summary when moving the batch. A missing or mismatched report shows an error while the remaining rows stay available. The batch and reports can be opened after all SSH sessions close.

Choose **Show host metrics** to compare CPU, I/O wait, available memory, disk latency and network readings across hosts in one saved batch. Check the collection times and coverage above each column. Peaks can come from different intervals. A dash means no measurement was available. Select a value to open its source lines in the report. **Back to batch** restores the same readings. Hide and show the metrics again to reload the saved files.

**Copy host metrics** puts a Markdown table on the clipboard. **Review host metrics** opens the same table in an editable Analysis draft. Both use host numbers in capture order and include coverage and partial warnings. Account, host, disk and interface names stay in the local view along with timestamps, errors and raw output. Check the numbers against the grid and add a question before approving a request. The draft has no linked shell.

To compare two runs, open the Before batch and choose **Compare with batch…**, then select the After summary. Hosts match by SSH user, host, and port. The comparison preserves Before order and appends hosts found only in the After batch. Each side shows whether the host was collected, failed, or absent. **Compare reports** opens the existing Linux triage comparison for a host with a report on each side. A missing report or changed host key leaves the fleet comparison available. **Back to batch comparison** returns to the same Before and After batches.

```powershell
& $ctl --pid 12345 open-diagnostic --window 1 --kind triage-batch --file '.\fleet-triage\summary.json'
& $ctl --pid 12345 open-diagnostic --window 1 --kind triage-batch --file '.\before\summary.json' --compare-with '.\after\summary.json'
```

You can also open either batch or the pair in a fresh window without an SSH connection.

```powershell
.\w11term.exe --open-triage-batch '.\before\summary.json' --compare-with '.\after\summary.json'
```

**Recent comparisons** remembers the two summaries in order and shows each parent folder beside its filename. Reopening reads both summaries from disk. Keep the matching host reports beside each summary for drill-down. To reverse the comparison, use **Compare saved diagnostics…** and choose the other summary first. You can also select a batch under **Recent files** as the baseline and compare another batch against it.

Use `open-diagnostic --kind triage-report --file PATH` to open an individual report directly.

The JSON pipe request uses `verb: "linux-triage-many"`, a `targets` array of `{pane, connection_generation}` objects, and an absolute `output_directory`. The result includes the absolute `path` and `summary_path`, an `outcome`, and the same ordered `targets` array written to the summary. Each result row includes the original pane and generation, the verified `endpoint`, and either `status: "collected"` with a relative `report` or `status: "failed"` with an `error`.

Exit code `0` means `complete`, `2` means `partial`, and `1` means `failed` or a request error. A finished batch returns its summary even when every remote collection fails. A preflight or local publishing error leaves no new output directory.

### Summarize a single saved batch

Use `summarize-linux-triage-batch` for the host metrics from one run. The command works offline. It reads the summary and validates the reports beside it without opening w11term or contacting the hosts.

```powershell
$batch = w11term-cli summarize-linux-triage-batch .\morning\summary.json | ConvertFrom-Json
$batch.hosts | Select-Object host, status, checks_complete, @{Name='CPU percent';Expression={$_.readings.cpu_busy.amount}}
w11term-cli summarize-linux-triage-batch .\morning\summary.json --format markdown --output-file .\morning.md
```

The default `--format json` writes `w11term-linux-triage-host-metrics` version 1. Each entry in `hosts` has a one-based `host` number in capture order. The status is `collected` if the report loaded, `failed` if collection failed, or `unavailable` if a collected report is missing, invalid or mismatched. Only loaded reports have numeric `checks_complete` and `checks_total`.

The `readings` keys are `cpu_busy`, `system_io_wait`, `available_memory`, `io_latency`, `interface_traffic` and `tcp_retransmits`. Each value is either `null` for missing data or an object with `amount`, `unit`, `partial`, source `check` and one-based output `line` when available. CPU and I/O wait are absolute percentages. A partial reading comes from an incomplete check. Peaks can come from different intervals.

Markdown uses the same host numbers and coverage as **Copy host metrics**. Both formats omit endpoint, disk and interface names, timestamps, errors and raw output. A valid summary can yield a table with no readings. Exit 0 means the export succeeded, even if some or all hosts failed. Exit 1 means an invalid request, unreadable summary or export failure. `--output-file` creates a new file and prints its path in a JSON receipt. Existing files are never replaced.

### Compare saved batches from a script

`compare-linux-triage-batches` reads saved batches without a running w11term instance. It lists the hosts in Before order, followed by hosts found only in After. By default it prints a version 1 JSON matrix with the Before and After summaries, their outcomes, and `rows` with a `collected`, `failed`, or `absent` status for each side. `has_report_pair` means both summaries declare a collected report. Use `--format text` for a readable list.

```powershell
& $ctl compare-linux-triage-batches '.\before\summary.json' '.\after\summary.json'
& $ctl compare-linux-triage-batches '.\before\summary.json' '.\after\summary.json' `
    --endpoint 'ops@build.example:22' --format bundle --output-file '.\build.w11triage'
```

`--endpoint` verifies the selected host’s two report files and host keys. It enables the same scope, filtering, and JSON or text output as `compare-linux-triage`. Use `--format bundle` with an endpoint to save a reopenable per-host `.w11triage` file. `--output-file` saves to a new file and returns its path in the JSON reply.

Valid summaries produce a matrix and exit `0` even when collection failed. An ambiguous endpoint, a missing or mismatched report for a selected host, or a request error exits `1`.

### Check fleet regression budgets

`check-linux-triage-batches` applies the same limits and settings files as `check-linux-triage` to every endpoint in either saved batch. Supply inline limit flags or a file from `save-linux-triage-budget-settings`. [Linux triage limits and settings](#collect-linux-performance-triage)

In a saved batch comparison in Diagnostics, use **Batch budget actions → Check budgets…** and choose the settings JSON. The comparison shows the fleet verdict and the result for each endpoint. Use **Batch budget actions → Save verdict…** to save the completed check as the same JSON report the CLI writes.

Choose **Compare reports** on a checked host to see all its limits, including the ones that passed. Inspect any measured limit to compare the original readings. The host view uses the limits from the fleet check even if the settings file has changed. If either report has changed, run **Check budgets…** again before opening that host. **Back to batch comparison** restores the original fleet verdict. Changes to limits in a host view apply only to that view.

```powershell
& $ctl check-linux-triage-batches '.\before\summary.json' '.\after\summary.json' `
    --max-cpu-busy-increase-pp 10 --output-file '.\fleet-budget-check.json'
```

The version 1 JSON report contains the aggregate `outcome`, counts by verdict, and host rows in Before order followed by After-only hosts. Each row retains both collection statuses. A verified pair includes the individual limit readings and evidence. An absent host, failed collection, unavailable report, or changed host key makes that row inconclusive.

Exit `2` means at least one verified pair exceeded a limit. Otherwise, exit `1` means at least one row was inconclusive or the request failed. Exit `0` means every host passed. Valid checks produce a report for all three verdicts. Use `--output-file` to save it to a new file and receive its path in the JSON reply.
