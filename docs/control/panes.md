# Pane layouts, input and screenshots

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Panes and terminal input](#panes-and-terminal-input)
- [Open an SSH shell over a shared connection](#open-an-ssh-shell-over-a-shared-connection)
- [Move and focus panes and tabs](#move-and-focus-panes-and-tabs)
- [Undo, arrange and resize layouts](#undo-arrange-and-resize-layouts)
- [Send input and capture the screen](#send-input-and-capture-the-screen)

## Panes and terminal input

`resize` routes to the window that owns the pane, including after a live tab transfer. Closing one window leaves the process pipe and the remaining windows’ sessions accessible.

`split-pane --pane ID --profile NAME --axis columns|rows [--directory PATH] [--activate]` starts a fresh session to the right of the pane (`columns`) or below it (`rows`). The command targets the pane's current tab and window, including background tabs and panes moved between windows. The reply includes `source_pane`, the new `pane`, `tab_id`, `window_id`, `axis`, and `active`.

By default the current selection and zoom stay in place. With `--activate`, the owning window selects the new pane and shows the split. The reply's `active` field reports this window-local selection. Desktop focus stays where it is.

```powershell
& $ctl --pid 12345 split-pane --pane $pane --profile 'Windows PowerShell' --axis columns
```

Direct pipe clients can send `{"verb":"split-pane","pane":42,"profile":"Windows PowerShell","axis":"columns"}`.

## Open an SSH shell over a shared connection

`open-ssh-shell --pane ID --connection-generation N [--current-directory | --command-directory ID | --directory PATH] [--axis columns|rows] [--activate]` opens another shell on the specified pane's authenticated SSH connection. Omit `--axis` for a new tab in the same window. Use `columns` for a split to the right or `rows` for a split below. Selection and zoom stay in place unless you pass `--activate`, which selects the new shell within its window.

Use a connected direct SSH shell with no pending prompts. Take the generation from `list` or `wait-ssh-connected` for that pane. A stale generation fails before creating a pane. Each new shell has its own input, output and scrollback. Closing the source pane leaves the other shells running.

By default the new shell starts in the account's login directory. Choose one of these options to change it.

- `--directory "/srv/Team Projects"` accepts a literal absolute remote path. Spaces, quotes and Unicode characters are preserved. Relative paths and control characters are rejected.
- `--current-directory` uses the source pane's latest committed directory report when the GUI handles the request. A missing report, a foreign host or a stale login fails before a new pane opens. The report comes from the remote shell. Use an explicit path when a script needs a specific folder.
- `--command-directory ID` uses the folder recorded when a retained command started, even if that command later changed directories or failed. Take the ID and connection generation from the same `list-commands` reply. The command never runs again. A missing command, missing directory or foreign host fails before opening a pane. The reply includes `source_command_id`.

All three directory options require a POSIX shell and SSH exec support. The reply includes the resolved `directory` when requested. A remote failure to enter the directory appears in the child pane.

```powershell
$login = & $ctl --pid 12345 wait-ssh-connected --pane 42 | ConvertFrom-Json
if (!$login.ok) { throw $login.error }
$child = & $ctl --pid 12345 open-ssh-shell --pane 42 --connection-generation $login.result.connection_generation | ConvertFrom-Json
if (!$child.ok) { throw $child.error }
& $ctl --pid 12345 wait-ssh-connected --pane $child.result.pane --timeout 15
```

The reply confirms pane creation. It contains `source_pane`, `source_connection_generation`, the new `pane`, `tab_id`, `window_id`, `axis` (null for a tab) and `active`. Wait for the new pane to connect before sending input. If the server refuses the channel or the connection drops, the pane reports the failure without trying another login.

Direct pipe clients can send `{"verb":"open-ssh-shell","pane":42,"connection_generation":7,"axis":"rows","directory":"current"}`. Set `directory` to `"command:12"` for command 12 on this pane and generation, an absolute path for an explicit location, or omit it for the login directory.

`move-pane --pane ID --target-pane ID --direction left|right|up|down [--activate]` moves an existing session beside a pane in another tab of the same process. The tab can be in either window. The response includes `pane`, `target_pane`, the destination `window_id` and `tab_id`, `direction`, and `active`. Pane IDs, connections, and scrollback survive the move.

The destination keeps its selection and zoom by default. Use `--activate` to select the moved pane in the destination window. The source selects a surviving pane if its selected pane moves. Desktop focus stays where it is. A move that would empty and close the source window is rejected.

```powershell
& $ctl --pid 12345 move-pane --pane $pane --target-pane 57 --direction right
```

Direct pipe clients can send `{"verb":"move-pane","pane":42,"target_pane":57,"direction":"right"}`.

## Move and focus panes and tabs

`move-tab --pane ID --window ID` moves the entire tab containing the pane to an existing window of the same process. Use `--new-window` in place of `--window` to move it to a fresh window. The move preserves the tab ID, pane IDs, split geometry, remembered selection, zoom state, and live sessions. The source needs another tab so moving the requested one leaves its window open.

An existing destination keeps its selection unless you pass `--activate`. A new window selects the moved tab. Both forms preserve desktop focus. The reply gives the destination `window_id`, `tab_id`, `panes` in layout order, and `active` for selection within the destination.

```powershell
& $ctl --pid 12345 move-tab --pane $pane --window 2
& $ctl --pid 12345 move-tab --pane $pane --new-window
```

Direct pipe clients can send `{"verb":"move-tab","pane":42,"window_id":2}` or `{"verb":"move-tab","pane":42,"new_window":true}`.

`focus-pane --pane ID` selects that pane and its tab in the owning window. If the tab is zoomed, the selected pane fills it. The command follows the pane across window moves and preserves desktop focus.

`zoom-pane --pane ID --on` selects and enlarges the pane within its split tab. `--off` restores the target tab's split layout while keeping its selection and the window's current tab. Both settings can be applied repeatedly. Each reply includes `pane`, `window_id`, `tab_id`, `active` for selection within that window, and `zoomed` for the target tab's resulting state.

```powershell
& $ctl --pid 12345 focus-pane --pane $pane
& $ctl --pid 12345 zoom-pane --pane $pane --on
& $ctl --pid 12345 zoom-pane --pane $pane --off
```

Direct pipe clients can send `{"verb":"focus-pane","pane":42}` or `{"verb":"zoom-pane","pane":42,"zoomed":true}`.

`get-tab-layout --pane ID` reads the terminal tab containing that pane. It works for a hidden tab, a zoomed split, or another window and preserves desktop focus. The reply gives `window_id`, `tab_id`, the tab's remembered `focused_pane`, `selected` within its window, and `zoomed`. A zoomed tab still reports its entire split tree.

The `layout` array starts at index 0. A node of kind `pane` contains a live pane ID. A node of kind `split` contains an `axis` (`columns` or `rows`), the fraction `ratio` assigned to its first child, and the zero-based indices `first` and `second`. Children are ordered left to right or top to bottom. The ratio is the stored divider weight. Measured cells are available through `list`. Node indices apply only to that reply.

```json
{
  "window_id": 1,
  "tab_id": 9,
  "focused_pane": 42,
  "selected": true,
  "zoomed": false,
  "layout_revision": 18,
  "can_undo": true,
  "can_redo": false,
  "layout": [
    {"kind":"split","axis":"columns","ratio":0.375,"first":1,"second":2},
    {"kind":"pane","pane":42},
    {"kind":"pane","pane":57}
  ]
}
```

Direct pipe clients can send `{"verb":"get-tab-layout","pane":42}`.

Use `copy-tab-layout` to apply the proportions of another open split tab in the same window. Choose one pane in each tab. Both tabs need the same pane count. The destination must be selected, unzoomed and large enough to fit the split. The source can be hidden or zoomed. The window can remain in the background.

```powershell
$destination = (& $ctl --pid 12345 get-tab-layout --pane 42 | ConvertFrom-Json).result
$source = (& $ctl --pid 12345 get-tab-layout --pane 51 | ConvertFrom-Json).result
& $ctl --pid 12345 copy-tab-layout --pane 42 --layout-revision $destination.layout_revision --source-pane 51 --source-layout-revision $source.layout_revision
```

Direct pipe clients can send `{"verb":"copy-tab-layout","pane":42,"layout_revision":18,"source_pane":51,"source_layout_revision":23}`. The reply includes `window_id`, `pane`, `tab_id`, `layout_revision`, `changed`, `source_pane`, `source_tab_id` and `source_layout_revision`.

The window checks both revisions together before copying the divider directions and ratios. If either changed, inspect both tabs again before retrying. The destination retains its own pane order and focus. The source keeps its layout and history. An identical split returns `changed: false` without an undo entry. Otherwise, one `undo-pane-layout` restores the destination.

Use `apply-workspace-layout --pane ID --layout-revision N --name NAME --tab-index INDEX` to arrange the running panes like a saved tab. The saved tab index is required and starts at 0, just as in `get-workspace`. The live and saved tabs must both be splits with the same number of panes. The live tab must be selected, unzoomed and large enough to fit the saved divider proportions. Its window can stay in the background.

```powershell
$tab = (& $ctl --pid 12345 get-tab-layout --pane 42 | ConvertFrom-Json).result
& $ctl --pid 12345 apply-workspace-layout --pane 42 --layout-revision $tab.layout_revision --name Desk --tab-index 1
```

Direct pipe clients can send `{"verb":"apply-workspace-layout","pane":42,"layout_revision":18,"name":"Desk","tab_index":1}`. The reply includes `pane`, `window_id`, `tab_id`, `name`, `tab_index`, `changed` and the resulting `layout_revision`.

The revision guards the live tab. The command reads the named workspace from disk at request time. It copies only the split directions and ratios, filling the left or upper branch first in live pane order. It keeps the focused shell and never starts sessions, runs startup commands or edits the workspace. Applying an identical layout with a current revision returns `changed: false` and preserves undo and redo history. A successful change takes one undo step.

## Undo, arrange and resize layouts

Use `undo-pane-layout` or `redo-pane-layout` to step through the same 32 edits as **Pane layout → Arrange panes**. Both take the pane ID and the `layout_revision` from the tab you just inspected. For example, this restores the previous layout only if the tab still has the same revision.

```powershell
$tab = (& $ctl --pid 12345 get-tab-layout --pane 42 | ConvertFrom-Json).result
if ($tab.can_undo) {
    & $ctl --pid 12345 undo-pane-layout --pane 42 --layout-revision $tab.layout_revision
}
```

Direct pipe clients can send `{"verb":"undo-pane-layout","pane":42,"layout_revision":18}` or use `"redo-pane-layout"` with the current revision. The reply gives `pane`, `window_id`, `tab_id`, `direction` and the new `layout_revision`. Treat revisions as opaque positive integers scoped to one running process. A stale revision fails without consuming another edit, even if the tree looks identical again. After a timeout, read the layout before deciding whether another edit is appropriate.

`can_undo` and `can_redo` describe what fits right now. Both are false for hidden or zoomed tabs and while moving panes or waiting for measurements. The window can be in the background. Restoring a layout keeps focus and running sessions in place. Adding or removing a pane clears that tab’s history. Starting a different edit after undo clears redo.

`arrange-panes --pane ID --layout grid|columns|rows|balance|main-left|main-top` arranges the selected split tab in the window that owns the pane. Any pane in that tab can be the target. The window can stay in the background and the command preserves the focused pane. The tab must be unzoomed, with every pane measured and enough space for at least one cell in each pane.

Use `grid` to fill rows from left to right in pane order, `columns` for a single row, or `rows` for a vertical stack. With two panes, `grid` gives the same result as `columns`. Use `balance` to even out divider positions while preserving the split tree.

Use `main-left` to give the pane named by `--pane` 60% of the width and stack the remaining panes on the right. Use `main-top` for 60% of the height and a row underneath. The remaining panes keep their relative order and share the space equally, subject to divider widths and rounding. A script can enlarge a monitoring pane while you keep typing in a different shell.

```powershell
& $ctl --pid 12345 arrange-panes --pane 42 --layout grid
& $ctl --pid 12345 arrange-panes --pane 42 --layout main-left
& $ctl --pid 12345 get-tab-layout --pane 42
```

Direct pipe clients can send `{"verb":"arrange-panes","pane":42,"layout":"grid"}`. The reply includes `pane`, `window_id`, `tab_id`, `layout`, `changed` and `layout_revision`. An already-applied layout returns `changed: false` and keeps the same revision. A successful edit updates the split tree immediately. Use `list` to read the terminal dimensions once the panes have been measured again.

`resize-split --pane ID --target-pane ID --percent N` sets the divider where the two panes' paths first diverge. The branch containing `--pane` gets `N` percent of that split's usable width or height and the opposite branch gets the rest. Decimal percentages between 0 and 100 are accepted when both branches have room for at least one cell per pane. Child divider weights stay in place.

The two panes must share a measured, unzoomed split in their window's selected tab. The command also works in a background window and keeps desktop focus and pane selection in place. The reply includes both pane IDs, `window_id`, `tab_id`, `axis`, the requested `percent`, the first child's resulting `ratio`, and `changed`. An identical weight returns `changed: false`. The reply confirms the layout edit. Use `list` to read subsequent measured cell sizes.

Direct pipe clients can send `{"verb":"resize-split","pane":42,"target_pane":57,"percent":62.5}`.

## Send input and capture the screen

```powershell
# Literal UTF-8, including a carriage return supplied by PowerShell.
& $ctl --pid 12345 send-text --pane $pane --no-paste "BOARD`r"

# Arbitrary bytes: BEL (Ctrl+G), then CSI C (right arrow).
& $ctl --pid 12345 send-text --pane $pane --no-paste --base64 'Bw=='
& $ctl --pid 12345 send-text --pane $pane --no-paste --base64 'G1tD'

# Binary input without text decoding or newline conversion.
& $ctl --pid 12345 send-text --pane $pane --no-paste --file .\input.bin
# --stdin also reads binary bytes; the producer must preserve bytes itself.

$screen = & $ctl --pid 12345 get-text --pane $pane | ConvertFrom-Json
if ($screen.result.text -notmatch 'fps=') { throw 'HUD missing' }

& $ctl --pid 12345 find-text --pane $pane 'connection reset'
& $ctl --pid 12345 find-text --pane $pane --whole-word 'error'
& $ctl --pid 12345 find-text --pane $pane --newest-first --limit 5 --regex 'error|timeout'
$latest = & $ctl --pid 12345 find-text --pane $pane --newest-first --context 3 'error' | ConvertFrom-Json
$latest.panes[0].context | Format-Table row, last_row, occurrences, text
$found = & $ctl --pid 12345 find-text --all-panes 'connection reset' | ConvertFrom-Json
$found.result.panes | Where-Object { !$_.error -and $_.count -gt 0 }
& $ctl --pid 12345 find-text --all-panes --regex --match-case 'ERROR\s+[0-9]+'
$hits = & $ctl --pid 12345 find-text --pane $pane --regex --whole-word --occurrence 2 'task-[0-9]+' | ConvertFrom-Json
$hits.result.panes[0].occurrence.match

# Fetch a page and follow the next offset while there are more matches.
$offset = 0
do {
    $reply = & $ctl --pid 12345 find-text --pane $pane --limit 16 --offset $offset --whole-word 'error' | ConvertFrom-Json
    if (-not $reply.ok) { throw $reply.error }
    $page = $reply.result.panes[0]
    $page.matches | Select-Object number, row, column, match, excerpt
    $offset = $page.next_offset
} while ($null -ne $offset)

& $ctl --pid 12345 screenshot --pane $pane .\frame.png
& $ctl --pid 12345 save-text --pane $pane .\shell-transcript.txt
& $ctl --pid 12345 save-text --pane $pane --screen .\live.txt
& $ctl --pid 12345 save-text --pane $pane --viewport .\as-shown.txt
```

`send-text` requires `--no-paste`. It sends the supplied bytes directly to the SSH channel or local ConPTY input pipe, with no bracketed-paste delimiters, key encoding, UTF-8 normalization, or escape expansion. `--base64`, `--file`, and `--stdin` accept arbitrary bytes including NUL and invalid UTF-8. The limit is 1 MiB per command. A successful reply acknowledges the write. The receiving program may still be processing it. Use `wait-for-text` to wait for output. A write timeout means delivery is unknown and retrying could duplicate input. Demo and replay panes reject raw input. Writes and SFTP requests during reconnect return errors.

Pass `--connection-generation N` to bind the write to the live session you
inspected. Use the generation from `list`, or from `wait-ssh-connected` for SSH,
with the same process and pane ID. A stale generation returns an error before
any bytes reach the replacement session. A successful scoped reply includes
`connection_generation` alongside `pane` and `bytes_written`.

`get-text` returns the current live screen, including alternate-screen TUI content. It excludes scrollback, trims trailing ASCII spaces on each row, and preserves the row count as `lines`. `text` joins those lines with LF. Graphics are not OCRed. Both text and screenshots include a snapshot generation to help correlate results. Reading does not change the user's scrollback position.

`screenshot` renders an immutable snapshot with the same DirectWrite/Direct2D code used by the window, including the selected font, ligature preference, and kitty/sixel images. It exports only the terminal grid, at the pane's last negotiated DPI; title bar, padding, and status bar are excluded. It works for background tabs and covered/minimized windows without selecting a tab or touching focus. Existing destination files are replaced atomically after PNG encoding succeeds. The parent directory must already exist. Captures above 16 megapixels are rejected. Current renderer limitations (including first-frame-only animated images) also apply to PNGs.

`save-text` exports the addressed pane’s retained screen and history as UTF-8
plain text with CRLF line endings. It joins soft wraps. While the alternate
screen is active it exports that screen’s rows. The reply contains `pane`,
`path`, and the number of UTF-8 `bytes` written. The CLI resolves the path from
its working directory and requires `--overwrite` to replace an existing file.
The parent directory must exist. The file is published atomically after capture.
Exports over 32 MiB fail. Full history captures also fail during a synchronized
update. Retry after the update to capture the newly committed text.

Use **one** of these options to export a committed frame instead. Both leave
the pane's focus and scroll position alone, join soft wraps, omit concealed
text and trim unused rows at the bottom.

- `--screen` saves the latest committed screen even while you read scrollback.
- `--viewport` saves the rows currently in view, matching **Save visible pane text…**.

These two modes report `view`, `generation`, `connection_generation`,
`scroll_offset` and `alternate_screen` alongside the file details. They keep
the last complete frame during synchronized output. An empty view or an
active credential or trust prompt fails before writing a file.

For any `save-text` mode, pass `--connection-generation N` with the positive
generation from `list` to reject a capture after an SSH reconnect. Full
history can include text hidden by the application or retained from an
earlier login in that pane.
