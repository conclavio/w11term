# Shortcuts, copy and paste

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Default controls](#default-controls)
- [Remap pane shortcuts](#remap-pane-shortcuts)
- [Clipboard and selection](#clipboard-and-selection)
- [Keyboard copy mode](#keyboard-copy-mode)
- [Keyboard hints and links](#keyboard-hints-and-links)
- [Compose a command](#compose-a-command)
- [Paste confirmation and OSC 52](#paste-confirmation-and-osc-52)

## Default controls

| Input | Behavior |
| --- | --- |
| Ctrl+Tab / Ctrl+Shift+Tab | Cycle through tabs or type a tab number. Release Ctrl to switch or press Escape to cancel |
| Ctrl+Shift+T | Open another tab using the startup connection or terminal lab |
| Ctrl+Shift+W | Close the selected tab |
| Ctrl+Alt+1 through Ctrl+Alt+9 | Select a tab by its position |
| Drag / double-click / triple-click | Select text / a word / a line; selection is copied automatically |
| Alt+drag | Rectangular selection |
| Right-click | Paste; with auto-copy disabled, copy an existing selection first |
| Ctrl+V (by default) / Ctrl+Shift+V / Shift+Insert | Normal paste, using negotiated bracketed-paste mode. In interactive PowerShell or named WSL panes, paste files copied in Explorer as quoted paths. |
| Ctrl+Alt+V / Clipboard → Paste raw | UTF-8 clipboard bytes, without bracket markers, trimming, newline conversion, or key encoding |
| Ctrl+Shift+A | Select all retained text in the focused pane |
| Ctrl+Shift+C / Ctrl+Insert | Copy the selection as plain Unicode text |
| Ctrl+C with a selection | Copy; without a selection, send Ctrl+C to the remote program |
| Ctrl++ / Ctrl+- / Ctrl+0 | Increase / decrease / reset font size (16 DIPs) |
| Ctrl+mouse wheel | Zoom the font |
| Ctrl+click a URL | Open an HTTP(S) or mail link. Hover first to underline the link and see where a web link goes. |
| Ctrl+click an SSH path | Select the entry in Files or preview a diagnostic at its source line |
| Middle-click a command’s output | Inspect that command in [Command history](history.md#navigate-command-output) |
| Shift+PageUp / Shift+PageDown | Browse scrollback by one visible page |
| Alt+Shift+PageUp / Alt+Shift+PageDown | Scroll all visible splits by one page of the focused pane |
| Alt+Shift+mouse wheel | Scroll visible splits together without forwarding wheel input to applications |
| Scroll up one line / Scroll down one line | Move the focused pane by a single screen row. Use the palette or assign `scroll_up_line` and `scroll_down_line` under **Settings → Keyboard**. Hold the key to repeat. These actions leave alternate-screen apps alone. |
| Ctrl+Shift+Home / Ctrl+Shift+End | Oldest retained history / return to the live screen |
| Ctrl+Shift+Up / Ctrl+Shift+Down | Previous / next OSC 133 prompt |
| Ctrl+Shift+F | Find text or a regular expression in the current pane’s scrollback |
| Ctrl+Shift+K | Search terminal actions and launch profiles |
| Ctrl+Shift+P | Find a pane by title, profile or SSH destination |
| Enter in find / F3; Shift+Enter / Shift+F3 | Next / previous find result, wrapping at either end |
| Escape in Find | Close Find and keep the current position |
| Shift+Escape in Find | Close Find and return to the original scrollback row, or follow new output if you started at the live edge |
| Mouse wheel | Scrollback using Windows' wheel-line/page preference, including accumulated fractional deltas; remote wheel events when mouse reporting is enabled |
| F11 | Toggle borderless fullscreen |
| F5 in the local lab | Reload the protocol demo |
| Ctrl+L in the local lab | Clear the display |

To compare two logs, line up each pane independently, then hold **Alt+Shift** while scrolling. Every visible split moves by the same number of rows. Each stops at its own history boundary. Wheel paging uses the pane under the pointer as the page size. Keyboard paging uses the focused pane. Panes hidden by zoom, other tabs and alternate-screen programs stay put. Release the modifiers to scroll one pane again.

The palette commands **Scroll visible panes up a page** and **Scroll visible panes down a page** are also available in **Settings → Keyboard** as `scroll_visible_panes_up` and `scroll_visible_panes_down`.

Double-click either part of a word that wraps at the edge of the pane to select the whole visible word. Triple-click any part of a wrapped line to select all its visible rows. Both gestures stop at a hard line break or the edge of the visible screen. Alt keeps selections rectangular.

Hold the second click and drag to extend a selection by whole words. Hold the third click and drag to select whole lines. You can reverse direction without losing the word or line you started on.

Hold Shift to select or right-click paste when a remote TUI enables mouse reporting. Selection retains scrolled rows, joins soft-wrapped lines, and copies graphemes without font/color formatting. Native pointer capture lets dragging continue outside the canvas, with automatic scroll at its top/bottom edges.

Use **Settings → Word selection delimiters…** to choose which punctuation separates words for double-click selection and screen-reader word navigation. For example, removing `/` keeps `/usr/bin` together. Leave the field empty to split on whitespace alone. **Save** updates existing panes. **Restore default delimiters** puts the original characters back in the editor so you can review them before saving.

## Remap pane shortcuts

Choose **Settings → Keyboard** to edit shortcuts for panes, tabs, the command palette, the pane picker and workspaces. Select **Edit…**, then **Record shortcut** and press a combination such as `Ctrl+Alt+Right` or `F8`. You can also type the shortcut in the field. Review the result and choose **Save shortcut**. **Clear shortcut** releases the key for the terminal. **Restore default** restores the action’s original binding. Saved changes apply immediately and update pane menus.

Recording listens for one combination in this window. **Esc** or **Stop recording** keeps the previous entry. Leaving the tab or switching windows also stops recording. Use Left Alt for shortcuts so Right Alt stays available for typing. Windows may intercept system shortcuts before the editor sees them.

Use **Find by key** on the Keyboard page to check one exact combination against the current bindings, including **Summon this window**. Press **Esc** to cancel. If a key is unassigned, search for an action and choose **Use F7**, for example, to preview the change. You still need to save it. **Back to search** restores your original text filter.

Select **Customized only** to see saved actions whose current keys differ from their defaults. The list includes cleared shortcuts and any action that lost its default key to another binding. Search by action, current key or default key. **Find by key** still checks all actions. The **Summon this window** shortcut lasts only for this window and stays out of the customized list.

Use **Export keyboard shortcuts** (the save icon beside **Review reset…**) to back up this window’s local bindings. The suggested filename is `w11term-shortcuts-YYMMDD_HHMM.json`. Choose a new name if the destination exists. The file includes all recognized actions, even those hidden by a filter. Unassigned actions have a `null` key. Profiles, credentials, other preferences and the temporary global shortcut stay out of the file.

Choose **Import keyboard shortcuts** (the folder icon) to open a backup. Review **Current** and **Imported** side by side, then choose **Apply shortcuts** to use the changes in this window and future launches. **Cancel** keeps your bindings and filter. The review holds a snapshot of the file. To pick up edits to the file, cancel and open it again. If another window saved different shortcuts, select **Reload shortcuts** and import again.

You can also share just a few bindings. Save a UTF-8 JSON file up to 128 KiB using the action IDs in an export. Omitted actions keep their keys. To move a key, include both its old and new actions and either clear or reassign the old one. This example assigns `F8` to **Focus right** and clears **Focus left**.

```json
{
  "format": "w11term-keyboard-shortcuts",
  "schema_version": 1,
  "bindings": {
    "focus_right": "F8",
    "focus_left": null
  }
}
```

The review rejects unknown or repeated actions, invalid keys and conflicting assignments. If an imported key conflicts with **Summon this window**, change or clear the summon shortcut first.

**Review reset…** shows every customized action with its current and default keys, including changes hidden by the search. **Restore defaults** applies the whole list together in this window and saves it for future launches. **Cancel** leaves your bindings and search intact. If another window changed the saved shortcuts, choose **Reload shortcuts** and review the updated list. If a default conflicts with **Summon this window**, change or clear the summon shortcut first.

If another action uses the key, the editor names it as you type. For example, **Reassign F7** moves `F7` to the action you’re editing and leaves its previous owner unassigned. **Cancel** keeps both bindings. Restoring a default that’s in use also asks you to reassign it. To resolve a conflict with **Summon this window**, clear or change the existing shortcut first. The global shortcut belongs to the current window.

**Copy selection as one line** and **Paste as one line…** start unassigned. Search for `one line` in **Keyboard** to assign either action. The copy shortcut also works in [keyboard copy mode](#keyboard-copy-mode), including immediately after **Select all terminal text**. The paste shortcut opens the [confirmation preview](#paste-confirmation-and-osc-52). The Clipboard menu and command palette show your current shortcuts.

| Pane action | Default shortcut |
| --- | --- |
| Split right or below | Ctrl+Alt+Shift+Right or Down |
| Focus a neighbor | Ctrl+Alt+Arrow |
| Resize the focused split | Alt+Shift+Arrow |
| Zoom pane or restore layout | Ctrl+Alt+Shift+Z |
| Close focused pane | Ctrl+Alt+Shift+W |

## Clipboard and selection

Turn on **Settings → Send Ctrl+V to the terminal** (`interaction.sendCtrlVToTerminal`) to use **Ctrl+V** in a terminal program, for example to enter visual block mode in Vim. The setting applies immediately to terminal panes. **Ctrl+Shift+V** and **Shift+Insert** still paste normally, and **Ctrl+Alt+V** still pastes raw text. In copy mode **Ctrl+V** still selects a rectangle. Windows text fields keep their usual paste shortcut.

Open **Tab menu → Clipboard** for **Paste**, **Paste as one line…**, **Paste raw**, **Copy selection**, and **Select all terminal text**. Press **Ctrl+Shift+A** to select the focused pane’s retained text, including lines above the viewport. Press **Ctrl+Shift+C** to copy it as plain text, or **Esc** to cancel. Selecting leaves the clipboard untouched even when copy-on-select is on. In a full-screen application using the alternate screen, the selection covers that application’s text. For output larger than the 1 MiB clipboard limit, use **Pane layout → Save scrollback as text…**.

Select several lines and choose **Copy selection as one line** in **Clipboard** or the command palette. In keyboard copy mode, press **o** with a selection. For example, select a column of PIDs with **r** and press **o** to put `731 42 8` on the clipboard. This uses the same spacing rules as [Paste as one line](#paste-confirmation-and-osc-52). Normal copy and copy-on-select keep their usual line breaks.

To quote terminal output in a bug report, choose **Clipboard → Copy selection as Markdown**. For a mouse selection, you can also use the command palette. In keyboard copy mode, press **Shift+M**. To use the same shortcut for both kinds of selection, assign one under **Settings → Keyboard**.

The clipboard gets one fenced `text` block containing only your selection. It keeps indentation, blank lines and your rectangular selection padding setting. Hidden formatting characters appear as escapes, and the fence expands to enclose any backticks in the text. The 1 MiB clipboard limit includes the fence.

## Keyboard copy mode

To fine-tune a selection made with the mouse or a screen reader, press **Ctrl+Shift+X**. The cursor starts at the end you last moved. Use the arrows to adjust it, press **x** to switch ends, then **y** to copy. Rectangles keep their shape. Entering copy mode leaves the clipboard alone, even with copy-on-select enabled.

In **Keyboard copy mode**, press **s** to save the selection as text, **p** to pin it or **d** to compare it with the reference. These keys also work after **Select all terminal text**. Each action reads the full selected range, including offscreen rows, and honors rectangular selection padding. If the terminal changes the selected rows before capture, select them again. Saving accepts up to 32 MiB. Pinning and comparing accept up to 256 KiB per selection.

**Ctrl+Shift+X** or **More → Panes → Input → Keyboard copy mode** lets you select text in the focused pane while its session continues running. Move with the arrow keys or **h/j/k/l**, page with **Page Up/Down**, use **Home/End** or **0/$** for the edges of a row, and **g/G** or **Ctrl+Home/End** for the ends of retained history. Press **v** for character selection or **Shift+V** for whole rows, then **y** or **Enter** to copy plain text. Soft-wrapped rows join in character and line selections. **Esc** cancels and restores your previous viewport. Inside an alternate screen the current grid is available. Remap the activation shortcut under **Settings → Keyboard**.

To copy columns from a table, move to one corner, press **Ctrl+V** or **r** in copy mode, move to the opposite corner, then press **y** or **Enter**. A rectangular selection copies each displayed row on its own line, including across a soft wrap. **Settings → Remove trailing whitespace in block selections** controls whether short rows are trimmed or padded to the selected width. Press the same selection key again to clear the selection, or switch between character, line and rectangular selection while keeping the original anchor.

The copy-mode status moves to the edge opposite the cursor. It shows the number of selected screen rows, or columns × rows for a rectangle. Press **F1** or **?** to show or hide the shortcut guide without changing your selection or pending count. Your next movement also hides the guide. **Esc** exits copy mode.

Press **x** to switch which end of the selection you move. If you selected one character too early, press **x**, then **Right** to trim it. Press **x** again to adjust the other end. For a rectangle, **x** moves to the opposite corner. The viewport follows the active end across scrollback. **Esc** still returns to where you entered copy mode.

To skip indentation and trailing spaces on the current screen row, press **Shift+Home** or **Shift+End**. **^** (Shift+6) also goes to the first nonblank character. On an empty row the cursor stays put. To select the text between the edges, press **Shift+Home**, **v**, then **Shift+End**.

In copy mode, **w** or **Ctrl+Right** moves to the next word start, **b** or **Ctrl+Left** moves to the previous word start, and **e** moves to the next word end. The **Word selection delimiters** setting controls where punctuation splits a word.

Press `*` (Shift+8 or numpad multiply) or `#` (Shift+3) to jump to the next or previous occurrence of your selection. With no selection, this searches for the word under the cursor. The search is literal and case-sensitive. Select up to 4 KiB on one logical line, including soft wraps. Use **n** and **Shift+N** to continue, or **3n** to jump three matches. You can start anywhere in retained history. Copy mode loads up to 10,000 matches at a time and wraps at the ends. If output changes before you cross into another set, use `*` or `#` to search again. Leaving copy mode discards this search and keeps your previous Find query and clipboard intact.

To retrace jumps, press **Ctrl+O** or **-** to go back and **Ctrl+I** or **=** to go forward. A count such as **2-** goes back two jumps. Copy mode remembers up to 64 jumps between search hits, matching brackets, command outputs, failures and bookmarks, plus **g**, **Shift+G**, **Page Up**, **Page Down** and **Select all terminal text**. Each jump restores the view, cursor and selection, including which end you were adjusting. Rows that have changed, left scrollback or can no longer be verified are skipped. A new jump clears the forward history.

After returning to a match, press **n** or **Shift+N** to continue from that occurrence, even across groups of 10,000 matches. Starting a new private search keeps earlier selections in the jump history and discards the previous private search.

Starting a new **\*** or **#** search releases the previous search results, so going back restores the selection but only the latest search can resume with **n**. **Esc** exits copy mode and discards this history.

On a parenthesis, square bracket or brace, press **%** (Shift+5) or **t** to jump to its partner. Press **v**, **%**, **y** to copy a whole nested block. Matching follows visible brackets in either direction across wraps and scrollback, including brackets inside quotes. A missing or mismatched partner leaves the cursor and selection in place and cancels queued keys. Each scan covers up to 4,096 rows, 262,144 cells and 256 nesting levels.

From inside a pair or on either bracket, press **u** to select the contents without surrounding whitespace or **Shift+U** to include the brackets. A count selects an enclosing level. For example, in `{[one], (two)}` with the cursor on `two`, **u** selects `two`, **Shift+U** selects `(two)` and **2u** selects `[one], (two)`. A missing level or empty inner selection clears the old selection.

Press **q** on a quoted value to select its contents without surrounding whitespace. **Shift+Q** includes the quotes. For example, on `path="/srv/game logs"`, **q** selects `/srv/game logs`. Single quotes, double quotes and backticks pair from left to right on one logical line, including soft wraps. A backslash escapes the next character and stays in the copied text. An apostrophe after a letter or digit cannot start a pair. Missing quotes and empty contents clear the old selection.

Press **i** to select the word under the cursor, or **Shift+I** to select the whole field, including punctuation. Use a count such as **3i** to include two more words and the spaces or delimiters between them. Punctuation runs count as words when listed in **Word selection delimiters**. A selection can cross a soft wrap. On a blank or concealed cell, these keys clear the selection.

Hold **Shift** with **W**, **B** or **E** to make the same moves across whitespace-separated fields. A URL, a path or `host:port` stays together. To copy the next field, press **Shift+W**, **v**, **Shift+E**, then **y**. Both kinds of motion support counts, skip whitespace and continue through soft wraps and retained scrollback.

Type a count before a movement to repeat it. **12j** moves down twelve rows and **3w** advances three words. Counts also work with the arrows, **h/j/k/l**, **b/e**, **Ctrl+Left/Right** and **Page Up/Down**. The overlay shows up to four digits. **Backspace** removes the last digit. **0** on its own still moves to the start of the row. To select ten rows, press **Shift+V** and then **9j** because the starting row is already selected.

With [shell integration](integration.md), press **[** or **]** to jump to the previous or next command output. **{** and **}** visit only failed commands with a reported nonzero exit status. Use **,** and **.** for previous and next [scrollback bookmarks](search.md). These jumps start at the copy cursor and accept counts. For example, **2[** goes back two outputs. The selection anchor stays in place. A rectangular selection keeps its column. Other jumps move to the first column of the destination row.

Press **m** to toggle a bookmark on the row under the copy cursor. **Bookmarked** appears in the status when that row is marked. Your selection stays active, so **x** lets you mark the other end. Your assigned bookmark, command-output and failed-command shortcuts also work relative to the copy cursor. Use bookmark search to edit individual marks if a resize brings several onto one row.

Press **c** in copy mode to select a completed command’s output. For example, press **[**, **c**, then **y** to copy the previous output. From a [Find match](search.md#find-text-in-one-pane) inside an error message, **c** expands the selection to the command’s output. Press **x** to adjust the start. The selection uses the shell’s OSC 133 markers, so it leaves out the prompt even when it shares a row with the output. Empty or erased output stays unavailable.

With a single visible command selected, press **F2** or your **Compose command** shortcut to edit it in the [command composer](#compose-a-command). You can do this while the shell is busy. An existing draft, a selection spanning multiple logical lines or hidden text leaves you in copy mode with the selection intact. Nothing is inserted until you choose **Insert**.

With a selection active, press **a** to start an editable [analysis](analysis.md) or **f** to attach it to an existing follow-up for this pane and connection. Your draft question stays in place. If a follow-up is unavailable, the selection stays active. Review the text for secrets before sending. Neither shortcut writes to the clipboard or submits a request.

## Keyboard hints and links

In an SSH pane, **Ctrl+Shift+click** an HTTP or HTTPS link to `localhost` or `127.0.0.1` to [review a local port forward](remote-sessions.md#forward-a-local-port). In Keyboard hints, select that link and press **T**. Choose **Copy forwarded URL** on a running listener to keep the path, query and fragment. Ordinary **Ctrl+click** and **Enter** still open the original URL.

Open **Keyboard hints** with **Ctrl+Shift+H**. Use **Tab** or **Shift+Tab** to step through the labels in either direction. The arrow keys work too. For a dense screen, type part of a label first to cycle through just the matches. **Backspace** returns to that filtered list. Moving between hints never opens a link or copies anything.

To copy several hints, select a label and press **Space** to mark it. Move with **Tab** or the arrows, then press **Space** again to add or remove a mark. Marked labels are teal and underlined. The banner shows the count. With marks set, **C** on a selected label or **Enter** copies all marked targets in screen order, one per line. This also works when the highlighted label is a URL. **Esc** discards the marks without changing the clipboard.

After choosing a hint, press **F** to find it in scrollback or **Shift+F** to find it across panes. Your assigned Find shortcuts also work. Search uses the literal pattern match, filename without line numbers, or visible link caption. The clipboard stays unchanged. A hint longer than 4 KiB stays selected so you can choose another action.

Press **V** on a hint to select its displayed text in [keyboard copy mode](#keyboard-copy-mode). For example, select a filename and extend the selection right to include the line and column. A hyperlink selects its visible caption. If the terminal replaces those cells while hints are open, reopen hints to select the new text.

In PowerShell and named WSL panes, **Ctrl+click** a path to select it in File Explorer. For a diagnostic such as `src/main.rs:12:8`, click the filename or the line number. Explorer selects the file without running it. WSL uses the pane's distribution to translate Linux paths.

In an SSH pane, hold **Ctrl** and move over a path to underline it. Click `/etc/hosts` to select it in [Files](files.md) or `src/main.rs:12:8` to preview line 12 and keep column 8 for [Copy location and VS Code](edit.md). A trailing slash opens the folder itself. The click uses SFTP on the same login and sends no shell command.

With [shell integration](integration.md), Ctrl+click and keyboard hints use the directory reported when a completed command started. If you build in `/srv/a`, then change to `/srv/b`, a link to `src/main.rs` in that build’s output still opens `/srv/a/src/main.rs`. A missing or invalid directory report for that command leaves the relative path available to copy. Absolute paths need no report.

Mouse-aware terminal applications keep their own clicks. Use keyboard hints there, or when you want to choose an action explicitly. **Settings → Detect URLs and file paths** controls automatic mouse detection. Explicit OSC 8 links keep priority.

Hover over a web link to see its destination in that pane’s status bar. This also works when an OSC 8 link shows a caption like **Open dashboard**. The preview shows the web scheme, ASCII hostname and any non-default port. Credentials, paths, queries and fragments stay out of the preview. If the full host won’t fit, widen the pane. Moving away restores the usual status.

**Ctrl+Shift+H** or **More → Panes → Input → Keyboard hints** freezes the focused viewport and labels its URLs and file paths. Type the letters shown beside a target. **Enter** opens a URL or copies a path, **C** copies either, **Backspace** edits the label, and **Esc** returns to the live pane. URLs use the same link rules as Ctrl+click, including OSC 8 hyperlinks. Paths can include quoted spaces and soft wraps. Keyboard hints and selected paths recognize `src/main.rs:12:8`, MSBuild locations such as `src/App.cs(12,8)`, and Python traceback frames such as `File "src/task runner.py", line 12, in check`. Ordinary copy and reveal use the filename alone. The SSH preview and log viewer use the reported line.

After selecting a file hint, press **A** to copy its absolute location, including any reported line and column. For example, a Rust error can copy as `/srv/project/src/main.rs:12:8`. This works in SSH, PowerShell and named WSL panes. When you mark several files, **A** copies one location per line in screen order, using each command’s own directory. If a mark is a URL or a relative path has no known base, the clipboard stays unchanged. Unmark it with **Space** or use **C** for the original text.

Press **Q** to copy the file paths as arguments for a shell command. For example, two marked SSH build errors can produce `'/srv/app one/src/main.rs' /srv/app2/src/lib.rs` for pasting after `ls -l --`. The list uses screen order and leaves out line and column numbers. SSH and named WSL panes use POSIX quoting. Local PowerShell panes use PowerShell syntax. Check the arguments before running them, especially if your SSH shell uses different quoting rules. If any path cannot be resolved or a mark is a URL, the clipboard stays unchanged.

Press **F2** to open a [command draft](#compose-a-command) with the selected file or all marked files in screen order. You can prepare it while the shell is busy. Direct SSH starts with `ls -ld --` or appends to a simple command you already drafted. Integrated PowerShell starts an empty draft with `Get-Item -LiteralPath` and separates multiple paths with commas. If a PowerShell draft already contains text, use **Q** to copy the arguments. **F2** leaves the prompt and clipboard alone.

To append paths at the cursor, type a command and a trailing space, such as `git diff -- `, then open hints. Select a file or mark several and press **I**. It inserts the same arguments as **Q** and leaves the clipboard alone. Review the line before pressing Enter. Use this at an idle, writable shell prompt, outside any open quotes, with broadcast typing off. For argument lists over 4096 bytes, use **Q** or mark fewer paths.

In a PowerShell or named WSL pane, press **R** to select a file or folder in File Explorer. With shell integration, you can change directories after a build and still follow `src/main.rs:12:8` back to the original project. WSL translates the path in the selected distribution, including files on Windows drives mounted there.

In an SSH pane, **R** reveals the selected Unix path in that pane’s SFTP drawer. For a file, press **P** to preview text or a PNG, JPEG or GIF image without leaving w11term. A diagnostic such as `src/main.rs:12:8` shows line 12 with two lines of context on either side. **Show full file** and **Back to source line** switch views without another download. If the line is out of range, the preview explains why and shows the full file. **Edit** opens the entire source for eligible files.

Press **L** to open the full log viewer with the reported line highlighted and ready to copy. If that line no longer exists, the viewer explains why and shows the end of the file. Paths without a line number open on the newest page. For unmarked output, relative paths use the shell’s current directory report (OSC 7), captured when hints open. Older relative links may become unavailable after a reconnect or when command history expires. [WSL path translation](https://learn.microsoft.com/en-us/windows/dev-environment/wsl-interop#path-translation)

Use **Settings → Hint patterns** to add, edit or remove named regular expressions. For example, an **Issue** pattern with `\bOPS-[0-9]+\b` labels issue numbers such as `OPS-104`. Select its label and press **Enter** or **C** to copy exactly the matched text. When the entire match is a supported URL, **O** opens it. When it is a recognized path, **R** reveals it in File Explorer or SFTP according to the pane.

Patterns match across soft wraps within a visible logical line. Explicit OSC 8 links take priority, followed by custom patterns in saved order, then automatic links and paths. Patterns use Rust regex syntax and must consume at least one character. You can save up to 16 patterns. Each invocation considers up to 512 custom matches across 256 KiB of viewport text and skips logical lines longer than 16 KiB.

Ctrl+click and keyboard hints skip concealed cells, including hidden parts of OSC 8 labels. A detected URL or path that crosses a concealed cell gets no shortcut. For **Quick connect from selected address** and selected file paths, keep the whole selection in view. Soft wraps are fine.

Terminal URL destinations can use up to 8 KiB of UTF-8 text. An OSC 8 link with a longer destination or more than 1 KiB of parameters keeps its visible label as text. Keyboard hints include up to 512 explicit links and 256 KiB of their destination text per viewport.

## Compose a command

Choose **Compose command…** in the command palette to draft the next line while a command runs. You can assign `compose_command` in **Settings → Keyboard**. **Esc** keeps the draft in memory for this pane. Reopen the composer to pick up where you left off. Closing a pane, tab or window with a draft offers [Resume draft](tabs.md#focus-pin-and-close). To discard just the line, clear the editor and press **Esc**. If a shell exits, you can still copy the draft before reconnecting. A new connection clears it.

To start with a [saved command](commands.md#saved-commands), select it in the palette and press **F5**. If the command has placeholders, use **F2** to fill them before pressing **F5**. The composer requires an empty draft. If another window changes the template while you fill it in, your values and preview stay open so you can copy them before reopening the palette.

To keep a draft for later, select the save icon beside **Insert** or use **Tab** to focus it and press **Enter**. Check the line and give it a name. **Save to commands** writes the exact line in plain text to `saved-commands.json`. Remove secrets first. If a name is taken, enter another one. **Esc** or **Cancel** returns to the editor. Saving keeps the draft and its path undo history in place. Nothing goes to the shell.

On a direct SSH connection, press **F3** in the editor or choose **Review command draft in SSH scratchpad** to check an edited line while your shell is busy. The [scratchpad](../control/scratchpad.md#run-a-check-in-the-ssh-scratchpad) opens an independent copy. Check the destination and working directory before choosing **Run on SSH**. Return to the pane and reopen **Compose command…** to keep editing your original draft or undo added paths.

To add remote paths to a command such as `tail -f`, press **Esc**, open [SSH Files](files.md#open-the-sftp-drawer), and click the folder path. Choose **Command draft → Append selected entry** or add all marked entries. The composer reopens with the paths quoted for the shell.

Choose **Undo paths** to remove the last batch added from Files, search results or keyboard hints. You can undo several batches in reverse order, even after **Esc** and reopening the editor. If you started with an empty draft, undoing the first batch also removes the suggested command. Editing the line yourself or inserting it successfully clears this undo history.

To edit a command printed in the terminal, select the command, open **Compose command…** and choose **Use selection**. This appears for an empty draft and one visible line, including text wrapped by the terminal. Hard line breaks and hidden formatting are excluded. Loading the selection leaves the shell and clipboard alone. Mouse selection still follows **Copy on select**.

From another pane, use **Find unsaved drafts…** and search for the profile or pane number. Choose **Resume command draft** to focus the original pane and reopen its editor. The finder omits command text, and file edits have separate entries even in the same pane.

At a fresh, empty shell prompt, choose **Insert** or press **Enter** in the editor. Check the line at the prompt, edit it if needed, then press **Enter** in the terminal to run it. A command finishing never triggers an insertion. The editor accepts one line of up to 4,096 UTF-8 bytes. It keeps pasted line breaks visible so you can remove them.

Use a direct SSH shell with OSC 133 prompt markers or a local PowerShell profile with shell integration enabled. Read-only panes, broadcast typing and alternate screens block insertion. When opening Files or resizing the window makes Bash redraw the same empty prompt, **Insert** stays available if w11term can verify the input position. If you have typed at the prompt, return to a fresh one even if you moved the cursor back to the start. A right-aligned prompt can also make the line appear occupied.

## Paste confirmation and OSC 52

The Settings tab exposes auto-copy, block-selection trimming, paste trimming, grid snapping, tab-switcher mode (tab order/MRU/disabled), Ctrl+scroll zoom, URL detection, and remote OSC 52 writes. These switches default to enabled, and the tab switcher defaults to tab order. Copies contain plain text. By default, normal paste removes trailing whitespace at the end of the entire payload when the application receives ordinary input. When the application requests bracketed paste, trailing spaces and newlines are preserved. Raw paste always preserves the original UTF-8 bytes. The resize border snaps to cell boundaries during manual dragging. [Windows Terminal interaction settings](https://learn.microsoft.com/en-us/windows/terminal/customize-settings/interaction)

Under **Settings → Multiline paste warning**, **Automatic** asks before sending multiple lines to an ordinary prompt or using raw paste. It lets a bracketed paste through without the multiline prompt. **Always** asks for multiline text in either mode, and **Never** turns off that prompt. **Warn about large pastes** is an independent switch, enabled by default, for clipboard text over 5,120 UTF-16 code units. A paste that meets both conditions opens one dialog. Confirmation sends the clipboard text captured when you invoked paste to the original pane and connection. Cancel sends nothing. These settings apply to keyboard, menu, and right-click clipboard paste. Scripts using `w11term-cli send-text` keep their existing byte and paste behavior.

**Confirm paste** shows the prepared text after any trimming and before terminal paste encoding. The dialog shows line and UTF-8 byte counts, displays control characters as escapes, and marks any content omitted from the preview.

For a normal multiline paste, select **Join as one line** to review the combined command. Clear it to restore the original preview. Both choices use the same captured text, even if you copy something else while the dialog is open. The option is hidden for empty results, control characters, and hidden formatting. Check the command before pasting. Raw paste always keeps its original bytes.

Choose **Paste as one line…** in **Clipboard** or the command palette to review a wrapped command before pasting. This action always asks for confirmation, even when warnings are off. It skips blank lines, joins lines with one space, removes spaces and tabs at joins and at the end, and converts remaining tabs to spaces. Leading spaces on the first line stay intact. Quotes and backslashes stay literal, so check any shell continuations. Control characters and hidden formatting are rejected. The preview shows the joined line in full through 4,096 UTF-8 bytes and marks omissions for longer text. **Paste one line** respects bracketed paste and never adds Enter.

Choose **Edit** on a complete one-line preview to fix a path, argument, or shell continuation. **Paste edited line** sends the edited text with spaces intact, respects bracketed paste, and adds no Enter. Keep the line within 4,096 UTF-8 bytes. The dialog explains any invalid input. **Restore joined text** discards the edits. Switching back to the multiline preview keeps the draft but sends the original if you choose **Paste** there. Canceling discards the draft. Editing leaves the Windows clipboard alone.

Remote programs can set the local Windows clipboard with **OSC 52**, without a forwarded control pipe. For example, on the SSH host:

```sh
printf '\033]52;c;%s\a' "$(printf '%s' 'Copied from the remote host 🌍' | base64 | tr -d '\n')"
```

OSC 52 writes are plain text and are capped at 1 MiB and four remote writes per second across the process. Clipboard-read queries receive no response. Background sessions can write by default. Turn on **Limit OSC 52 to the foreground pane** in Settings to accept writes only from the selected pane in the foreground w11term window. The app checks again when it writes to the clipboard. Turn off **Allow remote clipboard copy (OSC 52)** to disable remote writes entirely. Normal UI paste remains distinct from the control CLI's `send-text --no-paste`, which always sends raw bytes. For bytes that cannot be represented as Windows clipboard text, use `--file`, `--stdin`, or `--base64` through the CLI.

The primary device attributes reply (DA1) includes attribute 52 when the pane supports OSC 52 writes. Foreground-only panes advertise support and enforce focus when a write arrives. Disabling remote writes removes attribute 52 on the next query. [Windows Terminal's DA1 extension](https://github.com/microsoft/terminal/pull/19034)
