# Command palette and offline manuals

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Find actions](#find-actions)
- [Saved commands](#saved-commands)
- [Look up a command](#look-up-a-command)
- [Examples and private pages](#examples-and-private-pages)

## Find actions

Open **More → Command palette…** or press **Ctrl+Shift+K** to search actions for the current window. Search by words in any order, a profile name, or a current shortcut. You can also type letters in order within a command name, such as `rnmtb` for **Rename tab…**. Literal matches appear first, and the fuzzy results favor word starts and groups of consecutive letters. Use Up and Down to highlight a result, then press Enter or click it. Disabled commands stay visible when their pane or connection requirements are unmet. Escape returns to the current pane. The palette also works from Settings and other utility tabs.

With an empty search, **Recent actions** shows up to six actions you chose from the palette, newest first. The list belongs to the current window and shows actions available in the current tab or pane. Typing a query uses the usual search ranking.

Check **Available actions only** or press **F6** in the command palette to hide actions you cannot run from the current tab or pane. The window remembers the filter when you reopen the palette. Clear it to see unavailable commands and manage any hidden pins.

Highlight an action and choose **Pin selected action**, or press **Ctrl+Enter**, to keep it in **Pinned actions** above recents. Pins are shared across windows and survive app restarts. Press the same shortcut or choose **Unpin selected action** to remove a pin.

With the search empty, select a pin and use **Ctrl+Up** or **Ctrl+Down**, or the arrow buttons, to move it. The pin stays selected. If **Available actions only** hides some pins, they keep their places. Reopen the palette in another window to see the new order there.

Search `is:pinned` to find a pin or `is:recent` to find an action you used in this window. A recently used pin matches both. Try `is:recent !is:pinned` to find actions you might want to pin. Use `is:available` or `is:unavailable` to check what can run here. To clean up old pins, turn off **Available actions only**, search `is:pinned is:unavailable`, and press **Ctrl+Enter** on a pin to remove it.

To change a shortcut, highlight a remappable action and press **F4** or select the pencil beside **Pin selected action**. This opens its [keyboard editor](controls.md#remap-pane-shortcuts) without running the command. You can assign a key even when the action is unavailable in the current pane. If another Settings edit is open, finish or cancel it first. Reopening the same shortcut keeps your draft.

Saving, clearing, restoring the default, or canceling takes you back to the same tab and palette search. If the new key no longer matches your search, the action stays selected above the matches until you change the search. Switching tabs during the edit leaves the draft in Settings and cancels the automatic return.

Search `is:remappable` for actions with a keyboard editor. Narrow that list with `is:assigned` or `is:unassigned`. Try `is:unassigned pane` to find pane actions that could use a key. Use `is:customized` to see changes from the defaults, including keys you cleared. These filters use the active window’s bindings. **Available actions only** still applies. Prefix a filter with an apostrophe to search for the literal text.

Matching letters appear in bold in the command name or keyboard shortcut, so you can see which parts of each result matched your query.

Press **Page Up** or **Page Down** to move through a full page of results in the command palette, its dedicated pickers, the pane picker, or **Find in all panes**. The page size follows the current window and the space used by help or previews. The search box keeps keyboard focus.

Choose **?** or press **F1** inside the command palette to see search examples while keeping your current query and results.

Use `'raw` for a literal substring, `'tab'` for a whole word, `^open` for a prefix, and `F8$` for a suffix. Put `!` before a term to exclude it, as in `^open !recent`. A standalone `|` joins adjacent alternatives, so `^open tab$ | pane$` looks for names starting with **Open** and ending in **tab** or **pane**. Use a backslash to include a space or operator in a term, as in `^rename\ tab$`. [fzf search syntax](https://github.com/junegunn/fzf#search-syntax)

## Saved commands

Under **Settings → Saved commands**, add a name and a one-line command you reuse. In **Command history**, select a completed command and choose **Save as command…** to keep its original text under a name you choose. Search the palette by name or choose **Find saved command…** to search only that library. Use `^status\ check$` for the exact name **Status check** or press **F1** for more examples. Choosing a result inserts its text into the focused, writable direct SSH or local shell. You can edit the line in the shell before pressing Enter. Commands are stored as plain text on this Windows account.

To make a reusable template, save a line such as `journalctl {{[-u|--unit]}} {{service}} --since "{{time}}"`. In either palette, highlight the command and press **F2**, or choose **Fill…** beside it. Pick a flag spelling and enter values for the named fields. Repeated names share one value. Check the preview carefully. Values are substituted verbatim, including shell punctuation. Add any necessary quotes yourself. **Insert into terminal** leaves the line for review. Press **Esc** in the form to return to your search without inserting anything.

To start a [command draft](controls.md#compose-a-command), press **F5** on a saved command in either palette. For a template, press **F2** first, fill the fields and choose **Compose** on the preview. The draft stays in your direct SSH or integrated PowerShell pane, even while the shell is busy. It leaves any existing draft alone.

For example, start with `rg -n ERROR --`, press **Esc** and add marked paths from SSH Files. Check the line in the composer before choosing **Insert**. To keep this version too, choose **Save as command…** and give it a new name. The original stays unchanged. Review the line for secrets first, especially if it includes values you filled in.

On a writable direct SSH pane, press **F3** on a saved command or click the play icon to [review it in the SSH scratchpad](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad). This opens the original line for editing. To use specific values, press **F2**, fill the fields and click the play icon beside **Insert into terminal**. Check the SSH destination and command, then choose **Run on SSH**. Opening a review leaves your shell input untouched.

To review several saved checks together, search the main palette by [check set name](../control/scratchpad.md#reuse-a-set-of-checks) or type **Review SSH check set**. The result shows the number of checks. **Enter** opens an editable review on the active SSH connection.

Selecting the command itself always uses the original text, so literal braces in commands such as `docker ps --format '{{.Names}}'` still work. To mix literal braces and placeholders in a filled command, write `\{\{.Names\}\}` for the literal part. Filling a command leaves the saved copy unchanged.

If you remember the command but forgot its name, open **Find saved command…** and enter `text: --since` or `text: ^journalctl !debug`. This searches the command lines and shows an excerpt near the first match. Use `text:` alone to browse previews. Clear the prefix to return to name search. The general palette always searches names. Take care when sharing your screen because a command may include private data.

## Look up a command

Open **More → Command reference** to browse short manuals beside the terminal. Search for a command like `rg`, a subcommand like `git checkout`, or a task like `comparative benchmark`. Task search includes descriptions and example labels from the selected platform and common pages, including private manuals. **Look up selected command** finds the closest exact manual for a highlighted invocation such as `git checkout -- main.rs`. Selections without an exact command match use ordinary reference search. The platform defaults to Windows for local shells and Linux for WSL and SSH. The platform dropdown also applies to highlighted lookups. Each result identifies its platform and links to the command's documentation where available. w11term adds offline Linux pages for `diskwatch`, `mdd` (mddog), and `netwatch` when the catalog has no match.

On Windows, the offline catalog also covers `Get-Process`, `Get-Service`, `Get-WinEvent`, `Select-Object`, `Group-Object`, `ForEach-Object`, `Write-Output`, and `Format-Table`. Look up `Get-Process` for a working set ranking or `Get-Service` for a list of running services. Your private pages and matching tldr-pages take precedence.

Look up a pipeline from selected text in Linux or PowerShell, command history or the book icon on an analysis suggestion. For example, `git log -5 | rg "error|warning" | head` offers the known manuals in command order. **Manuals on this line** switches pages without changing the original line. A new search leaves the list. This handles up to 16 commands on one line of up to 4,096 bytes. A PowerShell tab or a PowerShell code block uses PowerShell quoting even when you choose a different manual platform. Batch commands and complex expressions such as nested substitutions or script blocks keep the first-command lookup.

Follow **See also** links to open related manuals offline. **Back to previous manual** restores the previous page, search query, and selected match.

Enable **Fuzzy search** to use the palette’s search operators on command names, titles, and platforms. For example, `^windows$ ^get gchld` finds **Get-ChildItem** for Windows. Choose **?** for examples. Turn off **Fuzzy search** to search descriptions and example labels for a task.

Use `w11term-cli command-reference "git checkout" --platform linux --format text` to read a manual offline from a shell. Add `--search` for task or partial-name matches. [Offline command reference](../control/system.md#offline-command-reference)

Use `w11term-cli open-command-reference "git checkout" --window 2` to show the manual in a running window while keeping keyboard focus where it is. [Control options](../control/system.md#offline-command-reference)

## Examples and private pages

Choose **Copy** to copy an example, or **Edit example** to fill in its placeholders. **Insert into terminal** puts the edited text in the selected writable shell. Press Enter in the terminal when you are ready to run it. English pages are available offline on first launch. **Update pages** downloads the latest English archive from tldr-pages and keeps the current pages available if the update fails. Search for a command and choose **New private page** or **Edit private page** to save TLDR-format Markdown for the selected platform. Private pages live in `%LOCALAPPDATA%\w11term\command-reference\pages\<platform>\<command>.md` and can also be edited outside w11term. [tldr-pages](https://github.com/tldr-pages/tldr)

Choose **Save page** on a manual to keep it in **Saved pages**. Each entry remembers the command and its platform, including private pages with the same command name as a bundled manual. The list stays available after restarting w11term. Use **Remove from saved pages** on an open manual to remove its shortcut. When a manual disappears from the catalog, its saved entry offers removal from the list.

In the private page editor, choose **Import Markdown…** to load a UTF-8 manual from a file. Review or edit it in the draft and choose **Save private page** to publish it for the displayed command and platform.

Switch to another sidebar and reopen **Command reference** to resume a draft or return to an installer. Work already in progress can finish while the sidebar is hidden.

Choose **Export Markdown…** in the editor to save a UTF-8 copy of the current draft to a separate file. The draft stays open and the library keeps its saved version.

Choose **Review private page removal…** in an existing manual’s editor to archive its saved Markdown and reveal the bundled manual when available. Open that command and platform in the editor and choose **Archived versions…** to preview a saved version. **Use archived draft** loads it into the editor for review before **Save private page**.

From the command palette, choose **Find saved manual…** and search by page title, command name, or platform. Try `^linux$ ^rg$ tmrgn` to find a Linux page for `rg` titled **Team rg notes**. Press **F1** or choose **?** for search syntax, **Enter** to open the selected manual beside the current pane, or **Esc** to leave the search.

After editing an example, choose **Save as command…**, give it a name, and choose **Save to commands**. This works offline and without a writable terminal. The shared command library keeps the edited text for recall from the command palette or an SSH group. Inserting or sending a saved command takes a separate action.

Choose **Fill placeholders…** in the example editor for a form with one field per distinct value and a choice for each short or long option. Enter values as they should appear in the command. The live preview includes the manual's surrounding quotes. **Apply values** returns the preview to the editable draft for review, saving, or insertion. [tldr-pages example syntax](https://github.com/tldr-pages/tldr/blob/main/CLIENT-SPECIFICATION.md#page-structure)

Choose **Ask…** in the example editor to open a new analysis. It starts with the manual’s platform and the edited command. Redact private values, ask about a flag or side effect and review the request before sending. Reopen **Command reference** to return to the original edit. To compare an example with terminal output or a previous answer, choose **Attach example** while that analysis is open.

While reviewing a suggested SSH command, open the book icon and edit a Linux or common example. **Use in review** replaces the whole line. **Undo example** brings back your previous edit. Check the destination and the entire line before choosing **Insert without Enter**. If you left an example open, the book icon restores it before switching manuals.

From **Command history**, select an entry and choose **Look up command manual**. Command reference opens beside the history entry and uses the source pane's platform. It looks for a manual matching the leading command and subcommand words, then falls back to the executable.

To look up a command while reading its output, choose **Look up manual for command in view** in the palette. This uses the command reported by the shell, even when its prompt is above the viewport. At the live edge it uses the latest visible completion. If the shell did not report the command, select the command text and use **Look up selected command**. Assign `lookup_command_in_view` in Shortcuts for one-key access.
