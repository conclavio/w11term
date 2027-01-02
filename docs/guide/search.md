# Find panes and search terminal text

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Find a pane](#find-a-pane)
- [Search across panes](#search-across-panes)
- [Find text in one pane](#find-text-in-one-pane)
- [Go to a scrollback position](#go-to-a-scrollback-position)
- [Retrace scrollback jumps](#retrace-scrollback-jumps)
- [Bookmark scrollback](#bookmark-scrollback)
- [Save or clear scrollback](#save-or-clear-scrollback)

## Find a pane

Use **Ctrl+Shift+P** or **More → Find → Find pane…** to search terminal panes in every window in the same w11term instance, including panes in other tabs and hidden splits. Search by title, name, profile, position, or SSH `user@host`. Find pane supports the palette's search operators. For example, `Window 2 ^build !staging` searches only Window 2 for build panes and excludes staging. Press **F1** or choose **?** for syntax help. Use the arrow keys or hover over a match to preview its live viewport, including terminal graphics. The preview preserves each pane’s grid size and focus. Screen readers can read the last two nonblank preview lines. Press Enter or click a result to bring its window forward and focus that pane. Escape returns to the pane you were using.

Find Pane accepts ordered-letter abbreviations such as `bldout` for **Build output**. Combine an abbreviation with an SSH address or port to narrow the results. Whole-query literal matches appear first.

Highlight a different pane in **Find pane** and press **Ctrl+Enter** or choose **Compare selected pane with active pane**. The comparison opens in your current window. It uses the active pane as the reference and the highlighted preview as the second capture. The other window can stay minimized. Closing the comparison returns you to the original pane, and any reference you previously pinned stays in place unless you pin a new one.

Choose **Refresh both** to compare the same two panes again after their output changes. The dialog keeps your changed-line filter when differences remain. If either pane is empty, unavailable, prompting for credentials or on a new connection, you can still inspect and save the previous comparison. Refreshing leaves pinned snapshots unchanged.

With an SSH pane highlighted, press **Ctrl+Shift+C** or use the copy icon to copy `user@host:port` for Quick Connect. The search stays open and the target window stays where it is. This also works when choosing a destination in **Move pane** or finding a host in a group. **Ctrl+C** still copies selected text in the search field.

In **Find pane** or **Move pane**, search by a folder reported by an SSH, PowerShell or WSL shell. Try `ops@conclav.dev /srv/logs` or `C:\src\w11term`. Folder matches use literal text and ignore case. The path appears in the result when it explains the match. A directory report for a different SSH host is ignored.

Start a **Find pane** or **Move pane** search with `ssh:here` to show only panes sharing the current SSH login, including those in other tabs and windows. A second login to the same host stays separate. Try `ssh:here logs` or `ssh:here Window 2`. The list updates as shells join or leave the connection. To search for the literal text instead, use `'ssh:here`.

Use `addr:here` in **Find pane**, **Move pane** or **Find tab** to include separate logins with the same SSH user, host and port, even across profiles. Try `addr:here is:unread` in **Find pane**. Hostnames ignore case. Usernames must match exactly. This works without a shell folder report. From a local shell the filter returns no matches. Use `'addr:here` to find the literal text.

Start **Find pane**, **Move pane** or **Find tab** with `cwd:here` to find shells working in the same folder across windows. Try `cwd:here logs` or `cwd:here Window 2`. Both shells must report their current folder. SSH matches require the same user, host and port, even across separate logins. Use `ssh:here cwd:here` to limit results to one login. WSL matches stay within the same distribution. Local Windows paths ignore case, while Linux paths preserve it. Results follow folder changes while the search is open. Use `'cwd:here` to search for those words literally.

Choose **Find panes with unread alerts** in the command palette or assign `find_unread_panes` under **Settings → Keyboard**. You can also start **Find pane** or **Move pane** with `is:unread` to see the unread alert count for each pane across windows, including panes hidden by zoom. Try `is:unread Window 2` or `ssh:here is:unread ssh:connected` to narrow the results. Counts update while you search. Searching and focusing a pane leave its alerts unread. SSH group notices stay with the group. Use `'is:unread` to find a literal title.

<a id="recently-used-panes"></a>**Recently used panes…** opens **Find pane** with `is:recent` filled in. Assign `find_recent_panes` under **Settings → Keyboard** for quick access. Results stay in visit order as you type. Try `is:recent ssh:here` for other shells sharing your SSH login, `is:recent is:unread` for recent panes with alerts, or `is:recent Tab 2` for one tab. Clear the prefix to search all windows. To find a title containing the literal text, enter `'is:recent`.

The list includes open shells previously focused in this window. Closing a pane or replacing its session removes that visit. From a utility tab such as Settings, the most recent shell appears first.

Use `is:watched` to list panes waiting for a matching line, output, silence or command completion. The picker shows each one-shot watch and updates as watches fire or are canceled. Try `is:watched quiet`, `is:watched Tab 2` or `ssh:here is:watched`. To search for the literal text, use `'is:watched`.

Use `notify:any` in **Find pane** or **Move pane** to see panes with [automatic alerts](alerts.md#watch-output-commands-and-disconnections). Use `notify:failed` for failed commands, `notify:long` for long commands or `notify:disconnect` for SSH disconnects and recoveries. Each result shows the enabled rules and the minimum duration in seconds where applicable. The list follows live overrides across windows. Command rules apply only while the shell is connected. The disconnect rule stays visible during a reconnect.

Use `is:line-watch` to [manage matching line alerts](alerts.md#watch-output-commands-and-disconnections) or `notify:match` for recurring line alerts and their minimum intervals. One-shot line watches also appear under `is:watched`. The pattern stays private. In Find Pane, use the bell beside a result to stop its line watch without switching panes. With two or more eligible results, the top bell offers to stop the filtered set.

Combine rules to require all of them. Try `ssh:here notify:failed notify:long` or `notify:disconnect ssh:offline`. Use `'notify:long` to search for that literal text.

Start **Find pane** or **Move pane** with `has:status` to see live program reports across windows. Use `is:waiting` for requests for input, `is:working` for running jobs, `is:paused` for paused progress, `is:error` for errors or `is:done` for completed work. Try `is:waiting approval`, `is:error Tab 2` or `ssh:here is:working`. Results follow the status shown for each pane and update while the picker is open. These filters use reported states, so an ordinary shell prompt or a pane named “Error” does not count. Start with an apostrophe to search for a literal filter name.

Use `ssh:all` in **Find pane** or **Move pane** to see SSH connections and their current states across windows. `ssh:offline` finds disconnected, stopped and failed sessions. `ssh:pending` shows queued connections, initial logins and reconnect attempts. Narrow it to an exact state with `ssh:connected`, `ssh:queued`, `ssh:connecting`, `ssh:reconnecting`, `ssh:disconnected`, `ssh:stopped` or `ssh:failed`. Add a host, profile or position, for example `ssh:offline prod` or `ssh:pending Window 2`. The list updates even when the remote shell is silent. Selecting an offline result takes you to the pane without starting another connection.

After a network interruption, try `ssh:interruptions` in **Find pane** or **Move pane**. Each open SSH pane that lost a connection appears once, most recent disconnect first. The second line shows when it dropped in Windows local time, how long recovery took and the total number of disconnects. Manual disconnects count too. Failed first logins stay out of this list, and retries during the same outage count once.

Use `ssh:down` to find panes still waiting for recovery, including ones retrying, or `ssh:restored` to see those that reconnected. Try `addr:here ssh:down` for the current SSH address or `ssh:interruptions prod` to watch matching panes recover without changing the search. This works with disconnect alerts turned off.

In **Find pane**, use the circular arrow beside a disconnected result to **Reconnect** in place. During an automatic retry delay the same button offers **Retry now**. The search stays open and your active shell keeps its place, even when the result belongs to another window. In `ssh:offline`, the row disappears when login starts. Use `ssh:all` to watch it connect or `ssh:prompt` to find a sign-in request. Clicking the row itself or pressing Enter still just opens the pane.

These buttons appear only in SSH status searches for direct shells. A saved startup command, durable session or game attachment still uses its own launch path. If the session changes before the click reaches its window, refresh the search or use the new row.

When two or more matching shells have exited, check the panes to reconnect together or choose **Check all** across every results page. **Reconnect checked** starts fresh sessions in place, with up to four logins at once across these batches. The number on the button includes checked panes on other pages and in other windows. **Clear checks** or editing the search clears the selection.

Only the exits you checked can restart. A new failure in the same pane needs a new check. Panes already retrying keep their scheduled retries and individual **Retry now** buttons. Try `ssh:interruptions` to watch the sessions recover or `ssh:prompt` to find those that need your attention.

**Last reconnect** shows the current state of the checked panes, even when they leave the offline results. Choose the summary to see those panes and the back arrow to restore your search. A prompt counts as **awaiting input**. An unavailable pane may have closed. These counts reflect later changes too, including another disconnect.

Reopen **Find pane** in the window that started the reconnect and type `ssh:batch` to revisit that set. Try `ssh:batch ssh:prompt`, `ssh:batch ssh:offline` or `ssh:batch prod`. This window remembers only the pane IDs from its last checked reconnect until you close it or start another batch. Restarting one pane leaves the set intact.

Use **Find SSH prompts** or start **Find pane** with `ssh:prompt` to locate sessions waiting for host-key verification, sign-in or a key passphrase. Press Enter to focus the pane and review its dialog. The search never answers a prompt. Results use fixed labels and omit challenge text, fingerprints and key paths. `is:waiting` continues to search for input requested by running programs. You can assign `find_ssh_prompts` under **Settings → Keyboard**.

Run **Show SSH connections** or **Find offline SSH panes** in the command palette to start one of these searches. Type a host or profile to narrow the results. Both actions accept optional shortcuts under **Settings → Keyboard** (`find_ssh_connections` and `find_offline_ssh`).

Run **Show pane activity** or **Find panes waiting for input** from the command palette to open **Find pane** with `has:status` or `is:waiting` already filled in. Edit the query to narrow it. Press Enter to visit the highlighted pane or Escape to stay where you are. Both actions start unassigned in **Settings → Keyboard** (`find_pane_activity` and `find_waiting_panes`).

Use **Focus next waiting pane** or **Focus previous waiting pane** to jump directly to another program asking for input in this window. Both commands follow tab and split order, wrap around, and skip the current pane. They leave approval requests unanswered. Paused progress alone does not count. Assign `focus_next_waiting` and `focus_previous_waiting` in **Settings → Keyboard** if you want shortcuts.

## Search across panes

Choose **More → Find → Find in all panes…** to search terminal text across tabs and splits in every window in the same w11term instance. Type a word or phrase to see each matching pane, its match count and an excerpt from the first match. Results in other windows show their window number. The search includes retained scrollback and words split across soft wraps. In an alternate-screen application it searches the current screen. Use Up and Down to choose a pane. Enter brings its window forward and opens its Find bar at the displayed match, where you can step through the other occurrences. Escape returns to your original pane and scroll position. You can assign **Find in all panes** a shortcut under **Settings → Keyboard**.

To investigate the hosts showing an error, search for a phrase such as `No space left on device`. In the list of matching panes, choose **Group matching SSH panes → Open temporary SSH group**. Review the number of panes and addresses first. The [group](groups.md) includes matching, connected SSH shells in this window across all result pages. Each matching shell appears once, even with many hits. Separate matching shells at the same address are separate recipients. If a connection changed, refresh with **F5** and review the new results.

Opening the group leaves your saved profiles unchanged and runs nothing. Use **Roster actions → Check SSH Health…** to check the selected hosts. Review the checked panes before sending any commands.

Press **F3** or **Shift+F3** to preview the next or previous match in the highlighted pane. The excerpt and position update without scrolling the terminal. Navigation wraps at either end. Press **Enter** to open that exact occurrence.

Press **F4** or select **Show surrounding lines** to preview the highlighted match. The **±2** menu sets how many lines to show on each side. Choose zero for the matching line alone, one, two (the default) or five. **Shift+F4** cycles these sizes for the current search. The preview joins soft wraps, masks concealed text, and highlights the matching line. Use **Up** and **Down** to change results or **F3** to step through hits in the same pane. **Esc** or **F4** returns to the list at the same hit. **Enter** opens the match. Use **F5** to refresh if the terminal rewrote the matching row.

Choose **Copy surrounding lines** inside the preview to copy the match line and its neighbors as plain text. The copy includes complete lines even if the preview shortens them, preserves blank lines and omits line numbers. **Ctrl+Shift+C** still copies just the match.

To check what changed around a message, open **Compare surrounding lines → Use as pane text reference**. Pick another result, adjust the line count if needed, then choose **Compare surrounding lines → Compare with pane text reference**. Each side uses the complete lines from its own preview, without the number column. The [comparison](capture.md#compare-pane-snapshots) opens in this window and leaves the clipboard untouched. Close it to return to the selected hit.

When a pane has several matches, press **Ctrl+Enter** or choose **List matches in this pane** to see a page of excerpts from it. Use **Up**, **Down**, **Page Up** and **Page Down** to browse. **Enter** opens the selected occurrence. **Escape** or the back arrow restores the original list of panes and the preview you left there. Editing the search or pressing **F5** returns to results for the selected scope. If the pane changes and the original match is no longer there, refresh the search.

Use the copy icon or **Ctrl+Shift+C** to copy just the bold match as plain text. You get the original spelling from the displayed result, including for case-insensitive and regex searches. The search stays open. If the match itself exceeds the 16 KiB preview limit, copying is disabled. **Ctrl+C** still copies selected text in the search field.

To widen a search you already have open, choose the panes icon beside the arrows in the Find bar, use **More → Find → Find in all panes…**, or press your assigned shortcut. The wider search starts with the current text and the **Match case**, **Regex** and **Whole word** settings. Edit it freely and press Escape to return to the original search.

The **star** in Find in all panes opens the same saved searches as the Find bar. Save a query here or reuse one in the current scope. Your pane filter and newest-first setting stay in place. A saved query never chooses a host for you. Press **Esc** in the library to return to the same results and selection without rescanning.

With the Find bar closed, select a phrase and open **Find in all panes** to search for it literally. This works with mouse selections and keyboard copy mode and reads the text directly from the terminal. Soft wraps are fine. A selection with a hard line break, an oversized selection or no selection leaves the field empty. The wider search ignores options from a closed Find bar.

Use the scope selector or press **F7** to cycle through **All windows**, **This window**, **This tab**, **This pane**, **This SSH login**, **This SSH address**, **This profile** and **This folder** when available. The search runs again with the same text and options. **This tab** includes every split, even when one pane is zoomed. **This pane** shows a list of occurrences in just the focused split. Starting **Find in all panes** normally selects **All windows**.

Choose the **bell** beside the scope to watch new matching lines across the displayed number of live shells. This includes panes with zero matches so you can catch the first error. Choose a single alert per pane or set a minimum repeat interval of 10 seconds, 1 minute or 5 minutes per pane. Changing or closing the search leaves the watches running. Each alert takes you back to its own pane and line.

Only panes in that scan can be armed. Existing line watches stay in place. A moved, reconnected, unavailable or unresponsive pane can reduce the confirmed count. Press **F5** to refresh. To see pending one-shot watches use `is:watched` in Find Pane. For repeated watches use `notify:match`. Use **Cancel matching line notification** in the relevant pane to stop a watch.

Press **F8** or use the arrow beside the scope to switch between oldest and newest matches first. This changes the order within each pane and keeps the panes in place. **Newest first** starts with the latest 10,000 matches per pane. Open the match list to keep browsing earlier results. Opening a result preserves that range in the Find bar, where the arrows still follow screen order. **Ctrl+Enter** reopens the list at that match with the same ordering.

**This folder** appears when the active shell reports a valid directory. It uses the same matching rules as `cwd:here` and searches the entire retained history of each matching pane, including output from before it entered that directory. If either shell changes folders, press **F5** to search again. Losing the active folder report leaves the scope selected and the search paused until you refresh or choose another scope.

**This SSH login** searches the retained text of shells sharing your connection across tabs and windows. Separate logins to the same address stay out of the results. If a shell disconnects, its old match won’t switch you to a replacement session. Use **Refresh** to search the current set of shells.

**This SSH address** searches across windows for SSH panes with the same username, host and port. It includes separate logins, different named profiles and Quick Connect sessions. Hostnames ignore ASCII case. Usernames are case-sensitive. Press **F5** to pick up new panes at that address. If the starting session is replaced, choose the scope again to search from the new session.

**This profile** searches panes opened from the same named local or SSH profile in any window. It includes independent SSH logins with the same username, host and port. Other profiles at that address stay out of the results. The profile scope appears in panes with a profile. Both SSH scopes appear in SSH panes.

Press **F5** or choose **Refresh** to include later output. The list or preview stays on the same occurrence, even if newer output changes its number. If the line was overwritten or left scrollback, **Previous match unavailable** appears. The search selects the first available hit in the same pane, or the first remaining pane if necessary. Refresh leaves the terminal views alone until you open a result.

Turn on **Match case** for case-sensitive matching or **Regex** for a regular expression. **Whole word** excludes matches next to Unicode word characters such as letters, digits, combining marks and underscores. These settings carry over to the selected pane’s Find bar. Queries accept up to 4,096 UTF-8 bytes, and results show `10,000+` when a pane contains additional matches. Regex search skips logical lines larger than 64 KiB and flags panes with incomplete results.

## Find text in one pane

Find searches the current pane’s retained history and visible screen. It starts with a case-insensitive literal search using Unicode lowercase matching. Turn on **Regex** for patterns such as `error\s+[0-9]+`, or **Match case** to distinguish uppercase and lowercase. Matches can span a line wrapped by the terminal and stop at a hard newline. Enter and Shift+Enter move between highlighted matches. Escape closes Find and restores terminal input.

Find, search excerpts, `find-text`, **Notify on next matching line**, pane previews and Windows screen readers treat text concealed with SGR 8 as blanks. A selection that includes concealed text leaves the search field unchanged. Full scrollback exports and terminal recordings can still contain the original text.

In the Find text box, press **Up** for an older search and **Down** for a newer one. Down past the newest search restores the draft you were editing. Each pane remembers up to 16 distinct queries with their **Match case**, **Regex** and **Whole word** settings. Navigate to a match or close Find after the results appear to keep a search. Invalid expressions and unedited selections stay out of the list. History lives in memory until the pane closes.

For a query you want to keep, choose the **star** in Find → **Save current…**, give it a name and press **Enter**. The search can have zero matches. Open the star in any terminal pane, filter by name or pattern, and click a result or press **Enter** to restore the exact query and all three options. **Esc** goes back without applying a search. Use the trash button and **Confirm removal** to forget one.

To distinguish several patterns in live output, enter one in Find, open the **star** and choose a color under **Keep highlighted in this pane**. Press **Esc** twice to return to the terminal. For example, mark `error|failed` with **Regex** in coral and `recovered` in mint. Each color keeps its own Find options. You can mark a valid query before the first match arrives. Hover over a colored **×** to check its pattern or click to clear that color. Choosing a new color for the same search moves it. The most recently added color wins where patterns overlap.

For a quick mark, select a word or trace ID and run **Toggle selected text highlight** in the command palette. It uses the first free color for an exact, case-sensitive literal. Repeat with the same text to remove that mark. When all four colors are busy, clear one in Find or use **Clear pane highlights**. Both commands have optional shortcuts (`toggle_selection_highlight` and `clear_pane_highlights`) that also work during keyboard copy mode. The selection must be visible and fit on one logical line, including soft wraps, within Find’s 4 KiB limit.

In the pane’s saved searches, click the **circle** beside a search or press **Ctrl+Enter** to highlight it without changing your current Find query. A filled circle shows the active color. Toggle again to remove it. A highlight keeps the pattern and options you chose, even if you later edit or delete the saved entry.

These four colors stay in memory. Clearing them, reconnecting or closing the pane removes them. They do not change copied text or control-pipe screenshots. A background scan uses complete logical lines in the visible area and up to 10,000 matches per color. Scroll to show the whole line if an end is outside the viewport. The usual 64 KiB per-line regex limit applies.

Up to 64 named searches are shared across sessions in `find-searches.dpapi` in the w11term data folder. Windows protects the names, patterns and options for your account. Only explicit saves go into this file. It contains no match output, pane identifiers or connection details.

Use the pencil to rename a search. To revise the pattern, adjust it in Find first, open the star and choose the pencil beside the saved version. Review both patterns, select **Use current Find query and options**, then **Save changes**. Leaving that box clear keeps the original pattern and options. If another window changed the saved search first, reopen the library to review its latest version.

Select a filename or error code and open **Find in scrollback** to search for it. Mouse, keyboard copy mode, and accessibility selections work. Find uses the selected text literally, including punctuation, and keeps the pane’s **Match case** setting. A single line can wrap across several displayed rows. With no eligible selection, Find restores the pane’s previous query and options. **Find next** and **Find previous** continue the previous search.

Turn on **Whole word** to find `error` in `error: denied` while skipping `errors` and `error_count`. It also works with regular expressions, terms starting with punctuation like `--debug`, and **Notify on next matching line**. A soft wrap never creates a word break. Opening Find from a selection clears **Regex** and **Whole word** so you can find that exact text again.

Under **Settings → Keyboard**, you can change or clear **Find in scrollback**, **Find next**, and **Find previous**. For example, clearing **Find next** gives the default F3 key back to the terminal application. The command palette shows the current assignments. Enter and Shift+Enter also navigate while the Find box is open.

In the Find text box, press **Ctrl+Up** for the oldest match or **Ctrl+Down** for the newest. **Up** and **Down** alone still recall previous searches.

For long logs, Find keeps up to 10,000 matches at a time. **Enter** and **Shift+Enter** move through the full retained history, wrapping only at the very last or first match. The number and scrollbar marks describe the current set. **More on both sides** means there are earlier and later matches. **Ctrl+Enter** opens the current set at the highlighted result, and **F4** opens its surrounding lines. If the output changes before the list opens, refresh the search.

Queries accept up to 4,096 UTF-8 bytes. The match count refreshes as output arrives, and `+` indicates more than 10,000 matches. If a pattern is invalid, the Find bar shows the reason as you edit. Regex search skips logical lines larger than 64 KiB and shows when the results are incomplete. Ordinary scrolling stays anchored to retained rows as new output arrives.

When a pane has scrollback, drag the scrollbar at its right edge to browse history, or click the track above or below the thumb to move one page. Drag to the bottom to follow new output. The scrollbar uses the pane's existing padding and preserves its column count. Assistive technology can use the focused terminal's UI Automation Scroll pattern to read the position, page through history or jump to a percentage.

While Find is open, **click a yellow mark** to select a match on that row. The orange mark and Find counter follow the selection. If several matches start on the same row, the first is selected. Press **Enter** to continue from there. **Esc** keeps your place and **Shift+Esc** returns to where you opened Find.

Pink marks beside the track locate captured output from commands that exited with a nonzero status. Click one to jump to that output, or use **Previous failed command** and **Next failed command** in the command palette. These marks are on by default and can be hidden under **Settings → Interaction**.

When browsing history in the focused pane, choose **↓ Live** on the status bar to return to the latest output. The number shows how many rows are below your view, including output already there when you scrolled up. Narrow panes show the arrow alone. Hover for the count, or use **Ctrl+Shift+End**. Other panes stay where you left them.

To see what produced a match, press **F8** in the Find box or choose **Find copy options → Open command for match**. [Command history](history.md) opens at that occurrence in the completed command’s output. Choose **Return to pane** to resume the same search. The optional `inspect_command_in_view` shortcut works here too. An explicit Find binding on F8 takes priority.

This needs shell integration and retained output that still agrees with scrollback. If a match falls in a prompt, crosses two commands or belongs to output that was overwritten, Find stays open and explains why it couldn't locate the command.

To adjust a match before copying, press **Ctrl+Shift+X** in Find or choose **Find copy options → Select match in copy mode**. The [keyboard copy mode](controls.md#keyboard-copy-mode) shortcut follows your remapping. Find closes with the matched text selected, including soft wraps. Extend the end with the arrow keys, press **x** to adjust the other end, or use **Shift+V** to select whole rows. Press **y** to copy or **Esc** to leave the clipboard unchanged.

In that selection, **n** or **F3** selects the next match. **Shift+N** or **Shift+F3** selects the previous one. The Find shortcuts follow your keyboard settings. Type **3n** to advance three hits. Each step replaces the selection with the complete match, even after you adjusted an endpoint. Navigation continues past 10,000 matches and wraps at the ends of the search. If new output arrives, you can still move among unchanged results in the current set. Reopen Find to load another set from the updated buffer.

Press **Ctrl+Enter** in **Find in scrollback** to browse results in one pane. With multiple matches you can also click the match count. The list opens at the current occurrence and keeps your search options. Move with **Up**, **Down**, **Page Up** or **Page Down**. Press **Enter** to reveal the selected match or **Esc** to return to the original Find bar. You can edit the query in the list without changing the original search until you choose a result.

The list and surrounding lines preview load more matches as you go. For example, **Down** on match 10,000 selects the next hit, even if its number in the new set is 1. The arrows stop at the ends of the log. **F3** and **Shift+F3** wrap at those ends. If the starting hit changed, press **F5** to refresh.

Press **F4** in the Find box to preview the lines around the current match. When there is one match, you can also click **1 / 1**. Use **F3** or **Shift+F3** to inspect another match and **Shift+F4** to change the number of nearby lines. Press **Enter** to jump there. **Esc** or **F4** returns to the original Find occurrence. A shortcut assigned to F4 that works in Find takes priority.

In **Find in scrollback**, choose **Copy current match** or press **Ctrl+Shift+C** to copy the selected occurrence as plain text. For example, searching for `id=[0-9]+` with Regex on and Match case off can copy `ID=123`. Soft wraps add no newlines. Concealed cells contribute spaces. Matches larger than 64 KiB leave the clipboard unchanged. **Ctrl+C** copies selected text in the search field.

Open the arrow beside the copy icon for **Copy current line**, **Copy all matching lines** or **Save all matching lines…**. Each log entry appears once in screen order even if it wraps or contains several matches. Repeated entries on separate lines stay separate. Both routes mask concealed text and trim trailing spaces.

To extract a list of values, open **Find copy options → Only matching text**. For example, enable **Regex** and search for `job-[0-9]+`. **Copy each match** puts each job ID on its own line in screen order, including multiple IDs in the same log entry. **Copy unique matches** keeps the first occurrence of each exact spelling. With case-insensitive search, `JOB-7` and `job-7` stay distinct.

**Save each match…** and **Save unique matches…** write the same plain text to a timestamped UTF-8 file and leave your clipboard unchanged. Both copy and save include offscreen matches outside the current set. Unique lists support up to 100,000 distinct values. A skipped regex line or an exceeded size limit stops the entire export.

To extract part of a match, put parentheses around the field in your regular expression. For example, search for `job-(?<id>[0-9]+)` and choose **Only matching text → Group 1 · id → Copy group 1** to get just the numbers. Each of the first eight capture groups has copy, save and unique options. Empty groups and groups that did not match are skipped. If no values remain, Find leaves the clipboard unchanged.

To keep related fields together, use **Only matching text → Copy capture table** or **Save capture table…**. For example, `task=(?<name>\w+)(?: pid=(?<pid>\d+))?` produces a row for each task and leaves the PID cell blank when the line has no PID. The tab-separated table includes the first eight groups in pattern order, using each group name or **Group N** as its header. Empty and unmatched groups keep their column. Repeated matches keep their own rows.

The table uses the original spelling from the terminal. Control characters are escaped. Values that could start a spreadsheet formula or a quoted field get a leading apostrophe. Use the individual group actions for plain values.

Use **Copy match counts** or **Save match counts…** to see which values recur most often. The plain text has two tab-separated columns, **Count** and **Value**. Ties keep their first-seen order. To count status codes across different requests, search for `status=([0-9]{3})` and choose **Group 1 → Copy counts for group 1**. Each occurrence counts, even when a line contains several matches.

For a quick look, choose **Only matching text → Browse match counts…** or **Browse counts for group 1…** in a capture group. The list is a snapshot. Type to filter by literal text, use ↑/↓ or Page Up/Page Down, and press **Ctrl+Shift+C** to copy one value. **Share** is the percentage of all occurrences in the snapshot, including rows hidden by the filter.

Press **Esc** to go back to your original search. **Enter** or a click starts a case-sensitive literal search for the chosen value anywhere in the same pane. Press **Up** in Find to recall the previous pattern and its options. You can copy a value longer than Find’s 4,096-byte query limit if it fits on the clipboard.

Choose **Pin counts as reference** to keep the complete snapshot in this window, even if you have filtered the list. Run another command, or open Find in a different pane, and browse its counts. **Compare with pinned counts** shows only changed values, ordered by the size of the change. Exact spellings are compared, and missing values count as zero. The filter applies to the comparison without changing either snapshot.

**Show current counts** returns to the latest list. **Clear pinned counts** releases the reference. The pin stays in memory until cleared or the window closes, separately from a pane text reference.

In the count view, **Export counted values** copies or saves all listed rows across every page, respecting your filter. Choose **Copy listed counts** or **Save listed counts…** for the count and value. In a comparison choose **Copy listed changes** or **Save listed changes…** for the before count, current count, signed change and value. Both formats are tab-separated plain text with headers. The text uses the full values even when the display shortens them. The clipboard limit is 1 MiB and the file limit is 32 MiB.

For a log error with useful details nearby, open **With context (2 lines each side)**. Copy the current line, copy all matches, or save all matches with up to two lines before and after each hit. Wrapped lines count as one. Overlapping excerpts share their common lines. A line containing `--` separates excerpts when rows were skipped. These choices apply once. The usual copy and save actions still include just the matching lines.

To compare two logs, search the first pane for a pattern such as `error`. In the same menu, choose **Compare matching lines → Use as pane text reference**. Search the second pane and choose **Compare matching lines → Compare with pane text reference**. The [comparison viewer](capture.md#compare-pane-snapshots) shows only matching lines, including matches above the viewport. Each side is a fixed snapshot of up to 256 KiB. The label identifies the source pane and omits the query.

To compare the output around an error, choose **With context (2 lines each side) → Use matches and context as reference** in the first pane. Search the second pane and choose **Compare matches and context** in the same submenu. Each side includes nearby lines only when you ask for them. Context and gap markers count toward the 256 KiB limit. Pinning replaces the current pane text reference and leaves the clipboard alone.

Copying and saving all matches cover the entire retained buffer, including results outside the current set. The clipboard holds up to 1 MiB. Saving captures up to 32 MiB as UTF-8 before the dialog opens and leaves the clipboard alone. If a regex skips a long line, or the text exceeds the chosen limit, the operation stops without writing a partial result.

In the same dropdown, **Explain current line with OpenRouter…** opens just the selected logical line. **Explain all matching lines with OpenRouter…** collects matching lines in screen order, including offscreen matches. A line with several hits appears once. Concealed text becomes spaces. The search expression and unrelated rows stay local.

Choose **With context (2 lines each side) → Explain current line with context…** or **Explain all matches with context…** to include nearby output in the editable preview. Check neighboring lines for secrets. The request explains that some lines provide context and that `--` can mark omitted output. It leaves out the search expression.

Check the editable [analysis preview](analysis.md#select-evidence-and-run-follow-up-checks) for secrets and add a question. The model gets a reminder that intervening output can be missing. Nothing goes to the clipboard or the model when the draft opens. Use the source pane link to return to Find. If the full capture exceeds 1 MiB or a regex skipped lines, narrow the search or choose a single line.

To add more evidence to an existing conversation, return to its source pane, search again and choose **Attach to follow-up → Current line** or **All matching lines** from the same arrow. This submenu appears after a reply when the pane and connection still match and the draft has no pending attachment. Edit or redact the lines and review your follow-up again. Your question stays in place.

To include nearby output in a follow-up, choose **Attach to follow-up → Current line with context** or **All matches with context**. The attachment keeps its own label when you save and reopen the analysis.

## Go to a scrollback position

Open **Ctrl+Shift+P → Go to scrollback position…** in a pane with scrollback. Pick a preset or type a position. The preview shows where the top of the pane will land. **Enter** jumps and **Esc** cancels.

| Input | Destination |
| --- | --- |
| `250` | 250 screen rows above live output |
| `-20` or `+20` | 20 rows up or down from the starting position |
| `0%`, `50%`, `100%` | Oldest retained row, halfway down the scrollbar, or live output |
| `0` | Follow live output |

Wrapped lines count as multiple rows. The preview uses the scrollback available when you opened the picker. New output leaves the chosen row in place unless you choose live output. If the row expires or the pane reconnects, reopen the picker to choose from the new range. Use **Jump back in scrollback** to undo a jump.

## Retrace scrollback jumps

Look for the **←** and **→** arrows in the focused pane’s status strip after a jump. Hover over an arrow to see how far its destination is from live output. The arrows stay in place when **↓ Live** disappears, so you can return from live output with one click. Narrow splits keep the command palette and keyboard actions available. The title bar and mouse Back and Forward buttons still navigate tools and panes.

Use **Jump back in scrollback** and **Jump forward in scrollback** in the command palette to revisit positions in the focused pane. Both commands start unbound. Assign them in **Settings → Keyboard**. For example, jump from the live prompt to a bookmark, then to a failed command. Back returns to the bookmark. Back again follows the latest output, even if more arrived while you were reading.

Bookmarks, command output, prompt jumps and explicit jumps to the start or live edge leave a return position. Close Find with **Esc** to keep the result as one jump, or **Shift+Esc** to return without changing the history. Scrolling and dragging the scrollbar leave history alone. A new jump after Back replaces the forward path. Keyboard copy mode has its own jump history.

Each pane keeps up to 64 positions in each direction in memory. The history stores row numbers, skips evicted lines and cannot cross a reconnect, history clear or screen reflow.

## Bookmark scrollback

While **Find in scrollback** is open, the star beside the bell marks the start of the selected match. A filled star removes the line’s bookmark. The shortcut assigned to **Toggle scrollback bookmark** does the same while Find has focus. Your search and scroll position stay in place. If resizing puts several marks on one row, use bookmark search to edit them separately.

Use **Toggle scrollback bookmark** in the command palette to mark the current cursor row or, while viewing history, the top visible row. Click a blue mark at the outer edge of the scrollbar, or use **Previous bookmark** and **Next bookmark**. Run the toggle again at the row to remove the bookmark. Each pane holds up to 256 marks and keeps them with retained text as the window resizes. They expire when their rows are discarded or when the terminal connection resets.

Choose **Find scrollback bookmark…** to search the focused pane’s bookmarks by their line previews or row positions. Try `^deploy dplalph !omega` to find a marked line beginning with Deploy that matches the abbreviation for Deploy Alpha and excludes Omega. Literal matches rank ahead of abbreviations, and equally ranked marks appear newest first. Concealed terminal text is omitted. Press **F1** or choose **?** for syntax help, **Enter** to jump to the highlighted result, or **Esc** to return at the current scroll position.

Choose **Find bookmarks across panes…** in the command palette to search the current window’s tabs and split panes. Each result shows the marked line, pane number, SSH destination when available and row position. Combine words from the line with a profile, pane name or tab title. For example, `^deploy omega palette-ssh` narrows a list of deployment checkpoints to one profile. Search leaves your panes in place. **Enter** switches to the source pane and reveals the mark after the terminal confirms it still exists. **Esc** keeps your current view. Press **F5** or choose **Refresh bookmark search** in either picker to update the excerpts and positions after new output or a resize. Refresh keeps your query and stays on the original connection in a focused search.

Give a marked line a name in either search with **F2** or the pencil button. Press **Enter** to save, **Esc** to discard the edit, or save an empty name to keep just the mark. The trash button removes just that bookmark, even if two marks share a row after resizing. The terminal text, active pane and current query stay in place. Names appear beside the original line and can be searched separately, so `^rollout palette-ssh` finds a mark named “Rollout gate” in that profile. Names stay local to the pane and expire with the marked text.

In either bookmark search, select a result and press **Ctrl+Shift+C** or choose **Copy bookmarked line**. This copies the whole retained line, joining soft wraps and leaving out the bookmark name and pane details. Concealed cells become spaces. You can copy from a background pane without switching to it. If the marked text changed, press **F5** to refresh. Blank lines and lines over 1 MiB leave the clipboard alone.

To collect several checkpoints, filter the bookmark list and open the arrow beside Copy. **Copy all listed lines** copies the retained lines in result order across all pages. **Copy listed bookmarks as Markdown** adds pane numbers and any names you gave the bookmarks. The search expression, pane titles and connection details stay out of the headings. Each mark contributes one line, even if two marks now share a line after resizing. Check the content for sensitive information before sharing.

To copy a continuous section of output, filter the list to **two bookmarks in the same pane** and choose **Copy between bookmarks**. The clipboard gets both complete lines and everything between them in terminal order, even lines that do not match the filter. Soft wraps join back together and concealed text stays hidden. This works without shell integration. The copy stops if the range changed or exceeds 1 MiB.

When the two bookmarks are hard to find with one filter, select either one, open the arrow beside Copy and choose **Start range here**. Change the search and select the other bookmark in that pane. The range follows the highlighted row, even when the first bookmark is hidden by your filter. Listed actions still use only the filtered list. **Clear range start** keeps your search. Refreshing with **F5**, editing a bookmark or closing the picker also clears the start.

The same menu offers two other ways to use either selection.

- **Save bookmark range as text…** writes up to 32 MiB of plain text. The Save dialog suggests a timestamped name such as `scrollback-range-261220_0930.txt`. Saving or canceling keeps your filter and clipboard intact.
- **Review bookmark range in Analysis…** opens an editable draft with the selected output. The draft omits bookmark names and pane details. It has no command target. Check the text for secrets, add your question and choose whether to send. The default input limit is 256 KiB and can be raised to 1 MiB for this review.

Choose **Save listed bookmarks as Markdown…** from the same menu for a local file up to 32 MiB. The Save dialog suggests a timestamped name such as `scrollback-bookmarks-261220_0930.md`. Saving and canceling both keep the filter and leave your clipboard alone.

Refresh with **F5** if some panes were unavailable. List actions require a complete search. Copying individual checkpoints stops if a marked line is blank, has changed, was discarded or exceeds 1 MiB. Continuous ranges preserve blank lines and require some visible text. Clipboard copies have a combined 1 MiB limit.

**Review listed bookmarks in Analysis…** opens the filtered Markdown in an editable draft. Check the bookmark names and text for secrets and add a question before sending. The draft includes pane numbers and omits the search expression, pane titles and connection details. It has no SSH command target, even for a single pane. The model gets a reminder that result order can differ from time order and that the marks may come from different hosts. The input limit starts at 256 KiB and can be raised to 1 MiB for this review.

Under **Settings → Keyboard**, assign shortcuts to **Toggle scrollback bookmark**, **Previous bookmark**, **Next bookmark**, **Find scrollback bookmark**, **Find bookmarks across panes**, **Previous failed command** and **Next failed command**. These start unassigned. Window-wide search also works from a utility tab. The other shortcuts apply to the focused terminal. Holding the toggle key changes the bookmark once.

## Save or clear scrollback

Choose **Pane layout → Save scrollback as text…** to keep the output of a completed build or SSH session. The Save dialog writes a snapshot of the originating pane, including text that has scrolled out of view. The UTF-8 file joins soft wraps and preserves hard line breaks. On the alternate screen it contains the current application grid. Scripts can save the same text with `w11term-cli save-text --pane ID PATH`. [Control reference](../../CONTROL.md)

Choose **Pane layout → Clear scrollback** to discard the rows above the current screen in that pane and return to its live output. The current screen, cursor and shell stay in place. The action is available when the primary screen has history, including in a read-only pane or after a shell exits. Find and text exports immediately use the remaining rows. You can assign the action a shortcut under **Settings → Keyboard**.
