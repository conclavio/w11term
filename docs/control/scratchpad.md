# Run checks in the SSH scratchpad

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Run a check in the SSH scratchpad](#run-a-check-in-the-ssh-scratchpad)
- [Collect overlapping samples](#collect-overlapping-samples)
- [Repeat and compare checks](#repeat-and-compare-checks)
- [Select excerpts for a follow-up](#select-excerpts-for-a-follow-up)

## Run a check in the SSH scratchpad

To start without capturing any terminal text, open the command palette in a writable direct SSH pane and choose **Open SSH scratchpad…**. Enter a new check or choose **Check sets…** and review a saved set. The action returns to an existing scratchpad on the same pane and connection, including unfinished edits. If you switch to another analysis after collecting results, **Recent analyses** keeps the scratchpad as an in-memory draft. Nothing runs until you choose **Run on SSH** or confirm the group.

From the [command composer](../guide/controls.md#compose-a-command), press **F3** to review a copy of the current line on the same SSH connection. This also works without shell integration. Finish or cancel any pending scratchpad edit first. Reviewing a draft leaves the interactive prompt, saved commands and original draft untouched.

Checks stay local. Use **Include scratchpad results** to create an editable copy, then check **Model settings** and review the request if you want an analysis. The first request includes the selected copy and your optional question. The pane, host label and other readings are never added automatically.

If the saved provider is unavailable, the scratchpad still opens and keeps your commands and results. Including results opens **Choose provider**. Choose **Back to SSH scratchpad** to keep working locally, or pick a provider to edit the attached copy. Nothing goes to a model until you review and send the request.

From **SSH Health**, expand **CPU** or **Memory** and choose the review icon beside the chart caption. **Run 2 together** collects fresh readings over the current SSH connection. The CPU pair checks load averages and per-core activity. The memory pair checks available RAM and swap, then measures paging, swapping and major faults. The counter checks wait two seconds between samples. **Summaries only** lets you review the measurements without including the commands or raw rows. **Back** restores the charts.

From **SSH Health → Services**, inspect a service and choose **Review service checks in SSH scratchpad** beside **Recent service runs**. Review or edit the commands for the canonical unit’s current state and its last 60 system journal entries. Choose **Run 2 together** to collect both or remove one first. Journal entries can include details from earlier invocations and may contain sensitive text.

Choose **Summaries only** to include the service state, result, automatic restart count and any recorded main exit or signal. The journal summary shows how many entries came back, the time between the first and last, and the busiest one-second window. It also counts matching systemd failure and restart scheduling messages for this unit when present. These counts describe the excerpt. They can differ from the current restart counter.

The unit name stays on the local result row. The summary copy leaves out commands, hostnames, PIDs, timestamps and journal text. A changed command, unknown state, incomplete result or backwards journal clock can prevent a summary. Deselect that result or review an excerpt instead.

From **SSH Health → Containers**, inspect a Docker container and choose **Review container checks in SSH scratchpad**. Review its state, health, restart count, out-of-memory flag and exit code alongside a single CPU, memory, I/O and task sample. These are independent readings. A stopped container can report zero counters. The resource check does not start a monitor.

Both checks use the full container ID and withhold output if Docker returns a different ID. If the container was replaced, refresh the list and inspect the replacement. The checks leave out logs, arguments, environment variables and mount paths. The full command text includes the ID.

Choose **Summaries only** to leave the container ID, commands and raw lines out of the attachment. The state summary includes an exit code for an exited, dead or restarting container. The usage summary shows CPU, memory, tasks and cumulative network and block I/O totals. CPU can exceed 100% across cores. An all-zero reading with no memory limit appears as unavailable. If a check is incomplete or the command changes, review its raw output instead.

From **SSH Health → Disk I/O**, expand **Show history** beside a device and choose **Review disk checks in SSH scratchpad**. Review the two commands before running them. One reads size in 512-byte sectors, read-only state and queue settings. The other samples reads, writes, sector counts, elapsed I/O time and requests in flight twice, one second apart. A partition has its own counters and shares the parent disk’s queue settings.

The original checks verify the device name, major and minor numbers and disk sequence before and after reading. The shortcut requires a Linux disk sequence number. If the device changed, refresh Health before reviewing it again. In a template, **Use inspected block device** fills `{{device}}` with the quoted kernel name, such as `'nvme0n1'`. Custom commands need their own identity checks.

Choose **Summaries only** to share capacity, queue settings, read and write rates, busy time, requests still in flight, average waits and queue depth. Rates use the measured interval. A dash for wait means no requests completed in that direction or timing was unavailable. The device name, number, sequence, timestamps, commands and cumulative counters stay local. Incomplete readings, counter resets and modified checks keep the raw result available for review.

From **SSH Health → Network**, choose **Show history** for a named interface and then **Review interface checks in SSH scratchpad**. The first check reads the link state, carrier, MTU, speed, duplex and transmit queue length from Linux sysfs. Virtual devices can report unavailable settings. The second reads cumulative RX and TX counters twice with a one-second wait. Compare the two readings for changes during that interval.

Each unedited command checks the Linux interface index against the Health sample before and after reading. If the name now points to a different device, reopen its history and review fresh checks. For your own templates, **Use inspected interface** fills `{{interface}}` with the quoted name alone. It does not add an index check to custom commands.

Choose **Summaries only** to share the link settings and traffic during the measured interval. RX and TX show average bytes per second. Packets, errors and drops show increases during that interval. The interface name, Linux index, uptime, cumulative counters and commands stay local. Edited checks, partial readings and counter resets leave the raw results available for review.

To check a specific process, inspect its PID in **Processes** or choose **Inspect main process** on a service. Choose **Review process checks in SSH scratchpad** next to the profiling and tracing controls. The first check reads memory, thread count and context switches. The second reads cumulative I/O counters twice, one second apart. Compare the difference between readings. Reading another account’s I/O counters can require extra permissions.

Both commands verify the selected PID’s start time before reading its files. If the PID changed, refresh Health and inspect the replacement. Editing the commands can remove this check. The drafts contain the PID and start tick. They omit process arguments, environment variables and paths to the program.

For the original, unedited checks, **Summaries only** includes RSS, peak RSS, thread count and swap usage when available, plus the changes in storage and system call counters. These are differences between the two samples. The requested one-second pause does not measure the exact elapsed time. Cancelled writeback is shown separately when it increases.

The PID stays in the local result label. The summary copy omits the PID, start time, commands and original lines. A changed command, failed or incomplete check, or decreasing counter leaves the raw result available for review without an automatic summary. Editing a result removes its automatic summary.

Use the toolbar **Back** arrow or select the original SSH pane to return to the same process, service or container details. Reopen the scratchpad from its tab or the palette to continue reviewing results. The inspection stays with the original pane and connection.

An unfinished command review stays in the scratchpad. Finish or cancel it before starting another pair. The scratchpad needs two free result slots.

You can collect evidence before asking a model anything. Open an analysis for a live SSH pane, selection, last command output, Linux triage report or log entry. Choose **New SSH scratchpad check** beside the question, review your command and run it on SSH. You can do this before entering an API key. Results stay local until you include them and approve a model request.

For the first question, **Include scratchpad results** adds an editable copy beside the original evidence. Use **Edit terminal text** or **Edit triage report** to trim the original and **Edit excerpt** to return to the copy. **Remove scratchpad results** leaves the question and original evidence intact. The final request includes both inputs when the copy is attached.

For a live journal or SFTP log, choose **Explain log entry** and then **Collect SSH Health** to check current memory or CPU pressure before your first request. You can also collect completed shell output or review a new SSH command. These actions use the original direct SSH connection. A log snapshot opened from disk stays detached even when an SSH pane is active.

Choose **Include scratchpad results**, then switch between **Edit log excerpt** and **Edit scratchpad results** to check both copies. The log entry stays fixed as you browse other rows. Mention the time of the incident in your question if it differs from the time of the new reading.

From a live SSH pane or its Linux performance report, open an analysis and ask for a diagnostic command. For example, ask how to check whether CPU pressure persists over two minutes. **Run in scratchpad** appears beside eligible code blocks marked `bash`, `sh`, `shell` or `zsh`. A report opened from disk cannot identify a live connection. For a saved analysis, [link the SSH pane](history.md#compare-a-previous-analysis-with-a-live-ssh-pane) and enable command review first.

1. Choose **Run in scratchpad** beside one block. If there are several different suggestions or one inside an earlier reply, **Choose checks…** beside **Ask a follow-up** gathers them from the current conversation. Replies appear newest first and checks keep their order within a reply. Repeated commands appear once, under their most recent reply. Truncated replies are skipped. Select up to three and choose **Review commands** to edit them together. Nothing runs yet. To write your own command, use **New SSH scratchpad check**. Verify the account, host, port and pane. Read and edit each full block, including redirects and chained commands. Each check can contain up to 32 lines and 4,096 UTF-8 bytes.

   When you reopen **Choose checks…**, each previously run suggestion shows its latest matching scratchpad result number and exit status. Stopped and truncated results are marked. Only exact commands match, so running `uptime -p` leaves the original `uptime` suggestion unmarked. You can select a check again to get a fresh reading. Reopening the list starts with nothing selected.

   For a longer list or a conversation with follow-ups, use **Filter suggested checks** to search the full command text, reply number or local result status. Try `exit 7` to locate a failed check. The list shows up to 20 matches per page in the original order. Changing the search or page keeps your selections and tells you how many are out of view. Clear the filter to see them again. **Review commands** always shows every selected command before you run anything.
   For a relative path, choose **Use source shell folder** in the command editor. It adds a quoted `cd` line to that check and stops the check if the folder is unavailable. Review the path before running it. It stays fixed if the shell changes folders later. **Undo replacement** restores the previous command. The button appears when the source pane reports an absolute folder for this SSH host through OSC 7. The path becomes part of the command and may appear in saved checks or follow-ups.

2. Choose **Run on SSH** to execute once with that account’s permissions. w11term checks the original connection again and opens a separate SSH channel. The command runs in a fresh shell with no terminal and closed standard input. Use explicit paths and noninteractive commands. Your interactive shell’s working directory and variables may differ.
3. Follow elapsed time, byte counts and the latest lines of standard output and error below the reply. Once output arrives, **Keep partial** ends collection and saves the captured output locally. The result is marked partial and starts unchecked. Select it to include it in a follow-up. **Stop collecting** discards the sample. Both actions wait for the SSH worker before enabling another check. The remote process may continue running after either action or a timeout.
4. When the check finishes, choose **View result** to jump to its output and exit status in the scratchpad. Until you choose it, you can keep reading the reply without losing your place. The selected input limit applies separately to each stream. If a stream exceeds the limit, the scratchpad keeps its beginning and up to 2 KiB of the most recent output, separated by `[Middle of stream omitted]`. Both ends and the marker fit within the same limit. This also applies to **Keep partial**. Collection ends after 180 seconds or on excessive output. The last received line may be incomplete. A missing exit status is marked explicitly.
5. Keep up to 12 results from one connection. Edit or uncheck sensitive entries. **Include scratchpad results** copies the selected text into one editable follow-up attachment. If the combined text is too large, reduce the selection, raise the limit or choose **Include excerpts** to keep the beginning and end of long results with gaps marked. Raising the limit cannot recover output already discarded during collection.

Scratchpad results stay in memory with the analysis. Editing or clearing the scratchpad leaves an already attached copy unchanged. Review the attachment and your question before sending. Only the submitted copy becomes part of the completed conversation and can appear in saved analyses or Open WebUI exports.

To keep a local text file, check the readings you need and choose **Save selected scratchpad results…**. This saves the full edited text in list order, even if it exceeds the model input limit. It omits unchecked readings, local names and the original versions of edited text. Any commands or sensitive values still in the editors will be in the file.

During a comparison the same button becomes **Save scratchpad differences…**. Apply or clear a pending filter first. The file contains exactly the displayed comparison, with the current pair selection, direction and line numbers. Both saves suggest timestamped names. They leave your selection and any staged attachment unchanged.

While a check runs, switch to another tab in the same window and open **Diagnostics overview → Activity → SSH scratchpad** to return to the analysis. The row identifies the original SSH pane and shows elapsed time or progress for a group. After collection, it shows the result count and exit status while the scratchpad notice is available. Commands, captured output and remote error messages stay out of the overview. Returning to the analysis leaves the results local.

The background tab and its sidebar row show **Running check** or how many checks have finished. If collection ends while you are away, the indicator shows the result count or flags partial results, a nonzero exit, limited output or missing results. Return to the tab to clear the indicator. The Activity row remains available while its scratchpad notice is open.

With multiple results, use **Select scratchpad results** beside the count. **Select failed results** checks only commands with a recorded nonzero exit. **Select finished results** checks all completed readings, including those without an exit status. Both skip empty and partial results. Check a partial result individually if you want it. **Clear selection** unchecks every row while keeping the readings. Changing the selection leaves an existing draft attachment intact.

Use the trash icon **Clean up scratchpad** to remove selected results, remove unselected results or clear the entire scratchpad. Check how many readings will remain before confirming. To keep only the most recent completed measurements, choose **Select latest per check**, then **Remove unselected results**. Check for partial or imported readings you want to keep first. Cleanup preserves your question and any attached copy, including edits to that copy.

Each result shows its collection time in your Windows time zone and elapsed time. For SSH checks this includes channel setup and ends when that check finishes or you keep partial output. A fast check keeps its own time even if another check takes two minutes. Shell history shows the original command timing when available. These labels stay local and do not affect comparisons or attachments.

Choose **View and edit** to give a reading a local name such as **Before restart** or **After restart**. The name stays on that result as you edit it or remove earlier rows. Clear the name to restore the automatic heading. Names are limited to 64 characters and stay out of the evidence, activity history and saved conversation.

## Collect overlapping samples

### Reuse a set of checks

Open **New SSH scratchpad check** or start a review from a suggestion. Add up to three distinct commands in the order you want to see them. Choose **Check sets… → Save current checks…**, review the commands and give the set a name. Remove secrets first. The local file `saved-check-sets.json` stores up to 64 named sets in plain text. It contains the name and commands only. Save templates before filling them to reuse their placeholders later.

In a writable direct SSH pane, press **Ctrl+Shift+K** and search for a set by name. Type **Review SSH check set** to see all sets. For example, `^service\ pair$` matches **Service pair**. The palette shows names and counts and keeps command bodies out of search. **Enter** opens the checks in saved order. Fill shared values or edit individual commands, verify the host and choose **Run on SSH** or **Run 2 together** or **Run 3 together** when ready. Finish any current review and make room for all results first.

On any SSH review, open **Check sets…** and search by name or command. Select a set to preview every check. **Load for review** replaces your unsent checks with that set, keeping the current SSH destination. To undo a load before editing the checks, choose **Check sets… → Restore previous checks**. If the set changed in another window, review its latest version before loading. A set needs enough free scratchpad slots for every result.

Choose the pencil in a set preview to edit its name and checks. Move a check up, remove it, or add a new one. **Save changes to set** updates the local copy and leaves the open SSH review unchanged. **Discard edits** returns to the library without writing. If another window has updated the same set, reopen the library to review that version.

**Remove set…** asks for confirmation and leaves the open review intact. Saving, loading and removing sets never starts a check or sends anything to a model.

### Fill and review checks

Use **Fill…** to set a common value across one to three single-line checks. For example, load `systemctl status {{unit}}` and `journalctl -u {{unit}}` and enter the service name once. Each line must fit within 4,096 UTF-8 bytes. Values go in verbatim, so check shell quoting in the preview. **Apply to checks** returns to the editable drafts. Use **Undo replacement** on a changed line to recover its template. Only the separate Run button starts collection.

When you come from a process or service in **SSH Health**, use **Fill… → Use inspected PID** or **Use inspected unit**. This works with saved sets too. Put `{{pid}}` in a check such as `ps -p {{pid}}`, or use `systemctl status -- {{unit}}`. Leave the placeholder unquoted. The service value includes shell quotes around the canonical unit name. A service’s **Inspect main process** page offers its numeric PID.

For a Docker container, use **Fill… → Use inspected container ID** with a template such as `docker container port {{container}}`. The preview uses the full 64-character ID, even when two rows have identical short IDs. Check the target again before running a custom command.

You can replace one built-in check with a single-line template and keep the other script. **Fill…** labels each check in run order. Multiline scripts stay unchanged, including Docker format expressions such as `{{.ID}}`. Review each check before running the group.

The button fills only the matching placeholder while it still has its initial value. Check the preview and choose **Apply to checks**. The saved template stays unchanged. A custom command using just a PID can still reach a replacement process if the original exits. Only the built-in process checks verify the start time.

**Collect overlapping measurements.** For example, to compare CPU and process activity during the same slowdown, open **Run in scratchpad** on the first suggested check, then use the same icon on another shell block. You can also choose **Add check** and type a command. A selected block fills an empty row first. Remove any unwanted rows with the × beside each command.

Choose **Collect SSH Health** beside **Collect shell output** to take one fresh reading on the source SSH connection. The scratchpad shows logical CPU count, load averages, available RAM, swap and Linux pressure stall averages. A single reading cannot measure CPU utilization. Missing pressure data is marked unavailable. The reading excludes process details, host identifiers and mount paths.

Collect again within 30 seconds to see activity since the previous reading. **Local interval** can show total CPU utilization, the busiest logical CPU, swap rates, major page faults and the increase in OOM kills. The elapsed time comes from the remote host. The readings must be from the same connection and Linux boot. Missing or reset counters are omitted.

The interval also shows how many milliseconds tasks spent waiting on CPU, memory and I/O. Compare these durations with the snapshot’s rolling pressure averages to spot short stalls. **Full** counts periods when every active task stalled and is already part of **some**. The summary omits missing counters and shows a measured zero as **0.000 ms**. Raw totals stay out of the scratchpad and its attachments.

The same pair of readings can show the block device with the highest busy percentage and the interface with the most combined receive and transmit traffic. Each shows its own measurement duration and byte rates. Device wait times and average queue depth appear when available. Interface errors and drops are increases over the interval. A high busy percentage alone does not establish storage saturation.

These are individual measurements. The busiest device or interface can change between intervals. Names and identifiers stay out of the result. A partial inventory, changed membership or reset rate counter skips that ranking. Missing timing or packet counters leave the other measurements available.

For a fresh interval, open **View and edit** on an SSH Health result and choose **Measure 5 s**. w11term takes two new readings five seconds apart and adds one result. Your earlier edits stay intact. **Stop collecting** cancels the measurement, including the wait between readings. Collection stops after the second reading.

Choose **Summaries only** to stage just the interval for review. Editing the reading removes that shortcut. Editing or deleting the most recent reading also clears its counters, so the next reading starts a new baseline.

Use **View result** to edit it locally. To check for changes, collect again, select both readings and choose **Compare**. Only the copy you include and review can reach the model. **Stop collecting** cancels the probe. A reconnect discards a pending reading.

Use **Collect shell output** beside **New SSH scratchpad check** to gather commands you already ran in the source SSH shell. The picker shows the last 64 completed commands recorded through OSC 133, newest first. Select the readings you want and choose **Add to scratchpad**. They appear in shell order with numbered output and exit status. You can edit them, search them and compare any two. Adding them runs nothing and sends nothing.

If you already found a command in **Command history**, choose **Collect output in SSH scratchpad**. The picker puts that capture first and checks it for you. Select any other readings you need, then choose **Add to scratchpad**. Even if you picked a failed command after its successful retry, the results follow the order they ran. The original SSH pane and connection must still be available.

After collection the same button becomes **View collected output in SSH scratchpad**. It takes you to your existing result, including any edits, local name and selection state. This works even when all 12 result slots are in use. To collect a fresh copy of the original, first remove the local result while the command is still in history.

In **View and edit**, choose **View original output** to read the retained shell output above your local edit. The page controls work independently of Command history. **Back** hides the original first. Saving or attaching the result still uses your edit. The preview omits the recorded command line, but the output itself may contain sensitive text. It becomes unavailable when the original command leaves history or the connection changes.

To bring over a pair from **Command output differences**, choose **Compare in SSH scratchpad**. Both captures must come from the same writable SSH pane and connection. **Add and compare** collects only missing readings and compares the edited copies in reference order. The list keeps its original order and checkboxes. If both copies already exist, the comparison opens immediately. Change the picker selection to collect a different set without opening a comparison. No commands run and nothing is sent.

Search by command or exit status, including abbreviations. **Failed only** shows known nonzero exits. The header counts selected commands hidden by the current filters. **Add to scratchpad** includes those selections too, so you can choose a successful retry and then find its failed predecessor.

**Include command lines** is off each time the picker opens. Turn it on to include recorded arguments when available. The working directory metadata stays out of the copy. Check the output itself for sensitive values. A command already in the scratchpad cannot be imported twice. Removing its result makes the command available again while it remains in history. Imported text never becomes a runnable check.

From the command palette or **Find saved command…** in a direct SSH pane, highlight a saved command and press **F3** to start a scratchpad review. The play icon beside a filled template opens the same review with your values. Finish or cancel an existing check draft first. The review needs one free result slot.

Use the library icon beside a check to **Choose a saved command**. Search by name or command text, then select a line to copy into that check. If the saved command changed in another window, review the updated list and choose again. **Back** keeps the draft as it was. **Undo replacement** restores the previous line until you edit the replacement.

From an empty check with room for several results, tick up to three distinct saved commands. Search keeps your selections, even when it hides a row. Choose **Review** to fill the blank and add any remaining checks in selection order. If any selected name or command changed on disk, the whole selection resets and the draft stays intact.

To keep a single-line check for later, open its library icon and choose **Save this check…**. Read the full command, enter a unique name, and choose **Save to commands**. Saved commands are stored in plain text on this device and can be reused across hosts. Remove any secrets first. Only the name and command line are saved. Saving leaves your review open and runs nothing.

Check the destination and every command before choosing **Run 2 together** or **Run 3 together**. Until then nothing runs. A group requires distinct commands and enough space for every result. Each check runs independently on a separate SSH channel with its own shell, output and exit status. Use this for independent readings. Start times can differ slightly, and one command cannot rely on another having finished.

For a live Linux triage report, choose **Recheck in scratchpad** on a sample, then **Add check ▾** to pick another report check. For example, start with `top` and add **Recheck vmstat 1 5** and **Recheck pidstat 1 5** to observe the same slowdown. The menu uses the built-in commands and offers substitutes for missing utilities. Choose **Custom command** for a blank row. You can edit or remove any check before running the group.

**When a utility is missing.** During analysis of a live Linux triage report, select the missing check in **Triage samples**. If a substitute is available, choose **Review /proc/stat…**, **Review ps…** or the alternative shown beside the check. This opens an editable scratchpad draft even when the failed command produced no output. Commands you type or choose from a reply still start unchanged and offer a separate **Use** button.

If the same report has other missing utilities, **Add check ▾** offers their substitutes alongside **Custom command**. For example, you can pair the CPU reading for a missing `mpstat` with disk and network readings for missing `iostat` and `sar`. The menu lists a shared substitute just once. Review up to three checks and choose **Run 2 together** or **Run 3 together**. Each row has its own **Undo replacement** until you edit it.

The alternatives collect different measurements. For example, `/proc/stat` supplies two readings of cumulative counters in place of `mpstat`. The `ps` snapshot shows CPU averaged over process lifetimes in place of `pidstat` or `top`. **Undo replacement** restores the original command until you edit the replacement. Review the command and destination before choosing **Run on SSH**. Opening the draft, undoing or canceling sends nothing.

**Local snapshot** appears above recognized readings. Run `cat /proc/meminfo` to see available memory, total memory and swap usage when reported. The summary requires `MemAvailable`. Run `cat /proc/loadavg` for the 1-, 5- and 15-minute load averages. This file cannot tell you uptime or the number of logged-in users.

From **SSH Health → Pressure stalls**, choose **Review pressure checks in SSH scratchpad**. The two commands read fresh kernel averages and measure stalls during a short interval. Choose **Run 2 together** to start them. The interval check reads the [Linux pressure counters](https://docs.kernel.org/accounting/psi.html) twice with a two-second wait. It shows the increase in milliseconds beside the actual elapsed time. **Full** is part of **some**. Adding the two would count time twice. The review includes each resource for which Health reported all required readings.

**Summaries only** keeps the averages and measured stall times with line references. Commands, uptime and raw cumulative counters stay local. Missing rows, a counter reset or an edited interval command leave the raw result available for inspection.

To check [pressure stalls](../guide/health.md#inspect-linux-pressure-stalls), review any of these commands separately or paste several into one **New SSH scratchpad check**. Use one command per line and list each file once.

```sh
cat /proc/pressure/cpu
cat /proc/pressure/memory
cat /proc/pressure/io
```

The summary shows the percentage of time tasks stalled over 10 seconds, one minute and five minutes. **Some** means at least one task was stalled. **Full** means all non-idle tasks were stalled and is shown for memory and I/O. The system-wide CPU full placeholder and cumulative microsecond totals stay out of the summary. A block produces one result. If a file is missing or the rows cannot be matched to every requested resource, review the raw output or run the checks separately.

**Local interval** shows changes across a recognized pair of counter readings. Both kinds of summary cite the original stdout line numbers. You can edit the summary and raw lines independently. Removing text is permanent for that result. Editing a row does not recalculate the summary. A failed, incomplete, truncated or ambiguous check keeps its raw output without a summary.

Choose **Summaries only** to prepare an editable attachment with result numbers and local summaries. You can mix snapshots and intervals. The commands and raw rows stay in your scratchpad. Review device and interface names before sending. Removing the attachment leaves the full results available. The button appears when every checked result has a summary and its original text is unchanged. Uncheck other results or use the regular include action to share your edits.

The `/proc/stat` summary shows overall CPU usage and the busiest logical CPU during the interval. Busy time excludes idle, I/O wait and steal. Guest time is already included in user or nice time. A counter decrease or a changed set of CPUs suppresses the summary. See the [Linux CPU counters](https://www.kernel.org/doc/html/latest/filesystems/proc.html#miscellaneous-kernel-statistics-in-proc-stat) and [guest time accounting](https://github.com/torvalds/linux/blob/master/kernel/sched/cputime.c).

The other paired checks show changes between the two readings. The elapsed time shown by the scratchpad includes SSH setup, so these summaries give counts over the interval.

| Alternative | What the local interval shows |
| --- | --- |
| [`/proc/diskstats`](https://docs.kernel.org/admin-guide/iostats.html) | The device or partition with the most sectors read and written, plus completed read and write counts. Devices are kept separate because multiple layers can record the same I/O. |
| [`/proc/vmstat`](https://github.com/torvalds/linux/blob/master/mm/vmstat.c) | Pages swapped in and out, major faults, and paging traffic in KiB. |
| [`/proc/net/dev`](https://github.com/torvalds/linux/blob/master/net/core/net-procfs.c) | The interface with the most combined receive and transmit bytes, excluding `lo`. Both directions show byte, drop and error counts. |
| [`/proc/net/snmp`](https://github.com/torvalds/linux/blob/master/net/ipv4/proc.c) | Incoming, outgoing and retransmitted TCP segments, plus TCP input errors. |

Alternatives use the original report on the same SSH connection. Pasted output, saved reports, permission errors and timeouts cannot trigger them. The editor leaves pipelines, redirects and compound commands alone.

All checks share a 180-second deadline. **Keep results so far** retains completed readings and stops collection for unfinished checks. Partial samples start unchecked. **Discard all** drops this group's results, including any that have finished. Either action can leave remote commands running. A channel failure leaves successful results intact. Results appear in review order, so you can edit, compare and include them individually.

## Repeat and compare checks

To sample again, choose **View and edit** and the circular arrow on the result. The review opens with the exact command you ran, including any edits you made before approving it. Check the destination and adjust the command as needed. **Run on SSH** collects a new result on the same connection and keeps the earlier sample. **Cancel** discards just the new review. A partial sample can still be running remotely, so check before repeating it.

For another round of measurements, check two or three results and choose **Review 2 again** or **Review 3 again**. The commands reopen in scratchpad order, even if the checks originally ran separately. Editing output leaves the original command available. Editing or removing a selected command header disables reuse for the selection. Uncheck that row to use the others. The review requires the same SSH connection and room for every new result. Edit or remove duplicates, then choose **Run 2 together** or **Run 3 together** to collect fresh readings. Cancelling leaves the previous results and your draft question intact.

You can repeat a group while its first readings are attached to a draft. For example, mask a hostname in the attachment, repeat the checks after a change, then choose **Add selected scratchpad results**. The new readings stay local until you add them. The edited first readings stay as you left them. Check the new output for the hostname too, then review the follow-up again before sending.

You can edit the captured output and keep the repeat action. Removing or changing the command in the result permanently removes that action, even if you paste the text back. Use **New SSH scratchpad check** to start a fresh review instead.

To compare two runs, check just those two results and choose **Compare**. For example, run `df -h` before and after freeing disk space. The preview starts in scratchpad order, except that a kept triage sample comes before its matching built-in recheck. A minus sign marks the first result and a plus sign marks the second. Each line number refers to its edited result.

Use **Swap sides** to reverse the comparison. With multiple pairs, swapping reverses each pair and keeps your checkboxes and edits. The scratchpad stays in its original order. Editing a result or changing the source selection closes the comparison. Choose **Attach differences** to add the displayed comparison to your follow-up. Review the attachment and question before sending.

After repeating a group, select both readings of each check and choose **Compare 2 pairs** or **Compare 3 pairs**. Each original command must occur exactly twice in the selection. The order of the second group can differ. Editing output keeps the pair available. Changing or removing a command from a result disables automatic matching for that result, even if you later paste the command back. You can still compare any two results explicitly.

To isolate a counter or device, enter text in **Compare lines containing…** and choose **Apply comparison filter**. The comparison keeps whole lines containing that literal text on either side, ignoring case. Filtering runs before the limit on displayed changes, so a late difference can appear even if earlier messages filled the original preview. Row numbers still refer to each edited reading. Swapping sides preserves the filter and pair choices. **Clear comparison filter** restores the full comparison. Only the displayed comparison is attached. The filter field itself stays local.

For timestamped logs, select **Ignore timestamps**. This skips a leading time with an explicit zone, such as `[2026-11-01T01:42:00-07:00]`, and one following space or tab. When both readings came from shell history, w11term also recognizes the time after the numbered row label. Row labels, embedded times and exit statuses still count. The filter searches the original edited lines first. Swapping sides and changing filters keep the setting.

Changed lines retain their timestamps. The preview, saved differences and attachment identify when timestamps were ignored. If only the times changed, you can save the comparison locally and there are no differences to attach.

Under **Select scratchpad results**, choose **Select latest per check** for a current snapshot. This checks the newest completed reading of each distinct command, including commands you ran only once. If the last attempt was partial, the previous completed reading stays eligible. Review the selected results before attaching them.

To see changes instead, choose **Select latest pairs**. This selects the two most recent completed readings of each repeated command. If more than three commands qualify, **Select latest 3 pairs** prioritizes the commands with the newest readings. Check the selection and choose **Compare**.

Both options treat **SSH Health** as a separate check. For example, if you collected Health and ran the same command before and after a restart, **Select latest pairs** selects four readings. Choose **Compare 2 pairs** to see each change separately. Even after editing, a Health reading can only match another Health reading and cannot be run as a command.

Command matching includes arguments and case. A finished check with a nonzero exit code qualifies. Partial results, empty readings, imported shell history and changed command headers are skipped. Changing the selection leaves existing attachments alone and runs nothing.

Use the result numbers above the comparison to include or skip individual pairs. The preview and its byte count follow that selection. **Attach differences** needs at least one changed pair and a preview that fits the input limit. After a successful follow-up, the readings for skipped pairs stay checked for your next question.

Comparison accepts up to 3 MiB and 200,000 line breaks per edited result. The preview marks partial captures, omitted lines and shortened lines. It shows up to 256 changed lines and 2,048 bytes of each line. When a single long line changes near the end, the preview skips part of the shared prefix to show the first difference. For example, you can see a changed value deep in a single line of JSON. Check the omission counts on both sides of the excerpt. When changed sections are too large to align individually, the preview warns that they can contain unchanged lines. Check the visible contents before sharing them.

To extend an edited scratchpad attachment, check the extra results you want. **Add 2 results**, for example, appends two new readings in scratchpad order. Check the result numbers beside the button. w11term skips results already used in the attachment, including matches, summaries and comparisons. This keeps earlier edits and redactions in place. If the new readings would exceed the input limit, shorten or uncheck one, or raise the limit. The draft stays intact until the whole selection fits.

## Select excerpts for a follow-up

For one result, open **View and edit** and choose **Add full result**. This appends that edited result alone, even if its checkbox is off. You can also add a different match from a result already represented in the attachment. Your question stays in place. Review the updated draft before sending.

After a reply, w11term unchecks the results you included. New checks stay selected. You can check an earlier result again to reuse it. Edits and redactions made in the attachment apply only to that copy, so check the original before reusing it. Removing the attachment or canceling a request keeps your selection for another try.

With two or more results, choose the magnifying glass in the **Scratchpad** heading to search all local readings, including unchecked ones. For just one reading, choose **View and edit** and the magnifying glass beside that result. Search matches literal text without regard to case. The arrows move between occurrences, skipping results without matches and wrapping at either end. The match number is within the current result.

While either scratchpad search is open, **F3** and **Shift+F3** move between matches. **Ctrl+Shift+F** returns focus to that search box. These shortcuts follow your Find bindings. In the search box, **Enter** moves forward, **Shift+Enter** moves back and **Esc** closes the search. The result editor and question keep their normal typing behavior.

To keep a local copy, choose **Save scratchpad excerpt…** in the scratchpad header. This writes just the numbered preview, including any context, omissions and coverage limits shown. It follows the current search mode, including **Matching lines in checked results**. With no preview the button is disabled. Saving leaves the draft, checkboxes and search unchanged. Close search to save full edited results or a comparison again.

Use **Scratchpad excerpt** to choose what to include. The choice stays in effect until you close the search.

- **With context** shows the current match with up to two nearby lines on each side and marks omitted text.
- **Line only** excludes neighboring lines. A very long line can be shortened around the current match.
- **Matching lines** gathers whole matching lines from this one result, even when searching across results. It keeps the original line numbers and order. A line with several matches appears once. If the first matching line cannot fit, switch to **Line only** for a shorter excerpt.
- **Matching lines in checked results** appears when searching across the scratchpad. For example, check two disk readings, search for the device name and compare the matching rows in a single preview. Each result keeps its own heading, line numbers and coverage warnings. Check or uncheck readings to update the preview. Return to a single-result mode to resume stepping through occurrences.

Both matching-line modes use the remaining **Input limit for this analysis**, including any scratchpad text already in the draft, headings and separators. The default is 256 KiB. Checked results share the available space. Shorter readings leave room for longer ones. The preview marks omitted lines. If a result cannot fit even one matching row, raise the input limit or uncheck a reading before attaching. After attaching a partial preview, you can increase the limit to add more uncovered lines.

When matches exceed the allowance, choose **Show last matching lines** to take the final matches from each reading. For example, use it to compare the latest errors across two long logs. Each excerpt keeps its original line numbers and order. The marker at the top identifies missing earlier lines. Clear the checkbox to return to the first matches. Lines already included in your draft stay excluded in either direction.

**Attach match** or **Attach lines** copies only the numbered preview into the draft. With an existing scratchpad attachment, use **Add match** or **Add lines** to keep earlier edits. If the combined preview exceeds the input limit, uncheck a reading or raise the limit. Changing the preview leaves earlier attachments and the original readings untouched. Check the lines for sensitive information and review the question before sending.

To compare several passages in one request, move to another match or search a different result. **Add match** appends the displayed preview to the current scratchpad attachment, keeping your edits and question. Partial and truncated captures carry a warning. If the combined attachment exceeds the selected input limit, shorten it or raise the limit. Adding a match clears any previous request approval.

While this attachment is open, search skips lines already included from the same result. Masking or deleting a line in the draft keeps it out of subsequent overlapping excerpts, even when switching search modes. This applies to the whole line, including shortened lines. The scratchpad tracks line numbers locally, so the same text elsewhere can still appear. Check each new preview before sending.

After **Summaries only**, you can add the rows that explain a reading. Open the result, search for a value, choose **Line only** and use **Add match**. Even with context enabled, the preview skips the summary you already included. Check the raw rows for details you may have masked in the summary.

If you edit the source result after attaching an excerpt, its original line numbers may no longer apply. Full results, comparisons and copies with the middle omitted also have no reliable line mapping. To start over with one of those results, remove the attachment first. This clears the draft copy and its line history while keeping your scratchpad readings.
