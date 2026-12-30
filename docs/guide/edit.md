# Preview and edit remote files

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Read text and Markdown](#read-text-and-markdown)
- [Inspect file bytes](#inspect-file-bytes)
- [Preview images](#preview-images)
- [Edit a remote text file](#edit-a-remote-text-file)
- [Open in VS Code](#open-in-vs-code)
- [Edit and restore deployed versions](#edit-and-restore-deployed-versions)
- [Follow an SFTP log file](#follow-an-sftp-log-file)

## Read text and Markdown

Select a regular file and choose **Preview text…** to read it over the pane’s existing SSH connection. You can select and copy text from the preview. It accepts UTF-8 files up to 256 KiB, including empty files. **Dotfiles** opens eligible source text in the saved profile’s dotfiles editor. **Close preview** returns to the listing.

Choose **Analyze…** to open an editable copy of the preview. With a match or a line jump selected, **Analyze…** copies only the visible excerpt and up to two lines on each side, including any ellipses. Switch formatted Markdown to **Source** first. The copy uses the existing preview and adds no file name, path or SSH details. In [Analysis](analysis.md), edit or search the copy, then choose **Use as evidence**. Sending requires a separate review.

If Analysis can take another attachment, choose **New analysis…** or **Add to first question…** (**Add to follow-up…** after a reply). You can add a file to a conversation linked to this SSH session or to one with no pane link. Choosing **Cancel** leaves the preview open. **Remove diagnostic text** takes the attachment back out of the draft.

**Find in preview** searches the captured text without another SFTP request. Type a case-insensitive literal and use **Enter** or **Shift+Enter** to move between matching lines. Type `:42` to go to line 42, or `:42:8` to keep column 8 for copying and editing. Double the first colon to search literally, as in `::443` or `::42:8`. Clear the field to return to the original diagnostic, folder search match or full file.

Choose **Copy location** beside the selected line to copy the remote path and line number, such as `/srv/app/src/main.rs:42`. When the location includes a column, the preview highlights the line, displays the column and copies both coordinates, as in `/srv/app/src/main.rs:42:8`. **Edit → Open in VS Code** passes the position to the [editor](https://code.visualstudio.com/docs/configure/command-line) for the original text.

A search match or line jump has its own line number. Clear **Find in preview** to restore the original diagnostic, including its column. Reopening a recent preview keeps the location you left selected.

**Find recent SFTP file…** searches the last 32 successful text and image previews in the current SSH pane. Filter by filename or folder, then press **Enter** to read the current remote file and return to the last selected line when available. Closing Files keeps the recent list in memory. Reconnecting or closing the pane clears the history.

In either recent file or recent log search, press **F4** or choose **Show in Files** to list the containing directory and select the entry. This works for pinned paths too. It reads the directory listing without downloading the file or starting a log viewer.

Press **Ctrl+Shift+C** or click **Copy selected remote path** in recent file, recent log, visited folder or SFTP bookmark search. This copies the literal absolute path as plain text and keeps the picker open. Line numbers, pin labels and shell quoting stay out of the clipboard. **Ctrl+C** copies selected text in the search field.

On a saved SSH profile, choose **Pin file to profile** or press **Ctrl+Enter** in that picker. Pins appear first. A pin marked **Line 12:5** opens the current remote file at line 12, column 5, even in a new connection. Older pins that specify just a line still work. **Unpin file** or **Ctrl+Enter** removes a pin even if the file has disappeared.

You can also choose **Pin source location** next to **Copy location** in a text preview. For example, enter `:42:8` in **Find in preview** and click the pin. If the file already has a pin elsewhere, review the old and new positions and choose **Move pin** to confirm. Selecting another match or closing the preview leaves the old pin in place.

When you keep reading after pinning a location, **Find recent SFTP file** offers two ways back to that file. **Enter** opens the saved pin. **Shift+Enter** or **Resume** opens your last position in this pane without moving the pin. Resume appears only when the positions differ. Reconnecting clears the pane’s reading history.

Each profile can store up to 64 pins per verified SSH destination. Pins store the remote path, preview type and optional line and column in `profiles.json`. File contents and searches stay out of the pin. A different host key, account, port or host-key alias has its own list.

Markdown files add **Source** and **Preview**. Both use the same captured file, and **Edit** opens the source text. Preview formats headings, lists, tables, and fenced code. Click the displayed HTTP or HTTPS address to follow a link. Image alt text and embedded HTML are displayed as text.

In **Preview**, use **Jump to heading** to move to a section or return to **Top of file**. The list shows the first 100 document headings in order. It skips headings inside quotes, lists and code blocks. Jumping uses the open preview without reading the file again.

After choosing a heading, select the **Line** link beside it to see the original Markdown at that line. This sets **Find in preview** to the heading’s line number so you can copy the location, pin it or open it in VS Code.

When you have a search match or source line selected, **Preview** scrolls to the corresponding block and marks it with a blue bar. A line inside a list, table or fenced code block selects the whole block. **Source** returns to your selection, including any column number. Choose **Show full file** to read from the beginning.

## Inspect file bytes

Select a regular file in Files or Find files and choose **Preview bytes…**. The read-only viewer reads up to 256 bytes at a time on the current SSH connection. It works with binary files and text in any encoding. Each row shows the hexadecimal offset, eight bytes in hex, and printable ASCII. Dots stand in for other bytes.

Use the arrows to page through the file. Enter a zero-based decimal or hexadecimal offset such as `509` or `0x1FD` and press **Enter** to put that exact byte first. **Last byte page** starts at the final 256-byte boundary. **Refresh byte page** rereads the current offset. Each request opens the file again, so a changing file can give different results between pages. If a read fails, the previous page stays visible.

Choose the magnifying glass to search from the displayed offset. Type hex pairs such as `7F 45 4C 46` or `7f454c46`, or check **UTF-8** for exact, case-sensitive text. **Enter** finds the next match and **Shift+Enter** searches backward. From offset zero, a first backward search starts at the end. The first byte of the match becomes the first byte on the page. Use **Back to byte offsets** to return to paging.

Each step checks up to 1 MiB of starting positions, including matches across page boundaries. If the viewer reports more data, step again to continue. A search pattern can be up to 64 bytes. If the size changes, refresh the page before continuing.

Choose **Pin bytes** to keep the displayed page in this window. Navigate to another offset, refresh the file, or open a byte preview on another SSH connection in the same window. **Compare** pairs the pinned page (A) and current page (B) from their respective first bytes. Each row keeps its original file offset. The comparison uses only the captured bytes and makes no SSH requests.

**Changes only** hides equal rows. A dash pair marks a missing byte on the shorter side. Counts cover only the two pages. **Back to bytes** returns to the current file and search. **Unpin** or closing the window releases the saved page.

## Preview images

Choose **Preview image…** on a PNG, JPEG or GIF in the SFTP listing or search results to see the image and its original dimensions. The preview reads a regular file over the pane’s existing connection and displays a scaled still image, including the first frame of an animated GIF. It accepts files up to 8 MiB with dimensions up to 4096 pixels per side and up to 8,388,608 pixels in total.

## Edit a remote text file

Choose **Edit** in the preview to change the text. **Save** replaces the original file. **Save as…** creates a sibling file under a new name. Editing preserves the UTF-8 byte order mark and the line endings on unchanged lines. Each pane keeps one in-memory draft when you close its editor. Use **Resume draft** in the drawer to return to it or **Discard draft…** to remove it. After an SSH reconnect, copy any edits you need, discard the old draft, and reopen the remote file to edit against its current contents. Closing the pane ends its draft.

Choose **New text file…** to start a blank draft in the displayed folder. Enter a filename and choose **Create file** to save it. New files use UTF-8 and LF line endings, and can be empty. If the name already exists, the editor keeps the draft so you can try another name. **Resume draft** restores both the filename and text after you close the editor.

Before replacing a file, w11term compares its contents to the version you opened. If another writer changed it, choose **Refresh and merge…** from the open draft or review. This reads the latest file over the same SSH connection and combines separate edits. For overlaps, compare the draft and current remote text, expand **Original text** if needed, and choose **Use draft** or **Use remote** for each section. **Review resolved changes** shows the combined result. **Use in editor** lets you refine it, and **Upload reviewed changes** checks the latest remote text again before writing. **Cancel merge** returns to the prior draft or review. **Save as…** can still save a sibling copy.

Replacement uses the server’s OpenSSH atomic rename extension and preserves the POSIX mode, owner and group when reported. The replacement gets a new inode, which matters for hard links, ACLs and extended attributes. SFTP has no atomic compare-and-swap, so another writer can still change the file between the last check and the rename. Servers with standard SFTP v3 support **Save as…**. If the connection drops during publication, refresh the directory and preview the destination to see which version reached the server.

## Open in VS Code

From **Edit**, choose **Open in VS Code** to open a local working copy of an existing remote text file. If you opened a diagnostic or selected a file search match, the first handoff uses [VS Code’s Go to Line option](https://code.visualstudio.com/docs/configure/command-line) to jump to that line. Editing the text or refreshing the remote version first drops the jump. Save in VS Code, then choose **Review saved changes** to compare the proposed upload with the captured remote text. **Upload reviewed changes** sends that reviewed snapshot after checking for remote edits. **Use in editor** brings the reviewed draft into the built-in editor. The handoff uses the standard Windows VS Code installation locations or a Code.exe on PATH and is available when w11term runs without administrator rights.

Remote `.code-workspace` files open as local text copies. Uploads use the original SSH filename. For an older working copy with the original extension, choose **Edit copy → Save as text copy** before opening it in VS Code.

To resume after closing w11term, reopen the same remote file in **Edit** and choose **Recover VS Code copy…**. Pick from the registered copies for that file, ordered by modification time in the Windows time zone. Selecting a copy shows its local path. Choose **Review copy** when the authenticated SSH destination, remote path, and original remote bytes match.

If you only remember the host, open **Files → More folder actions → Saved VS Code copies…**. The list groups new handoffs by remote file for the current authenticated SSH destination and shows the most recently modified copies first. From the filter, press **Tab** to reach the paths and use **Up** and **Down** to select one. Tab to **Local copies…** or **Open remote file…** and press **Enter** to review its local versions or open the current remote text. Earlier handoffs without an index entry are still available from **Recover VS Code copy…** on the remote file.

Use **Filter saved file paths** to search the loaded index, including entries beyond the first 64 results. For example, `^/etc dply !archive` finds saved files whose names match `dply` under `/etc` and excludes archive paths. Returning from **Local copies…** keeps the filter.

From a connected SSH pane, choose **Find saved SFTP copies…** in the command palette to open the picker before browsing any remote directory. The path filter is ready for typing when the picker opens.

Choose **Recover SFTP copies offline…** in the command palette to search indexed working copies after a restart, including from a local PowerShell pane. Search by remote path or saved SSH destination, then review a version, reopen it in VS Code, or export it with **Save as…**. Older indexed copies with no saved host identity appear under **Unknown SSH destination**. Opening the connected picker for that destination supplies the identity for future offline searches.

If the remote file was removed, renamed, or has become unreadable, choose **Local copies…** beside that file. Pick a saved version by its Windows-local modification time and size to see its changes against the SSH file captured at handoff. The review supports UTF-8 files up to 256 KiB and shows changes to the BOM and line endings.

When several versions exist, use **Compare against** to choose a different saved copy as the baseline. Removed lines come from that baseline and added lines come from the selected version. Switch back to **Original SSH file** to see the changes since handoff. This comparison is also available in offline recovery.

After saving in VS Code, choose **Refresh review** to load the latest bytes of the selected copy and any comparison copy. A failed refresh keeps the previous review visible.

Choose **Merge these copies…** when both were made from the same captured SSH original. The merge uses the two snapshots shown in the comparison. Independent line edits combine automatically. For overlaps, choose the selected or comparison copy for each conflict and review the result. **Save merged copy** creates a third working copy in the library, using the original file's BOM and line-ending format. Both source copies stay available.

## Edit and restore deployed versions

Choose **Edit copy…** to make a change in w11term, including in offline recovery. **Save as new copy** adds another version to the library and opens its review. The editor preserves the selected copy's UTF-8 BOM and line endings and asks before discarding unsaved edits from the picker.

Choose **Version actions → Name version…** to give a saved copy a name such as “Before deploy.” The name appears beside its timestamp and size in the local library and the comparison chooser. Save a blank name to clear it. Select **Named versions** under **Saved copy view** to search by version name, remote path, or SSH destination. Choose **Review version…** to open the exact copy.

Choose **Version actions → Import local version…** from an active copy to bring in an existing Windows text file, even offline. The new version inherits the selected copy's captured SSH original. From the connected editor, **Recover VS Code copy… → Import local version…** uses the remote text currently open in the editor as the original and works before any saved copies exist. Both paths accept UTF-8 text up to 256 KiB, preserve the file's BOM and line endings, and open the new draft for review. When connected, review the draft on SSH and approve the upload to apply it.

Choose **Version actions → Archive version** from a local review to take that version out of the active lists. Select **Archived versions** under **Saved copy view** to find it by name, path, or SSH destination. You can review and export archived copies offline. Choose **Version actions → Return to active copies** to use a version for editing, comparison, or SSH review again. Archiving preserves the local file, its name, and the captured original.

To permanently remove an archived version, open its review and choose **Version actions → Delete archived version…**, then confirm **Delete archived version**. This removes the Windows copy and its captured original and deployment record. If the working folder contains other files, move them to a separate folder before retrying.

Choose **Open in VS Code** or **Save as…** from the selected version. Export copies the exact saved bytes to a new Windows file, keeps existing destinations intact, and applies the same Windows security marking as an SFTP download. The local review, open, and export actions work when the original remote file is unavailable.

Choose **Review on SSH…** from the connected picker to compare the selected snapshot with that file's current SSH contents. If the file changed since handoff, independent edits merge against the captured original and overlaps open the conflict resolver. **Upload reviewed changes** checks the live file again before replacing it.

**Close editor** and **Resume draft** preserve the exact SSH review for later approval. From any tab in the same window, search the command palette for **Resume SFTP draft**, a filename, profile or pane number. Choose a result to reopen the editor in its original pane. These entries disappear when the draft is gone and stay out of pinned and recent commands.

Choose **Save review locally** to register a separate SFTP version containing the reviewed bytes and the SSH file used as its baseline. It appears in the saved-copy library after a restart. A review resumed after reconnecting can still be saved under its original SSH destination.

Check **Keep deployed version** before choosing **Upload reviewed changes** to save the reviewed bytes and their SSH baseline on Windows before sending them. The copy appears in **Saved copy view → Deployed versions** after SSH acknowledges the upload. If the upload fails, the local draft stays in **Saved files**. Review or export the deployed snapshot, or use **Edit copy…** to start a new draft from it.

From a connected saved-copy review, choose **Compare against → Current SSH file** to see changes from the selected saved snapshot to the live file. The comparison reads the file without opening an editor or writing to SSH. **Refresh SSH comparison** reads the live file again and keeps the prior comparison visible if the read fails.

Choose **Snapshot** above a text preview or **Save SSH snapshot** in a live comparison to keep the exact SSH bytes already read. The new **SSH snapshot** appears under **Named versions** and retains the captured file as its original. You can find, compare, or edit it offline, including when no earlier working copy exists.

The live comparison also checks the acknowledged deployment history for that SSH destination and file, including archived versions. If the captured SSH bytes match a recorded version, **Review matching deployment** opens the most recent match found. A match describes the file at the time of the comparison.

Choose **Save comparison as text…** to save all changed lines from the displayed snapshots, including lines omitted by the preview. The report identifies both sides and labels BOM and line-ending changes. It saves to a new Windows file and works with captured originals, pairs of saved versions, and live SSH comparisons.

To undo a deployed version, open the saved review you uploaded and compare it against **Original SSH file**. Choose **Version actions → Create rollback version** to save the reverse change as a separate draft named **Rollback**. The draft uses the deployed version as its comparison baseline and restores the captured original. **Review on SSH…** merges unrelated edits made since deployment and shows overlapping edits for resolution. Approve **Upload reviewed changes** to apply the rollback.

Choose **Restore to SSH…** and confirm the original directory, type another destination, or use **Browse folders…**. Select **Open restore draft** to review the saved UTF-8 snapshot and enter a filename. **Create file** writes it over the current authenticated connection and requires a free filename. When the saved baseline is missing, the restore editor still shows the full saved text.

Copies made against older remote contents are marked **Remote file changed**. New handoffs keep the original remote text alongside the working copy in the local application data directory. Choose **Merge copy…** to combine separate edits and resolve overlaps inside w11term. Copies without the original text can be merged manually in VS Code using the displayed path. **Upload reviewed changes** checks the remote file again before replacing it.

Use **Browse…** to select a registered copy directly, including one outside the list. The picker starts in that file's working-copy directory. Open its dated draft folder, then **work**, and select the saved file. Copies created before recovery was added can still be opened directly from **editor-work** in the application data directory.

## Follow an SFTP log file

Choose **Tail text file…** in the listing or search results to read up to 200 lines from the last 64 KiB of a regular UTF-8 file. The drawer shows the file size and indicates when it omitted earlier text. **Refresh tail** reads the path again, so it picks up appended output or a log file replaced by rotation. You can select and copy the text.

Choose **Follow tail** to refresh about once a second and keep new output in view. The tail shows leading timestamps with an explicit offset in the client’s Windows time zone. Clear **Windows local timestamps** to see and copy the original text. The last snapshot stays visible while the file is temporarily unavailable during rotation. **Pause follow** stops the automatic reads and keeps the snapshot available to select and copy. Closing the tail also stops the reads.

Run **Preview SFTP file…** from the command palette to read a remote file by path. PNG, JPEG and GIF paths switch to **Preview image** and hide the line field. Choose **Open SFTP log…** for the full log viewer. Enter a line number to see that line in context. Leave it blank for the entire text preview or the newest log page.

For text previews, **Line number** accepts a line such as `42` or a line and column such as `42:8`. Both numbers start at one. To paste a complete location like `src/trace.rs:11:3`, leave the line field empty, paste into the path field and choose **Use line 11:3**. The log viewer offers **Use line 11** because logs navigate by line. Skip this action to keep a literal filename such as `server.log:12`.

Select a path such as `src/trace.rs:11:1` in the terminal before running either command to prefill the path and line. Selected relative paths use the shell’s reported directory. For paths you type, the open drawer’s folder takes precedence. The dialog shows the host and base directory. You can edit both fields or cancel before w11term reads anything. **Preview file** or **Open log** lists the parent directory over SFTP and opens the exact regular file. Spaces and shell metacharacters are literal. You need permission to list the folder and read the file.

Choose **Move to window** on a paused log to keep reading it while you use Files or the terminal. If you are viewing a list of matches, open a result first. The [detached reader](logs.md#pop-out-a-snapshot) uses the local capture, keeps the highlighted line, and restores an active search in the background. The original window returns to the folder. The reader stays on that snapshot even if the remote file changes. Reopen the file in Files to follow new output.

Choose **Find recent SFTP log…** to search pinned logs and the last 32 distinct log paths opened successfully in this SSH pane. Search by filename or folder and press **Enter** to read the current file from the server and show the newest page. To start watching for new entries immediately, press **Shift+Enter** or choose **Follow**. **Pause follow** stops the automatic updates. Closing the drawer keeps the history in memory. Reconnecting or closing the pane clears the history.

To select the log in its folder without opening it, press **F4** or choose **Show in Files**.

In the picker, choose **Pin log to profile** or press **Ctrl+Enter** to remember a live log across connections. Choose **Unpin log** or press **Ctrl+Enter** again to remove it. The saved profile keeps up to 64 log paths per verified SSH destination, separately from file preview pins. Opening a pinned log always reads the newest page at that path, even after rotation. Use a saved log bookmark to keep a particular snapshot and line.

Choose **Open full log…** from the file actions, search results, or a paused tail. It opens on the newest page with selectable monospace text, aligned line numbers, and color for common timestamps and severity labels. A leading ISO timestamp with an explicit offset is shown in the client’s Windows time zone, using the offset in effect on that date. Clear **Windows local timestamps** to view the original timestamp. **Find** searches the timestamps as displayed and supports regex and case matching. In the Find field, press **Enter** to find the first matching line or advance to the next one. **Shift+Enter** starts at the last matching line or moves back. Both directions wrap. You can also choose **Previous match** or **Next match**.

Choose **Save log snapshot…** to save the entire current capture with its SSH endpoint and remote path. The snapshot keeps the original file bytes, timestamps, and line numbers. Open it from **Open saved diagnostic…** or with `w11term --open-health-log` to browse it offline. To find pauses between repeated events, run `w11term-cli search-ssh-log service.txt --gaps --limit 5 heartbeat`. The [gap report](../control/logs.md#find-gaps-between-matching-entries) gives the longest intervals, timestamps and original line numbers across the whole search.

Highlight a line and choose the bookmark icon beside **Copy log entry** to save and name it in one dialog. The snapshot keeps the full captured file with its original timestamps, and the bookmark keeps the original line number. Use **Find saved log bookmark…** to return to it later.

After finding a match, choose **Save matches…** beside **Find** to write a local UTF-8 report. It includes the SSH endpoint, remote path, search options, and matching lines from every page with their original line numbers. The report uses the selected timestamp format and the snapshot available when the save dialog opens. It records any lines skipped by the 64 KiB search limit.

Choose **Show matches** to browse the captured file's matching lines. Expand **Longest gaps between matches** to find pauses across the full captured file. Choose either line number to inspect that end of the gap. Select a line to see its surrounding entries, then choose **Back to matches** to return to the same results page. **Save with context…** includes nearby entries for the whole search. Resuming follow clears the list so a later search uses the new capture.

Type a line number next to the displayed range and press **Enter** or choose **Go to line** to highlight that line. An out-of-range number leaves the current page visible and reports the available range. Like paging or searching, jumping to a line pauses follow.

Use **Back** and **Forward** beside the page arrows to revisit up to 32 positions in the open SFTP log. Jumps by line, time, page or match share one history. A new jump after going back replaces the forward path. If you change searches, a previous match reopens as a selected line. Resuming follow clears the history so an old position cannot lead into a rotated file.

Type an incident time and press **Enter** or choose **Go to time** to highlight the earliest captured timestamp at or after that instant. Use a Windows-local time such as `2026-06-30 17:05` or include a UTC offset to distinguish repeated local times. The jump searches the captured text and pauses follow.

Choose **Copy log entry** when a line is highlighted to copy the SSH endpoint, remote path, original line number, and displayed entry as plain text.

Use **Explain…** beside the copy action to review a highlighted SFTP log row with OpenRouter. Pause follow first. The analysis sidebar reuses the indexed capture and supports search, cited lines and follow-up excerpts even if the remote file rotates. You can edit or redact the draft before sharing it. Switch to the shell and back to continue from the same line. **Close source log** releases the capture and keeps your conversation.

Choose **Follow log** to jump to the end and read appended bytes as the log grows. **Pause follow** keeps your current position and cancels an in-progress download while checks for new output continue. Paging or searching also pauses follow. A shorter file or a changed byte sample at the saved boundaries marks a log change. Resuming follow after such a change opens the current file and restarts line numbering. The viewer uses a temporary local file and supports up to 256 MiB. Long lines are shortened for display. When you open a match, the preview shows the matching part. **Copy log entry** includes the selected line up to 64 KiB, even when the preview is shorter. Longer lines are skipped during search and labeled **Copy shortened entry** when selected by number or time. The lightweight **Follow tail** view continues to work for larger files.

While following an SFTP file, enter text or a regex and choose **Pause on next match**. This watches newly completed lines in each download using the current case and timestamp settings. A partial line waits for its newline. Truncation or replacement restarts the watch at the first line of the new file. The first match opens in context, and the rest of that download stays searchable. **Cancel pause on match** or editing the search disarms the watch without stopping follow. Each accepted pause sends one [Attention alert](alerts.md) with the line number in that version of the file.
