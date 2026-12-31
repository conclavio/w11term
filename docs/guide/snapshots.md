# Record and compare SSH Health

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Save an SSH Health snapshot](#save-an-ssh-health-snapshot)
- [Investigate intervals and OOM kills](#investigate-intervals-and-oom-kills)
- [Record history and check budgets](#record-history-and-check-budgets)
- [Correlate journal entries](#correlate-journal-entries)
- [Compare intervals and snapshots](#compare-intervals-and-snapshots)

## Save an SSH Health snapshot

Choose **Save SSH Health snapshot…** in the Health header to export the last sample as JSON. The file holds the SSH endpoint, Windows-local sample time and offset, CPU, memory, pressure, mounts, device activity, network, and the available per-process CPU and memory readings. The snapshot is fixed when the Save dialog opens. It marks stale or partial data and preserves missing values separately from zero. Linux paths and device names that contain invalid UTF-8 also include their original bytes in base64.

Saving a snapshot while the **Storage I/O** sort is active also captures its process read and write rates, exact sample interval and coverage. The saved viewer ranks measured PIDs. In a before-and-after comparison, it groups measured rates by process name and shows deltas when both process groups and their scans have complete coverage. Use `w11term-cli ssh-health-snapshot --pane ID --process-io` to collect the same counters with the sidebar closed. [SSH Health snapshot commands](../control/health.md#collect-an-ssh-health-snapshot)

Use `check-ssh-health` with `--max-process-read-increase-bps` or `--max-process-write-increase-bps` to enforce an allowed rate increase for a named process group using two saved snapshots or a comparison archive. [SSH Health checks](../control/health.md#check-saved-ssh-health-snapshot-budgets)

Open **Process major page faults** in a saved snapshot to rank measured PIDs. In a comparison, the section groups by exact process name and shows the measured coverage on both sides. Use `--max-process-major-fault-increase-per-second 'worker=0.625'` to check a group from the CLI. [SSH Health checks](../control/health.md#check-saved-ssh-health-snapshot-budgets)

Click **Last sampled** in the SSH Health overview to inspect the last two minutes immediately. The charts open at the latest interval. Live sampling pauses while you explore the frozen readings. You can drag across a spike, compare with a saved history, or review the selection with OpenRouter. **Return to SSH Health** resumes sampling. Any separate timed recording stays available.

To see which processes were busy during a spike, expand **CPU** or **Memory** while sampling. In recent history, choose **Jump to peak**, then expand **Processes at interval peaks**. The CPU and RAM tables show the processes sampled at their respective peaks, with local timestamps. These historical rows stay in memory and cannot launch live tools against a recycled PID. Pin a baseline to compare CPU and RSS changes for matching processes. PID reuse creates separate rows. Search across all intervals by name or exact PID, including names seen before a rename. Select a process to chart its CPU and RSS across recent history, step between recorded readings or jump to its highest observed value. In **Inspect interval**, check **Include process rankings in analysis** to preview the readings with labels like *P1* in place of process names and PIDs. The local tables show which process each label means. In a reply, open **Cited evidence** and select a cited process to see its local identity and original readings without moving the chart.

Choose **Save SSH Health history…** beside **Last sampled** to export the last two minutes of chart data as JSON. The `w11term-ssh-health-history` report includes the verified SSH endpoint, a stale flag, and 24 five-second buckets ordered oldest to newest. Each bucket identifies its age relative to the latest interval. Sampled buckets include the last accepted timestamp with its Windows offset and the chart peaks for CPU, RAM, swap, pressure, network, and block I/O. A bucket with no sample has `null` peaks. The report freezes when the Save dialog opens.

## Investigate intervals and OOM kills

In a saved history or recording, expand **Inspect interval** to line up CPU, RAM, network and disk peaks. Hover over a column to compare all the plots or click to select it. Switch interfaces and disks above their plots without losing your baseline. Choose **Show CPU cores** to see which cores are busy even when the host average looks low. Click a heatmap cell to inspect that CPU and interval.

When you choose **Review interval with OpenRouter…**, the draft marks the plotted CPU, disk and interface **On chart**. They keep a place in the excerpt even on a busy host. The review respects **Changes only** and uses aliases for devices. After a reply, select another column and choose **Attach selected interval** or **Attach interval comparison** in the analysis tab. Review the new readings with your follow-up question. Use **Cited evidence** under a reply to jump back to a referenced column by local time. The charts return to the core, pressure resource, interface and disk from the latest reviewed excerpt for that column. Your current baseline and filters stay in place.

If you change the charts after a reply, use the history icon in the analysis heading. Its tooltip shows **Restore interval**, **Restore comparison** or **Restore range**. It brings back the last Health view you shared, including its baseline and filters, even when the reply contains no citations. Your draft stays in place. [Review workflow and privacy](../control/analysis.md#review-terminal-text-with-openrouter)

Rolling and timed Health histories preserve observed kernel OOM increases. In **Inspect interval**, select a bucket marked with OOM kills or use **Jump to last OOM increase**. The saved count and sample window are available offline. From a matching connected SSH pane, use **Kernel journal for this OOM increase** to open that window on the recorded boot.

With **Full range** enabled, select the largest OOM increase between your markers to inspect it. **Back to range** restores the selection. The Markdown export lists each recorded increase with its local time window. Analysis previews use counts and relative offsets, even when **Changes only** hides every plotted metric. An increase can span a sampling gap.

Use `w11term-cli ssh-health-oom-log --pane ID --history history.json --output-file kernel.txt` to save the recorded kernel window from a matching connected pane. [Capture the kernel journal for a saved OOM increase](../control/health.md#capture-the-kernel-journal-for-a-saved-oom-increase)

Choose **Save OOM evidence bundle…** from the incident's kernel journal, or use `pack-ssh-oom-evidence` offline. Open the resulting `.w11oom` file in Diagnostics to see the recorded interval and browse its kernel journal. [Share a recorded OOM incident](../control/health.md#share-a-recorded-oom-incident)

Expand **Kernel journal victims** to see which processes the captured journal reports as killed, how much resident memory they used, and their memory cgroups when available. Open a victim's original journal line from its row. Use `w11term-cli summarize-ssh-oom-evidence incident.w11oom` for the same offline summary. [OOM bundle summary](../control/health.md#share-a-recorded-oom-incident)

Use **Compare saved diagnostics…** to compare two OOM bundles offline. See how often each task and cgroup appears, inspect each capture's separate kill counter and sample window, and jump to the first matching record on either side. The CLI offers the same comparison with `compare-ssh-oom-evidence BEFORE AFTER`. [OOM bundle comparison](../control/health.md#share-a-recorded-oom-incident)

When the kernel records the limiting cgroup's usage and limits, **Kernel journal victims** shows those readings beside the affected task. The Before and After view shows the first matching dump on each side and links to the exact source lines. [Reported cgroup limits](../control/health.md#share-a-recorded-oom-incident)

Use `w11term-cli ssh-health-history --pane ID` to collect the same retained report in a script. Add `--output-file PATH` to save it as a new file. [SSH Health control commands](../control/health.md#save-retained-ssh-health-history)

## Record history and check budgets

Choose **Record SSH Health history** beside **Last sampled**, then pick a duration of 5, 15, 30, 60, or 115 seconds. The recording takes a sample every five seconds from the SSH pane you started on. You can keep typing, switch panes, or close the sidebar. Return to SSH Health to see progress or choose **Save SSH Health recording…** when the recording is ready. **Cancel SSH Health recording** stops collection, and **Dismiss SSH Health recording** clears the result. Losing the original SSH connection ends the recording.

Choose **Inspect SSH Health recording** to view the charts and compare intervals before saving. You can export an interval comparison as Markdown or save the full JSON from the viewer. **Back** returns to live Health and keeps the completed recording available.

From the recording viewer, choose **Compare with saved SSH Health history…** to use an earlier history as Before and the current recording as After. You can export the comparison as Markdown or save a reopenable archive with both inputs. **Back** returns to the same interval in the recording viewer.

Use `w11term-cli ssh-health-record --pane ID --seconds 30 --output-file health.json` to record from a script. [Timed SSH Health recordings](../control/health.md#record-ssh-health-for-a-fixed-duration)

Add `--oom-evidence-file incident.w11oom` to save the latest recorded OOM increase and its kernel journal in the same run. [Timed SSH Health recordings](../control/health.md#record-ssh-health-for-a-fixed-duration)

Use `w11term-cli compare-ssh-health-history before.json after.json --changes-only` to compare peak readings and sample coverage across two saved histories. The offline JSON report includes the Windows time and offset of each peak. Add `--format markdown` for a shareable report. [Compare saved SSH Health histories](../control/health.md#compare-saved-ssh-health-histories)

Expand **Compare OOM kills** to see each capture’s count and sample window. The latest recorded increase can open its kernel journal on a matching SSH pane. The JSON and Markdown reports include both sides’ OOM evidence. [Compare saved SSH Health histories](../control/health.md#compare-saved-ssh-health-histories)

When the captures show different Linux boots, the comparison keeps core, interface, and disk readings on their original sides. Host-wide CPU, RAM, and pressure still show their changes. [Comparison scope](../control/health.md#compare-saved-ssh-health-histories)

Use `w11term-cli check-ssh-health-history before.json after.json --max-cpu-peak-increase-pp 5` to enforce a peak regression budget in a script. Checks can also cover RAM and I/O stalls. [Check saved SSH Health history budgets](../control/health.md#check-saved-ssh-health-history-budgets)

In a history comparison, expand **Memory activity budgets** under **Memory** to check increases in peak swap-in, swap-out, and major page fault rates. The same checks are available from the CLI and reports include coverage for each rate. [Memory activity budgets](../control/health.md#check-saved-memory-activity-budgets)

Expand **OOM kill budget** in a saved SSH Health history or completed recording to check its Linux OOM count against a limit. Save the check as JSON or run it offline with `w11term-cli check-ssh-health-oom history.json --max-kills 0`. [Check OOM kills in a saved SSH Health history](../control/health.md#check-oom-kills-in-a-saved-ssh-health-history)

Add `--disk 259:0 --max-disk-read-wait-increase-ms 2.5` to check one disk's peak read wait. Write wait and average queue depth have separate limits. Both histories need matching SSH endpoint, Linux boot ID, and device identity. [Disk timing budgets](../control/health.md#check-saved-disk-timing-budgets)

In an SSH Health history comparison, select a measurement in **Disk I/O** and expand **Disk timing budgets**. The panel checks the selected device against the displayed Before and After histories. **Save disk timing budget report…** exports the same JSON as the CLI. [Disk timing budgets](../control/health.md#check-saved-disk-timing-budgets)

Reopen a history from **Diagnostics overview → Open saved diagnostic…**, from recent diagnostics, or with `w11term --open-health-history PATH`. The sample heading and interval selector show the date, time, and offset in the viewing machine’s Windows time zone. Expand a resource to inspect its recorded peaks and gaps. If a device was replaced during the recording, its identities appear on separate rows.

## Correlate journal entries

In recent, recorded or saved history, choose **Logs around sample…** under **Inspect interval** when a matching SSH pane is active. After an interval analysis receives a reply, you can also open this menu from the charts beside it. This requires exactly one connected SSH pane in the window matching the recorded host, user and port. With multiple matches, switch to the SSH pane you want. Choose **System journal** for the whole host, or choose **Service journal** or **Docker logs** and select a specific source. The viewer opens a five-minute range centered on the selected sample. System and service journal queries use the recorded Linux boot ID when available. The bounds use Windows local time, and **Time range…** lets you adjust them. **Back to interval** restores your selected sample and baseline. Switching to an unrelated pane or losing the SSH connection restores the interval.

With **Full range** on, choose **Logs between samples…** to narrow the system, kernel, service or Docker logs to the time between the two marked observations. Dragging in either direction works. The query includes both boundary seconds. Clear **Full range** to return to the five-minute window. After checking the logs, choose **Back to interval** and return to the analysis tab. Its citations, selected readings and unsent question still belong to that history.

Both actions highlight the entry closest to the selected sample, even when you drag back from a later baseline. The selected row shows its distance from each observation. These are sample times, so the actual peak may have occurred earlier in the interval.

To switch observations, choose the clock beside **Go to time** and pick **Selected sample** or **Pinned baseline**. **Find nearest log entry…** searches the entire capture for the closest timestamp on either side, favoring the earlier event on a tie. Use **Back in log** to return to your previous position.

To ask about a log entry in the same conversation, pause the log, select a line and choose the paperclip **Attach log line … to Health analysis**. This opens the matching analysis tab with the excerpt ready to edit. If several conversations share this history, switch to the one you want and choose **Attach log line … to follow-up**. You can trim the surrounding lines, redact sensitive text and review the excerpt with your question. **Back to interval** restores the charts. Opening the log or attaching a line sends nothing to the model.

To share timing without the original date, keep the capture open and choose **Redact text… → Use time offsets**. For example, `[-0.35s]` means 350 ms before the selected sample’s last observation. The precise peak time is unknown. The preview keeps line numbers and previous edits. Check the messages for embedded dates and timestamps without a time zone, which stay visible. **Undo redaction** restores the prior preview.

Expand **Cited evidence** under the reply to inspect the original lines on your machine. For example, `[log:1:4]` opens line 4 in the first shared log while that capture is still open. **Back to interval** switches the links back to chart samples. Reopening a journal starts a new capture, even for the same time window.

The interval's **Service journal** picker looks for services in the newest 2,048 journal entries in that range. It can find units that have since been removed. Choose **Current services** to browse the host's installed and loaded units for the same journal range.

Choose **Compare saved diagnostics…** and select two histories to see their peak changes and sample coverage in one view. Choose a resource group or filter by name, then select a measurement to see both histories on a shared scale. **Changes only** shows peaks or coverage that changed. The comparison remembers the order you choose in recent diagnostics.

When the active SSH pane matches one of the captures, choose **Journal around Before peak** or **Journal around After peak** beneath its selected measurement. Choose **System journal** or **Kernel journal** to open a five-minute range around that peak, scoped to the recorded Linux boot when its ID is available. **Back to history comparison** restores the selected measurement and any disk timing budget inputs.

When each peak has a matching connected SSH pane in this window, **Compare peak journals** reads the two windows into the SSH log comparison. Choose **Kernel journal** to compare kernel records or **Service journal** with an exact systemd unit to compare that service on both sides. The comparison can use background panes or two different hosts. If several panes match one capture, focus the pane you want to use. Inspect individual entries, export the message changes, or save a reopenable comparison. The log comparison uses the displayed Before and After order.

Choose **Find services in peak windows** to fill the service field from names seen in either journal. The suggestions identify which side recorded each unit. Type part of a name to narrow the list, or enter a full unit directly.

Select a severity such as **Warnings and above** to apply the same cutoff to both journal queries before capture. This works for system, kernel, and service journals. The comparison records the cutoff in both snapshots and restores the selector when you return to the Health comparison.

Choose **Save reopenable SSH Health history comparison…** to keep both recordings and their displayed Before and After order in one JSON file. Reopen it from **Open saved diagnostic…**, recent diagnostics, or with `w11term --open-health-history-comparison PATH`. The archive still opens after the original files move.

Choose **Export history comparison as Markdown…** to share the peak values, sample counts, and changes with the currently displayed Before and After order. The report covers every resource group and follows **Changes only**. It includes the source filenames and the Windows-local date, time, and offset of each peak.

## Compare intervals and snapshots

Expand **Inspect interval** and choose one of the five-second buckets to see its CPU, RAM, swap, pressure, network, and disk readings together. Each value is that metric’s peak within the bucket. The chooser starts on the latest interval and keeps gaps selectable, so a missing sample stays distinct from an idle interval.

Use **Jump to peak** beside the interval selector to find the highest recorded reading for a metric. The menu includes the busiest logical CPU and the leading interface or disk for each device metric. A device peak also selects that exact interface or drive on the timeline. Equal peaks open the most recent matching interval.

Expand **Pressure stalls** in the timeline to compare CPU, memory or I/O delays with demand. A jump to a pressure peak opens the matching plot. **Some** means at least one task was stalled. **Full** means all non-idle tasks were stalled. Each column shows the highest recorded 10-second average in that interval. With **Full range** enabled, the open pressure plot also contributes to the range table, Markdown export and editable analysis preview.

Drag across any chart to compare a range. Start at the baseline and release at the reading you want to inspect. The gold strip previews the span on every chart. Releasing selects **Full range** when the span contains at least two sampled intervals. You can drag in either direction.

Choose **Use interval as baseline** on a sampled bucket, then choose another bucket to see both readings and the change from the baseline. Percentages use percentage points for the change. Missing readings and replacement devices have no numeric delta. Use **Clear interval baseline** to return to a single interval.

Check **Full range** to catch spikes between those two readings. A gold line marks the included columns. The table shows each plotted metric’s median and highest interval peak, the offset of that peak and the number of readings. Hover over an offset for the local timestamp. Choose a value in **Peak** to inspect that interval on its own. **Back to range** restores the original comparison, including the plotted sources and filters. The Markdown export includes this table. **Review full range with OpenRouter…** and **Attach full range** include the plotted series in chronological order in your editable preview. The model can cite an intermediate column and you can open it under **Cited evidence**.

Check **Changes only** to hide unchanged measurements, including unchanged directions on a network interface or disk. A reading that appears or disappears stays visible. The filter stays on while you switch intervals and clears when you remove the baseline.

Choose **Export interval comparison as Markdown…** beside **Changes only** to save the displayed comparison for sharing. The report freezes both intervals and the filter when the Save dialog opens. It includes the SSH endpoint, history filename, and Windows-local sample times.

For a script, run `w11term-cli ssh-health-snapshot --pane ID --output-file PATH` to collect a fresh snapshot over an existing SSH connection. [SSH Health snapshot commands](../control/health.md#collect-an-ssh-health-snapshot)

Reopen the JSON from **Diagnostics overview → Open saved diagnostic…** or find it through **Find saved diagnostic…**. The read-only view displays sample times in the time zone of the Windows machine viewing the file, with the offset in effect at each sample. To launch directly into a snapshot without opening a terminal session, run `w11term --open-health-snapshot PATH`.

Choose **Compare saved diagnostics…** to open two snapshots together, or run `w11term --open-health-snapshot BEFORE --compare-with AFTER`. The viewer shows both readings and calculates changes where both values are available. It groups processes by command name and shows network errors and drops per sample. Reopen a comparison from recent diagnostics. Use **Export comparison as Markdown…** in the header to save the full comparison, including collapsed sections and the two source filenames, for sharing.

Select **Changes only** to focus on differences in readings or sample coverage. An entry reported by just one snapshot stays visible, even when its utilization or size was unavailable. The Markdown export includes all readings regardless of the filter.

To ask about one part of a saved snapshot or comparison, expand it and choose the review icon at the top of the section. For example, **Review Memory section** prepares an editable draft with the section summary and visible readings. It respects **Changes only**, preserves the Before and After order, and flags stale samples and different SSH endpoints. The draft leaves out the SSH connection address and local filenames. Check the preview for identifying details such as mount paths and process names before approving a request. Opening the draft does not send data or link a terminal.

Once you receive an answer, expand another section in the same open snapshot or comparison and choose the paperclip, for example **Attach CPU section to follow-up**. It keeps your question and adds an editable copy of the visible readings. **Relate readings** suggests a question. Review the updated request before sending. Use **Remove Health section** to discard the attachment. The paperclip is available only while that document and its conversation are open together. Reopening a file starts a separate review.

In the live **SSH Health** header, choose **Compare with saved SSH Health snapshot…** to use a saved file as Before and the current reading as After. The After reading is fixed when the file picker opens. Use **Back** to resume the live view for the selected pane.

Use **Save reopenable SSH Health comparison…** to keep both frozen inputs in one JSON file. Reopen it through **Diagnostics overview → Open saved diagnostic…**, recent diagnostics, or `w11term --open-health-comparison PATH`. The file embeds both readings and their source names, so it travels independently of the original snapshot files.

Use `w11term-cli compare-ssh-health BEFORE AFTER` to compare snapshots offline in a script. It writes Markdown by default, with `--changes-only` available to focus on differences. Use `check-ssh-health` to enforce budgets for CPU, memory, and I/O pressure regressions. [SSH Health comparison commands](../control/diagnostics.md#open-ssh-diagnostics)
