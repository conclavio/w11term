# Read, search and compare logs

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Save and reuse searches](#save-and-reuse-searches)
- [Pop out a snapshot](#pop-out-a-snapshot)
- [Timestamps and live logs](#timestamps-and-live-logs)
- [Copy and review entries](#copy-and-review-entries)
- [Bookmarks and timelines](#bookmarks-and-timelines)
- [Measure time across logs](#measure-time-across-logs)
- [Review an incident timeline](#review-an-incident-timeline)
- [Reopen and search logs from scripts](#reopen-and-search-logs-from-scripts)
- [Search and compare saved captures](#search-and-compare-saved-captures)

## Save and reuse searches

In SSH Health, saved logs, SFTP log previews and the detached reader, choose **Whole word** to skip partial matches. For example, `event 2` matches `event 2:` and skips `event 20`. The same rule applies to regular expressions, filters and **Pause on next match**. It checks the characters just outside the match, so punctuation in a literal such as `--pid` works too.

The **star** beside Find in SSH Health, saved logs and SFTP log previews opens the [same saved searches as terminal Find](search.md#find-text-in-one-pane). Use **Save current…** to name a pattern and its Regex, Match case and Whole word settings. Filter by name or text and select a search to use it. Removal requires confirmation and applies to the shared library. Use terminal Find to rename or update an entry.

When a log is paused, choosing a different search scans the current snapshot. In a live sidebar or SFTP log, it fills Find and clears the previous match filter or pending match pause. Following continues. Closing the library or choosing the same query leaves the current position and live settings alone.

Windows protects the name, pattern and search options for your account. The library does not store log lines, file paths or connection details.

## Pop out a snapshot

Choose **Pop out log snapshot** in a service log, the kernel journal or another Health log to open a resizable dark reader. The title identifies the service or container, including the PID when you opened the journal from a process. The reader opens at the exact lines you were reading and stays there by default. Turn **Wrap lines** on or off, select text, or choose **Copy page** for the displayed text without line numbers. Very long rows are previewed.

If a search match is selected on the visible page, the reader opens on that match with the same query, case, regex and whole-word options. Press **F3** to continue the search or **Esc** to see the page of results containing that match. Press **Esc** again to clear the reader’s filter and return to the original lines. Searching in either window leaves the other window where it was.

In the detached reader, choose the **star** next to the filter to browse, save or remove searches. Press **Esc** to close the library without disturbing the displayed lines. Using a different saved search pauses only this reader and searches its current snapshot. **Back** returns to the previous filter, page and selected match. **Forward** revisits the saved search. Editing or deleting a saved entry later does not change the search in this window’s navigation history.

Click any line number to read its full entry, including in filtered results or the lines around a match. This pauses a live reader. You can also highlight a line with **F3** or **Go to line** and choose **View full entry** beside **Copy page**. The reader wraps the retained text and opens at the part containing the match. Use **Previous part** and **Next part** for long entries. **Copy full entry** copies all parts together. Entries over 1 MiB stay in preview. **Back to log**, mouse Back or **Esc** returns to the previous page and highlight without using a history step.

Choose **Explain full log entry…** in the reader to prepare an editable analysis in the original window. It includes one numbered entry across all parts with the displayed timestamp. Even with **Format JSON** on, the draft uses the original text. The window title, path, filter and nearby entries stay out of the draft. Check the entry itself for secrets before sending. The action does not send anything or connect a shell. If the entry and its labels exceed 1 MiB, the reader explains why it cannot make a complete draft.

Use **Return to reviewed log entry** in the analysis heading or the toolbar Back arrow to return to that reader. It restores the original search, line, JSON view, part and in-entry match. Your later reader location stays in Back history. The reader keeps up to 16 analysis positions in memory. Closing it or resuming its live stream retires those links.

After a reply, open another full entry in the same reader and choose **Attach full log entry to follow-up** (paperclip). Your question stays in place and the new evidence needs a fresh review. If you already edited or removed that record, the attachment withholds the original. Only one attachment can be staged at a time.

When a reply cites a reviewed row, choose **Cited evidence** and its **log line** to reopen that entry in the same reader, including its search and position. The reader shows the original local text, which can include information you removed from the request. The return arrow still opens the first entry.

To time a request, open its first entry and choose the clock **Measure from this entry**. The reader shows signed seconds from that point, even if you filter out the first entry. It uses the UTC offsets in leading timestamps, so an hour repeated at the end of daylight saving time still measures correctly. A dash (—) means the line has no recognized timestamp with an offset. The extra column stays out of searches and ordinary copies.

Choose **Time from line** to jump to the reference and **Back** to return. Set a different reference by opening another entry and choosing its clock. Choose **Clear time reference** or resume live following to hide the column.

To share the full search result, open the arrow beside **Copy page** and choose **Copy all matching lines** or **Save all matching lines…**. Both include complete matching lines across all pages in file order, even text beyond a preview. They skip surrounding context. With a reference set, **Copy all matches with elapsed times** and **Save all matches with elapsed times…** include the reference line number and timestamp, then each match’s original line number, signed time difference and text separated by tabs.

If the copy exceeds 1 MiB, the clipboard stays unchanged. Use **Save** from the same menu to write up to 256 MiB of UTF-8 text with Windows line endings. Saving uses the detached reader’s filter and timestamp format, pauses live updates, and leaves the clipboard alone. A canceled or failed export leaves the destination untouched.

For a JSON object or array, choose **Format JSON** in the full entry to see the nested fields on separate lines. A short journal prefix can precede the payload. Formatting preserves the order of fields, duplicate keys, escapes and numeric precision. **Copy original** copies the retained line with the selected timestamp format. Clear **Format JSON** to return to the original part and highlight. The option appears only when formatting changes the display and fits within 64 nesting levels and 1 MiB.

Press **Ctrl+F** in a full entry to search just that entry. Enter literal, case-sensitive text up to 1 KiB. Search spans all parts, including matches that cross a part boundary. **F3** and **Shift+F3** step through occurrences and wrap around. Switching JSON formatting runs the same search on the text you see. **Esc** clears this search and restores your part. Press **Esc** again to return to the log with its original filter.

To trace a request ID across the snapshot, enter it in **Find in entry** and choose **Find in log**. The reader looks for that exact case-sensitive text in the captured lines using the selected clock. Whitespace added by **Format JSON** exists only in the entry view. If the search finds nothing, the entry stays open. Press **Esc** to cancel a search in progress. After a successful search, **Back** restores the entry, its display mode and the occurrence you were reading. Mouse Forward revisits the results.

Click an underlined request, correlation, trace, span or transaction ID to find its value throughout the captured log. For example, clicking `Req.abc-123` in `"request_id":"Req.abc-123"` also finds `requestId=Req.abc-123`. The search is literal and case-sensitive. **Back** restores the entry. This works locally without opening a URL or changing the clipboard. The reader links up to 24 complete IDs per part. Use **Find in log** for other values.

If the sidebar was following a live log when you opened the reader, choose **Follow sidebar** to watch the newest 32 lines in the larger window. Both views share one SSH stream. **Pause reader** freezes only this window. Paging, editing the filter or jump field, and copying a page also pause the reader. Resuming clears the reader’s search and navigation history and catches up to the latest entries.

When the original follow session stops, the reader shows **Sidebar follow ended**. A live reader keeps the final entries, including the line that triggered **Pause on next match**. A paused reader keeps its place. To follow a different log or a restarted stream, pop out a new reader.

**Filter all lines** searches the retained snapshot, including indexed files, using the timestamps shown. **Match case** and **Regex** are optional. Search skips indexed rows longer than 64 KiB and reports how many were skipped. The four navigation buttons page through the log or the matches. Clearing the filter returns to your previous position.

The reader highlights the first matching text on each result line in cyan. Choose **Show context** to read the surrounding log without clearing your search. Only the active match stays highlighted, with up to two preceding lines. The arrows now step between individual matching lines, and the footer shows the match count and original line number. **Back to matches** restores the exact filtered page you started from.

In the detached reader, **Ctrl+F** focuses the filter. **F3** opens context at the first result on the displayed page. Use **F3** and **Shift+F3** to move forward and backward through matches, wrapping at either end. **Esc** returns to the results, then clears the filter on a second press.

Press **Ctrl+G** to enter a destination and **Ctrl+Enter** to jump. With a filter active, enter `#25` to open the 25th matching line in context. Each matching line counts once. **Esc** shows the results page containing that match. A plain `25` always means original line 25.

To investigate a pause, filter for a request ID or event. **Gaps** lists up to five of the longest intervals between consecutive matching lines in file order, across all result pages. Choose **Start** or **End** to see that line in context. **Back** returns to your previous view. Missing or reversed timestamps and skipped oversized rows break the sequence. The menu appears when at least one gap reaches a millisecond.

Use the **Back** and **Forward** arrows beside the title or the corresponding mouse buttons to retrace line, timestamp and match jumps. Back restores the filter, match and surrounding lines you left. Each detached reader remembers up to 32 locations independently of the sidebar and other windows. Paging through results and failed jumps leave that history alone.

Enter an original line number and choose **Go to line**, or paste a timestamp and choose **Go to time**. A time such as `2026-06-30 17:05` uses the Windows time zone. Include the offset for a repeated hour, for example `2026-11-01T01:30:00-07:00`. You can also paste a timestamp with brackets or a journal offset such as `+0000`. The reader finds the earliest timestamp at or after that instant across the retained log. A successful line or time jump clears the filter and highlights the entry in context. If the jump fails, the current page and filter stay in place.

## Timestamps and live logs

**Windows local timestamps** is on by default in these viewers. The timestamp at the beginning of each log line uses the offset that Windows applies to that date and keeps any fractional seconds. Turn the option off to view or copy the server's original timestamp. Search uses the timestamps currently displayed.

In these log viewers, choose **Follow log** to see the latest 200 entries and subsequent output on a separate SSH channel. **Pause follow** freezes the displayed text for reading and search. Searching or moving to an earlier page also pauses the stream. Following again loads the current recent tail. The live buffer keeps the newest 2,000 lines, up to 256 KiB, and marks when older text has dropped out. [journalctl follow](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html) · [Docker log follow](https://docs.docker.com/reference/cli/docker/container/logs/)

When you open a system, kernel, service or single-container log directly from **Services** or **Containers**, switching to another shell on the same SSH connection keeps the recent log in place. A live follow continues on the same channel, including its filter, pause rule and detached readers. A paused log stays paused. **Back** reloads the list for the focused pane.

This also works for combined [Compose project and service logs](docker.md). Each container keeps its original channel and status. Once the new pane shows the running log, you can close the original shell. Leaving the viewer or switching to another SSH connection stops the streams, even for the same host.

If you load a historical range directly in one of these viewers, another shell on the same SSH connection keeps the completed capture, time range, page and search results. Paging and searching use the existing local copy. **Refresh** reads the same interval again. A separate login to the same account starts fresh. Process-specific views, related journals, open range editors, failed requests, pending reads and action reviews do not transfer.

To watch a subset of a busy log, enter text or a regex while following and choose **Show only matching live lines**. The funnel shows the latest 32 matching lines with their original numbers and keeps watching for new ones. Check **Hide matches** to suppress repeated messages such as health checks and show the latest 32 other lines. This only changes which lines you see. **Pause on next match** still watches for the search text. **Show all live lines** or editing the search restores the full retained log.

**Pause follow** in a filtered view highlights the last visible line in the full log. To inspect a different entry, use **Go to line** with any retained line number, including hidden ones. **Find** pauses and searches the entire retained log. **Save filtered lines…** writes a numbered text report of all retained lines in the filter count, including those beyond the 32-line preview. The report freezes when the dialog opens. In **Hide matches** mode it omits the query itself. **Save log snapshot…** still includes the hidden lines.

To catch a specific event, enter text or a regex while following and choose **Pause on next match** beside the search box. The viewer stops at the first new complete matching line, highlights it, and keeps the preceding entries available for paging or export. The search uses the selected case and timestamp settings and skips shortened lines. **Cancel pause on match** or changing the query or search options keeps the stream running. The search stays on Windows and pausing leaves your interactive shell connected. Scripts can [wait for a new SSH log line](../control/logs.md#wait-for-a-new-ssh-log-line) without opening the viewer. The [Attention inbox](alerts.md) gets one SSH alert with the matched line number.

Choose **Time range…** in a log viewer to query older entries. **From** includes its time and **Before** excludes its time. Enter dates and times in the Windows time zone, or paste a timestamp such as `2026-11-01 01:30:00 -07:00`. Keep the offset when the clock repeats an hour to distinguish the two occurrences. The returned range is stored in a local temporary file. You can jump to the first or last page and search across the snapshot. Lines over 64 KiB are shortened in the viewer and skipped by search. The text export includes their full contents. A range request has a 30-second deadline and a 128 MiB output limit. Narrow the range if the host returns too much data. An unsuccessful refresh leaves the previous result available. Choose **Recent logs** to return to the tail or resume following. [journalctl time filters](https://www.freedesktop.org/software/systemd/man/latest/journalctl.html) · [Docker log time filters](https://docs.docker.com/reference/cli/docker/container/logs/)

Under **Time range…**, use **Quick range…** to load the last 15 minutes, hour, or 24 hours, or choose **Today** for entries since the start of the current Windows calendar day. Refreshing a preset reloads the same absolute interval. Choose the preset again to include newer entries.

To investigate a matching log entry, highlight it with **Find** or **Go to line**, then choose **Time range… → Quick range… → Around a timestamp…**. If the highlighted line starts with a recognized timestamp, **Event time** shows it in Windows local time with its offset and any fractional seconds. You can edit it or paste another timestamp. Opening the editor and cancelling makes no SSH request.

**Load range** opens the page containing the closest timestamp and highlights that line. Ties go to the earlier timestamp, then to the first matching line in the capture. **Refresh** keeps the event time. Ordinary ranges and captures without recognized timestamps open on the last page.

The default span is five minutes. Enter a total duration such as `30s`, `5m`, `2h` or `1d` and choose **Load range**. For a seven-second span the query starts three seconds before the event’s whole second and ends four seconds after it. Switch to **From and before…** to recover your manual bounds before submitting. [Capture the same window from the CLI](../control/logs.md)

After loading a range, use **Time range… → Quick range… → Previous time window** or **Next time window** to move by the same elapsed duration. For example, moving forward from 10:00–10:05 loads 10:05–10:10. The two windows share a boundary without repeating entries. These choices use the displayed result, even if you edited the fields or another request failed. A choice disappears if the full window would fall outside the supported dates.

To check what else happened during that interval, select the clock beside the timestamps, **Other journals for this time window**. Choose **System journal** or **Kernel journal**. The new view uses the displayed bounds and keeps any boot and severity filters applied to the original result.

For example, find a container restart and open the kernel journal. The closest entry to your highlighted timestamp appears with its distance from the event, such as **120 ms before event**. If you opened the first log around a specific time, the second journal uses that exact time even if the first log only found a nearby entry. Highlight another timestamped line to investigate it instead. **Back** returns to your original page and search match without fetching it again. Return there before opening another related journal.

Use the **Save log snapshot** button next to **Time range…** to write a UTF-8 text report with the SSH endpoint, log source, and every line retained when you open the dialog. The report uses the timestamp format selected in the viewer and includes the loaded time range or any limits that affected retained live output. Search and paging leave the export scope unchanged. Live follow continues while the dialog is open.

After **Find** returns results, choose **Save matches…** beside the match count to save only the matching lines from the whole search. The text report includes the source, search options, and the line numbers and timestamp format shown in the viewer. This also works when searching a saved snapshot offline.

Choose **Show matches** to browse the matching lines by page in SSH Health or in a saved snapshot. **Longest gaps between matches** lists up to five positive gaps across all results when the matching lines have usable timestamps. Select a line number to see where the gap started or ended. Untimed matches, backward timestamps and skipped oversized entries interrupt the measurement. Select a result to open its original log context. **Back to matches** returns to the same results page. Line numbers include earlier dropped entries, and changing the search or timestamp display clears the results.

From the results list, **Save with context…** exports the whole search with up to three lines before and after each match. The UTF-8 report labels each row as a match or context and includes overlapping lines once. Surrounding text over 2 KiB is marked as shortened. Matching rows keep their full captured text, and all rows use the selected timestamp display.

In SSH Health and saved log snapshots, type a line number and press **Enter** or choose **Go to line** to return to an original line from an export. SSH Health and saved snapshots use the displayed line numbers, including the original numbering when earlier live output was dropped.

After a jump, use the **Back in log** and **Forward in log** arrows to revisit up to 32 positions in the current snapshot. These include page changes, matches, bookmarks, and jumps to a line or time. Returning to a match restores its place in the current search. If the query has changed, the old line stays selected without replacing your new query. Refreshing the snapshot or starting live follow clears the history.

In SSH Health, saved log snapshots and SFTP log previews, the mouse Back and Forward buttons retrace these same jumps. They stop at the ends of the log history and stay inactive while searching, reading a page, showing the match list or following live output. Use the title-bar **Back** arrow to leave a Health log or **Close log** to return to the SFTP folder.

With the cursor in **Find** in an SSH Health log or saved snapshot, press **Enter** to search and move to the next matching line. **Shift+Enter** starts from the last match or moves to the previous one. Both wrap at the ends. Searching pauses a live follow.

In SSH Health and saved logs, enter a timestamp and press **Enter** or choose **Go to time**. The viewer searches the whole capture and keeps the current page visible when no entry qualifies.

## Copy and review entries

In a detached reader, **Copy page** copies the displayed previews without line numbers. The arrow beside it offers **Copy page with line numbers**, which keeps the original line numbers even in filtered results.

When a line is highlighted, the same menu offers **Copy line number** and **Copy full entry**. The latter reads the retained line from the snapshot with the current timestamp format, including text beyond the on-screen preview. It adds no header or line number. Entries over the 1 MiB clipboard limit leave the clipboard unchanged. If you copy something else while the reader fetches the entry, the newer copy wins.

Choose **Copy log entry** when a line is highlighted to copy the SSH endpoint, source, original line number, and displayed entry as plain text. For saved snapshots, the copied reference also includes the local path.

**Explain log entry with OpenRouter…** beside **Copy log entry** opens an editable draft for a highlighted SSH Health log entry, including saved snapshots. Pause live follow first. The draft includes up to three lines on each side from the current page. Use **Trim context** to keep a smaller range or just the selected line. Review the numbered excerpt for secrets and add your question before sending. To compare another event after the reply, highlight it in the same capture and choose **Attach log line … to follow-up**. If a repeated line differs from the version you shared, its original text is withheld in the new draft. The analysis tab keeps a local view of the source next to the conversation. Expand **Cited evidence** to jump to the original lines referenced by the model, including text redacted before sending.

For live journal and SFTP reviews from a direct SSH shell, the pane name returns to the original session. At a fresh shell-integration prompt you can review and insert a suggested command, press Enter yourself and attach the result to a follow-up. Saved log files have no shell target.

For an entry inside a saved comparison, the viewer and copied text identify the archive, the saved **Before** or **After** side, and the embedded filename. The clipboard includes the local archive path. **Save bookmarked excerpts…** uses filenames only, so the shared Markdown omits local folders.

In a live SSH Health log, highlight a line and choose the bookmark icon beside **Copy log entry**. Pick a snapshot destination and enter a bookmark name in the same dialog. The snapshot captures the retained lines, and **Find saved log bookmark…** can take you back to that entry later. SSH Health stays on the live log.

## Bookmarks and timelines

In a saved log, highlight a line with search, **Go to line**, or **Go to time**. Open **Log bookmarks** to name the line and return to it later. Jump to a bookmark to highlight it, then choose **Edit highlighted bookmark** to rename or remove it. Bookmarks are stored on this PC and follow byte-identical copies of the snapshot.

Use **Find saved log bookmark…** in the command palette to search labels, snapshot filenames, SSH sources, and original line numbers. Opening a result verifies the snapshot before jumping. If the file moved or changed, choose **Locate matching snapshot…** and open a byte-identical copy to jump to the line and update the bookmark’s location.

When you bookmark a line inside a saved comparison, the picker shows the `.w11log` filename and the saved **Before** or **After** side. If the archive moves, use **Locate matching comparison…**. w11term checks the selected log’s contents before opening the line. Opening a standalone copy of the same log also updates its bookmark location.

Use `w11term-cli list-ssh-log-bookmarks pair.w11log --side after` to see the same bookmarks in a script. The import and export commands accept the same `--side` option, so you can share bookmarks for one log in a comparison.

Choose **Save bookmarked excerpts…** under **Log bookmarks** to share the bookmarked lines as Markdown. The report includes the original line numbers, bookmark names, and up to three lines before and after each bookmark. Overlapping excerpts share a single copy of each line. Timestamps use the viewer’s current format.

Under **Log bookmarks → Bookmark files**, use **Export bookmarks…** to save a `.w11bookmarks` file containing labels, original line numbers, and the snapshot fingerprint. Share it alongside the log snapshot. On another PC, open the matching snapshot and choose **Import bookmarks…**. Import adds missing bookmarks and keeps local labels on lines already bookmarked.

Scripts can list, export, and import the same bookmarks without opening a window. [Offline bookmark commands](../control/logs.md#exchange-saved-ssh-log-bookmarks)

Choose **Build SSH log bookmark timeline…** in **Diagnostics → More diagnostic file actions** to turn bookmarked lines across several saved snapshots into an incident report. Timestamped entries appear in chronological order, followed by entries without a timestamp. Each entry keeps its label and original line and opens against the verified snapshot. [Offline timeline builder](../control/logs.md#build-a-timeline-from-saved-ssh-log-bookmarks)

Reopen the report from **Diagnostics overview → Open saved diagnostic…**, **Recent files**, or with `w11term --open-health-log PATH`. Add `--line N` to open a saved snapshot at an original line number from a report. The read-only viewer indexes the exported text and can search the full snapshot offline. By default it displays timestamps in the viewing machine’s Windows time zone. Clear **Windows local timestamps** to see the exact timestamps saved in the file.

## Measure time across logs

Choose **Gaps** beside the page count to jump to either end of the five longest delays between consecutive matching events across all pages in the loaded report or search batch. The menu appears when there is a positive interval of at least a millisecond. Ties favor earlier entries. Missing or backward timestamps exclude that pair. A gap describes the current results, so unrelated log activity may have continued during that time.

In an SSH log search or bookmark timeline, expand a timestamped event and choose the clock beside **Open original log line**. Each result now shows signed seconds from that event alongside the local timestamp. Negative values occurred earlier. A dash means the entry has no usable timestamp. Offsets account for time zones and daylight saving changes. Differences between machines can also reflect clock skew.

Choose **Time from event** to jump back to the reference. If the filter hides that event or it is outside the loaded batch, the jump is disabled and the offsets stay visible. You can measure from a different event or use **Clear timeline time reference** to hide the offsets. Starting a new search resets the reference. The measurement is local to this view and does not change exports or the time origin of a model review.

In a saved timeline, use **All times** next to the reference to limit results to **±5 s**, **±30 s**, **±5 min** or **±1 h** around that event. Both endpoints are included. The window applies to the whole saved report, including other pages and files. Only timestamped events that also match your text filter appear. Choose **All times** again to keep the reference and remove the time limit. Clearing the reference also removes the time limit. Neither action clears your text filter.

**Save matching entries as Markdown…** includes only the matching rows and identifies the window by event number and duration. **Save as Markdown…** still exports the entire saved timeline. The model review uses the currently visible page within the window.

## Review an incident timeline

Open a saved search or bookmark timeline, filter it if needed and select the event you want to investigate. Choose **Review timeline page with OpenRouter…** beside the page count. The editable draft includes only the current page of up to 12 events. Each row identifies the original timeline entry, source number and log line. Offsets are relative to the first timed entry on this page. Untimed events are marked **time unknown**. The selected event is marked even when its timestamp is missing.

To compare **two specific events**, set a [time reference](#measure-time-across-logs), then expand another timestamped event and choose **Review timeline pair with OpenRouter…** beside the clock. Both events must match the current filter in the same loaded report. They can be on different pages. The new draft lists the reference first at zero, followed by the selected event with its signed offset. It omits intervening rows. This starts a fresh review of the original local messages, so check both for sensitive values even if you redacted them in a previous conversation.

Source numbers identify snapshot files. Multiple files may come from one host. The draft excludes bookmark names, query and filter text, source paths, SSH metadata and surrounding lines. It includes up to 2 KiB per matching log message, which can reveal more than the short list preview. Check for secrets, addresses and hostnames in the messages themselves. Edit the draft and review it before choosing **Send reviewed request**. Opening the draft neither sends data nor connects to a server.

If the answer cites an event such as `[event:2]`, expand **Cited evidence** to bring that entry into view on the original timeline. Its locally displayed message can include text you removed from the draft. The link preserves your follow-up question. It does not open a file or contact the server. A filter can hide cited rows. Clear it to see those links again. Links require the same timeline to remain open.

To ask about an event outside the original page or pair, select it on the same timeline and choose **Attach timeline event** beside your follow-up. The draft adds only that event and keeps your question. Its time is relative to the first timed event in the original draft, so an earlier event can have a negative offset. If the original page had no timestamps, the draft reports that there is no common time origin.

Edit the message, choose **Review follow-up**, then **Send reviewed request**. **Remove timeline event** discards the attachment before sending. Events already included in a draft you sent are excluded from the attachment choices, including rows you edited or removed. This prevents accidentally bringing back a redacted message.

## Reopen and search logs from scripts

Use `w11term --open-health-log journal.txt --at-time '2026-11-01T01:30:00-07:00'` to open the earliest timestamped entry at or after an incident time. Include a UTC offset to distinguish repeated local times. With no offset, the command interprets the date and time in the Windows time zone. [Saved-log launch and receipt](../control/diagnostics.md#open-ssh-diagnostics)

Use `w11term-cli search-ssh-log journal.txt --regex 'request .* failed'` to search a saved snapshot without opening a window. It returns matching lines as JSON with the original line numbers you can pass to `--line`. Add `--context 3` to include nearby entries in the reply. [Saved log search options](../control/logs.md#search-a-saved-ssh-log)

Use `w11term-cli search-ssh-log pair.w11log --side after 'request failed'` to search one log inside a saved comparison. Change `after` to `before` for the other log. You can search the archive directly even if the original files have moved.

If the counts match but events happened in a different order, run `w11term-cli compare-ssh-logs pair.w11log --first-difference`. It reports how many entries matched in sequence and where the two logs first diverged. [Find the first difference in log order](../control/logs.md#find-the-first-difference-in-ssh-log-order)

In the Windows comparison viewer, expand **Log order and step timing**. Choose the document icon beside the first difference to inspect the original line. **Return to SSH log comparison** keeps the result open. The scan uses the applied filter and grouping across all retained entries, independent of the count category and sort order.

The viewer also shows the largest delay and speedup between consecutive matching entries. The line numbers beside each duration open the start and end of that step in the original log. Timing stops at the first difference. Missing or backward timestamps reduce the number of timed steps.

To find a slow retry even when the messages match, run `w11term-cli compare-ssh-logs baseline.txt incident.txt --first-difference`. The [step timing report](../control/logs.md#compare-elapsed-time-between-matching-log-entries) shows where the time between consecutive messages increased or decreased most. It compares only the matching part of the two runs.

For a regression test, run `w11term-cli check-ssh-logs baseline.txt incident.txt --max-step-delay-ms 250`. This permits each gap to grow by up to 250 ms. The check returns 0 on success, 2 for a slowdown over the limit and 1 for a comparison error or incomplete evidence.

Open a match with `w11term --open-health-log-comparison pair.w11log --side after --line 42`. Use the side and original line number from the search result. **Return to SSH log comparison** takes you back to the pair.

To see the individual requests behind a grouped row, use `w11term-cli search-ssh-log pair.w11log --side after --exact-message 'request * failed'`. The search applies the saved grouping rule to each entry and returns the original request IDs.

## Search and compare saved captures

In **Diagnostics**, choose **More diagnostic file actions** → **Search saved SSH logs…** and select up to 32 snapshots. Search for text or a regex, optionally within a time window. The timeline merges timestamped hits in chronological order. Select a hit to see nearby lines or open its source at the original line. Use **Save timeline…** or **Save entries…** in the **Export** menu to keep the current batch and its context in a reopenable report.

Use the **star** next to the search field to save or load a pattern with **Regex**, **Match case** and **Whole word**. Loading a pattern keeps the selected snapshots and time range. Choose **Search SSH logs** when ready.

When a timeline includes its search settings, choose the **pencil** beside the query to edit them. A new run reads the linked snapshots from the beginning, even if the saved report shows a later page or has no more hits. Use **Back** to return to the saved page, selection and time reference. The original report stays unchanged. To load only later hits with the original settings, choose **Continue SSH log search**.

Use `w11term-cli search-ssh-logs journal.txt app-log.txt 'request failed'` to look for the same message across several saved logs. Add `--from` and `--before` for an incident window, using Windows-local times or explicit offsets. Add `--timeline` to read one chronological sequence across the captures, and add `--context 3` to include source lines around each hit. [Multi-file search options](../control/logs.md#search-several-saved-ssh-logs)

Save a timeline page with `--timeline --output-file incident.w11timeline`. Open it in **Diagnostics** to browse the hits and their saved context, then jump to an original log line and return to the report. Use **Filter timeline entries** to narrow the saved rows by bookmark label, message, source filename, or SSH endpoint. Enter a label or source abbreviation, combine terms, or exclude a term with `!`. Choose **Export → Save matching entries as Markdown…** to share the active filter, its hits across all pages, and the sources they reference. **Continue SSH log search** uses the filters stored in a new report to load more hits from the original snapshots. If a snapshot moved, use **Timeline sources → Locate…**, then **Export → Save relinked copy…** to keep the updated path. Use `w11term-cli resume-ssh-log-timeline incident.w11timeline` to continue from a script. Choose **Export → Save as Markdown…** to share the recorded entries, bookmark labels, and saved context in an incident report. Choose **Save portable bundle…** in the same menu to share the timeline with its snapshots. Open the bundle through **Open saved diagnostic…** and choose where to restore it. [Timeline scripting and export](../control/logs.md#search-several-saved-ssh-logs)

Select **Include saved bookmarks** when saving a portable timeline to carry the bookmarked lines with the snapshots. Restore puts each verified `.w11bookmarks` file next to its matching snapshot. In the restored timeline, expand **Timeline sources** and choose **Import bookmarks** for that snapshot. Import verifies the file again and keeps any conflicting labels in your local collection.

Select a timestamped hit and choose **Open another source at this time…** to check a related captured log. w11term verifies the saved source and opens its earliest timestamped line at or after the hit. The viewer shows both times in the Windows time zone. **Return to SSH log timeline** restores the selected hit and page. Use `w11term-cli correlate-ssh-log-timeline REPORT --entry N` to collect the corresponding entries from all saved sources. [Timeline scripting and export](../control/logs.md#search-several-saved-ssh-logs)

In the same menu, choose **Compare all sources at this time** to see the matched lines and time offsets together. The comparison shows each source's latest available timestamp when its capture ends before the selected hit. Open a matching line for more context, then return to the comparison or the original timeline. The comparison's export icon saves the displayed evidence as a Markdown report you can share.

Use **Compare saved diagnostics…** to open two SSH log snapshots as Before and After. Select the document icon beside either filename to open the complete saved log, even if all messages are unchanged. The comparison groups identical messages after removing valid leading timestamps and shows new messages, missing messages, and changes in frequency. Choose **All changes** in the category picker to search all three types together. That view labels each result by how it changed.

**Filter messages** searches every page in the selected view and defaults to case-insensitive literal matching. Choose **Regex**, **Match case** or **Whole word** as needed. The **star** opens the shared Find library. Loading a search fills the filter and preserves literal spaces. Press **Enter** in the filter field or choose **Apply** to update the results. Exports use the last applied filter. Clear the field and apply again to see every result. In **Message grouping**, press **Enter** in the grouping regex field to apply just that rule.

Expand a message and choose **Open Before** or **Open After** to highlight its first occurrence in context. For repeated messages, select **Last occurrence** to jump to the final match in file order. The displayed line numbers change for both snapshots. Timing shifts still compare the first entries. **Back** restores your page, category, filter, expanded message, and occurrence choice. The capture summaries show the source, time range, and any dropped, shortened, or oversized lines. Diagnostics keeps the pair in recent comparisons. You can also launch `w11term --open-health-log BEFORE --compare-with AFTER`.

Choose **Largest change first** under **Sort** to rank the matching messages by the absolute difference between their Before and After counts. Equal changes are ordered by message text. The sort covers every page, including in **All changes**.

Choose **Last occurrence first** to work backward from the end of After. Messages found only in Before follow, starting with the last one in that file. This works with missing or out-of-order timestamps. Expanding a repeated message selects its final occurrence by default. Clear **Last occurrence** to inspect where it began.

Inside an opened Before or After log, use the arrows beside **Occurrence** to step through every repeat of the compared message. The arrows follow the original file order and use the grouping rule from the comparison. Each stop highlights the original entry with its surrounding lines. Find keeps its own search and position.

Under **Message grouping**, enter a regex that matches variable parts such as request IDs, then choose **Apply**. w11term replaces each nonempty match with `*` after removing the leading timestamp, then compares the resulting messages. **Open Before** and **Open After** still show the original lines. Clear the regex and apply again to compare messages by their original text. Markdown reports record the applied regex, and reopenable comparisons save it alongside the original snapshots.

Use **Export log comparison** to save Markdown or JSON. **Export all changes** includes every category in message order. **Export current results** includes all pages of the selected category in the chosen sort order and records the applied filter and its options. Both formats include the source order, capture coverage, and time range in the viewing machine’s Windows time zone. Each bound includes its own date and offset, including across a daylight-saving transition. [JSON report fields](../control/logs.md#ssh-log-comparison-json)

Run `w11term-cli compare-ssh-logs BEFORE AFTER` or pass a `.w11log` bundle to produce the same JSON offline. [CLI options and JSON fields](../control/logs.md#ssh-log-comparison-json)

Run `w11term-cli ssh-health-log --pane ID --output-file snapshot.txt` to capture logs from an already connected SSH pane. Add `--kernel` for kernel records. Use `--last 15m` for an elapsed window or `--today` for the Windows client's local calendar day. Pass `--command-id` and its connection generation to use the time window of a completed shell command. The capture uses a separate SSH channel and leaves the window and sidebar alone. Log entries and range bounds use the Windows client’s time zone by default, with the offset for each date. The output opens in Diagnostics and works with the offline comparison and check commands. [Capture options](../control/logs.md#capture-ssh-log-snapshots)

Add `--boot BOOT_ID` to either a system journal or `--service UNIT` capture to select a Linux boot. You can pass the boot ID from a saved SSH Health history directly. Add `--invocation ID` to a service capture to select a single run by its ID in SSH Health service details.

Use `w11term-cli check-ssh-logs` in CI to limit new or missing messages and increases or decreases in message frequency. [Exit codes and capture coverage](../control/logs.md#check-ssh-log-limits)

To catch a change in startup sequence, run `w11term-cli check-ssh-logs startup.w11log --require-same-order`. Use `--filter` to focus on the steps that matter. Exit code 2 flags a difference. Exit code 1 signals a failed check or insufficient evidence, including a filter that matched neither log.

Choose **Save reopenable log comparison** from the same menu to save one `.w11log` file with both original snapshots in the displayed Before and After order. From a script, use `w11term-cli compare-ssh-logs BEFORE AFTER --archive --output-file comparison.w11log`. The file includes the full log contents. Open it offline with **Open saved diagnostic…**, from recent diagnostics, or with `w11term --open-health-log-comparison PATH`. You can still open a changed message in its source snapshot. [Bundle options](../control/logs.md#save-an-ssh-log-comparison-bundle)

Log comparisons and offline OOM journal reports use private scratch storage under w11term’s standard local Windows data directory. When a process first needs this storage, it reclaims verified scratch files from abandoned w11term runs in bounded batches. Running captures and viewers keep their scratch files until they finish.

Use `w11term-cli unpack-ssh-logs comparison.w11log --output-dir recovered` to recover the original Before and After snapshots for other tools. The receipt records which original name belongs to each file and any saved grouping rule. [Bundle options](../control/logs.md#save-an-ssh-log-comparison-bundle)
