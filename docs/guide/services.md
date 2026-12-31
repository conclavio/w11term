# Services, timers and journals

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Inspect systemd services](#inspect-systemd-services)
- [Compare service runs](#compare-service-runs)
- [Dependencies and timers](#dependencies-and-timers)
- [Journals and service controls](#journals-and-service-controls)

## Inspect systemd services

Open **SSH Health** from the tab menu, then choose **Systemd services**. The view combines installed service files and loaded units with failed services first. Filter by unit name, state, or description. Choose a service to read up to 200 recent journal entries, then use **Back to services** to return to the same filter.

Before a deployment, choose **Use service list as baseline** beside the count. The pin covers every unit in the completed list, including other pages and filtered rows. Refresh the list, then select **Changes only**. The totals cover the full comparison. Search and status filters narrow the displayed results. **All states** includes read-only entries for units no longer listed. Absence from the two systemd queries alone does not establish that a unit was deleted.

Choose **Copy service table** beside the pin to paste the filtered results into a spreadsheet. The tab-separated text includes every page in the current sort order and the time of the reading in your Windows time zone. With a baseline pinned, it also includes the earlier reading time, previous states and a change note. A unit no longer listed has blank current fields. New units have blank previous fields.

Copy uses the loaded list without another SSH request. If a refresh fails, copy stays disabled until the next successful reading. If the table exceeds 1 MiB, narrow the filter and try again.

Each row shows changes to load, activity, substate or unit file state. **Start time changed** means both readings reported different start or activation timestamps. A missing timestamp does not count as a restart. The pin stays on this SSH connection across successful refreshes and sibling shells. A failed refresh leaves the previous result in place. **Clear service list baseline** returns to the current list.

After a refresh, use **Journal between service lists** beside a service to read its journal for the comparison window. This works even for a unit that disappeared. **Find nearest log entry…** offers **Before** and **After** at the exact Windows receipt times. The query includes both boundary seconds. Adjust the range if the server clock differs. **Back to services** restores the filtered comparison.

When you inspect a service from the list, switching to another shell on the same SSH connection keeps the loaded details and any dependency lists you followed. **Back to dependencies** restores the filter and page. **Back to services** reloads the list with your filters. A separate login starts with its own service list.

If a recent journal exceeds the 256 KiB snapshot budget, the viewer keeps the newest complete lines that fit. The viewer and saved snapshots identify omitted lines, and search results keep their original line numbers.

Use the inspect icon beside a service or **Inspect service** from its journal to see the main PID, last process exit, automatic restarts, resource accounting, and unit file. Start and exit times use the client’s Windows time zone. When a listed name is an alias, the inspector shows the canonical unit. **Refresh service details** checks the selected unit again. **Back** returns to the same list filter or journal search. [systemctl show](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

Choose **Review service snapshot with OpenRouter…** beside **Recent service runs** to explain the readings already on screen. The editable draft includes recognized states, exit information, timestamps, restarts and available resource measurements. Unit and account names, process IDs, paths, service messages and journal entries stay local. Opening the draft runs no commands and sends nothing. Review the text before sending, or use **Back** to return to the inspection. For fresh data, use **Review service checks in SSH scratchpad**.

After **Back**, use **Return to snapshot review** to reopen the same draft or conversation. To check what changed after a reply, choose **Refresh service details**, then **Review updated snapshot**. Choose **Attach snapshot to follow-up** to keep the conversation and your question, or **Start a new snapshot review**. You can edit the new reading and review the request before sending. Adding a reading clears any previous send approval.

The follow-up option requires the same open inspection, SSH pane and connection, and canonical service. If a service alias now resolves to another unit, start a fresh review. Finish or remove any existing attachment first.

For a quick local comparison, choose **Refresh service details** and expand **Changes since last inspection**. Read each change from left to right. The list covers state, main PID, process exit, restart count and policy, start and exit times, memory, swap, tasks and their limits. Times use the Windows time zone. Missing values appear as **Unavailable**. If the restart counter drops, the comparison flags the decrease without calculating a restart rate.

Before changing a service, select the pin beside its name (**Use inspection as baseline**). Refresh as often as needed and open **Changes since pinned inspection** to check recovery against that same reading. **Clear inspection baseline** immediately restores the comparison of the two latest successful readings. The pin stays local to this inspection and clears if the alias resolves to a different unit.

Use **Service journal between inspections** beside the pin to read the canonical unit’s journal across runs. The window includes the whole second of each reading on the Windows clock. A pin sets the start of the window until you clear it. **Back to service details** restores the comparison. If the Windows and server clocks differ, adjust the range in the viewer.

In **Find nearest log entry…**, choose **Before** or **After** to jump to the entry closest to that reading. The offsets use the exact Windows receipt times, including fractions of a second. The same jumps work in **Other journals for this time window** while the original range is displayed. They search the downloaded log locally.

Expand the changes and choose **Review comparison…** to draft a question about both readings. **Before** uses your pinned inspection or the previous successful one. **After** is the current inspection. The draft includes recognized states, exit data and resource counters. It excludes unit names, PIDs, paths, service messages and the journal. Review and edit the text before sending.

**Return to comparison review** reopens edits for the same pair. After a reply, refresh and expand the new changes. **Review updated comparison** can attach the new pair to a follow-up or start a new comparison. Each send requires a separate review. Single-snapshot conversations stay separate.

After the model answers a comparison, go back and open **Service journal between inspections**. Select a line and choose **Attach log line … to comparison review**. This also works in the related system and kernel journals for the same window. The shortcut requires one matching conversation for that exact pair on the original SSH connection, with room for an attachment.

Review the numbered excerpt before sending. Log text can contain secrets or identifiers omitted from the comparison. Use **Trim context** or redact text, then review the follow-up. The local log stays beside the answer so you can inspect cited lines from that capture. **Back to inspection log** returns to the SSH log viewer with your selection intact.

In **Redact text…**, **Use time offsets** replaces recognized leading timestamps in the draft with signed seconds from both Windows readings. For example, `[Before +0.5s, After -0.25s]` places an entry half a second after the first reading and a quarter second before the second, assuming the host clock agrees with Windows. Review unrecognized dates, dates inside messages and earlier turns separately. **Undo redaction** restores the prior draft.

Only successful readings count. A failed refresh keeps the previous result for the next comparison. Changing the canonical service or opening a new inspection resets the comparison. No extra SSH or model request is needed.

**Service message** shows up to 240 characters of the [status reported by the service](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html#StatusText). A service can also report an errno separately from its process exit code. Refresh the details to check for an update.

If **Configuration** says **Unit files changed on disk**, check the unit file and its drop-ins against the loaded settings. The warning reflects systemd’s `NeedDaemonReload` flag. [Reloading the system manager](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html#daemon-reload) affects the host. Viewing details never triggers a reload.

Choose **Open unit file in Files** to preview the reported main unit file over SFTP on the same SSH connection. When the unit has overrides, **Drop-ins** lists them in the order systemd reports. Select any path to preview that file. Close the read-only preview to browse the containing folder with the file selected. [systemd drop-in files](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html)

**Resources** compares current memory and task counts with their effective maximums. A parent slice can share its limit across services, so the percentage alone cannot tell you how much more a service can allocate. When the unit sets a different maximum, both values appear. Older hosts may report only the unit setting. [systemd resource controls](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html#MemoryMax=)

Check **Peak memory** for spikes and **Memory high** for the threshold where the kernel can start slowing allocations. Swap appears when there is activity, a previous peak or a finite unit limit. Refresh service details to take another reading. Missing measurements stay blank.

Close Files to return to the service or timer you were inspecting. Health keeps your list filter and the details you already loaded. Opening the main process’s working directory also returns you to that process when you close Files.

For several [systemd service results](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#%24SERVICE_RESULT), **Runtime** suggests a next check even when there is no main PID or exit status. For example, `start-limit-hit` means the unit reached its start limit. Look for the earlier failure in the journal. For `oom-kill`, check the kernel journal to identify the affected process before attributing the kill to the unit’s memory limit. Refreshing the details replaces the hint along with the result.

When **Last result** is `exit-code`, **Runtime** keeps the original exit number and suggests what to check for common [systemd startup failures](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#Process%20Exit%20Codes). For example, `200/CHDIR` points to the working directory and `203/EXEC` to the executable or its interpreter. Programs can also return these numbers themselves. Confirm the cause in the service journal.

**Configured working directory** shows the unit’s explicit [WorkingDirectory setting](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#WorkingDirectory=) even when there is no main PID. Choose the folder icon to list that path in SSH Files. **Back** brings the directory back into view in service details. A second **Back** returns to the list or dependency view you came from.

Use the terminal icon next to the folder to open a **New tab**, **Split right of source pane** or **Split below source pane** in that directory. The shell shares your SSH login. You can inspect a stopped service this way without starting it.

Files and the new shell see the path as your SSH account. Services can have a different view of the filesystem. A home-directory shortcut, a separate service root or image, or missing root information leaves the value visible as text only. For a running process that has changed directories, use **Inspect main process** to see its current location.

Check **Configuration** for the service user and group when investigating access errors. These are the account settings systemd reports, even when the service is stopped. Only explicit names appear. **DynamicUser · yes** indicates that systemd can allocate an identity when the service starts. [systemd user and group settings](https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#User=)

Choose **Inspect main process** to see the service’s executable, arguments, owner, and working directory. The probe checks the reported PID and service invocation before and after reading the process. If the service changes, return to **Service details** and refresh to inspect its new main process.

Use **Show executable in Files** beside the executable path to locate the inspected process’s binary over SFTP. The [process identity and path checks](processes.md#descriptors-and-sockets) run again when you click. Back returns to the main process.

Once the main process loads, you can switch shells on that SSH connection while inspecting [memory, threads, storage I/O or open handles](processes.md). The inspector keeps its last reading, filters and watch state. **Back to process details** returns to the same PID, then **Back to service details** returns to the unit. A pending or failed main process lookup does not transfer.

Choose **Journal for this invocation** to see entries from the selected service run. Follow, refresh, and time-range queries keep the displayed invocation ID, even if the service starts again. Saved snapshots include the unit and invocation ID. **Back to service details** restores the inspection you opened it from.

Use the clock beside **Recent service runs** to open **Logs around service events**. Choose a service, system or kernel journal around the last start or exit. Each choice opens a five-minute window centered on the recorded time, shown in the Windows client’s time zone. The viewer highlights the nearest timestamped entry and shows how far it falls before or after the event.

For an out-of-memory kill, try **Kernel journal around last exit**. System and kernel logs include other activity on the host. The service option includes all runs of that unit within the window. **Back** returns to the same inspection.

When there’s no invocation ID, choose **Recent service journal** from an inspection opened from the service list or a process. This reads up to 200 entries for the unit across runs, so check the timestamps before attributing a message to a failure. If you entered details from the journal, **Back** returns to the existing log.

Use `w11term-cli ssh-health-service-runs --pane ID --service UNIT` to discover recent invocation IDs without opening SSH Health. Pass a returned ID and connection generation to `ssh-health-log` to capture that run. [Service run discovery](../control/services.md#list-systemd-service-runs)

Use `w11term-cli compare-ssh-service-runs` with two invocation IDs to save a `.w11log` comparison for offline inspection. Add `--after-pane` to compare against a second connected host and `--after-service` when its systemd unit has a different name. Use `--first 1m` to match windows from each run's first listed journal second. Set independent windows with `--before-from` and `--before-until` or `--after-from` and `--after-until`. [Live comparison options](../control/services.md#compare-live-systemd-service-runs)

## Compare service runs

Choose **Recent service runs** to open an earlier invocation’s journal. The picker lists up to 20 runs with journal times in the Windows client’s time zone and shows the offset in effect at each timestamp. On hosts without a usable invocation list, it groups the latest 2,048 journal records and labels those times as observations. Select a run to open its journal, then choose **Back to service runs** to return to the picker. [journalctl invocation listing](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html)

Select runs as **Before** and **After**, then choose **Compare run journals** to read up to 200 recent entries from each invocation. When two or more runs are available, the picker starts with the preceding and latest recorded runs. Choose a severity cutoff to apply it to both queries before capture. The SSH log comparison records each exact invocation ID and cutoff and supports opening original entries and saving a reopenable comparison. **Back to service runs** restores the run order, windows, and cutoff.

After opening a log entry, use the window’s **Back** arrow once to return to the expanded comparison row and again to return to the run picker. This also works when comparing runs on two hosts.

Choose **Before time window…** or **After time window…** to capture that side over a specific period. The editor starts with the selected run's observed journal span. The start is inclusive and the end is exclusive. Times use the Windows client's time zone, and an explicit offset distinguishes a repeated hour. You can combine a window with recent entries or compare two windows from one invocation. **Use recent Before entries** and **Use recent After entries** reset each side independently.

With two distinct runs selected, choose **Match run windows…** to set both sides to the same elapsed duration from each run's first listed journal second. Choose 30 seconds or 1, 5, or 15 minutes, then review both windows before comparing. Each window remains editable. If journal retention or the bounded run scan excluded earlier records, the first listed entry can occur after the service started.

When both captures have a time window, choose **First-entry timing changes** to see which messages first appeared earlier or later in their own window, even when the counts match. **Largest timing shift first** ranks them by the magnitude of the shift. Expand a row to open the original entries. Timing uses the first captured entry with its original line number and requires a recognized timestamp on that entry in both windows.

In **After SSH pane**, select a connected Linux SSH pane in the same window to compare against another host. The picker loads runs for the same unit. Choose **Find peer services** to search the peer's loaded and installed service instances by name, state, or description. Selecting a result loads its runs. You can also enter an exact name in **After service unit** and choose **Load peer service runs**. Pick the After run and compare. The result shows both SSH endpoints. Returning to the picker restores both choices, and a peer reconnect requires loading its runs again.

## Dependencies and timers

Choose **Dependencies** to see a service’s directly related units as reported by the running systemd manager. Each row shows how the unit is related, such as `Requires`, `RequiredBy`, or the ordering relationship `After`. Filter by unit or relationship, select a service to inspect it, then choose **Back to dependencies** to return to the same page and filter. [systemd unit relationships](https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html#Mapping%20of%20unit%20properties%20to%20their%20inverses)

Choose **Timers** beside **System journal** to list loaded system timers and installed timer files, including disabled timers without a loaded schedule. File state is separate from the next and last timestamps reported by the system manager. Those timestamps use the Windows client’s time zone and the offset in effect at each timestamp. Filter by timer name, activated unit, or file state. Select an activated service to open its journal and use **Back to timers** to restore the list and filter. If the installed file listing fails, Health shows the loaded list with a coverage notice. The host’s `systemctl` needs to support JSON timer listings. [systemctl timer and unit-file listings](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

To investigate a spike, change **Timer order** from **Next scheduled** to **Last triggered**. The most recent trigger appears first. **Name** sorts all units alphabetically. Use **Schedule** to narrow the results before paging. **Scheduled** requires a next trigger. **No next trigger** and **No last trigger** show loaded timers where systemd supplied no corresponding timestamp. A missing last trigger alone cannot tell you whether a timer has ever fired. **Not loaded** shows installed files outside the loaded list and is available only with a complete file listing. If a refresh loses that listing, this filter resets to **All timers**. Search and sorting run locally.

Choose **Inspect schedule** on a concrete timer to see its calendar and elapsed-time rules, accuracy window, randomized delay, persistence settings, runtime state, and unit and drop-in file paths. An installed timer without a loaded schedule shows its configuration and the absence of schedule timestamps. **Refresh timer details** reads the selected timer again. Use **Open unit file in Files** or choose a path under **Drop-ins** to preview the reported configuration over SFTP on the same connection. The inspector also opens the activated service’s journal and returns to the same filtered timer list. [systemd timer settings](https://freedesktop.org/software/systemd/man/latest/systemd.timer.html)

Choose **Preview calendar** to calculate up to five upcoming occurrences of an inspected calendar rule. Choose a rule when the timer has more than one. The SSH host evaluates the rule with its system timezone or the timezone named in the rule, and Windows displays the results with the offset in effect at each occurrence. Accuracy windows, random delays, and other trigger rules can affect when systemd actually fires the timer. [systemd-analyze calendar](https://www.freedesktop.org/software/systemd/man/latest/systemd-analyze.html)

When you open **Timers** from the service list, switching between shells on that SSH connection keeps the loaded timer list, search, schedule filter, order, inspected schedule and selected calendar preview. Use **Refresh** to recalculate the dates. If a read or change is still running, the other pane opens a fresh service list.

Use `ssh-health-timers` and `ssh-health-timer` with `w11term-cli` to read the inventory, inspect a named unit, or preview a calendar rule on an existing SSH pane. [Timer control commands](../control/services.md#list-and-inspect-systemd-timers)

From **Service details**, choose **Activating timers** to see the loaded timers systemd reports for that service’s canonical unit. Inspect a timer from the results, then use **Back to timers** and **Back to service details** to return to the original service. [systemd unit relationships](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html)

In the timer inspector, choose **Journal around last trigger** to open a five-minute window of the selected service’s journal. The closest timestamped line is highlighted with its offset from the trigger. Use the journal’s normal search, range, and snapshot controls. **Back to timer details** restores the inspection.

Choose **Timer journal** in the inspector to read messages for the timer unit itself, including messages from the system manager. Search, filter by severity, view a time range, follow live output, or save a snapshot that identifies the timer. **Back to timer details** restores the same inspection. [journalctl unit filter](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--unit=)

Use `ssh-health-log --timer UNIT` to save a timer journal through `w11term-cli`. Use `compare-ssh-watch-journals --timer UNIT` to compare timer messages from the windows around two saved watch rounds. [SSH log capture](../control/logs.md#capture-ssh-log-snapshots)

From a current timer inspection, choose **Start**, **Stop**, or **Restart**. Review the SSH endpoint, exact timer name, and the units it is configured to activate. Starting or restarting can activate those units immediately when a trigger is already due. Before running the action, w11term checks the timer identity and activation targets on the same SSH connection. It reports the outcome and refreshes the timer state. [systemd timer settings](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)

Choose **Enable timer** or **Disable timer** to change a loaded timer's persistent unit-file state. The review shows the current file state and the exact SSH endpoint. The remote check verifies the file state again before calling systemd, which applies the timer's install rules and may also change related units. Use **Start** or **Stop** to change the running schedule. [systemctl unit-file commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html#Unit%20File%20Commands)

The list and journal run as read-only requests on sibling channels of the pane’s existing SSH connection. Journal access follows the SSH account’s existing permissions. Use the refresh icon to update the current list or journal. **Find in service journal** searches every line of the captured snapshot, including earlier pages. Use **Regex** or **Match case** to refine the search, then **Previous match** and **Next match** to move between matching lines.

## Journals and service controls

Choose **System journal** above the service list to browse host-wide entries from system services and the kernel. Choose **Kernel journal** for kernel records such as driver errors, device resets, and out-of-memory messages. Both views support search, live follow, time ranges, and snapshots. [journalctl filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html)

System, kernel, service, and invocation journals default to **All severities**. Choose a threshold such as **Warnings and above** to filter by the journal's recorded priority. The filter applies to recent entries, the selected time range, and live follow. Changing it while following restarts the stream with the new threshold. Saved snapshots record the cutoff. [journalctl priority filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--priority=)

Expand **Journal boots** to list up to 64 retained boots, newest first. The picker shows the time of each boot's first journal entry in the Windows client's time zone. Select a boot to narrow recent entries or the current time range. You can combine it with a severity filter. The selected boot is identified by its journal ID, which is included in saved snapshots. Choose **All boots** for live follow. [journalctl boot list and filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html#--list-boots)

Open a specific service and choose **Start**, **Stop**, or **Restart**. Review the exact SSH account, host, port, unit, and action before confirming. w11term uses the SSH account’s existing systemd permissions and reports access errors from the remote host. The service state refreshes after a submitted command returns. If the server closes the action channel without reporting an exit status, the viewer marks the outcome unconfirmed so you can check the current state before trying again. [systemctl service commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html)

In **Service details**, choose **Enable service** or **Disable service** to change a loaded service's persistent unit-file state. The review shows the canonical service, any alias you selected, and the unit file. w11term rechecks the identity and state before the change and refreshes the canonical service after confirmation, even if systemd removes the alias. Systemd applies the unit's install rules, which can affect related units. Use **Start** and **Stop** for runtime changes. [systemctl unit-file commands](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html#Unit%20File%20Commands)
