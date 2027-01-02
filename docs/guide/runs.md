# Follow SSH group runs

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Find submissions](#find-submissions)
- [Live output](#live-output)
- [Output alerts](#output-alerts)
- [Record output](#record-output)
- [Inspect and export results](#inspect-and-export-results)
- [Compare results and follow up](#compare-results-and-follow-up)

## Find submissions

After delivery, the group follows each host separately. Matching shell markers show when the command runs and give its captured output and exit status. **View full output** opens that command’s history entry while the pane still retains it. The group keeps the last eight submissions, each with an output preview per host. Use **Previous submission** and **Next submission** to revisit them while a slow command continues in the background.

Choose **Find run…** in the results or **Find group run…** in the command palette to jump to a retained submission. Search its command text or enter a run number such as `#3`. Runs appear newest first, with repeated commands listed separately. Enter opens the selected result and Escape returns to the current submission. The command draft and checked hosts stay in place.

Use **Find group runs across tabs…** in the command palette from any tab to see retained runs in the current window. Search by group tab title, command or exact run number. Active runs appear first, with their host progress updated while the picker is open. Enter opens the result in its original group tab. Escape leaves your current tab in place.

In **Find run…** or **Find group runs across tabs…**, press **F6** for optional fuzzy search. Try `prb #3 !debug` to find run 3 with a command such as **probe** and exclude debug runs. `#3 | #12` accepts either run number. Press **F1** for syntax help.

While a verified command runs, its result shows elapsed time. On completion it shows **Shell time**, the interval between the shell markers as received by w11term. Network and output buffering can affect that interval. Timing is available when the shell reports the start of command output and the command can be matched to the submission.

## Live output

Choose **Live output…** on a submission to follow recent output from all its hosts, newest first. Each line identifies its source and lets you focus that pane. **Pause output** freezes the available history while the shells continue, and **Resume output** catches up to the newest retained lines. The combined feed keeps 128 lines. Selecting a host can recover lines that a burst from another host pushed out of the combined feed. Each host can retain up to 128 lines, with a shared budget of 512 additional lines per run. The view marks skipped or shortened output. It shows completed text lines from verified shell markers and the final line when the command ends. For prompt-only appliances or a full transcript, open the source pane or its command history.

**Find in live output** starts with case-insensitive literal search. Turn on **Regular expression** to match a pattern against each retained line or **Match case** to distinguish uppercase from lowercase. Use the host dropdown to narrow the results to one SSH pane. The match count uses the retained lines in the selected feed. The view keeps the filters when you pause, resume, or visit an originating pane. An invalid pattern shows a diagnostic and disables export until corrected. **Clear output filters** restores the combined feed and the default search options.

Turn on **Show surrounding lines** to include up to two retained lines before and after each match from the same host. The view labels those lines as context and shows the match count separately. Copy and save include the context in the order shown.

Choose **Oldest first** to read the output in the order w11term received it. **Show elapsed time** annotates each line with the local capture time since w11term started tracking the run. Lines from the same batch can share a time. Both options carry over when you switch runs, and copy and save use the displayed order and timestamps.

Scripts can use `w11term-cli wait-ssh-group-output` to wait for a matching line and get its host and capture time. Use `get-ssh-group-output` to read available lines in batches or `follow-ssh-group-output` to stream retained and live lines as JSON Lines. Pass a returned cursor or line ID as `--after-line` to continue in the same run. [Control protocol](../control/groups.md#ssh-group-rosters-and-runs)

## Output alerts

While a run is active, enter a search and choose **Notify on next match**. The alert uses the search options and host filter selected when you arm it. It watches new output even when the view is paused or another tab is active. Live output and the run results both show the armed query, match options, and host scope. Choose **Cancel output alert** from either view before it fires. The first match adds the host and a short excerpt to the Attention inbox. Open the notice to return to that run's results.

Choose **View matching output** in the Attention inbox for the matched line and up to two nearby lines on each side from the same host. If that history has expired, the view shows the saved alert excerpt. From there, return to the inbox or open the original run results while they are retained.

From the command palette, choose **Find armed SSH output alerts…** to review alerts across group tabs in the current window. Search by saved query, host scope, tab title, command, or run number such as `#4`. Enter opens the run, preserving its Live output view if it is already open for that run. Alerts leave the picker when they fire, are cancelled, or the run settles.

**F6** also enables fuzzy search in the armed alerts picker. Combine a group or command abbreviation with literal rule text, for example `dply \^ready\$` to find deploy alerts whose saved rules contain `^ready$`.

Choose **Send options → Send with alert…** to catch a match from the start of a command. Review the command and recipients, set the search rule, then choose **Send with alert**. w11term rechecks the command and prompts and arms the alert before dispatch, including for queued and canary runs.

Turn on **Record full output** in the same review to choose a new text file before sending. The alert uses your search rule, and the recording retains marked output up to its size limit and saves host outcomes when the run settles. Cancelling the file picker leaves the command unsent. Scripts can use `submit-ssh-group-command --record-output PATH` and wait for the writer with `wait-ssh-group-run`.

Open **Saved alert rules…** in Live output or the send-with-alert review to save a named copy of the current query and matching options. Select its name to fill in the search for a new run. The preset uses the current view's host scope, and you choose when to arm or send. Saved rules are available across windows and restarts.

In **Send with alert…**, turn on **Alert if expected output is missing** to look for a confirmation line across the selected hosts. A verified match clears the alert quietly. If the run settles without a match, the Attention inbox reports either **Expected output missing** when capture completed for all recipients or **Could not verify expected output** when delivery or capture was incomplete.

Select **Require a match from every host** when each recipient needs to produce its own confirmation. Scripts can arm the same check with `submit-ssh-group-command --expect-output`. The inbox summarizes missing and unverified hosts at settlement. Open the notice to see which hosts fall into each group. Copied results, saved text and JSON reports, and the CLI run detail include each recipient's resolved check, including successful matches.

When a run settles, **Follow up on missing output** opens a blank group command for just the hosts that finished without printing the expected line, even if they exited successfully. Hosts that matched or had incomplete evidence stay out. If an affected host is hidden or its login changed, the draft stays untouched. Review the checked hosts before sending, or choose **Restore draft** to bring back your previous command and selection.

## Follow up on matching hosts

In **Live output…**, search for a message such as `No space left on device`. Choose **Prepare follow-up** to edit the original command with just the matching hosts selected. Check the count, replace the command with your next check and review the recipients before sending. **Restore draft** recovers the previous command and selection.

Each matching host counts once. Context lines never add recipients. **Pause output** freezes the set of lines you are searching. If the set of matches changes before you click, or a matching host is hidden, reconnected or no longer available, the draft stays untouched. A running command can still produce a draft. Normal prompt checks apply when sending.

## Record output

The run selector switches among retained submissions and keeps the text search, its options, and the selected host. If the selected host is absent from a run, the view stays scoped to that host until you select another. The destination opens in live mode. **Back to results** opens the selected run, and any original recording continues on its own run.

Choose **Copy shown output** or **Save shown output…** to share a plain-text excerpt of the active view, with source labels and newest lines first. The save dialog takes a snapshot when it opens. Paused views export the frozen lines that match the current filters.

In **Live output…**, choose **Record output…** to write that submission's host-labeled output to a new UTF-8 text file in arrival order. The recording starts with the retained lines and continues while the view is paused or another tab is focused. Missing or shortened lines are marked in the file. Choose **Stop recording** to finish writing and see the saved path.

Each SSH group recording is capped at 256 MiB, including its header and host outcomes. The file marks where capture reached the limit and reserves space for outcomes when the run settles. You can also choose **Stop recording** to save the outcomes known so far. Commands and live output continue after the cap. For CLI recordings, `--record-max-bytes` can set a smaller limit.

At the end of a recording, **Host outcomes** lists each checked host's delivery status and the shell result known at the time. A host still running when you stop is shown as running. For confirmed completions the file includes the exit code when the shell reported one.

After saving, choose **Show in File Explorer** to select the file or **Copy recording path** to copy its full path. If you save several recordings of the same submission, use the **Saved recordings** selector to revisit an earlier file from the results or the live output view.

Choose **Send options → Send and record…** beside the group command to attach a recorder before dispatch. Pick a new text file and w11term will recheck the command, checked hosts, and their prompts before sending. Cancelling the picker or choosing an existing file leaves the command unsent. If the checked scope changes while the file is being prepared, it records that no command was sent. The recorder saves automatically once every host finishes, rejects the send, or loses its connection, even while another tab is active. To finish sooner, choose **Stop recording** in the live output view.

## Inspect and export results

The submission progress bar and counts cover every recipient in the viewed run. Use **Filter submission results** to see waiting, running, successful, or attention-needed results. **Needs attention** includes nonzero exits, commands withheld or unconfirmed, and outcomes without a verified exit status.

Use **Search result recipients** to find recipients by profile, pane, or SSH address. Search ignores case and combines with the outcome filter. It follows you through earlier and later submissions in the same tab and clears on a new run or when you open a run from Attention. The table shows how many recipients match. **Interrupt selected** and **Prepare retry** use the matching results and the live roster scope.

Choose **Notify when run finishes** from **Run actions** on a pending submission to get one entry in the Attention inbox once all its hosts settle. The alert includes success and attention counts, and selecting it takes you back to the retained submission. If another application has focus, the owning taskbar button flashes. The results show when the notification is armed. Choose **Cancel run notification** from the same menu to disarm it while the run is pending.

Use **Sort submission results** to show the longest or shortest shell times first. The sort compares live elapsed time with completed durations. Ties keep their submission order and untimed results appear last. The sort stays with the group tab as you move between submissions. Exports keep the original submission order.

Choose **Load command** from **Run actions** on a previous submission to put its exact text back in the group editor. Edit it if needed, check the current host selection, then choose **Send** to run it. **Restore draft** recovers the text you were editing before loading from history.

Press **Ctrl+R** in an SSH host group, choose **Command library → Recent commands…**, or find **Recent group commands…** in the command palette to search the last 50 distinct commands submitted from this tab, newest first. Search matches the full command without regard to case. Press Enter to load the selected command as a draft or Esc to return to your current draft. The host filter and checked hosts stay as they are. Recent commands are kept in memory for the life of the group tab.

Press **F6** to enable fuzzy search in this picker. Try `gst ^git !debug` to find commands such as `git status` and exclude debug commands. Fuzzy matches are ranked by relevance, with the newest command first when ranks tie. Press **F1** or choose **?** for syntax help.

Choose **Prepare retry** to load the exact command and select original recipients with a confirmed nonzero exit or withheld delivery. The roster and result filters scope the selection to the hosts you can see. Review the command and checked hosts, then choose **Send** when the targets have fresh prompts. **Restore draft** also restores the previous host selection and roster filter. Unconfirmed delivery and exit outcomes remain available in **Needs attention** for inspection.

Choose **Command library → Saved commands…** or **Find saved command…** in the command palette to browse the library while the group is active. Search saved names with abbreviations and operators. For example, `^fleet flthlth !uptime` finds **Fleet health**. Press **F1** for examples. Choosing a command fills the draft for review, and **Restore draft** restores the previous text.

For [saved commands with placeholders](commands.md#saved-commands), choose **Fill…**, review the expanded line and select **Load into group draft**. You can still edit or restore the draft before sending anything to the hosts.

Choose **Command library → Save as command…** to add the draft to the shared library. Enter a name and choose **Save to commands**. The form shows the exact text it will save, and sending remains a separate action.

Choose **Copy results** from **Run actions** to copy the viewed submission as plain text, including every recipient’s delivery, execution and interrupt status. The report uses full output retained in each pane and labels any preview that stands in for expired output. Large reports shorten output to fit the clipboard while retaining every host’s status.

Choose **Save results…** in the same menu to write a UTF-8 report of the viewed submission. It includes every recipient and all retained output from completed commands, even when the roster or result filters hide a host. A host still running appears with its status at the time you opened the Save dialog.

When the result filters show a nonempty subset, use **Copy shown results**, **Save shown results…**, or **Save shown results as JSON…**. These reports keep the displayed recipient order, the original recipient count, and the run's dispatch settings and queue activity. Text reports identify the subset in their heading. JSON reports include `total_recipient_count`, with the shown hosts in `recipients`.

Scripts can find windows and live groups with `w11term-cli list-ssh-groups`, discover a window's saved group names with `list-saved-ssh-groups`, and launch a saved group with `open-ssh-group`. Use `get-ssh-group-roster` to check live selection and `wait-ssh-group-ready` to wait for verified prompts. Use `submit-ssh-group-command` with explicit pane IDs to send a shell line and get a run ID. Use `get-ssh-group-run` to inspect the run, `wait-ssh-group-run` to wait for final outcomes, or `save-ssh-group-report` to export a JSON or text report with captured output. [SSH group control commands](../control/groups.md#ssh-group-rosters-and-runs)

Command results, reports, and output recordings show the dispatch settings captured for that run. These settings stay with the run when you change the next draft. **Show queue activity** lists pauses, resumes, canary decisions, and stops with elapsed time since submission. Reports and completed recordings include the most recent 32 queue events and count any earlier events omitted.

Text and JSON reports include the known per-host times when you open the Save dialog. In JSON, `execution.elapsed_ms` is the running time for a verified running command and `execution.duration_ms` is the final time for a completed command.

**Save results as JSON…** exports the same snapshot for scripts. The document has `schema_version: 1`, a `submission_id` scoped to its group tab, `kind` (`command` or `environment`), `label`, `command`, and an ordered `recipients` array. Each recipient has `pane_id`, `name`, `profile`, `address`, and `command`. A command submission puts the shared command at the top level. An environment export puts the commands on the recipients.

- Command submissions include `dispatch_policy` with the numeric `parallel_limit` (null means unlimited), `interval_ms`, effective `stop_on_failure`, and a `canary` with its `pane_id` and `label` when selected. The canary field is null for a run without one. With an expiry configured, `queue_expiry_ms` gives the time allowed for unsent commands.
- When queue events exist, `queue_activity` contains an `omitted` count and an ordered `events` array with `elapsed_ms` and `kind` for each event.
- `delivery.state` and `interrupt.state` use `pending`, `sent`, `rejected`, or `unconfirmed`. A queued command uses `queued` until dispatch and `skipped` if removed before sending. A host skip in `queue_activity` carries its `pane_id`. A rejection includes `reason`. The `interrupt` field is `null` until an interrupt is requested.
- `execution.state` uses `awaiting_markers`, `awaiting_prompt`, `running`, `prompt_returned`, `completed`, or `unavailable`. A completed execution includes `connection_generation`, `command_id`, and `exit_code`. The exit code is `null` when the shell supplied none.
- `output.state` uses `complete` or `preview` with `text`, or `unavailable` with `reason`. A run without a completed capture has `output: null`. A complete, empty capture uses an empty `text` string.

## Compare results and follow up

Choose **Compare results…** from **Run actions** to group the viewed submission by exact captured output and verified exit code. Smaller groups appear first. Each distinct result shows its hosts, an output preview, and where its output first differs from the largest group. If sizes tie, the earliest group in the submission is the reference. Running commands, unverified exits, and results with only a truncated preview are listed separately. Use **Refresh comparison** to include results that arrived after opening the view.

For timestamped logs, select **Ignore timestamps** to group hosts by message and exit code. Hosts with identical messages and different exits stay separate. A merged group identifies the pane used for its preview. If you picked a reference host, the preview and differences use that host’s own output. **Refresh comparison** keeps the setting when timestamps are present. Clear the checkbox to restore exact groups from the same captures.

When two or more groups differ from the reference, choose **Prepare follow-up for all differences** to select their hosts together. For example, if three servers run the expected version and two others each report a different one, this selects both exceptions. Choose **Use as reference** to change which group to exclude. The selection respects **Ignore timestamps** and omits pending or incomplete results.

Every differing host must still be visible in the roster on its original SSH login. The editor loads your original command for review. Edit it and check the recipients before sending, or choose **Restore draft** to return to your previous command, filter and selection.

Choose **View differences** on a result to see added and removed lines against the reference group with original line numbers and both exit codes. Large differences show a bounded excerpt. Use **View full output** from the comparison to inspect a longer result in its command history. The detail view starts with the group’s timestamp setting. Changing it here affects the detail view, **Save full differences…** and new analysis previews. Going back preserves your groups.

Choose **Review SSH group differences** to ask your configured model about the two displayed results. The panes can share a host. The editable preview includes both exit codes even when the output matches. It uses the displayed timestamp setting and includes only numbered changes. Host labels and commands are omitted, but output itself can contain private data. Check and redact it before sending. Opening the preview neither sends a request nor runs another command.

Use **Back to SSH group differences** to revisit the original pair. Changing the input limit can rebuild an untouched preview while that comparison remains open. If the pair or timestamp setting changed, open a fresh review from the new view. Your edited or redacted text stays intact.

Use **Compare with earlier run…** on a completed host result to compare the same pane and SSH address across two retained runs. Pick the earlier run and choose **Compare output**. Both sides need complete output and a reported exit code. The view shows the two run IDs, command labels, and exit codes. Choose **Save full run differences…** to export the complete line changes.

Choose **Review SSH run differences** to open a draft comparing **Earlier** with **Current**. It uses the same timestamp setting, includes both exit codes, and numbers changes against the original output on each side. If the commands differed, add the relevant details to your question. The draft omits both command labels. Use **Back to SSH run differences** to return to the selected runs.

Choose **Compare runs…** from **Run actions** to see those changes across the entire group. The overview separates changes in output and exit status, hosts in one run only, and unavailable comparisons. Search by host label or SSH address and filter by classification. Choose **All hosts** to include identical results. Choose **Compare runs** again to refresh the captures. Open **View differences** on a comparable host for the detailed diff and return to the same filters when finished.

Choose **Prepare follow-up** to put the newer command into the group editor with just the changed hosts selected. The count follows the comparison’s host search, classification filter and **Ignore timestamps** setting. Hosts need comparable output from both runs and a change in output, exit status or both. If a recipient has reconnected or is hidden in the roster, the draft stays untouched.

Edit the command and review the checked hosts before sending. **Restore draft** brings back the previous text, filters and checked hosts. Preparing a follow-up sends nothing.

If the outputs differ and include a timestamp with a time zone, choose **Ignore timestamps** to compare messages. A leading timestamp such as `[2026-11-01T01:30:00-07:00]` and one following space or tab are skipped. Embedded times, extra spaces and exit codes still count. The overview updates the counts and filters on the captured results. **View differences** inherits this choice. You can switch back to exact text there without changing the overview. Changed lines retain their original timestamps in both the viewer and the saved report.

Use **Copy comparison** or **Save comparison as JSON…** to share the run labels, counts and every host classification, including hosts hidden by filters. The JSON report uses `schema_version` 1 and includes `earlier` and `current` runs, `ignore_timestamps`, `counts` and `hosts`. Each host entry identifies its pane, profile label, SSH address and classification. Exit codes are available when both runs provided comparable captures. An unavailable comparison includes a detail message.

Choose **Use as reference** on a result group when a particular host is the expected baseline. Refresh keeps that choice while the host still belongs to a comparable group. **Use largest group** restores automatic selection.

In the diff view, choose **Save full differences…** to write a UTF-8 report of the current comparison. It includes the command, both hosts and exit codes, and changed lines at full length. If the changed sections are too large to align, the report includes both full unmatched sections in source order.

Choose **Prepare follow-up** on a result group to return to the roster with the original command in the editor and that group’s visible, matching panes checked. The button shows how many hosts are in scope when the roster excludes some members. Edit the draft if needed, then use **Send to _n_ hosts** when the intended shells are ready. **Restore draft** brings back the previous draft, roster filter, and checked hosts.

While viewing a submission, choose **Interrupt selected** to send Ctrl+C to its selected hosts that still report the matching command as running. The result shows Ctrl+C delivery and the command’s eventual exit status separately. w11term uses each pane’s current keyboard mode.
