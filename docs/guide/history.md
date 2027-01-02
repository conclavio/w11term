# Inspect and compare shell commands

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Navigate command output](#navigate-command-output)
- [Save and compare captures](#save-and-compare-captures)
- [Reuse commands](#reuse-commands)
- [Inspect logs and search command history](#inspect-logs-and-search-command-history)
- [Terminal inspector](#terminal-inspector)
- [Find and interrupt running commands](#find-and-interrupt-running-commands)
- [SSH connection details](#ssh-connection-details)

## Navigate command output

Choose **Previous command output** or **Next command output** from the command palette to step through every retained command that has an output start in scrollback. These actions work even if the shell omits the prompt or exit status. They align the output with the top of the pane where possible, stop at the ends, and affect only the focused pane. Assign keys in **Settings → Keyboard** or use `previous_command_output` and `next_command_output` in the shortcut settings. Both start unassigned.

Choose **Open command in view** in the palette to inspect that output in **Command history**. In scrollback it selects the first visible command, including one whose output began above the top row. At the live edge it selects the newest visible completion. **Return to pane** restores the original scroll position. The optional shortcut is `inspect_command_in_view`.

While [Find](search.md) has focus, **F8** and `inspect_command_in_view` open the command that produced the selected match. This works even when several commands are visible. **Return to pane** restores Find with the same query and result.

To retry a visible command with different arguments, choose **Insert command in view**. It uses the same selection rule, returns to the live prompt and inserts the recorded line at the cursor. Check the line and press Enter yourself to run it. The clipboard stays unchanged. This requires a retained single-line command, a writable idle shell and broadcast typing off. Assign `insert_command_in_view` under **Settings → Keyboard** to do it in one keystroke.

When several commands are visible, **middle-click** an output row to open that command in history. If commands share a row, the newest one wins. This requires retained shell integration markers. Applications that request mouse input keep their middle button.

On a writable direct SSH pane, choose **Add command output in view to SSH scratchpad**. Review the preselected capture and choose **Add to scratchpad**. The recorded command line starts unchecked. If you already collected the output, this opens the edited copy directly. **Back** returns to the same pane and scroll position. Assign `collect_command_in_view` for keyboard access.

**Explain command in view with OpenRouter** opens an editable preview for that same capture. Add the command line only if you want to share its arguments. Nothing goes to the model until you review and send. Assign `explain_command_in_view` in Shortcuts for direct access. After a reply, return to the pane and scroll to an earlier result. **Attach command in view to OpenRouter follow-up** adds that capture to the conversation and keeps your unsent question.

**Copy command in view** and **Copy command output in view** use the same selection without opening history or moving the pane. They copy the shell-reported command line or the full captured output, including lines outside the viewport. If the chosen text is missing or empty, the clipboard stays unchanged. Assign `copy_command_in_view` and `copy_command_output_in_view` in Shortcuts to use them from the keyboard. **Copy last command output** still targets the latest completion.

For a bug report, choose **Copy command and output in view as Markdown** or assign `copy_command_markdown_in_view` in Shortcuts. In command history use **M↓**. In **Find command history…**, open **Command output options → Copy command and output as Markdown**. This copies the full command and output as separate code blocks with the exit status, including when it is unknown. Both parts must be present. Hidden formatting is shown as escapes. No account, host, or directory metadata is added. Review the copied text for sensitive arguments or output before sharing.

**Save command output in view…** freezes the capture before opening the Windows Save dialog. It leaves the pane’s scroll position and clipboard alone. You can assign `save_command_output_in_view` in Shortcuts.

**Save as type** starts on **Output only (\*.txt)** each time. This saves plain UTF-8 with the original line breaks. When both the command and its output are present, choose **Command and output (\*.md)** to save the same Markdown transcript as the copy action above. Check the command arguments and output before sharing the file.

The alternate screen has no local scrollback. A TUI receives wheel reports when it enables mouse reporting. For other TUIs, **Alternate-screen wheel keys** enables the arrow-key fallback used by pagers. It defaults to on for standard profiles and off in game mode. Shift+wheel scrolls local primary-screen history and has no effect on the alternate screen. Find on the alternate screen searches its current contents. Returning to the primary screen restores its history position.

When you scroll into the middle of a command’s retained output, its command line appears at the top of the pane. Select it to jump to the start of the output. **Settings → Interaction → Show command context in scrollback** controls this behavior and is on by default.

**OSC 133 semantic prompts.** With shell integration enabled, Ctrl+Shift+Up/Down jumps between prompt starts. **More → Panes → Command history** opens the focused pane’s completed commands, newest first. Type in **Search command history** to match any part of the captured command line, including text beyond its shortened list label. The search ignores case and treats punctuation literally. Check **Include command output** to also search the full retained output. When an output match is found, the preview starts near the first match. Use **Command status** to narrow the results to failed commands, successful commands, or commands whose shell omitted the exit status. Select a command to preview its output and exit status. **Copy command** copies the captured command line. **Copy output** copies its full plain text, joining soft wraps and preserving hard newlines. **Refresh history** selects the latest matching command, and **Return to pane** takes you back to the originating shell. **Copy last command output** is available under **Pane layout**.

Long output has first, previous, next and last page controls below the preview. You can read the whole retained result and select text on each page. During a search, **Return to output match** takes you back to the selected occurrence. Paging leaves the search position, clipboard and live pane alone.

The toolbar stays above the preview as you scroll. **Command** groups manual lookup, insertion and saving a reusable command. **Output** lets you find the original output in the pane or save it. Hover over an icon for its action name.

## Save and compare captures

Choose **Save output…** to save the selected capture as plain text or, when available, as a Markdown transcript. This also works with a read-only source pane. Saving matching lines always writes just those lines as plain text.

When a command has an earlier capture, choose **Compare earlier runs** on the Output toolbar. **Previous run** compares with the most recent earlier invocation. **Previous successful run** uses the last earlier exit code of zero. Both choices use the exact command line and reported folder from the same pane and connection. If neither run reported a folder, w11term matches on the command line alone. The search ignores history filters and sort order. Missing output disables that choice. Returning to history keeps your selection and any pinned reference.

From the pane, choose **Compare command in view with previous run** in the palette. In scrollback this follows the first visible command, even if its first line is above the viewport. At the live edge it follows the newest visible completion. **Compare command in view with previous successful run** appears when a different successful baseline is available. Choose **Return to pane** to continue where you were reading.

To compare two captures, select the first and choose **Use output as reference**. Select a second capture in any pane’s history and choose **Compare with reference**. To include captures from other windows, use **Find command history…** with **All windows** checked. The view shows both exit statuses and the changed lines with their original line numbers. Choose **Save full differences…** to export all changed lines while both captures are retained.

For repeated log checks, turn on **Ignore timestamps** to align messages that start with different dates and times. The timestamp needs an explicit zone such as `Z` or `-08:00`. This leaves exit codes, original line numbers and changed lines intact. The text report and **Review command differences with OpenRouter…** use the displayed comparison. **Save both command outputs…** keeps both original captures.

For two captures from the same writable SSH pane and connection, choose **Compare in SSH scratchpad**. Review the reference and selected output, then choose **Add and compare**. The [scratchpad](../control/scratchpad.md#repeat-and-compare-checks) uses existing local edits and leaves other readings out. **Back** returns to the original differences.

You can also work directly from the terminal. Choose **Use command output in view as reference** in the palette, switch to another command in the same window, then choose **Compare command in view with reference**. Both panes can be on different hosts. The reference is shared with command history and its window-wide search. It stops working if the original capture is evicted, the source pane closes or the connection changes. Use **Clear command output reference** to remove it, or select a new one. Pinning a palette action saves only the action, never the command or its output.

To continue an existing conversation, choose **Attach differences to follow-up** beside the new analysis action. The paperclip adds an editable snapshot of the comparison to your question and clears any earlier approval. Check the changed lines for sensitive output, redact them as needed, then review and send. The standalone review retains links to the original lines. The follow-up is a text snapshot.

For an analysis linked to a terminal, compare two captures from that pane and session. To compare different hosts, use an unlinked conversation. Finish or remove any pending attachment first.

**Review command differences with OpenRouter…** prepares the exit statuses, elapsed times and changed lines for local review. The preview uses **Input limit for this analysis** (256 KiB by default). Both sides get space, and a longer side can use the other side’s spare bytes. Change the limit before editing to resize the preview from the same live comparison. Once you edit or redact the preview, the text stays as you left it. The comparison itself still covers at most 256 changed rows and 2,048 bytes per row.

The draft shows original line numbers and marks shortened or omitted content. It leaves out unchanged lines and identifying headers. When sections are too large to align, it skips lines present on both sides, including moved lines and changes in repeat counts. Review the text before sending. After a reply, open **Cited evidence** to check the reference or selected line in its original capture. Nearby rows stay local. Choose **Back to command differences** to inspect the same comparison again.

When two saved command outputs are identical, **Analyze…** is still available if both times are known and differ or the exit code changed. The preview omits shared output and file labels. You can edit or remove the timings before sharing. Elapsed time includes anything between the two shell markers as observed by the client, so a delay by itself does not identify the cause.

Choose **Compare earlier runs → Run history…** to see the selected command and its earlier runs in this pane and connection. The full command and reported working directory must match, including whitespace and case. Two runs with no reported directory also match. List filters and later runs do not affect the chart.

The bars show elapsed time from oldest to newest. A dot marks a missing duration. The median uses earlier, timed runs that exited successfully. Failures remain visible in the table. Select **Compare** on an earlier row to compare its output with the selected run. A run whose output was dropped still contributes its timing. Go back once to revisit the chart and again to restore your search, selection and pinned reference.

Use **Compare with…** beside the median to jump to the closest, fastest or slowest earlier timed success. The menu shows the exact capture number. Ties go to the most recent run. If all three choices point to one capture, the button opens it directly. The comparison uses that run’s measured time and retained output. If its output was lost, the choice is unavailable. Scripts can [select the same reference](../control/commands.md#compare-retained-command-output).

To paste the table into a spreadsheet, choose **Copy run timings as TSV** beside **Back to command history**. Each row includes the capture number, Windows-local finish time with milliseconds and UTC offset, exit code, elapsed milliseconds and whether output is available. Missing measurements leave blank cells. The clipboard excludes command text, output, directories and host names.

The **Elapsed** line compares the reference and selected run. It shows how much faster or slower the selected command was, even if both outputs match. Times come from the shell markers observed by w11term. A missing start marker leaves the elapsed time unavailable. Saved command comparisons and full difference reports include these times.

Choose **Save both command outputs…** in the comparison toolbar to keep both sides in a `.w11diff` file. Reopen it with `w11term --open-file-comparison run.w11diff` after the sessions close. The archive contains the full output, including any sensitive text, and supports up to 256 KiB per side. For larger captures, use **Save full differences…** or save each output separately.

Scripts can use [`compare-command-output`](../control/commands.md#compare-retained-command-output) to compare with the previous run, the last successful run, or a specific capture from another pane. Add `--require-match` to exit with code 2 if the output or exit code differs. The reply omits command lines and output text. Add `--save-comparison run.w11diff` to save a new archive.

After the panes close, run `w11term-cli check-file-comparison run.w11diff --require-match` to check both the output and saved exit codes. Add `--output-only` to check just the text. Older archives without recorded exit codes still use text alone.

To check a new command against a saved result, use `compare-command-output` with `--against-comparison run.w11diff --side after`. Choose `before` to use the original reference instead. Older archives require `--output-only` for this check.

In **Command history**, select a command and choose **Compare earlier runs → Saved comparison…**. The viewer compares your selection to the second capture in the file. Choose **Use first capture** to switch to the original reference. Both sides stay available if the file changes while you review it. The viewer calls out changed exit codes even when the text matches. Close it to return to the same command.

Choose **Compare earlier runs → Local text file…** to check a command against an expected UTF-8 file of up to 256 KiB. The viewer compares text alone. In scripts, use `--against-file expected.txt --expect-exit-code 0 --require-match` to require a successful command as well, or `--against-file expected.txt --output-only` to ignore the exit code.

Choose **Show output in pane** to return to the source pane and scroll to where the selected command’s output began. The location follows the text when the pane is resized. If its start has left scrollback, history stays open and you can still copy or save the captured output.

## Reuse commands

When the shell reports a working directory, history shows the path captured at the command’s start. **Open command directory** opens an SSH path in the original pane’s file drawer while its connection is available, or opens a supported local path in File Explorer. A later directory change leaves the saved path intact.

In SSH Files, the window’s **Back** arrow retraces folders opened on this visit, then returns to the selected command and output page. If you arrived from **Find command history…**, press **Back** again to restore the search. Choose **Close files** to stay in the terminal. Returning to history requires the original tab, command and SSH connection to still be available.

Choose **+** beside **Open command directory** to start a fresh shell there. Pick **New tab**, **Split right of source pane** or **Split below source pane**. The original pane keeps its current directory. This works with live direct SSH sessions, interactive PowerShell and named WSL distributions. SSH uses the original login. The command itself stays in history and never runs automatically.

Command history shows the selected capture’s timestamps in the Windows time zone and the elapsed time observed between shell markers. Choose **Slowest first** under **Command order** to compare commands with measured durations. Captures without a start marker show their finish time and sort after timed commands.

Choose **Insert command** to paste the selected one-line command into its source pane for editing. Press Enter in the shell when you are ready to submit it. The action requires a live, writable shell on the same connection. You can still copy commands that contain line breaks or tabs.

On a writable direct SSH pane, choose **Collect output in SSH scratchpad** in the Output toolbar. The selected capture appears first and checked. Review the selection and choose **Add to scratchpad**. This copies the recorded output and status locally without running the command or contacting a model. **Include command lines** starts off. Use **Back** to return to your history selection. [Compare the collected readings](../control/scratchpad.md#repeat-and-compare-checks)

Scripts can read the same OSC 133 history with `w11term-cli list-commands` and retrieve one command’s output with `get-command`. Use `w11term-cli find-command-output --pane 2 --status failed --regex 'error|timeout'` to get matching lines with their command IDs and line numbers, even after the output leaves scrollback. Add `--context 2` to include two lines on each side within the same command. [Command history in the control reference](../control/commands.md#completed-shell-commands)

## Inspect logs and search command history

History uses the original command line when the shell reports it as OSC 133 C’s `cmdline_url` field. This preserves multiline input, indentation and quoting even when the prompt reprints the command. Current Fish and the bundled Zsh integration can supply it. If the field is absent, invalid, or exceeds 4,096 UTF-8 bytes, history uses visible text between the B and C markers when available. Output runs from C to D or the next prompt. The pane footer shows an explicit numeric exit status. Each pane retains up to 64 commands and 4 MiB of captured text in memory. A command whose output exceeded 1 MiB or left scrollback before completion shows the reason in its preview. Alternate-screen applications leave shell history intact. A terminal reset or reconnect clears it. [Kitty command-line reporting](https://sw.kovidgoyal.net/kitty/shell-integration/#notes-for-shell-developers)

For a timed command from a connected Linux SSH pane, choose **Logs around command…** in its history preview. Choose **System journal**, **Kernel journal**, **Service journal**, or **Docker logs**. SSH Health opens beside the command output and starts with the seconds covering the command's recorded start and finish, displayed in Windows local time. **Back to command history** closes the sidebar and keeps the selection. Changing commands or tabs, or losing the source connection, closes that log view.

**Service journal** looks for units in the newest 2,048 journal entries from that command's time range. You can find a service that was removed during a deployment. If the scan missed a service or journal access is restricted, choose **Current services** to browse installed and loaded units for the same time range.

Choose **Find command history…** from More or the command palette to search retained SSH and local shell commands across the current window. Search ignores case and matches the full command line, captured working directory, pane name, profile, or SSH address. Use **Command status** to show failures, successes, or commands with an unknown exit status. Results default to **Newest first**. **Slowest first** shows elapsed times and puts captures without timing last. Check **Include command output** to match literal text in retained output and open the preview near the match. **F7** cycles status, **F8** changes order, and **F9** toggles output search. Use the arrow keys and **Enter** to open a result. **Back to search results** restores your query, filters, and selected capture if it is still retained. **Esc** closes the picker and returns to the tab or pane where you started if it is still open. You can assign a shortcut to open the picker under **Settings → Keyboard**.

Start **Find command history…** with `cwd:here` to find commands that started in the active shell’s current directory. A command remains searchable from that directory after its shell moves elsewhere. The same endpoint and folder rules apply as in **Find pane**. Start with `ssh:here` for commands from shells sharing your current login. Use `addr:here out:timeout` to search output across independent logins at the same SSH user, host and port with **Fuzzy search** off. Try `ssh:here cwd:here cargo` or combine the filters with **Include command output** or **Fuzzy search**. A missing folder report or login gives no matches for that filter. To search for a literal filter name, use `'cwd:here`, `'addr:here` or `'ssh:here`.

In either history search, use `exit:137` to find a specific exit code or `duration:>=30s` to find slow commands. Put these filters after any window scope and before the command or output text. For example, `addr:here exit:2 duration:>5s out:timeout` finds commands on this account that took over five seconds, exited with code 2 and printed “timeout”. The status dropdown still applies.

Use whole numbers with `ms`, `s`, `m` or `h`. Durations accept `<`, `<=`, `>`, `>=` and `=`. A bare duration matches exactly. Combine bounds as in `duration:>=1s duration:<1m`. Commands without timing or exit information cannot satisfy a filter for the missing field. Both filters work with fuzzy command text. In literal mode, use `'exit:2` or `'duration:>5s` to search for those words themselves.

To find a change in runtime, use **one** of `slower:` or `faster:` with a whole duration or percentage. For example, `slower:500ms cargo` finds runs at least half a second slower than usual. `addr:here faster:25% exit:0` finds successes that took at least 25% less time. Use `slower:0ms` for any increase. Prefix a literal search with an apostrophe, as in `'slower:2s`.

Each result uses the median of its own earlier timed successes, with the same full command and reported directory on the same pane and connection. A failed run can be a result. It never sets the baseline. Other filters only narrow the results. Missing measurements and first runs are excluded, and percentage searches also skip zero medians. The result shows the time difference. Open **Run history…** to compare the underlying captures.

In either command history search, turn off **Fuzzy search** and type `out:error` to find captures whose output contains “error”. This excludes commands that only mention the word in their name, arguments, or folder. Use `out:` alone for all commands with nonempty retained output. In **Find command history…**, try `ssh:here cwd:here out:timed out` to narrow a search to the current login and folder. **F3** and **Shift+F3** step through matches. Removing `out:` restores your previous **Include command output** setting. Start with `'out:` to search for the literal prefix.

In a pane’s **Command history** view, check **Fuzzy search** to match abbreviations and search operators against full command lines. For example, `gst ^git !debug` finds a command such as `git status` and excludes lines containing `debug`. Choose **?** for syntax help. The status filter and selected sort order still apply. Switching back to literal mode restores the previous **Include command output** setting.

If the command ran in another window of this w11term instance, press **F5** or check **All windows**. Search by window name, command, or output. For example, `out:permission denied` finds the commands that printed that message. Each result from another window includes its window name or number. A fresh search starts in the current window.

Press **Enter** to preview the selected capture here. **Back to search results** keeps the query, scope and selection. **Return to pane** takes you to the source window. If that pane moves, reconnects or stops retaining the command, search again. A pane asking for credentials stays out of other windows’ results.

To copy a command, highlight a result and press **Ctrl+Shift+C** or choose **Copy selected command** beside the search box. You get the original command, including spacing and line breaks, even when you found it by searching its output. The search stays open. **Ctrl+C** still copies selected text in the search box.

The arrow beside the copy icon opens **Command output options**. Choose **Copy command output** or **Save output…** for the whole retained capture, including its line breaks. The suggested filename includes the pane, command ID and local timestamp. When an output match is selected, **Copy matching output line** copies the original line without its line ending. Use **F3** or **Shift+F3** to choose another occurrence. These actions keep the search open and work with results from other windows.

Choose **Command output options → Open output in reader** to search the full output of a single result in a separate window. The same action is on the **Output** toolbar in **Command history**. The reader keeps the captured output, including lines outside the original search, even if the source pane closes. The title identifies the pane, command number and exit status without exposing command arguments.

To find other commands from the same project folder, highlight a result and choose **Filter to command folder** (**F10**). The filter keeps the exact folder where the command started even if the shell has moved on. Change the query, search captured output or switch on **All windows**. Press **F10** again or use the × beside the folder to clear the filter even when no results remain.

SSH matches require the same user, host and port. WSL paths stay within one distribution. Windows folders ignore case and Linux paths preserve case. The filter combines with `cwd:here`, `ssh:here` and `addr:here`, so conflicting filters can leave the list empty. **Save results as JSON** includes the active folder in `folder_filter` separately from the query.

Choose the folder icon (**F4**) to browse the command’s original folder. PowerShell and WSL use Explorer. SSH opens **Files** in the source pane. Use the toolbar’s **Back** arrow to retrace folders, then return to the search with your filters, selected command and output match intact. This return requires the same window, SSH login and retained command. **Close files** leaves you in the terminal.

To start a shell in the selected command’s original folder, choose **Open shell in command directory** beside Copy. Choose **New tab** (**Shift+F4**), **Split right of source pane** or **Split below source pane**. A split opens beside the pane that ran the command, even when you searched from another tab. The original shell stays where it is and the command never runs again automatically.

This works for commands with a usable folder report from a live SSH, PowerShell or named WSL shell in this window. SSH reuses the original login. A command needs no captured output. For a result in another window, open the result and choose **Return to pane** to work in that window.

To reuse a command from another shell, open **Find command history…** in the pane where you want to type. Highlight a result, even one found by its output.

Choose **Compose from history** (the pencil) to start a local draft in the original SSH or integrated PowerShell pane, even while it’s busy. You can edit it, hide it with **Esc** and resume it with **Compose command**. Finish or clear an existing draft first. Nothing goes to the shell until you choose **Insert** at an empty prompt.

For an idle shell, two shortcuts are also available.

- Press **F2** to edit a local copy. **Esc** discards the edit and returns to the same result. **Enter** inserts the edited line into the original pane.
- Press **Shift+Enter** or choose **Insert command into current pane** to insert the original command directly.

Both paths leave the captured command and clipboard unchanged. Check the shell input line before pressing Enter there to run it.

The receiving shell must be writable and idle, with broadcast typing off. Insertion accepts a single line up to 4,096 UTF-8 bytes without control characters or hidden formatting. If the receiving shell reconnects, reopen the search.

In **Find command history…**, highlight a result and choose **Look up command manual** to open its capture with an offline manual for the source pane’s platform.

With **Include command output** enabled, use **F3** or **Shift+F3** to step through matches within the highlighted command’s output. The excerpt shows your position and wraps at either end. **Enter** opens the preview near that occurrence. In the preview, the arrow buttons and the **Find next** and **Find previous** shortcuts (default **F3** and **Shift+F3**) continue through the output. This also works in a pane’s **Command history** with output search enabled. **Back to search results** restores the occurrence you reached for the window-wide query. Changing the pane’s filter leaves that saved search alone. **Copy matching output line** copies the full line containing the selected match, including original spacing, without its line ending. **Copy output** still copies the entire capture.

The arrow beside **Copy matching output line** lets you copy all matching lines or save them as UTF-8 text. Both actions search the selected command’s full output, including lines outside the preview. A line with several matches appears once. Repeated lines remain separate, in their original order. The text uses Windows line breaks between records.

Choose **Show matching output lines** from that arrow to browse numbered excerpts, 32 matching lines per page. The list opens at the selected match. Choose a line to read it in context. The window’s **Back** arrow and **Back to output** both return to the original match. Use the folder icon in the Command toolbar to open the command’s directory while browsing matches. **Back** in SSH Files restores that list first. Line numbers include intervening blank and unmatched lines. The match count above the list counts individual occurrences.

To explain only the current page of matches, use the OpenRouter icon in the Output toolbar while browsing the list. The paperclip attaches that page to a follow-up in the same session. Both actions prepare an editable preview with the exit status and numbered excerpts. Choose **Back to output** to restore the usual command preview.

To compare two results, select the baseline and press **Ctrl+Enter** or choose **Use output as reference**. Search for another capture and press **Ctrl+Enter** again to compare. Both search and per-pane history share the reference. **Back to search results** restores the query, filters and selection. Use the **Clear reference** button beside the reference title to start over.

Enable **Fuzzy search** with **F6** to use the command palette’s search operators on commands, working directories, pane names, profiles, and SSH addresses. For example, `^git glg :2290$ !status` finds Git log commands from port 2290 and excludes status matches. **?** or **F1** shows examples. Switch back to literal mode to search retained output. The status and order controls work in both modes.

Choose **Save results as JSON…** or **Ctrl+S** to export the query, filters, and metadata for all result pages in order. The report records which matches came from output and counts results that expired before saving. When `all_windows` is true, each result includes the source window in `pane.window_id`. Output text stays out of the JSON report.

## Terminal inspector

Choose **More → Terminal → Terminal inspector** to see the focused pane’s cell grid, text area in physical pixels, DPI, in-band resize subscription, primary or alternate screen, mouse and keyboard modes, bracketed paste and synchronized output. The panel follows focus across splits and tabs. It reads the local parser, so it can show a pending synchronized update while the terminal still displays the last committed frame. Close it with **×** or the More menu. To inspect a background pane, run `w11term-cli inspect --pane ID`. [Control protocol and example](../control/inspect.md#live-pane-inspection)

After an established SSH connection ends, **Disconnects** shows how many times this pane has gone offline and how long the current interruption has lasted. The clock keeps running through retries and freezes when a replacement connection succeeds. Hover over the line for the original connection number and local time. A manual disconnect counts too. This works with inbox notifications off.

**Reported directory** shows the shell’s latest folder URI, including while idle. Check it when the tab tooltip has no folder. For example, a nested SSH login can report a different hostname. The inspector shows that report even when folder actions can’t use it.

When shell integration reports a command start, the inspector shows the running command, its starting directory when available, and a live elapsed time. A matching directory appears only once. If the shell reports a new directory, both are shown. The control reply supplies the full shell-reported command line and its capture ID. When the command finishes, look up that ID in command history.

For a repeat command, **Earlier successes** shows the median and number of timed successes for that exact command and starting directory in this pane and connection. Once the current run passes that median, the inspector shows how much longer it has taken. The line only appears when there are earlier timings to compare.

## Find and interrupt running commands

Choose **Find running commands…** from More or the command palette to see active shell captures across the window, longest-running first. Search by command, starting directory, pane name, profile, or SSH address. **Enter** focuses the source pane, and **Esc** returns to the original pane. The list refreshes while open and removes completed or disconnected commands.

Start with `cwd:here` to find commands that started in your current folder, or `ssh:here` to find commands sharing your current SSH connection. Use `addr:here` to include separate logins for the same user, host and port. Combine the filters with literal or fuzzy terms, for example `cwd:here ssh:here build`. If the active shell reports a new folder, the picker updates while each running command keeps its original starting folder. A leading apostrophe searches for the filter word itself.

Use `duration:>=30s` to see commands running for at least 30 seconds. Put time limits after any folder or SSH filters and before the search text. For example, `ssh:here duration:>=1m duration:<5m build` shows builds on this connection from one minute until five minutes. The list updates about once a second, so very short ranges can pass between updates. Use `ms`, `s`, `m` or `h` with whole numbers. A leading apostrophe searches for literal text like `'duration:5s`. Running commands have no exit code, so `exit:2` stays ordinary search text.

Use `slower:25%` or `slower:5s` to spot a job that's already taking longer than usual. The list shows how far each match has passed the median of earlier timed successes for the same full command, starting directory, pane and connection. A job appears as it crosses the threshold. Commands without a baseline stay out of the results. For a zero median, use a time threshold. Try `ssh:here slower:10s is:unwatched build` to find overdue builds you haven't set an alert for. The word `faster:` stays literal until a command finishes.

Press **F6** or check **Fuzzy search** to find an active command by abbreviation. Try `gst ^ops@ !debug` to find a running **git status** on an SSH session for `ops` and exclude commands or panes containing `debug`. Matches rank by relevance, with the longest-running first when ranks tie. Press **F1** or choose **?** for syntax help. Literal matching is the default for shell text and paths.

Press **Ctrl+Shift+C** or choose **Copy selected running command** beside the search box to copy the original command line reported by the shell. The result may contain line breaks or invisible characters shown as escapes in the preview. The picker stays open and the command keeps running in its pane. Copy is disabled if the shell didn’t report a command line.

Use the folder icon beside the search box to open the directory where the highlighted command **started**. SSH directories open in Files on the command’s connection. The window’s **Back** arrow retraces folders from this visit, then returns to your original pane and search. If the same command is still in the results, its selection and open output preview return too. **Close files** stays in the SSH pane. Local PowerShell and WSL folders open in Explorer. The folder icon requires a usable directory report from the shell.

To investigate a running job from a second shell, use the arrow beside the folder icon. Choose **New tab**, **Split right of source pane**, or **Split below source pane**. The new shell starts in the command’s original folder. Splits appear beside the source even when you started the search from another tab. An SSH shell shares the same login. The original job keeps running, and w11term sends no command text to the new shell.

Choose **Show recent command output** or press **F9** to preview up to six terminal rows from the highlighted command, including its current unfinished line. The preview updates about once a second and labels omitted rows. It leaves focus in your current pane and pauses during synchronized updates. Alternate-screen applications can be viewed in their source pane.

Scripts can read the same sample with `w11term-cli get-running-output` using the command's `start_token` from `inspect` or the `command-started` event. [Running command output](../control/inspect.md#running-command-output)

Use `w11term-cli wait-running-output` with the same token to wait for a status line from that command. It accepts literal text or a regular expression. [Running command output waits](../control/inspect.md#running-command-output)

Use `w11term-cli wait-command --start-token` to get that command's exit status and full retained output. The same token works if the command finished before the script began waiting. [Completed shell commands](../control/commands.md#completed-shell-commands)

Use `w11term-cli interrupt-command` to send Ctrl+C to an exact running capture on SSH or local PowerShell without switching panes. [Running command controls](../control/inspect.md#running-command-output)

In **Find running commands…**, highlight a command and press **F10** or choose **Interrupt selected command…**. Check the command and source pane, then choose **Send Ctrl+C** or press **Ctrl+Enter**. **Esc** dismisses the review. The picker confirms the write while you stay in your current pane.

Keep the picker open to see the interrupted command's exit status when the shell reports completion. **View command output** opens that exact captured result in command history.

Highlight a result and choose **Notify when selected command finishes** to watch it while keeping your current pane. The Attention inbox opens the capture from that notification. Choose **Cancel selected command notification** to disarm it. **F8** toggles the watch for the highlighted result. The watch ends if the selected capture is replaced or its session disconnects.

When two or more commands can be watched, use the arrow beside **F8** to manage notifications for every matching page. For example, filter by `ssh:here is:unwatched` to watch the jobs currently running on this connection. The menu shows how many notifications you can start or cancel. It skips commands that finish, change or leave the results while the menu is open. New matches stay untouched.

**Watched** beside the elapsed time means you have set a manual completion alert. Use `is:watched` to find those jobs or `is:unwatched` to find jobs where you can set one. For example, `ssh:here duration:>=5m is:unwatched build` finds builds on this login that have run for at least five minutes without a manual alert. Press **F8** to arm one and it leaves the filtered list. Automatic notification rules do not affect these filters. Both filters skip commands whose start the shell could not identify reliably.

## SSH connection details

For an SSH pane, the inspector shows the connection state and the current step and endpoint during login or reconnection. If the connection ends during a failed step, the inspector keeps the step and error visible. Once connected, expand **Verified SSH route** to see the destination and each jump host with its verified SHA256 host-key fingerprint and any configured host-key alias. Each peer shows the initial key exchange, host-key algorithm, cipher, and whether strict key exchange was negotiated. The route disappears when the authenticated connection ends.

For each peer, the same view shows the sign-in method the server accepted. For public-key sign-in it includes the user key fingerprint, whether it came from a key file or agent, and the issuing CA fingerprint for a user certificate. It also shows any completed password or keyboard-interactive steps after the key. Scripts can read the same details from `w11term-cli inspect`. [Control reply fields](../control/events.md#waiting-geometry-tabs-and-events)

**SSH transport** shows the connection’s ID, and **Other panes** lists the other live panes sharing that login. A split that reuses the connection shows the same transport ID. A separate login to the same profile gets a different one. The list updates as panes connect and disconnect.

Move the pointer over the focused pane to read its column and row, counted from 1 at the top-left of the visible grid, including while viewing scrollback. **Hyperlink** shows the allowed OSC 8 target or a detected URL under that cell. Moving into the padding or another pane clears the readout. Hovering leaves keyboard focus and the link destination alone.

See also [Read, compare and wait for completed commands](../control/commands.md).
