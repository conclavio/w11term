# Windows, tabs and profiles

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [List windows and tabs](#list-windows-and-tabs)
- [Rename, pin and color tabs](#rename-pin-and-color-tabs)
- [Open a profile or window](#open-a-profile-or-window)

## List windows and tabs

`list-windows` returns the registered windows ordered by `window_id`, including windows with only utility tabs. Each entry has `name` and `active_tab_title` (nullable), `tab_count` including utility tabs, terminal `pane_count`, and `active` for the most recently active window in the process. Windows with a global shortcut also include `summon_shortcut` (for example, `"Ctrl+Alt+F8"`). Clearing the shortcut removes the field. `mode` is `normal`, `fullscreen`, or `drop_down`. Only `drop_down` includes `height_percent` and `auto_hide`. The `focus_mode` and `always_on_top` booleans are independent of `mode`. For example, a fullscreen window can also hide its tab strip and remain on top. `minimized` reflects the native window at query time. This listing is read-only and never activates a window.

`find-window --name "Build logs" [--timeout SECONDS]` returns one `list-windows` entry directly as `result`, without activating or restoring the window. It matches the exact, case-sensitive window name, ignoring tab titles. An absent name fails immediately unless you specify a timeout of 1 to 3600 seconds to wait for a window to open or be renamed in the running instance. Duplicate names always fail immediately. Use `list-windows` and a numeric ID to disambiguate. A missing GUI still fails immediately. Direct clients can send `{"verb":"find-window","name":"Build logs","timeout_seconds":3}`.

Use `--window "@Build logs"` in place of `--window ID` with `open`, `move-tab`, `list-alerts`, `mark-alerts-read`, `list-tabs`, `set-tab-position`, `reorder-tabs`, `rename-window`, `rename-tab`, `pin-tab`, `set-tab-color`, `get-workspace`, `save-workspace`, `repair-workspace` and `open-workspace`. Quote the selector in PowerShell. `"@5"` selects the name `5`, `5` selects ID 5 and `"@@Ops"` selects the name `@Ops`. The name must match exactly one window at dispatch. Missing or ambiguous names fail without falling back to the active window. Use `--window-name` with `--new-window` to create a named window.

Direct clients can send `{"verb":"list-tabs","window_id":{"name":"Build logs"}}`. Replies keep numeric IDs. Each request resolves its destination once. To keep targeting the same window across several commands, save the numeric ID from `find-window` and keep using the same `--pid`.

`list-tabs --window ID` returns `window_id` and the left-to-right `tabs` array for that window. Each item gives its `tab_id`, one-based `position`, displayed `title`, `selected`, `pinned`, `zoomed`, `pane_count`, and remembered `focused_pane`. The effective `color` and explicit `color_override` use the named tab palette. A null override follows the focused pane's profile. A utility tab such as Settings has zero panes and a null `focused_pane`.

`reorder-tabs --window ID --tab ID [--tab ID ...]` sets the entire strip order, including utility tabs. Provide every current tab ID once and keep pinned tabs before unpinned tabs. Invalid orders leave the strip intact. The reply gives `window_id`, ordered `tab_ids`, and `changed`. These commands preserve tab selection and desktop focus, including in a background window.

`set-tab-position --window ID --tab ID --position N|first|last` moves one tab, including Settings or another utility tab. Numbers count from 1 across the whole strip. `first` and `last` mean the ends of the tab’s own pinned or unpinned section. For example, with two pins the first unpinned slot is 3. A missing tab, out-of-range number or move across the pin boundary fails without reordering. The reply gives `window_id`, `tab_id`, `previous_position`, `position` and `changed`. Repeating the same move returns `changed: false`.

The CLI rejects `--pane` for commands that do not use a pane target. For
example, use the documented window and tab IDs when listing or reordering
tabs, renaming or pinning a tab, changing its color, or managing a workspace.

```powershell
& $ctl --pid 12345 list-tabs --window 2
& $ctl --pid 12345 set-tab-position --window 2 --tab 14 --position first
& $ctl --pid 12345 reorder-tabs --window 2 --tab 10 --tab 14 --tab 12
```

Direct pipe clients can send `{"verb":"list-tabs","window_id":2}`, `{"verb":"set-tab-position","window_id":2,"tab_id":14,"position":2}` or `{"verb":"reorder-tabs","window_id":2,"tab_ids":[10,14,12]}`. Use a JSON number for a numbered slot, or the string `"first"` or `"last"`.

## Rename, pin and color tabs

`rename-window --window ID (--name NAME | --reset)` updates the name shown in the Windows caption, **Find window**, and `list-windows`. It preserves desktop focus, minimization, the active tab and all sessions. A closed ID or a conflicting edit in the Rename window dialog fails. The reply includes `window_id`, `name`, and `changed`. Repeating the same name returns `changed: false`. Direct clients must include the name, for example `{"verb":"rename-window","window_id":2,"name":"Build logs"}`. Use `null` to clear it. A name belongs to the live window and does not rename a workspace.

`rename-tab --window ID --tab ID (--name NAME | --reset)` sets or clears the explicit title of a terminal tab. `rename-pane --pane ID (--name NAME | --reset)` sets or clears the name of one pane, including after it moves. The commands target hidden tabs and background panes without selecting them or changing desktop focus. Names can contain 1–128 characters, with no control characters or surrounding spaces.

Replies include `window_id`, `tab_id`, the explicit `name` (null after reset), and `changed`. Pane replies also include `pane`. The names appear in later listings and workspace saves. Direct pipe clients must supply the `name` field. Send `{"verb":"rename-tab","window_id":2,"tab_id":10,"name":"Fleet Ops"}` or `{"verb":"rename-pane","pane":42,"name":null}` to reset a pane.

`pin-tab --window ID --tab ID (--on | --off)` pins or unpins a terminal tab. Pinning puts it at the end of the pinned section and protects it from tab close actions. Unpinning puts it at the start of the unpinned section.

`set-tab-color --window ID --tab ID (--color NAME | --reset)` uses the tab palette `red`, `orange`, `yellow`, `green`, `blue`, or `purple`. Use `--color none` to hide the marker and `--reset` to follow the focused pane's profile. Both commands preserve selection and desktop focus, including in background windows, and both settings are included in workspace saves. Replies give `window_id`, `tab_id`, `pinned`, `color_override`, effective `color`, and `changed`. Direct pipe clients can send `{"verb":"pin-tab","window_id":2,"tab_id":10,"pinned":true}` or `{"verb":"set-tab-color","window_id":2,"tab_id":10,"color":"blue"}`. Send `"color":null` to restore the profile color.

## Open a profile or window

`open --profile NAME --window ID` opens in that window and returns its `window_id` alongside the pane ID and grid. Omitting `--window` uses the most recently active window. An unknown or closed ID fails. `--activate` selects the newly opened tab in the target window. Pipe requests preserve desktop focus.

Pass `--directory PATH` to `open`, `open --new-window` or `split-pane` to override the starting folder for one launch of a saved profile. The CLI resolves a relative Windows path against its own working directory, so `.` follows the caller even if w11term started elsewhere. Direct pipe clients can set `directory` to an absolute path in `open`, `open-profile-window` or `split-pane`. Omit it to keep the saved setting.

For an interactive named WSL shell or an SSH profile, supply an absolute Linux path. SSH opens a fresh login with the profile's authentication settings and needs POSIX shell and exec support. Use `open-ssh-shell` to reuse an existing connection. Durable and RustMUSH sessions manage their own folders. An invalid path type or unavailable local folder fails before a pane opens. A remote failure to change directories appears in the new session.

```powershell
& $ctl --pid 12345 open --profile 'Windows PowerShell' --directory .
& $ctl --pid 12345 open --profile 'PowerShell 7' --new-window --directory 'C:\src\Team project'
& $ctl --pid 12345 split-pane --pane 42 --profile 'Fleet Ops' --axis columns --directory '/srv/app'
```

`list-profiles` reads the running instance's profile catalog in the same order as the profile picker. The reply includes `startup_profile` (nullable) and a `profiles` array with `name`, `backend` (`ssh` or `local`), and `pinned`. SSH entries give `host`, `user`, and `port`. Local entries give `wsl_distribution` for interactive WSL profiles, or null. The reply omits authentication settings, executable paths, arguments, and working directories.

Add `--window-name TITLE` to `open`, `open-workspace`, or `move-tab` with `--new-window` to name the window as it opens. For example, `w11term-cli --pid 12345 open --profile staging --new-window --window-name "Build logs"` opens staging in a window named Build logs. The name is available in `list-windows` when the command returns. The profile, workspace, tab and source window keep their names. Direct clients can pass `window_name` to `open-profile-window`, `open-workspace-window`, or `move-tab` with `new_window` set to true. Use `rename-window` for an existing window.

`open --profile NAME --new-window [--cols N --rows N]` opens a saved profile in a new window of the same process, preserving desktop focus. The reply has the new `window_id` and `pane`, the initial terminal `cols` and `rows`, and `active: true` for the selected pane within that window. The new window is registered on the same pipe when the reply arrives. With no grid options, the window can restore its saved geometry. Use `list` for the measured grid after window layout. For direct pipe clients, send `{"verb":"open-profile-window","profile":"Fleet Ops","cols":120,"rows":32}`.
