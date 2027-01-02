# Manage tabs, panes and windows

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Title bar and tab sidebar](#title-bar-and-tab-sidebar)
- [Reorder and find tabs](#reorder-and-find-tabs)
- [Name and switch windows](#name-and-switch-windows)
- [Split panes and broadcast input](#split-panes-and-broadcast-input)
- [Focus, pin and close](#focus-pin-and-close)
- [Duplicate and reopen](#duplicate-and-reopen)
- [Move tabs and arrange panes](#move-tabs-and-arrange-panes)
- [Labels and titles](#labels-and-titles)
- [Restart and disconnect](#restart-and-disconnect)

## Title bar and tab sidebar

The native WinUI tab strip sits in the title bar. Click **+** to open a profile in a new tab. **+** and **More** stay in the toolbar beside the window controls as tabs fill the strip. The other toolbar icons toggle SFTP files in an SSH pane, open **Pane layout**, open scrollback Find, and open the command palette or Attention inbox. When space gets tight, **Terminal tools** groups SFTP, pane layout, Find, and the command palette beside the inbox. **More** (the ellipsis) includes those commands alongside Workspaces, SSH host groups, SFTP transfers, Attention inbox, and Settings.

The **Back** arrow in the full and compact title bars follows the visible tool. The mouse Back button follows the same path, including with a minimal toolbar, except in [log readers](logs.md) where it retraces jumps within the document. The arrow is disabled when there is nowhere to go back to.

- At a terminal, use **Back** to retrace visits across tabs and splits in the current window. Mouse Forward retraces them in the other direction. [Pane history](#pane-history) skips closed shells.
- In **SSH Health**, use the mouse Back and Forward buttons to retrace [parent and child process inspections](processes.md#find-linux-processes). Back from the first inspection returns to the list or dashboard. Back from **Largest files** restores the directory results. In **Files**, use the mouse Back and Forward buttons to navigate [folder history](files.md).
- Opening a CPU profile or packet capture from Health pauses sampling. If you switch panes while reviewing a [socket or listener](processes.md#descriptors-and-sockets), interface or CPU profile, choose **Return to source pane** first. Use Back to leave the review, then Back again to restore your Health inspection. Reconnecting ends this route.
- In CPU and syscall capture, Back dismisses process search or a review first, keeping the PID and duration for editing. A standalone CPU form returns to the flame graph, then Diagnostics, then the terminal.
- **Trace this process** lets you review a syscall trace in Health beside the shell. A trace tab opens after you choose a save location. Back from the results returns to the original SSH pane and keeps the trace available.
- In the Attention inbox, Back closes a reconnect review without retrying, then returns from the login report or output match to the same filtered list.

Use the **Home** icon on a CPU capture form or packet comparison to visit Diagnostics and return with your draft or selection intact. You can leave a running capture and reopen it from **Diagnostics → Activity**. The elapsed clock runs from confirmation through transfer and verification. The capture limit applies to recording on the remote host, so the clock can exceed it.

Open **Tab width and title bar…** in the command palette to change tab placement, width, numbers or title bar tools. Each group marks the current choice. Type `width wide` to show more of each title or `width compact` to fit more tabs. Enter applies the choice and Escape leaves your settings alone. The same presets are available in **Settings → Interaction → Tab width**. **Standard** is the default. **Adaptive** keeps the same toolbar icons as Standard and stretches tabs into unused space up to the Wide size. While recording the active pane, Adaptive leaves the extra space for the recording indicator. The setting applies immediately. The tab strip can still shrink in small windows to leave room for dragging the window and using the caption buttons.

Under **Settings → Interaction → Tab placement**, choose **Top** (the default), **Left** or **Top and left**. In the title bar picker, search for `placement left !top` to use just the sidebar. The active title, **+**, **More** and the toolbar stay in the title bar. Choose **Top and left** to keep the draggable strip alongside the sidebar.

The left side shows numbered tabs and the focused pane’s connection or folder when available. Click to switch, right-click for tab actions, or use the magnifier to search. Below 1,040 logical pixels of window width (1,560 pixels at 150% scaling), the top strip takes over. Widen the window to restore the sidebar automatically. Focus mode hides both.

Open **Tabs** at the top of the sidebar to change its width, **Expand all split tabs** or **Collapse all split tabs**. The two actions also appear in the command palette and accept optional shortcuts under **Settings → Keyboard**. They leave focus and zoom in place. Newly split tabs start collapsed.

The sidebar shows when SSH needs a host-key decision, sign-in or key passphrase. A collapsed split tab counts these prompts first, separately from offline or connecting panes, even when PowerShell has focus. Expand it to see each affected pane’s state. The label clears when SSH connects.

Expand a split tab with its chevron to see each pane’s name and destination in layout order. You can inspect a background tab without leaving the current shell. Select a pane to focus it directly. Right-click a pane and choose **Zoom pane** to fill the tab with it, even from a background tab. Selecting another pane keeps it zoomed. Choose **Restore panes** on the zoomed row to return to the split layout. Use **Rename pane…** on any row to label a shell without switching to it. **Use default** clears that label. Collapsing the list leaves the split layout alone.

Right-click a tab in the strip or sidebar and choose **Copy SSH address** to copy its focused pane’s Quick Connect destination, including any nondefault port. For a different pane, expand the tab in the sidebar and right-click that pane. Both actions leave focus and zoom alone, even on background tabs.

When a direct SSH, PowerShell or named WSL shell reports its folder, the same menus offer **Copy current directory**. You can copy a path from a hidden split while another pane stays zoomed. If the shell changes folders or reconnects after you open the menu, reopen it to copy the new path.

Choose **Open files here** to focus the reporting SSH pane and browse its folder in [Files](files.md). Selecting a hidden split keeps the tab zoomed on that pane. **Open current folder in File Explorer** uses the reported PowerShell or named WSL folder without selecting the tab. Both actions check the original shell and folder again when you click.

Use **Show tab sidebar** or **Hide tab sidebar** in the command palette, or click the left chevron to collapse it. Reopening it restores your last choice of **Left** or **Top and left**. You can assign **Toggle tab sidebar** under **Settings → Keyboard** (`toggle_tab_sidebar`, unbound by default).

Drag the right edge of the tab sidebar to resize it. Release the divider to save the width for future windows. While the sidebar is visible, use **Widen tab sidebar** or **Narrow tab sidebar** in the command palette. Each step is 48 logical pixels. **Reset tab sidebar width** restores the default of 240. You can assign shortcuts to all three actions under **Settings → Keyboard**. The saved width ranges from 192 to 480 logical pixels. A smaller window temporarily limits the width to leave at least 800 for the workspace.

Choose **Fit tab sidebar to titles** to size the list to the full tab captions and expanded pane names, including those on background tabs. The command measures the current text once. Later title changes leave the saved width alone. Assign `fit_tab_sidebar` in **Settings → Keyboard** for a shortcut.

Long tab titles shorten in the middle so you can still see the host ending or port. When that would make different titles look identical, w11term tries to show the part that differs, such as `…prod-db-01…` and `…prod-db-02…`. Hover over a tab for the full title. **Find tab**, screen readers, and the CLI keep the full name.

When a program status and title cannot fit together, the tab strip and sidebar use a short status mark to leave room for the host. `?` means input is needed, `!` means an error, `Ⅱ` means paused, `▶` means running and `✓` means done. Running tasks with a percentage keep their number. Hover over the tab for the full status and title.

When titles match, the strip shows their positions, for example `2 · PowerShell` and `5 · PowerShell`. The numbers follow the tab order and match **Ctrl+Alt+1** through **Ctrl+Alt+9**. They disappear when the titles become distinct. Under **Settings → Interaction → Tab numbers**, choose **Matching titles only** (default), **Always**, or **Never**.

Hold **Ctrl** and press **Tab** or **Shift+Tab** to look through tabs in this window. Use Up and Down to move one row, Page Up and Page Down to move one visible page, or Home and End to jump to the first or last choice. Release Ctrl to switch or press Escape to stay put.

To go straight to tab 10, press **Ctrl+Tab**, keep holding **Ctrl**, type **10**, then release **Ctrl**. Use the number row or keypad. Backspace corrects a digit. If the number doesn't match a tab, releasing Ctrl leaves you where you started.

The highlighted row stays in view as you cycle. Row numbers follow the tab strip even in most-recently-used order. Each terminal shows its focused pane’s SSH destination or shell and reported folder when available. In short windows, hover over a row for those details.

**Ctrl+Tab** shows terminal progress, analysis replies and SSH checks alongside the destination. Short windows use the same compact marks as the tab strip. Hover for the full status. Pressing Escape leaves a completed check or reply marked until you visit its tab.

The tooltip and Windows UI Automation help text identify the original SSH destination or local shell even when you rename the tab. Both the tooltip and **Ctrl+Tab** show SSH prompts, pending connections and offline panes even with the sidebar hidden. Split tabs count each affected pane once. For a split tab, the last focused pane comes first, followed by up to three other panes.

The **Folder** line shows the last focused pane’s reported working directory, even in a background tab. SSH, PowerShell and named WSL shells can report folders. Reports for other hosts and invalid paths clear the line. The directory is a hint from the shell and may differ from the folder a program is using.

Under **Settings → Interaction → Title bar tools**, **Automatic** adjusts the toolbar to the available space. Choose **Compact** to group tools into a menu next to the inbox even in wide windows, or **Minimal** to keep just **+** and **More**. You can still reach the other tools through **More**.

## Reorder and find tabs

To reorder the selected tab, drag it or use **Move tab left** or **Move tab right** in **More** or the command palette. Both actions can be assigned shortcuts under **Settings → Keyboard**. Moving a tab keeps the same pane focused. Numbered tab shortcuts follow the new order. Closing a tab closes its panes, and closing the last tab closes the window. Each visible pane renders independently. Background sessions continue receiving output.

Choose **Move tab to position…** in the palette or right-click a tab in the strip or sidebar. Type a one-based position such as `3` or `Tab 3`, search for a title, or enter `first` or `last`. Each choice shows where the moved tab will land relative to the named tab. Pinned and unpinned tabs stay in their own sections. Moving a background tab keeps the current terminal selected. Press Escape to cancel. The `move_tab_to_position` shortcut starts unassigned.

Choose **More → Find → Find tab…** or search for **Find tab** in the command palette. Search by title, tab position, window name, pane name, profile, SSH address or reported folder across this w11term instance, including tabs beyond the visible strip. A query like `Window 2 ops@conclav.dev /srv/logs` finds a connection even if you renamed the tab. The profile, address and folder must match the same pane. Each tab appears once, with the folder shown when it explains the match.

Filter **Find tab** by `is:pinned`, `is:unread`, `is:split`, `is:zoomed` or a color such as `color:blue`. The color follows the tab’s displayed marker, including profile defaults and `color:none`. Try `is:unread !is:pinned` for unread work outside your pins or `Window 2 is:split color:red | color:orange` for red or orange splits. Positive filters show their matches beside the tab number. Use `'is:pinned` to search for that literal text in a title.

Use `has:status` in **Find tab** or **Find window** for live program reports, analysis replies and SSH scratchpad checks. Try `is:working`, `is:waiting` (a program needs input), `is:paused`, `is:done` or `is:error`. Add a word from the status, as in `is:error interrupted` or `is:done ready`. Waiting for a model counts as work in progress. Results update while you search. Returning to the analysis clears its completion indicator.

Run **Show tab activity** in the command palette to open **Find tab** with `has:status` already filled in. Refine the search or clear it to browse all tabs. You can assign a shortcut under **Settings → Keyboard** (`find_tab_activity`).

A split tab uses the same overall status as its tab header. To find the specific pane reporting a status, use **Find pane**. Activity filters use the reported state, so a tab named “Error” alone won’t match `is:error`.

In **Find tab**, type `Tab 10` to jump to the tenth position, even beyond the visible strip. In **Find pane** and the move destination picker, combine positions such as `Window 2 Tab 3 Pane 1` with names or addresses. These are one-based positions in each window and tab. Filtering keeps the original positions. To search for the phrase “Tab 1” in a title, escape the space as `Tab\ 1`.

**Find tab** also matches the address in an open SSH profile editor or Quick Connect form. Look for **Draft** beside the address. Hover over the tab or use **Ctrl+Tab** to see the destination. Selecting a draft takes you back to the form without connecting.

While testing an SSH profile, the tab tooltip, **Ctrl+Tab** and **Find tab** show **Testing**, **Input needed**, **Test passed** or **Test failed**. Try `draft failed` to find a login to fix or `input needed` to return to a prompt. Editing the connection clears its test status. Prompt text and error details stay in the editor.

When a draft has matching SSH panes, choose **2 open** (or the count shown) or press **F4** to preview them across windows. The username, host and port must match exactly. Press **Escape** to restore the tab search or **Enter** to focus a pane. Pressing **Enter** on the draft itself still opens the editor.

To pick a particular split, click the pane count beside a **Find tab** result or press **F4**. The preview starts on the pane whose name, profile, SSH address or folder matched your query. A tab title match starts on the last active pane. You can still browse the other panes in that tab. Enter focuses the chosen pane. Escape or the back arrow restores your tab search and selection. The pane search keeps any `ssh:here`, `addr:here` and `cwd:here` filters. Remove them to include other panes in that tab.

For a direct jump from **Find tab**, press **Ctrl+Enter** or choose **Focus matching pane** beside the search field. The arrow appears when the match is in a different split from the one you last used. Plain Enter still returns to the last active split.

Press **Ctrl+Shift+C** or choose the copy icon in **Find tab** to copy the SSH address of the matching pane or draft. Hover over the icon to check the exact `user@host:port`. A title-only match uses the tab’s last focused pane. Copying leaves the search open and the target window in place. Local panes and drafts without a complete, unambiguous address have no copy action.

Start a **Find tab** query with `ssh:here` to see tabs with a pane on your current SSH connection. Use `addr:here` to include separate logins at the same SSH user, host and port. Try `ssh:here Window 2 /srv` to find a shared shell by window and folder. Tab numbers keep their original positions. The list updates as shells join or leave the connection.

Search accepts abbreviations such as `ckpttls` for **Cockpit tools** and the command palette's operators. Press **F1** or choose **?** for syntax help. Use Up and Down to choose a match, Enter to bring its window forward and restore the tab's last focused pane, and Escape to keep your current tab. To focus a particular split, use **Find pane**. Assign a shortcut for **Find tab** under **Settings → Keyboard**.

## Name and switch windows

Choose **More → Window → Rename window…** or run **Rename window** from the command palette to name the current window. The name appears in the Windows title and in cross-window search and move results. Search by its name in **Find tab…**, **Find pane…**, or **Move pane to existing tab**. The numeric **Window N** filter remains available if several windows share a name. Names last until the window closes. **Use default** clears the name.

Use **More → Find → Find window…** or run **Find window** from the command palette to switch between windows in the same w11term instance. Search by name, any tab title, **Window N**, or the assigned **Summon this window** shortcut. For example, type `^Ctrl+Alt+F8$` to find that exact shortcut. Search for `minimized`, `fullscreen`, `drop-down`, `auto-hide`, `focus mode`, or `always on top` to narrow the list. Use `focus !always` to find compact windows without Always on top. Combine them with a name or height, as in `logs drop-down 60% minimized`. Names and titles accept abbreviations and the command palette's operators. For example, `^production 'build' !logs` matches a name starting with Production and a whole word “build” while excluding “logs.” Press **F1** or choose **?** for syntax help. Enter brings the selected window forward, restores it if minimized, and keeps its active tab and pane. Escape keeps you in the current window. Assign a shortcut under **Settings → Keyboard**.

Combine a window name or mode with a tab number or state. For example, `minimized is:unread`, `Window 2 Tab 3` and `production is:split color:blue` each show one row per matching window. The tab title, position and state must all match the same tab. When a background tab matches, the row shows its number and title followed by the active title.

To jump directly to a matching background tab, press **Ctrl+Enter** in **Find window** or choose **Focus matching tab** beside the search field. The action restores the tab’s last focused pane. Plain Enter keeps the window’s active tab. The arrow only appears for a background match.

To look inside a window before switching, choose its tab count or press **F4**. All of that window’s tabs appear, with the matching tab selected. A window-only match selects the active tab. Press **F4** again to browse a tab’s panes. Enter switches to the selected result. Escape or the back arrow returns one level and restores the previous search. You can preview panes in a minimized window without restoring it.

## Split panes and broadcast input

Choose **Split automatically** from **Pane layout** or the command palette to open another shell of the current profile. It chooses right or below using the focused pane’s size, text metrics, divider and footer. It favors the layout that leaves more room for an 80 × 24 terminal in each half. Restore a zoomed pane first. Assign a key under **Settings → Keyboard** (`split_auto`) to reuse the same shortcut in both wide and tall panes.

Use **Pane layout** to split right or below. Splitting the current host opens a new shell channel on its authenticated SSH connection when the endpoint, user, authentication method and host-key settings match. A server that declines the extra channel gets a separate login attempt. Choosing a specific profile always opens an independent login. Each pane owns its PTY and SFTP handles. Either pane can close while the other keeps running.

In **Pane layout**, choose **Find profile to split right…** or **Find profile to split below…** to search by profile name or SSH address. The same actions are in the command palette. Enter opens the selected profile beside the focused pane. Escape returns to that pane. With a compact toolbar, open **Terminal tools → Pane layout**. If the toolbar hides those tools, use **More → Panes → Pane layout**. The same menu offers text and image exports.

Choose **More → Panes → Input → Broadcast typing to panes** or search for it in the command palette to type into the connected, writable direct SSH and local shells visible in the current tab. The bar below the panes shows the recipient count and lets you stop. Switching tabs or changing the eligible panes ends the broadcast. Typing and committed IME text are mirrored. Use the per-pane paste commands for clipboard text.

## Focus, pin and close

Click a pane to focus it, drag a divider to resize, or zoom one pane and restore the layout when finished. `Alt+Shift+Arrow` moves the nearest divider on that axis by five percent of its span. Hold the chord to keep moving it. The same resize actions appear under **Panes → Focus and resize**, and saving a workspace keeps its divider positions. The control CLI keeps targeting the same pane as focus and layout change.

To switch keyboard focus without clicking, turn on **Settings → Interaction → Focus follows mouse** (`interaction.focusFollowsMouse`). Move the pointer into another visible split in the active window to type there. This setting is off by default because moving the mouse can change which host receives your keystrokes.

Scrolling, rearranging splits under a stationary pointer, or moving the mouse with a key or button held keeps the current keyboard target. Move again after releasing the key or button to switch panes. Find, side panels, dialogs and broadcast typing suspend automatic focus changes.

Use **Choose split visually** from the command palette to see a numbered map of the current tab, including panes hidden by zoom. Click a tile or use the arrow keys to preview a neighboring split. If two panes touch that edge, the longer shared edge wins. Arrows stop at the outside edge of the map. Tab and Shift+Tab cycle through all splits in number order. Home and End jump to the first and last split.

You can also type a split number and correct it with Backspace. Enter focuses the selection and keeps zoom on if you were zoomed. Esc returns to your shell without changing focus. To give the map a shortcut, assign `choose_split` in **Settings → Keyboard**.

Use **Focus next split** and **Focus previous split** in the command palette to visit every pane in the current tab in sidebar order. Both wrap at the ends. Zoom stays on as you move, so you can inspect each shell at full size. Neither command has a default shortcut. Assign keys in **Settings → Keyboard** or use `focus_next_split` and `focus_previous_split` in your shortcut settings.

Use **Panes → Focus and resize → Focus last-used split** to toggle between the last two shells you used in this tab. For example, you can check a different tab, return to your editor, then jump straight back to its log pane. Zoom stays on. Find the command in the palette or assign `focus_last_used_split` under **Settings → Keyboard**.

### Pane history

Choose **Go back to previous pane** or **Go forward to next pane** in the command palette. If you went from your editor to a server log and then to PowerShell, Back twice returns to the editor. Forward takes you to the log again. Selecting another pane after going back replaces the forward path. Each window keeps up to 128 visits in memory and skips closed or replaced shells. Zoom stays on as you move between splits.

The title bar Back arrow and mouse Back and Forward buttons follow this history at the terminal. Open tools such as Files and SSH Health keep their own navigation. To assign keys, use `pane_history_back` and `pane_history_forward` in **Settings → Keyboard**. Both start unbound.

**Panes → Focus previous pane** returns to the last terminal pane you used in this window, including a pane in another tab. Invoke it again to switch back. For example, you can alternate between an SSH editor and a PowerShell build. From Settings, the action returns to the terminal you just left. Find it in the command palette or assign a shortcut under **Settings → Keyboard**. In split tabs it lives under **Panes → Focus and resize**.

For an earlier shell, choose **Recently used panes…** in the command palette. The list shows previously focused terminals in this window, newest first. The current pane is omitted. Preview a result with the arrow keys, then press **Enter** to switch to it or **Esc** to keep working where you are. Previewing a pane leaves the order unchanged. [Filter recent panes](search.md#recently-used-panes)

Choose **More → Tabs → Pin tab** or use the command palette to keep a terminal tab on the left of the strip. A pushpin marks the tab and its close button disappears. **Close tab** and **Close pane** leave it open when the action would close the whole tab. You can still close an individual split, move the live tab to another window, or close the window itself. Choose **Unpin tab** to restore the tab’s close button. Saved workspaces remember pins.

Right-click a tab header to rename it, set its color, pin or unpin it, duplicate its layout, or close it. Rename, color, pin and close can operate on a background tab while your current pane stays selected. Duplicating opens and selects the new tab.

Assign **Rename tab…**, **Rename focused pane…**, or **Rename window…** under **Settings → Keyboard**. All three start unassigned. Tab and pane shortcuts apply to terminals. The window shortcut also works from utility tabs. Choose **Use default** in the rename dialog to clear a custom name.

Choose **Close tabs to the left**, **Close tabs to the right** or **Close other tabs** from the More menu or command palette to close tabs around your selection. From a tab's right-click menu, these commands use the clicked tab. All pinned tabs stay open. Focus stays on the selected tab if it survives and moves to the clicked tab if the selection closes. Closed terminal layouts enter the usual reopen history, with the rightmost eligible tab reopening first.

If a bulk close includes a profile editor, a Quick Connect form, an unsaved workspace layout, a file edit or a command draft, w11term asks before closing it. **Keep editors** preserves each affected tab and all its panes, even when the Files drawer is closed or another split is focused. Only the other targeted tabs close. **Cancel** keeps everything open. Confirming the full count discards these drafts, which cannot be reopened from terminal history.

**Close pane** checks the selected pane for unsaved SFTP and command drafts. **Close tab** checks every pane in the tab, including hidden splits. Closing a window checks every tab in that window, including pinned tabs.

Closing a tab or window also checks for changes to SSH and local shell profiles, including unfinished jump hosts, forwarding fields and profile copies. Quick Connect protects entered details, even an unfinished SSH command. Blank and unchanged forms close immediately. A form’s own **Cancel** button discards it directly. Closing a workspace editor with unsaved tab or pane changes offers **Resume draft**. Reopening Workspaces also preserves these edits.

Use **Find unsaved drafts…** in the command palette to check this window for pending files, command drafts, SSH and local profile edits, workspace layouts and Quick Connect forms. You can pin the finder or assign it a shortcut in **Settings → Keyboard** (`find_unsaved_drafts`, unbound by default). Individual results stay out of pins and recent commands. Search by filename, profile, form, tab or pane number. Quick Connect results show the tab number and omit the address and key paths. Search for `workspace` to resume layout edits. The result shows the tab number and keeps command text and connection details private.

When closing with one draft, **Resume draft** cancels the close and returns directly to its editor. With several, **Find drafts** lists just the files, command drafts and forms that would be lost. Enter resumes the selected draft and Esc returns to your current tab. Both keep all panes open.

**Cancel** keeps your current pane selected. **Discard and close** closes without saving. If an editor dialog is open, finish or close that dialog first. The CLI `close-pane` command returns an error for an unsaved SFTP or command draft and leaves keyboard focus alone. Drafts are held in memory and cannot survive a forced process exit.

## Duplicate and reopen

Choose **More → Tabs → Duplicate tab layout** to open a fresh copy near the current tab. It keeps the tab name, pane arrangement, divider positions, focused pane, zoom and read-only input locks. Each SSH pane makes an independent login, and each local shell starts a new process. The original tab keeps its jobs and scrollback. A configured local or SSH starting directory carries over. Copies start unpinned. You can assign **Duplicate tab layout** a shortcut in Settings.

Choose **Duplicate tab layout in new window** from **More**, the tab’s context menu, or the command palette to open the same fresh copy in a separate window. The source tab stays in place. This action has its own optional shortcut in **Settings → Keyboard**.

After changing directories in several splits, run **Duplicate tab layout in current folders** from the command palette. Each new shell starts in the folder its original pane last reported, including panes hidden by zoom. The action also accepts a shortcut in **Settings → Keyboard**. It leaves your profiles and running shells untouched.

Every pane needs a current [shell integration](integration.md) folder from an ordinary SSH shell, PowerShell, or a named WSL distribution. If a report is missing, the palette identifies the pane. Use **Duplicate tab layout** to start from the configured folders instead. Windows checks local launch paths before starting any copies. Remote and WSL folders are checked by the new shells at startup. SSH uses a fresh login with a directory-only startup, which skips login-time dotfile and tool sync.

If you close a terminal tab by accident, choose **More → Tabs → Reopen last closed tab layout** in the same window. The tab returns to its former position with its name, splits, focus, zoom and input locks. SSH panes log in again and local shells start new processes with empty scrollback. Each window remembers up to ten eligible layouts. Repeat the action to reopen them from newest to oldest. Closing Settings or a tab that runs a startup command, durable session or game attachment leaves that history intact. The action also appears in the command palette and can be assigned a shortcut in **Settings → Keyboard**.

Choose **More → Find → Recently closed tabs…** to reopen a specific layout from that history. Search by tab title, pane name, profile, SSH address, or former tab position. Names accept abbreviations and the command palette's search operators. For example, `^tab\ 1$ oprtns !scratch` finds an Operations layout that was in the first tab and excludes Scratch. Press **F1** or choose **?** for syntax help. Equally ranked results appear newest first and show the former tab position and pane count. Enter reopens the selected layout. Escape keeps your current tab. The picker is also available from the command palette and **Settings → Keyboard**.

In **Recently closed tabs…**, choose **Reopen in new window** or press **Ctrl+Enter** to restore the selected layout in its own window. The layout stays in history until the new window opens successfully.

Choose **More → Tabs → Reopen last closed pane** to recover an ordinary SSH or local shell you closed from a split. Each window remembers up to ten panes separately from closed tabs. Repeat the action to rebuild nested splits, newest first. If you also closed their tab, reopen the tab layout in the same window first.

Each reopened pane starts a fresh shell with its name, text size and input lock. Surviving panes keep running. If the original split position or its neighbors have changed, the shell opens in its own tab. The action is also available in the command palette and **Settings → Keyboard**.

To pick an older pane, run **Recently closed panes…** from the command palette or assign it a shortcut in **Settings → Keyboard**. Search by pane name, tab title, profile or SSH address. Each result shows the original side of the split. Press **F1** for search syntax, **Enter** to reopen the selection or **Esc** to leave the history unchanged.

Choose **Reopen in new tab** or press **Ctrl+Enter** to give the selected pane its own tab and leave the current splits alone. A **New tab** marker in the results means the original split is unavailable, so plain **Enter** will also open a new tab.

In either history, search for part of a folder path and check the selected entry’s folder preview. Hover over the preview to see each pane. Choose the folder icon or press **Shift+Enter** to reopen in the last folders reported before closing. This starts fresh shells and requires a usable folder report from every pane. Plain **Enter** keeps the original launch settings.

If a Windows folder is missing, the entry stays in history so you can retry. SSH and WSL check their folders during startup. SSH launches with an explicit directory skip login-time dotfile and tool sync.

Folder reports stay in this window’s in-memory history. In either **Recently closed panes…** or **Recently closed tabs…**, select an entry and choose **Remove from history** (trash icon) or press **Ctrl+Shift+Delete**. This removes just that entry from the window's reopen history. Live shells, saved profiles and workspaces stay unchanged. Plain **Delete** still edits the search text.

## Move tabs and arrange panes

Duplication works with ordinary SSH and interactive local shell launches. The menu explains when a workspace startup command, durable viewer, RustMUSH player session or local command makes a tab ineligible. If a profile has been edited or removed, the duplicate still uses the original pane’s connection settings.

Choose **More → Panes → Move and swap → Move tab to new window** to move the whole terminal tab, including every split, to another native window. The tab keeps its title, focused pane, split proportions and zoom. Each SSH channel and local shell keeps running with its scrollback. The last tab leaving a window closes that window after the destination takes ownership. Both windows share a process and control pipe. Use the pane’s `window_id` in `w11term-cli list` to find its current window.

Choose **More → Window → Move all terminal tabs to another window** and select a window in the same instance. The command palette also lists each destination. The existing sessions, split layouts, and tab order within the pinned and unpinned sections move together. The source window keeps utility tabs such as Settings and closes if the move empties it.

Use **More → Panes → Move and swap → Move tab to existing window** to move the live tab back into another window in the same process. Choose a destination by its window ID and active tab title. The moved tab joins the end of the destination’s tab strip and becomes selected. The command palette also lists the available destinations.

Both move commands are also on the tab header’s right-click menu. Moving a background tab keeps the source window’s current tab selected.

To monitor an SSH or local shell, choose **More → Panes → Input → Enable read-only pane input** or search for **read-only** in the command palette. The pane’s status line and picker entry show **Read-only**, and `w11term-cli list` reports `read_only: true`. Typing, IME commits, paste, and application mouse input are blocked. A control-pipe write gets a read-only error. Output, terminal query replies, resizing, selection, copying, and scrollback search continue. Use **Disable read-only pane input** to resume typing. The lock follows the live pane when it moves. Newly opened panes start unlocked. Closing panes and SFTP file operations are still available.

To trade places with a neighboring pane in the same tab, choose **More → Panes → Move and swap → Swap pane left**, **right**, **up**, or **down**. Focus follows your shell. Both panes keep their sessions and IDs, and the dividers stay in place. When two panes share an edge with yours, the action uses the same neighbor as directional focus. Unzoom to swap panes. All four actions are searchable in the command palette and can be assigned shortcuts under **Settings → Keyboard**.

To bring a small log or shell into the largest space, choose **Swap with largest split** in the command palette or **More → Panes → Move and swap**. Focus stays with your session and the dividers stay in place. The command uses pane area, taking the first largest pane in layout order on a tie. It is unavailable while zoomed or when your pane is already one of the largest. **Undo pane layout** reverses the swap. You can assign `swap_with_largest_split` under **Settings → Keyboard**.

Choose **Swap with split visually** in the command palette to exchange places with any other pane in the tab, even across several dividers. The dimmed tile marks your current pane. Click a destination, or preview it with the same arrow keys, Tab or a split number and press Enter. Esc cancels. Your shell keeps focus in its new position. **Undo pane layout** restores the swap in one step. Restore zoomed panes before swapping. The optional shortcut is `swap_with_split`.

In a split tab, the **Pane layout** toolbar menu offers **Zoom pane**. It becomes **Restore panes** while the focused pane is zoomed. All of these actions are also in the command palette.

Use **Pane layout → Pane text size** or search the command palette for **Increase pane text size** or **Decrease pane text size** to change the focused pane's font size. It follows the pane between tabs and windows and applies to previews and PNG captures. Saved workspaces, duplicated tabs, and reopened panes and tabs keep explicit adjustments. **Reset pane text size** uses the profile or window default again.

Choose **Pane layout → Rotate split** to turn the divider next to the focused pane. Side-by-side panes become stacked, with the left pane on top. Rotate again to restore the original arrangement. In a nested layout this changes only the focused pane’s immediate split and preserves both branches, their proportions and running sessions. The action is available when the split is visible and the panes fit in the new orientation. You can assign it a shortcut under **Settings → Keyboard**.

Choose **Pane layout → Balance panes** to even out the rows and columns in the current tab. For example, splitting the right half of a tab again creates three columns of different widths. **Balance panes** gives each about a third of the available width. It accounts for the dividers and each pane’s minimum size, and keeps your focused pane, running shells and split arrangement. You can also run it from the command palette or assign a shortcut under **Settings → Keyboard**.

Use **Pane layout → Arrange panes** to turn a live tab into equal **Columns**, **Rows** or a **Grid**. The grid is available for three or more panes and fills each row from left to right in pane order. Each shell stays connected, the focused pane keeps focus, and applications get their new terminal dimensions. Restore zoomed panes first. An arrangement is unavailable if it already matches the tab or the panes cannot fit. You can also find the three actions in the command palette and assign shortcuts under **Settings → Keyboard**.

Choose **Pane layout → Arrange panes → Apply pane layout…** to preview a split. **Main pane on left** gives the focused shell 60% of the width and stacks the other panes on the right. **Main pane on top** gives it 60% of the height with the others side by side below. The other panes keep their relative order. Type `is:preset` to see just these options. Press **Enter** to apply or **Esc** to cancel. The picker is also available from the command palette and **Settings → Keyboard**.

To reuse a custom split, search the same picker by tab title or workspace name. It shows other tabs in this window and saved workspace tabs with the same number of panes. Start with `is:open` or `is:saved` to narrow the results. For example, `is:open Ops left` finds an open Ops tab with a left/right split at the top level. Each diagram shows the split and the percentage describes the first divider.

Only the divider directions and proportions change. Live panes fill the layout in their current order, visiting the left or upper branch first at each split. The current shell keeps focus. The source tab stays as it was, even if zoomed. If its split changes or the tab moves while you are choosing, reopen the picker. Saved profiles, commands, directories, fonts and names stay out of the running tab. Even a tab with a missing profile can supply the layout. If the layout needs more room, enlarge the window and try again.

To get back a hand-sized split, choose **Pane layout → Arrange panes → Undo pane layout**. **Redo pane layout** reapplies it. Both commands are in the palette and can be assigned shortcuts in **Settings → Keyboard**. Neither has a default binding.

Each live tab keeps its last 32 layout edits, including divider resizes, swaps, rotations, balancing and presets. Dragging a divider counts as one edit. Undo restores the pane positions and proportions while keeping the current shell focused. If a previous layout would be too small, enlarge the window or reduce the font size and try again. Unzoom a zoomed tab first.

Moving the whole tab to another window keeps its history. Adding, closing or moving individual panes between tabs clears the affected history. A new edit after undo clears redo. Duplicated, reopened and saved workspaces start with the layout they open with and an empty history.

Choose **More → Panes → Move and swap → Move pane to new window** to give the focused pane in a split its own native window. The moved shell keeps its session, scrollback and pane ID. The other panes stay in their original tab. The action is also available from the command palette and can be assigned a shortcut under **Settings → Keyboard**.

To move a running shell beside one in another tab, choose **More → Panes → Move and swap → Move pane to existing tab…**. Search by title, profile or SSH address and press Enter or click the destination. The picker includes other windows in the same w11term instance and supports abbreviations and search operators. Try `Window 2 ^build !logs` or press **F1** for examples. Press an arrow key or choose **Move left**, **Move right**, **Move above** or **Move below**. Escape cancels at either step. The moved pane keeps focus, scrollback and its control ID. SSH channels and local processes keep running. Moving the last pane closes its source tab and closes the source window if it is empty. You can assign a shortcut in Keyboard settings.

## Labels and titles

By default, a tab shows its focused pane’s label. Turn on **Settings → Use application titles for tabs** to let a shell or editor name its tab. For example, when Vim saves the shell title, sets its own and restores the original on exit, the tab header follows each change. Switching between split panes shows the focused pane’s title. The window title and tab switcher follow the same setting.

Hover over a tab to see its full title and connection details. SSH panes show the login, host and port used to open the pane. Local panes show the executable name or WSL distribution. A custom title still leaves the saved profile visible in the tooltip. Split tabs list the last focused pane first, then up to three more panes in layout order. The numbers match the pane IDs in `w11term-cli list`.

Choose **More → Tabs → Rename tab…** to give a group of panes a name such as `Production logs`. That name takes precedence across the tab strip, window title, tab switcher and pane picker. Saving a workspace keeps the name. Choose **Use default** to let the focused pane supply the label again. The control pipe’s `list` reply includes the optional explicit `tab_title` alongside each pane’s own `label` and terminal `title`.

Choose **Pane layout → Rename focused pane…** to tell two shells on the same host apart. You can also use the command palette. For example, name one `Deploy` and the other `Logs`, then type either name in the pane picker. You can still search by the shell’s title, profile or SSH address. Your pane name follows the shell when you move it and is saved with its workspace. An unnamed tab shows its focused pane’s custom name, even when application titles are enabled. **Use default** restores the usual label for that pane.

## Restart and disconnect

To restart a background shell, right-click its tab and choose **Restart exited pane**. This acts on that tab’s focused pane. For another split, expand the tab in the sidebar and right-click the individual pane, even if a sibling is zoomed. The current shell keeps focus. The action appears only when that pane can restart.

To recover a different window’s SSH shell without switching to it, run **Find offline SSH panes** and use the [reconnect button](search.md#find-a-pane) beside its result.

When a direct SSH shell or local program has exited, choose **Panes → Restart exited pane** or find the action in the command palette. It opens a fresh login or local process in the same split, with the same pane ID and retained scrollback. The action becomes available after the previous transport finishes, including any automatic reconnect attempts. Durable sessions use their own reattach actions. Saved remote startup commands require an explicit new launch.

While a direct SSH pane is connecting or retrying, choose **Panes → Stop SSH attempt** or find the same action in the command palette. The pane and its scrollback stay available for **Restart exited pane**. For a background connection, right-click the tab or its individual pane in the sidebar and choose **Stop SSH attempt**. Scripts can read its attempt token from `w11term-cli list` and pass it to `stop-ssh-attempt`.

When a direct SSH pane is waiting between retries, choose **Panes → Retry SSH now** or find it in the command palette. This action also appears when you right-click a waiting tab or sidebar pane. It starts the next retry early in the same pane using the time left in the existing retry window. Scripts can use `w11term-cli retry-ssh-now` with the token from `list` or `events`.

For a connected direct SSH pane, choose **Panes → Disconnect SSH shell…** or find it in the command palette. Confirm to end that shell and any file transfers in the pane. The pane and scrollback stay open, and **Restart exited pane** opens a fresh shell when you want to reconnect. Scripts can disconnect an exact connection generation with `w11term-cli disconnect-ssh-shell`.
