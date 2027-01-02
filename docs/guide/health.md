# Monitor a Linux host

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Read SSH Health](#read-ssh-health)
- [Pause on a spike](#pause-on-a-spike)
- [Resize SSH Health](#resize-ssh-health)
- [Check recent CPU usage](#check-recent-cpu-usage)
- [Check memory and swap](#check-memory-and-swap)
- [Inspect Linux pressure stalls](#inspect-linux-pressure-stalls)
- [Inspect Linux network traffic](#inspect-linux-network-traffic)
- [Inspect Linux disk activity](#inspect-linux-disk-activity)

## Read SSH Health

In **Settings → Keyboard**, assign a shortcut to **SSH Health** to open the live dashboard from a connected SSH terminal. The shortcut starts unassigned and skips game sessions. The tab menu and command palette show your chosen keys and remain available for browsing saved snapshots offline.

Choose **Pause SSH Health sampling** beside the sample time to hold the current graphs and process list still. You can search, sort, expand a tree or pin a memory baseline. **Refresh** collects one reading and leaves the panel paused. Choose **Resume SSH Health sampling** to take a fresh reading and restart polling. If you just enabled storage I/O, collect two readings within 30 seconds to see rates.

A manual pause follows shells sharing this SSH connection. Changing to another connection normally restores automatic sampling. A [process match or a paused page opened for review](processes.md#find-linux-processes) stays paused on its original connection when you switch tabs and return with **Processes** selected. Closing Health clears the pause. Separate recordings, process watches and log streams keep their own controls.

When you focus another pane that shares the same verified SSH connection, the live graphs keep their history and polling continues. This includes splits that reuse the connection. A [process opened from a list or ranking](processes.md) keeps its loaded details and charts. A separate login starts with fresh history and default filters, even on the same host.

After a pane reconnects, choose **Last disconnect** on the Health overview. Open the system or kernel journal around either the disconnect or the recovery. Each choice reads a five-minute window on the current connection and highlights the closest timestamped entry. **Back** returns to Health. The menu appears only for the pane that lost its session, even when a sibling shares its new connection.

These are the times Windows observed the events, shown in your local time zone. The journal uses the host clock, so check for clock differences and adjust the range if needed. The search includes retained boots in case the host restarted. Manual disconnects also count. Nothing reads the journal until you choose an entry.

If you open a CPU profile for a process or a packet capture for an interface or socket from Health, you can switch panes while you review it. Choose **Return to source pane** to resume on the original shell. Use **Back** to leave the review, then **Back** from the draft to restore the Health view you came from. A new login to the same host cannot take over the draft.

You can switch to PowerShell or check another server and come back. While the sidebar is open, Health remembers graphs and list filters for the three most recently visited inactive connections. Only the selected connection is polled. Missed intervals show as gaps. Closing Health clears this history, and disconnecting the last shell on a connection discards its readings.

**Processes**, **Services** and **Containers** each remember their own search and page on that connection. Processes also keeps its sort order and tree setting. Services keeps its status filter and sort order. Switching panes with Services or Containers open fetches fresh rows. If the results shrink, the list moves to the last available page.

Open **SSH Health** on a connected Linux pane. Use the tabs above the readings to switch between Overview, [Processes](processes.md), [Services](services.md) and [Containers](docker.md). CPU and Memory align their histories on a common time axis. Dots mark missing intervals. Expand CPU to see up to 16 logical CPUs per page. The ranked tables show PID, name and either CPU percentage or resident memory (RSS). Select a row under **Top CPU processes** or **Top memory processes** to inspect that process. **Back to Health** returns to your expanded charts.

In **Services**, combine search with **Running** to exclude stopped units and completed one-shot services. **Active** includes running and exited active units. **Recent starts** sorts by the most recent main process start in the current boot, including restarts. It falls back to the time the unit became active. Units without timestamps sort last by name.

In process details or a service’s **Main PID**, choose **Open shell in working directory** beside the folder icon for a right-hand split. Use the arrow beside it to choose **New tab**, **Split right of source pane** or **Split below source pane**. The inspector stays open. All three choices use your SSH account on the same connection. The original shell keeps its directory and input.

The shell starts in the directory shown in the snapshot. The process may move or exit after sampling. Refresh its details if you need the latest path. These actions require a usable absolute path and a direct SSH shell, and the server must allow SSH exec.

If a graph shows a spike, open **SSH Health options** and choose **Review Linux performance triage…** on the live Overview. Check the endpoint and [sampling commands](../control/triage.md) before choosing **Run triage**. Leaving the preview without running keeps your previous report.

Use the toolbar **Back** arrow to step out of a detail or search, then return to the expanded graphs. Health pauses sampling during triage and marks missed intervals as gaps. You can switch panes during review or collection and read the resulting report from another pane. Keep triage open and choose **Return to source pane** in the review or report, then **Back** to restore Health. **Back** on another pane opens Diagnostics. Reconnecting ends the return path.

To investigate a CPU spike, choose **Inspect PID** for a process in the live report. After checking the process details, use **Back** to revisit the report and **Back** again to restore the expanded Health graphs and earlier peaks.

If you select a process in the report to prepare a CPU profile, you can switch panes while reviewing it. Choose **Return to source pane** in the CPU profile, then use **Back** to step through the report to the same Health graphs.

In a live report, choose **Network** under **Findings by resource**. Beside **Peak interface traffic**, choose **Review packet capture on eth0** (the name follows the measured device). w11term checks the interface list on the original SSH connection. If that name is missing, refresh the list or explicitly choose a different interface. A saved report only shows the evidence.

If the host lacks `sar`, look for **/proc/net/dev fallback**. The shortcut uses the non-loopback interface with the largest increase in received and transmitted bytes across two readings. Choose **Show evidence** to see both rows for that interface, even if its position changed. Idle, incomplete or invalid readings leave the shortcut hidden.

Triage also shows the before and after lines for the busiest CPU and overall CPU counters, the busiest disk, memory counters and TCP statistics when it uses paired kernel readings. Line numbers refer to the original check output. You can select and copy each reading separately.

If `tcpdump` is missing, you can copy the suggested install command. After installing it on the host, refresh the interface list to continue.

Review the filter, duration and size limit before choosing **Capture and save…**. Opening the draft does not start recording. Use **Back** to return to the report and again to return to Health.

## Pause on a spike

On the live **Overview**, open **SSH Health options → Pause on health spike…**. Choose a metric and a threshold, then **Watch**. For example, set **Any CPU core** to **≥ 95%** to catch a busy worker even when the host average is low. With **First match**, the first new reading that meets the limit freezes the graphs and identifies the busiest core. Expand **CPU** or **Memory** before arming the watch if you also want process rankings.

**After spike** defaults to **Freeze immediately**. Choose **15 seconds**, **30 seconds** or **60 seconds** to see what followed a hit. The alert still fires once at the trigger. The graphs, process list, journal time and CLI snapshot stay on that reading while Health samples later five-second intervals on the same connection.

Use **Finish now** to stop early. Once a later interval is available and collection has stopped, choose **Compare intervals**. The history viewer opens with the trigger interval as the baseline and the last measured interval selected. Missing readings stay gaps. The comparison uses interval peaks, so a lower value at the end can still hide activity in between. **Include process CPU, memory and I/O** adds process data to the follow-up intervals.

To keep collecting while working in another tab, enable **Keep watching across tabs** before arming. Otherwise switching connections ends the capture. Leaving Overview also ends it. Health requires a boot ID and stops if the boot changes or uptime goes backward. A failed probe can leave a partial capture. Reconnecting never attaches the watch to the new login.

To ignore short spikes, change **First match** to **2**, **3**, **6** or **12 in a row**. Health normally checks every five seconds. The active and background rows show progress, such as **2/3 in a row**. A nonmatching or missing reading, failed probe, reboot, repeated uptime or gap of ten seconds or more resets progress. For **Any CPU core**, different cores can meet the limit in successive readings. The last match freezes the graphs and triggers one alert. **New OOM kill** always fires on the first increase. The [CLI](../control/health.md#wait-for-an-ssh-health-threshold) has the same option.

You can also watch total CPU, RAM, swap or root filesystem usage. The limits use the same whole percentages as the display. **New OOM kill** checks for an increase in the Linux counter on the same boot. Missing measurements and old peaks in history cannot trigger a watch. It uses regular Health samples, including manual refreshes, and can miss a spike between samples.

Choose **RAM available** to keep a reserve in bytes. For example, enter `1 GiB` in **At most** and choose **3 in a row** to pause when three consecutive samples have 1 GiB or less available. The watch uses the Memory panel’s estimate of available RAM, including reclaimable memory. On hosts without `MemAvailable` it uses free memory plus buffers and cache, capped at total RAM. Use a whole number of bytes or a binary unit such as `512 MiB`. Zero is valid.

A hit expands **Memory**. Select **Include process CPU, memory and I/O** before arming to see which processes were using the most memory at the time. **Watch for next health spike** waits until available RAM rises above the limit before counting another incident.

Choose **Swap in**, **Swap out** or **Major page faults** to catch memory activity even while RAM usage looks steady. Enter a positive rate with up to three decimal places. Swap is measured in pages per second and major faults in faults per second. For example, `0.2` matches one page swapped in over a five-second interval. Major faults can also come from reading file-backed pages.

The first sample sets a baseline. Each later interval at or above the limit counts toward the alert. A missing or reset counter, reboot, repeated uptime or gap of ten seconds or more breaks the run. A hit opens **Memory**. After rearming, Health takes another baseline and waits for a rate below the limit before counting new matches.

To catch sustained storage activity, choose **Disk I/O busy**. Choose a device by its kernel name and major and minor numbers, or leave **Any device** selected. With **≥ 75%** and **2 in a row**, Health takes a fresh baseline and waits for two intervals with at least 75% busy time. In **Any device** mode, different disks can qualify in successive intervals. Health freezes the graphs and opens the last interval’s busiest matching disk under **Disk I/O**.

To spot a slow disk even when it is mostly idle, choose **Disk read wait** or **Disk write wait**. Select a device and enter a limit in milliseconds. For example, `12.5` and **2 in a row** pause Health when the average wait per completed request reaches 12.5 ms for two successive intervals. Only requests in the chosen direction count. An interval with no completions breaks the streak. After rearming, the watch needs a measured average below the limit before it can fire again.

The watch needs a Linux boot ID and a nonzero disk sequence number. Hosts without these can still show disk activity. If a selected device is replaced or the host reboots, choose it again. **Watch for next health spike** takes a fresh baseline and waits for activity to fall below the threshold before counting the next spike.

To catch intermittent packet loss, choose **New packet errors or drops**, select an interface by name and Linux index, then choose **Watch**. The first sample sets a baseline. The next increase in receive or transmit errors or drops freezes Health and opens the interface’s history under **Network**. A missing reading, a counter reset or a gap of ten seconds or more requires two comparable readings. The watch stays tied to the same boot, name and index. If the device is replaced, select it again.

To catch sustained traffic, choose **Network receive rate** or **Network transmit rate** from the host’s perspective. Select an interface and set **At least** to a positive byte rate. For example, choose transmit, enter `10 MiB/s`, and select **3 in a row** to catch a sustained upload. The first sample establishes a baseline. Each interval averages bytes transferred over elapsed time. A gap or counter reset breaks the streak. The watch works even when the host omits packet error counters.

When the limit is reached, Health opens that interface’s history. You can start a packet capture from there. Rearming takes a new baseline and waits for a measured rate below the limit before counting another spike.

Choose **Capture packets on …** beside the frozen reading to review a new capture on that interface when supported. Captures start only after approval, so they can help investigate a recurrence. **Watch for next health spike** takes a new baseline to exclude activity during the pause.

Choose **Root inodes used** to catch a filesystem filling up with small files while plenty of disk space remains. It watches the visible mount at `/`. Choose **≥ 95%** for an early warning or **≥ 100%** to pause only when no inodes remain free. The watch shows **No reading** when the server omits a usable inode count. **Root disk used** continues to check space in bytes.

For a separate volume, select **Mount disk used** or **Mount inodes used**. Choose the mount point and its Linux ID from the list. Only mounts with a reading for the selected metric appear. The watch follows that mount across samples, including while watching across tabs. A missing or replaced mount cannot trigger the watch or clear an existing alert. If you remount a volume, select it again to watch the new mount.

To keep a specific reserve, choose **Mount space available** or **Mount inodes free**. Select the filesystem and enter the **At most** limit. The editor shows the current reading and starts with `5 GiB` or `1000` inodes. Enter whole bytes or a whole number of binary units such as `1536 MiB`. Available space excludes reserved blocks. A value of `0` watches for exhaustion. A reading at or below your limit counts as a match.

To catch resource contention, select a **PSI** metric. The watch checks the same 10-second average as [Pressure stalls](#inspect-linux-pressure-stalls). **Some** means at least one task stalled. **Full** means all non-idle tasks stalled. For example, **PSI · I/O full** at **≥ 0.5%** ignores a reading of 0.49% even if the I/O **some** value is much higher. **No reading** means the last sample lacked that series. The watch keeps waiting.

Keep the overview open. By default, changing SSH connections cancels a pending watch. Shells sharing the same connection keep it. A hit runs once and sends an [Attention alert](alerts.md). Inspect **Last sampled** for the preceding two minutes, or choose **Resume SSH Health sampling** to collect new readings.

To catch the next incident with the same settings, choose **Watch for next health spike** beside the frozen reading. Sampling resumes and **Waiting for recovery** stays visible until usage drops below the limit or free capacity rises above it. Missing data cannot clear an incident. A fresh run of matching readings then fires one new alert. For **Any CPU core**, all reported cores must have readings below the limit. CPU and OOM watches first take a new baseline so activity during the pause is excluded. **Resume SSH Health sampling** clears the watch.

Select **Keep watching across tabs** before starting to monitor a host while working in PowerShell or a different SSH session. Each background watch shows the verified SSH address, pane and threshold. Select its row to return to the live graphs with the watch still armed. The adjacent **×** cancels just that watch. If the original pane closes, a surviving split on the same SSH connection can take over.

Up to three inactive connections can be watched. By default the background probe skips process rankings. A hit freezes that host's graphs without changing focus. Choose its alert to return.

Select **Include process CPU, memory and I/O** to collect process details on every watch sample, even with charts collapsed or another tab active. This adds work on the host and includes process names and IDs in saved snapshots. The alert itself only describes the metric. With no comparable previous reading, resident memory is still useful but CPU and I/O rates are unavailable.

For a frozen storage alert, choose **Scan current inode use** or **Scan current disk use** beside the log menu. The tooltip names the mount point. The scan ranks directories on the filesystem that triggered the alert. It checks the mount identity and uses the same time and output limits as the **Disk** view. The directory counts reflect the time of the scan. Files may have changed since the alert. Use **Back** to return to the frozen reading.

When a frozen sample has a process list, choose **Processes at health spike** beside the log menu. Memory and OOM spikes sort by resident memory. Disk space, inode and I/O pressure alerts sort by storage activity when available. Other spikes use CPU usage. The list shows processes present at sampling time. A task that was killed or already exited may be absent. **Back** returns to the frozen graphs without another SSH request.

Leave the table open to keep its filter, sort order and page when you switch to PowerShell or another host and back. Health keeps these results with the original SSH connection. A second login to the same address has its own measurements.

Closing Health or leaving **Overview** cancels pending watches. Canceling or pausing one host stops its own watch. A watch can follow a surviving shell on the same authenticated connection in this window. It never follows a reconnect, even to the same host.

After a hit, you can switch to PowerShell or another host. Leave **Overview** selected and choose the alert to return to the frozen reading on the original connection. Health keeps up to three inactive connections. Closing Health, disconnecting, resuming or refreshing releases the captured result. The alert remains in the inbox.

Select the **Paused** spike reading to open logs around the observation. Choose the system journal, kernel journal, a service journal or Docker logs. The viewer opens the five-minute window centered on the time Windows received that sample and selects the nearest timestamped entry. Journal requests use the recorded Linux boot when available. A host clock difference can shift the results. **Back** returns to the frozen graphs.

## Resize SSH Health

Open **SSH Health** from the tab menu. Drag the divider along the sidebar’s left edge, or use **SSH Health options** in its header to narrow, widen, or reset it with the keyboard. w11term remembers the width between launches and fits it to smaller windows so the terminal stays visible.

**Last sampled** shows the date, time, and offset in the Windows time zone. The date and offset also appear when a sample goes stale.

## Check recent CPU usage

Open **SSH Health** and expand **CPU** to see recent utilization for the whole host and each logical core. The newest reading is on the right. Each five-second slot keeps its highest measured utilization, with dots for missing samples. Hover over a chart to read its values and peak. History covers two minutes and follows the verified SSH connection.

Select a live chart in **CPU**, **Memory** or **Pressure stalls** to inspect its peak. With the keyboard, tab to the chart and press **Enter**. History pauses at the latest five-second interval with that value and selects the matching core or pressure resource. Open **Processes at interval peaks** to check which tasks ranked highest during the same interval when rankings were collected. **Return to SSH Health** restores the expanded charts.

Choose **Review CPU checks in SSH scratchpad** beside the chart caption for load averages and a fresh two-second sample across logical CPUs. [Review both commands](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad) before collecting. Back returns to the same charts.

## Check memory and swap

Expand **Memory** to see RAM used and swap used over the same window. RAM used is total RAM minus Linux's estimate of available memory. Each chart uses the capacity reported with that sample. Swap history appears when the host reports configured swap during the window.

Choose **Review memory checks in SSH scratchpad** beside the chart caption to check current memory and swap use and measure changes in paging and major faults over two seconds.

**Swap in**, **Swap out**, and **Major page faults** show activity per second from comparable samples on the same Linux boot. Their charts keep peaks in the two-minute history, including brief bursts that have already settled. Saved histories retain the same rates for interval inspection and Before and After comparisons. [Linux virtual memory counters](https://man7.org/linux/man-pages/man5/proc_vmstat.5.html)

Collapsed **Memory** flags [Linux OOM kills](https://github.com/torvalds/linux/blob/master/mm/oom_kill.c) observed in the rolling history. The first sample establishes a baseline. The warning clears as incidents leave history or the host reboots.

Expand **Memory** for the total since boot and the change since the previous comparable sample. **Kernel journal for last OOM increase** opens the recorded boot and time window on the same SSH connection. If several refreshes detect increases in one five-second history interval, the journal and evidence bundle cover them together. A quiet refresh keeps the link available.

## Inspect Linux pressure stalls

Open **Pressure stalls** in SSH Health to see how often workloads waited on CPU, memory, or I/O. The table shows the kernel’s 10-second, 1-minute, and 5-minute averages. **Some** measures time when at least one task stalled. **Full** measures time when all non-idle tasks stalled and is shown for memory and I/O. A dash marks a reading the host did not report. These metrics share the existing Health refresh. [Linux pressure stall information](https://docs.kernel.org/accounting/psi.html)

The charts beneath the table show two minutes of 10-second averages on a shared scale. Each position shows the highest reading in its five-second interval. Dots mark missing readings and underscores mark measured zero pressure. Recent peaks stay visible when a later sample omits pressure readings.

Choose **Review pressure checks in SSH scratchpad** beside the legend to compare the averages with [stall time over a fresh two-second interval](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad). The review includes only resources with complete readings. Back restores the pressure charts.

## Inspect Linux network traffic

Open **Network** to see average receive and transmit rates and the number of interface errors and drops since the previous Health sample. The collapsed header shows how many interfaces reported an increase in errors or drops. New interfaces and reset counters need two comparable readings. The probe reports up to 512 interfaces and flags a partial sample. Linux includes receive packets missed by the device in the receive drop counter. [Linux interface statistics](https://docs.kernel.org/6.14/networking/statistics.html)

Choose **Show history** beside an interface to compare its last two minutes of receive and transmit rates on a shared scale. Each position shows the highest rate measured in a five-second interval. Dots mark missing readings and underscores mark measured zero traffic. If Linux replaces an interface with one of the same name and a different index, the new interface starts with fresh history.

Select an RX, TX, error or drop chart to open recent history at that counter’s highest reading for the expanded interface. History pauses at the most recent tied peak and selects the same interface index. Choose **Return to SSH Health** to go back to the expanded row.

With an interface history expanded, choose **Review interface checks in SSH scratchpad** to inspect the Linux link settings and take two readings of the byte, packet, error and drop counters. [Review the commands](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad) before running them. This uses the current SSH login and reads counters without capturing any packets.

An error or drop can still be visible here after the current reading returns to zero. The charts show the largest increase between consecutive samples in each interval, separately for RX errors, RX drops, TX errors and TX drops. The peaks may have happened at different times. Quiet interfaces show a short summary and the number of intervals measured.

When a recent error or drop is still in history, expand **Network** and select **Peak at** to inspect the largest increase across all interfaces. The shortcut shows the Windows local time, interface and count. It pauses live sampling and selects the original interface and interval, even if Linux has since reused the name. **Return to SSH Health** resumes sampling.

In recent or saved history, use **Jump to peak** to find the highest RX or TX error or drop count. The menu only lists counters with increases. Ties open the most recent interval. You can compare the spike with CPU, memory and traffic, pin a baseline or drag across a range. Older files without packet counters still show throughput.

Choose **Capture packets on** beside an interface to open a fresh capture draft. This shortcut requires a literal device name and a known Linux interface index. **Review packet capture** shows the index and checks it on the original SSH connection. **Capture and save…** checks again before starting. If a device disappears or its name now belongs to a different index, return to **SSH Health → Network** and select the current device.

Editing the filter, duration or size limits keeps the same device selected. Changing the interface or loading saved settings starts a fresh selection. Saved settings omit the host-specific index so you can reuse them elsewhere.

Run `w11term-cli check-packet-captures` or `check-packet-excerpts` to enforce CI limits on packet counts and original bytes across saved captures. [Packet comparison limits](../control/packets.md#check-packet-comparison-limits)

## Inspect Linux disk activity

Expand **Disk I/O** in SSH Health to see per-device read and write rates, time spent busy during the sample interval, and requests currently in flight. The list puts the busiest devices first. Device and partition rows can show activity from the same storage stack. A new or reset device needs two comparable readings for rates. The regular **Disk** section shows mount capacity and directory sizes. [Linux block I/O statistics](https://docs.kernel.org/admin-guide/iostats.html)

The **Disk** section flags partial or unavailable mount inventories and filesystem capacity readings. Valid capacity rows and the rest of the Health sample stay visible when a filesystem probe fails, times out, or reaches its output limit.

In **Disk** or a device’s **Disk I/O** mount list, filter by path, filesystem type or device number. For example, `xfs 259:0` finds XFS mounts on that device. All words must match, in any order and regardless of case. Filtering and sorting use the existing sample. Clearing the filter brings back the other mounts in the same list.

Use **Disk used** or **Inodes used** for the highest percentages first. **Least free space** and **Fewest free inodes** put the lowest available counts first, which can bring smaller volumes to the top. Unmeasured entries come last. **Path** restores the original order. Each device list and the main list keep separate choices while you inspect directories or switch between shells on the same connection.

If a new file fails with `No space left on device` while bytes are still free, check **Disk** for exhausted inodes. A filesystem needs an inode for each new file or directory. The summary shows inode use on `/`, and each measured mount shows the free and total counts. w11term rounds usage down so 100% means zero free. Filesystems without a usable count still show their byte readings. Saved snapshots and comparisons include these counts when available.

Choose a mount in **Disk** or **Disk I/O** to scan its largest directories. Switching between shells on the same SSH connection keeps the selected device, directory and scan. A running scan continues on its original channel while that shell stays connected. A stopped scan stays stopped. Choose **Rescan** for fresh results.

**Space** ranks immediate subdirectories by allocated bytes. If a filesystem has space left but cannot create files, choose **Inodes** to find directories with many entries. Each row counts the inodes in that whole subtree. The total includes the current directory and files directly inside it. A scan counts hard links to the same file once and counts a symbolic link without following it. Scanning a child separately can count a hard-linked file that the parent scan attributed to a sibling.

From a finished **Overview → Disk** directory scan, choose the bell (**Watch this filesystem**). Even in a subdirectory, the alert watches the entire mount. **Space** starts with an available-space limit and **Inodes** with a free-inode limit. Adjust the value and choose **Watch**, or use **Back** to return to the same listing without another scan. The bell appears during live sampling when the selected measurement is available and no other watch is set.

The inode scan needs `du --inodes` on Linux. It stays on the same filesystem and uses the same time and output limits as **Space**. Partial results may omit directories or undercount their contents. Opening a child, going up or rescanning keeps the selected measurement. Switch back to **Space** at any time, including after a scan stops or fails.

Directory scans stop after three seconds. If the scan times out, w11term keeps any complete rows it received. Choose **Retry for up to 20 seconds** to give that directory a longer scan. The same mount check, 1,025-row limit and 512 KiB output limit still apply. You can stop the scan at any time. **Rescan** and navigating to another directory use the three-second limit again.

**Back** or **Up** scans the parent directory. At the root, **Back** returns to the frozen alert or the mount list, depending on where you started. From a mount scan, **Mounts** goes straight to that list from any depth. A separate SSH login starts without your directory scan.

**Read wait** and **Write wait** show how long completed requests spent in the Linux block layer on average. A dash means the interval had no completed requests in that direction or Linux did not provide a comparable timing. **Avg queue** estimates the average number of requests in flight over the sample interval. Saved SSH Health snapshots and their comparisons carry all three measurements. [Snapshot fields](../control/health.md#collect-an-ssh-health-snapshot)

Open a device's two-minute history to see how its waits and queue depth changed. In a saved history or recording, **Jump to peak** opens the bucket with the highest measured wait or queue depth. History comparisons track coverage separately for each measurement and keep replacement devices separate. [Compare saved SSH Health histories](../control/health.md#compare-saved-ssh-health-histories)

Choose **Show history** beside a device to see its last two minutes of busy time, read rates, and write rates. Busy time uses a fixed 0–100% scale, and read and write rates share a scale. Each position shows the highest reading from its five-second interval. Dots mark missing readings and underscores mark measured zero activity. A replacement device starts its own history even if Linux reuses the device number.

Select any live disk chart to inspect its peak, including read and write waits and average queue depth. The timeline selects that device by name, device number and sequence. You can compare the interval with CPU, memory or network readings before returning to the device.

When Linux reports a disk sequence number, expanding a device also reveals **Review disk checks in SSH scratchpad**. [Inspect its settings and I/O counters](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad) without leaving the SSH login. Back returns to the same history.

Choose **Rank processes by storage I/O** in Disk I/O, or select **Storage I/O** in the Processes sort menu. The list ranks processes across the host by combined read and accounted write rates and shows the two rates separately. After two comparable samples, the coverage line shows how many processes could be measured and how many counters the SSH account could read. A reused PID, unreadable file, or decreasing counter leaves the rate unavailable. Select any row for process details. [Linux process I/O accounting](https://docs.kernel.org/filesystems/proc.html#proc-pid-io-display-the-io-accounting-fields)

[Storage filters](processes.md#find-linux-processes) such as `write:>=4MiB/s` enable those counters under any sort order. Collection stops when neither the sort nor the filter needs them.

Choose **Rank processes by major faults** in Memory, or select **Major page faults** in the Processes sort menu. The list ranks PIDs by major page faults per second over the last comparable sample interval. The rate comes from the same process scan as CPU and resident memory and is available in saved snapshots. [Linux process statistics](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)

Use **Browse mountpoints** beside a device to see filesystems with that device number, including bind mounts. Choose a mountpoint to run the usual bounded directory scan. The scan checks the mount ID and device number on the SSH host before reading the directory. [Linux mount information](https://docs.kernel.org/filesystems/proc.html#proc-pid-mountinfo-information-about-mounts)

In **Disk** or **Disk I/O**, drill into a directory and choose **Largest files** to check the regular files directly inside it. Results are ranked by allocated space. A sparse file can have a large logical size while occupying very little disk space. A partial scan ranks only the files it could read within the limits.

**Rescan** refreshes the current list. From **Largest files**, use the toolbar **Back** arrow or select the previous tab (**Space** or **Inodes**) to restore its directory results without scanning again. Choosing the other measurement starts a fresh scan. You can switch to another shell sharing the SSH connection while a scan runs.

Choose **Open shell in scanned directory** beside the folder icon to open a new tab or split right or below. The new shell starts in the directory shown above the scan, even if your prompt is elsewhere. It reuses the SSH login and keeps the scan available in both panes. The action requires a completed listing and a path w11term can use exactly.

Choose the folder icon beside a file to select its name in a fresh SSH Files listing. Close Files to return to your ranked results. If the name has disappeared, Files tells you. The icon is available only for paths that Files can represent exactly. Opening the listing does not download the file.

See also [Open SSH Health and saved diagnostics](../control/diagnostics.md).
