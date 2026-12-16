# External control

Build both executables with `cargo build --release --bins`. `w11term.exe` is the GUI and `w11term-cli.exe` is its console companion. Control commands connect to an existing instance, write JSON to stdout, and exit with code 1 on errors. Commands use one reply, while `follow-ssh-group-output` emits JSON Lines.

Launch directly into a remote session with a known cell box:

```powershell
.\target\release\w11term.exe --profile play-6792 --cols 170 --rows 48
.\target\release\w11term.exe --cols 170 --rows 48 ssh pixeltest@conclav.io --port 6792 --identity .\hostinger
```

Geometry applies to the initial PTY as well as the window. Either dimension can be supplied separately (the other defaults to 120 columns / 32 rows). Allowed ranges are 1–1000 columns and 1–500 rows. Subsequent manual window resizing updates the PTY normally. The window must fit the requested grid on the available desktop.

Find the instance and pane:

```powershell
$ctl = '.\target\release\w11term-cli.exe'
& $ctl instances
$listing = & $ctl --pid 12345 list | ConvertFrom-Json
$pane = $listing.result.sessions[0].id
```

Omit `--pid` when exactly one process is running. Each process serves all its windows on one pipe. Zero processes fail immediately and multiple processes require an explicit PID. Each session in `list` includes its process-local `window_id`, `tab_id` and pane `id`. Moving a live tab between windows changes its window ID and preserves its tab and pane IDs. Visible panes in all windows report `visible: true`. At most one pane reports `active: true`, in the most recently active window. Settings and New Profile pages are excluded.

When a pane reports OSC 9;4 progress or OSC 7501 program status, `list` includes an `activity` object on that session. For example, `{"state":"working","percent":42}` identifies a build in progress and `{"state":"waiting","request":"permission"}` identifies an approval request. The possible states are `working`, `paused`, `waiting`, `done` and `error`. The optional `request` field distinguishes `permission`, `question` and `auth`. The optional `percent` is an integer from 0 to 100. With no current report the entire field is absent.

The report follows the sidebar's per-pane priority rules, including on background tabs. The `activity` object omits free-form application names, titles and messages. A program can report completion before its shell command exits. Use [list-commands](#completed-shell-commands) for the shell's reported exit code.

```powershell
$listing.result.sessions |
    Where-Object { $_.activity.state -eq 'waiting' } |
    Select-Object id, label, activity
```

Each pane also has an `activity_id`, even when idle. Use it with [wait-for-activity](#waiting-for-pane-activity) to follow changes without polling or switching tabs.

Every pane in `list`, tab in `list-tabs` and window in `list-windows` or `find-window` includes an integer `unread_alerts`, including zero. The counts follow the Attention inbox. Group alerts count toward their group tab and window only. A window can also retain alerts from closed sources. These commands leave alerts unread and omit their text.

```powershell
(& $ctl --pid 12345 list | ConvertFrom-Json).result.sessions |
    Where-Object unread_alerts -gt 0 |
    Select-Object id, window_id, tab_id, unread_alerts
```

`list-alerts --window ID|@NAME [--unread] [--pane ID | --tab ID] [--filter QUERY] [--after-arrival ID] [--include-text] [--timeout SECONDS]` reads a snapshot of the Attention inbox without activating the window, marking anything read or responding to the remote application. The result includes the numeric `window_id` and up to 128 `alerts`, newest first. Use `--unread` to skip acknowledged rows.

Each alert includes `timestamp_ms` (Unix milliseconds) and `received_at` (the same instant in RFC 3339 with the Windows client’s local offset). Pane alerts retain the original event time, including events recorded before the inbox attached. Group notices use the time they reached the inbox. Each alert has a process-wide `arrival_id` (zero is valid), `unread`, `kind`, `pane` and `tab_id`. Alerts follow a moved pane and keep their IDs. A closed pane can have retained alerts with a null `tab_id`. Group alerts belong to the group tab and have a null `pane`, even when they identify a `matched_pane`. The `--pane` filter matches only the owner. Use this as a snapshot, since moving a pane can bring older alerts into another window.

The `category` identifies the event type for the inbox filter. Values are `bell`, `notification`, `command`, `ssh`, `sftp`, `output`, `program`, `recording` and `group`. The `kind` describes the destination. Pane and SFTP transfer alerts include their event `sequence`. Group runs, canaries and output checks include `run_id`, output hits add `matched_pane` and `line_id`, group login notices include `sequence` and health watches include `watch_id`. Add `--include-text` only when you want `source` and `message` previews. They may contain sensitive or remote-supplied text. Treat them as display data.

```powershell
& $ctl --pid 12345 list-alerts --window "@Build logs" --unread --filter "type:command !staging"
& $ctl --pid 12345 list-alerts --window 2 --pane 17 --include-text
& $ctl --pid 12345 list-alerts --window 2 --after-arrival 9 --filter "type:ssh | type:notification"
& $ctl --pid 12345 list-alerts --window 2 --pane 17 --filter type:command --after-arrival 12 --timeout 60
```

Without `--timeout`, the command returns immediately, including when the list is empty. With `--timeout` (1–3600 seconds), it returns as soon as any retained alert matches, including a match already present. Combine it with `--after-arrival` to wait for a later alert. A change to read status or a pane moving into the selected tab can also make a retained alert match. The result is a snapshot and short-lived notices can expire before you see them.

The wait resolves the window once. Renaming it keeps the wait on the original window. Closing it or reaching the deadline returns an error. Unrelated activity does not extend the deadline. Direct clients can send `{"verb":"list-alerts","window_id":2,"unread":true,"filter":"type:ssh","timeout_seconds":30}`.

`--filter` uses the inbox search syntax against the recorded source label and message. Combine text with `type:command`, `is:read`, `is:unread`, `pane:17`, `run:3` or local dates like `on:2026-12-13`. The `before:` and `after:` date filters are exclusive. Quote a multiword query as a single argument. The filter is limited to 4096 UTF-8 bytes. Filtering does not enable `--include-text`.

`--after-arrival` excludes the supplied ID and all earlier arrivals. The first result is the newest match. Keep its ID for the next call with the same filters and GUI process. An empty result leaves your saved ID unchanged. If you need older notices moved from another window or marked unread again, omit the cursor. The inbox retains up to 128 notices. Direct clients can send `{"verb":"list-alerts","window_id":2,"filter":"type:ssh","after_arrival":9}`.

`mark-alerts-read --window ID|@NAME --arrival ID [--arrival ID ...]` marks only the specified alerts read. It leaves the window and keyboard focus alone and sends nothing to the remote application. Use the same running instance and the numeric window ID from `list-alerts`. IDs are local to that process and can repeat after a restart.

Supply 1 to 128 distinct arrival IDs. If any alert moved to another window, expired or was removed, the entire request fails without changing any alert. Read the inbox again before retrying. A successful reply includes `window_id` and `marked`, the number of newly acknowledged alerts. Repeating the same request while those alerts are retained returns zero. Direct clients can send `{"verb":"mark-alerts-read","window_id":2,"arrival_ids":[0,9]}`.

```powershell
$snapshot = (& $ctl --pid 12345 list-alerts --window 2 --pane 17 --unread | ConvertFrom-Json).result
if ($snapshot.alerts.Count) {
    & $ctl --pid 12345 mark-alerts-read --window $snapshot.window_id --arrival $snapshot.alerts[0].arrival_id
}
```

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

`rename-window --window ID (--name NAME | --reset)` updates the name shown in the Windows caption, **Find window**, and `list-windows`. It preserves desktop focus, minimization, the active tab and all sessions. A closed ID or a conflicting edit in the Rename window dialog fails. The reply includes `window_id`, `name`, and `changed`. Repeating the same name returns `changed: false`. Direct clients must include the name, for example `{"verb":"rename-window","window_id":2,"name":"Build logs"}`. Use `null` to clear it. A name belongs to the live window and does not rename a workspace.

`rename-tab --window ID --tab ID (--name NAME | --reset)` sets or clears the explicit title of a terminal tab. `rename-pane --pane ID (--name NAME | --reset)` sets or clears the name of one pane, including after it moves. The commands target hidden tabs and background panes without selecting them or changing desktop focus. Names can contain 1–128 characters, with no control characters or surrounding spaces.

Replies include `window_id`, `tab_id`, the explicit `name` (null after reset), and `changed`. Pane replies also include `pane`. The names appear in later listings and workspace saves. Direct pipe clients must supply the `name` field. Send `{"verb":"rename-tab","window_id":2,"tab_id":10,"name":"Fleet Ops"}` or `{"verb":"rename-pane","pane":42,"name":null}` to reset a pane.

`pin-tab --window ID --tab ID (--on | --off)` pins or unpins a terminal tab. Pinning puts it at the end of the pinned section and protects it from tab close actions. Unpinning puts it at the start of the unpinned section.

`set-tab-color --window ID --tab ID (--color NAME | --reset)` uses the tab palette `red`, `orange`, `yellow`, `green`, `blue`, or `purple`. Use `--color none` to hide the marker and `--reset` to follow the focused pane's profile. Both commands preserve selection and desktop focus, including in background windows, and both settings are included in workspace saves. Replies give `window_id`, `tab_id`, `pinned`, `color_override`, effective `color`, and `changed`. Direct pipe clients can send `{"verb":"pin-tab","window_id":2,"tab_id":10,"pinned":true}` or `{"verb":"set-tab-color","window_id":2,"tab_id":10,"color":"blue"}`. Send `"color":null` to restore the profile color.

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

`list-workspaces` reads the saved workspace catalog and returns `workspaces` in name order. Each entry has `name`, `tab_count`, and `pane_count`.

`get-workspace --name NAME [--window ID] [--tab-index N]` previews a saved workspace without opening it. The reply contains `name`, zero-based `active_tab`, ordered `tabs`, and sorted `required_ssh_profiles`. Each tab has its `title`, `pinned`, `color_override`, remembered `focused_slot`, and `layout`. The layout array follows the same split and child-index format as `get-tab-layout`, with saved `slot` values for pane leaves. Slots identify positions in a recipe and receive new live pane IDs on open.

With `--tab-index N`, the preview includes just the requested tab and its profile requirements. `tab_index` echoes the original zero-based index, `active_tab` is 0 in the one-tab result, and slot IDs keep their saved values. An invalid index fails.

Pane leaves include `pane_name`, `font_size`, and a `source` with `kind`, the nullable `profile` name, and `startup`, `startup_command`, `startup_directory` and `durable` flags. A workspace SSH recipe sets `startup` and one or both of `startup_command` and `startup_directory`. A directory alone opens an interactive shell. These flags describe the saved layout and exclude profile defaults and shell initialization. The preview omits connection settings, credential and recording paths, launch commands, and durable session identifiers. With `--window`, `profile_check` gives that `window_id` and its `missing_ssh_profiles`. This checks saved SSH profile names against the selected window's catalog. Without a window, `profile_check` is null. Direct pipe clients can send `{"verb":"get-workspace","name":"Fleet Ops","window_id":2}`.

`rename-workspace --name OLD --to NEW` renames a recipe in the saved workspace catalog. The new name must be unused. The layout and workspace identity carry over, so the workspace switcher still recognizes an open window under the new name. The reply gives `old_name` and `name`. The command preserves live sessions and desktop focus. Direct pipe clients can send `{"verb":"rename-workspace","name":"Fleet Ops","new_name":"Production Ops"}`.

`repair-workspace --window ID --name NAME --replace OLD NEW [--replace OLD NEW ...]` replaces missing SSH profile references in a saved workspace. Each pair updates every pane that refers to `OLD`. The command checks the selected window's SSH profile catalog and applies the same connection checks as the GUI repair, including for startup commands and durable sessions. All requested replacements are saved together, and the workspace keeps its identity. The reply includes `name`, `window_id`, the `replacements` object keyed by old name, and `updated_panes`. Repair changes the saved recipe while leaving live sessions and desktop focus in place.

Direct pipe clients can send `{"verb":"repair-workspace","window_id":2,"name":"Fleet Ops","replacements":[{"missing":"ops-old","replacement":"ops"}]}`.

`save-workspace --window ID --name NAME` saves the terminal tabs in that window as a new workspace and registers the window under the saved name for the workspace switcher. It captures the same pane launch recipes, split proportions, titles, and remembered selection as **Save workspace** in the GUI. Utility tabs are skipped. Saving keeps the current sessions, selection, and desktop focus in place. Existing names are rejected, and the reply includes `name`, `window_id`, `tab_count`, and `pane_count`. Direct pipe clients can send `{"verb":"save-workspace","window_id":2,"name":"Fleet Ops"}`.

`open-workspace --window ID --name NAME` appends a fresh copy of a saved layout to the specified window. The existing selection stays in place by default. Pass `--activate` to select the saved tab and pane within that window while preserving desktop focus. Missing SSH profiles in the requested tabs cause the entire request to fail before any tabs are added.

`open-workspace --new-window --name NAME` opens a fresh copy in a new window of the same process and selects its saved pane while preserving desktop focus. The reply arrives after the new window has registered with the control pipe. By default the window has the usual saved workspace identity and can be found by the workspace switcher. For direct pipe clients, send `{"verb":"open-workspace-window","name":"Fleet Ops"}`.

Both opens accept `--tab-index N` and `--skip-ssh-commands`, together or separately. The first restores just that saved tab and its focused pane. The second opens ordinary SSH shells in the saved directories after validating the selected SSH destinations. Local programs, shell initialization and approved login sync still run. Neither option changes the catalog. A new window opened with either option stays out of **Switch workspace**. The reply echoes `tab_index` when supplied and includes `skip_ssh_commands` when either option is used. Direct pipe example `{"verb":"open-workspace","window_id":2,"name":"Fleet Ops","tab_index":1,"skip_ssh_commands":true}`.

The reply contains `name`, `window_id`, and `tabs` in saved order. Each tab contains its new `tab_id` and `panes` (new pane IDs in layout order). `workspace_active_pane` identifies the saved active pane's new ID, and `active` reports whether the new workspace selection took effect in that window.

```powershell
& $ctl --pid 12345 list-profiles
& $ctl --pid 12345 open --profile 'Fleet Ops' --new-window --cols 120 --rows 32
& $ctl --pid 12345 list-workspaces
& $ctl --pid 12345 get-workspace --name 'Fleet Ops' --window 2
& $ctl --pid 12345 repair-workspace --name 'Fleet Ops' --window 2 --replace 'ops-old' 'ops'
& $ctl --pid 12345 save-workspace --window 2 --name 'Fleet Ops'
& $ctl --pid 12345 open-workspace --window 2 --name 'Fleet Ops' --activate
& $ctl --pid 12345 open-workspace --new-window --name 'Fleet Ops'
& $ctl --pid 12345 rename-workspace --name 'Fleet Ops' --to 'Production Ops'
```

## Portable workspace files

Export, inspect, and import individual workspace files offline.

```powershell
& $ctl export-workspace --name 'Fleet Ops' --output-file '.\fleet-ops.json'
& $ctl inspect-workspace-file '.\fleet-ops.json' --profiles '.\profiles.json'
$review = & $ctl import-workspace '.\fleet-ops.json' --name 'Fleet Ops copy' | ConvertFrom-Json
$review.result | ConvertTo-Json -Depth 100
# After reviewing the recipe, approve the same import.
& $ctl import-workspace '.\fleet-ops.json' --name 'Fleet Ops copy' --review $review.result.review
```

Export writes a new portable workspace JSON file. It refuses an existing destination. Inspect
returns the absolute `file_path`, the layout summary and required SSH profile names, and the
effective `recipe` with launch commands, executable arguments, and recording paths. When a profile
catalog is checked, `profile_check` gives its absolute `profiles_path` and sorted
`missing_ssh_profiles`. The field is null when inspection skips the catalog. Where it checks a
catalog, inspection also returns `resolved_ssh_profiles` for the named profiles it found.

Import first returns `applied: false`, a `review` token, and the validated `recipe` that would
be saved. Review the local executable, arguments and working directory, recording paths, and
any SSH startup commands or connection options in the recipe. `resolved_ssh_profiles` gives the
target and ordered jump hosts for available referenced profiles. `profile_check` reports any
missing profiles. The preview reads only the workspace file and the profile catalog.

Inspect and import apply the same rules as the graphical review. Use a local SSH profile for
custom routes or host-key lookup settings and for durable sessions. Inline file, agent, and
saved SSH credentials become a password prompt. Inline sync approvals, forwards, group prompt
patterns, and RustMUSH services are omitted. When a rule changes the recipe, `restrictions`
describes the changes using `inline_credentials`, `inline_automatic_actions`, or
`inline_game_integration`. Imports accept up to 64 tabs and 256 panes. A workspace recording and
its sidecars must be regular files on a local drive when opened.

Repeat the same command with `--review TOKEN` to save a new catalog entry. The token binds the
source and destination paths, the name, the recipe after remapping, and the referenced profile
settings. If those change, preview the import again. The confirmed reply has `applied: true`.
The name defaults to the one from the file, and confirmation refuses an existing name. You can
save a workspace before its SSH profiles are available and open it separately when it is ready.
Export and import return `name`, the absolute `file_path`, `tab_count`, and `pane_count`. Import
also returns `workspace_catalog_path`. The catalog is under `W11TERM_DATA_DIR` when set, or the
app’s normal data directory.

Use `--replace OLD NEW` on inspect or import to map a saved SSH profile name to a name in the
destination catalog. Repeat it for each source name. The default profile catalog supplies the
replacement targets unless you pass `--profiles PATH`. Both commands report the resulting
`profile_check` and a `profile_remap` with the `replacements` object and `updated_panes` count.
Confirmation retains `profile_check` when `--profiles` or `--replace` was supplied.

```powershell
& $ctl inspect-workspace-file '.\fleet-ops.json' --profiles '.\profiles.json' --replace 'Build old' 'Build here'
$review = & $ctl import-workspace '.\fleet-ops.json' --name 'Fleet Ops copy' --profiles '.\profiles.json' --replace 'Build old' 'Build here' | ConvertFrom-Json
$review.result | ConvertTo-Json -Depth 100
# After reviewing the remapped recipe, approve with the same options.
& $ctl import-workspace '.\fleet-ops.json' --name 'Fleet Ops copy' --profiles '.\profiles.json' --replace 'Build old' 'Build here' --review $review.result.review
```

The mapping applies to every reference to the source name, even when that name exists in the
destination catalog. Each replacement must be a saved SSH profile, and startup commands and
durable sessions keep their existing host and account checks. An invalid mapping prevents the
whole import. The original JSON file remains available for use on another machine.

## Panes and terminal input

`resize` routes to the window that owns the pane, including after a live tab transfer. Closing one window leaves the process pipe and the remaining windows’ sessions accessible.

`split-pane --pane ID --profile NAME --axis columns|rows [--directory PATH] [--activate]` starts a fresh session to the right of the pane (`columns`) or below it (`rows`). The command targets the pane's current tab and window, including background tabs and panes moved between windows. The reply includes `source_pane`, the new `pane`, `tab_id`, `window_id`, `axis`, and `active`.

By default the current selection and zoom stay in place. With `--activate`, the owning window selects the new pane and shows the split. The reply's `active` field reports this window-local selection. Desktop focus stays where it is.

```powershell
& $ctl --pid 12345 split-pane --pane $pane --profile 'Windows PowerShell' --axis columns
```

Direct pipe clients can send `{"verb":"split-pane","pane":42,"profile":"Windows PowerShell","axis":"columns"}`.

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

## Compare pane text

Use `compare-pane-text` to check the latest committed screen against another
pane, a known-good UTF-8 file or a saved pane capture. The reference is
`before` and the pane selected with `--pane` is `after`. Two live panes must
be in the same w11term process. They can be in separate windows. The check
leaves focus alone and sends no input.

```powershell
& $ctl --pid 12345 save-text --pane 1 --screen .\expected.txt
& $ctl --pid 12345 compare-pane-text --pane 2 --against-file .\expected.txt --ignore-line-endings --require-match
& $ctl --pid 12345 compare-pane-text --pane 2 --against-pane 1 --connection-generation 4 --against-connection-generation 7 --save-comparison .\check.w11diff
& $ctl --pid 12345 compare-pane-text --pane 3 --against-comparison .\check.w11diff --side after --wait 15
```

With `--against-comparison`, choose `--side before` for the original reference
or `--side after` for the original target. The last example waits for pane 3
to match the saved text of pane 2. It works even if panes 1 and 2 have closed.
Only the stored text is used. Labels never cause a file or session to reopen.
An ordinary file comparison or a blank capture is rejected. The new report
identifies the chosen reference with `before.kind` set to `comparison` and
`before.side` set to the requested side.

The default `--screen` ignores the reader's scroll position. Use `--viewport`
to compare the rows in view. Both modes omit concealed characters and join soft
wraps. The two sessions supply independent frames, so check the reported frame
and login generations when correlating updates. The optional login guards
reject a changed connection on the corresponding side before saving.

Each input must contain visible text and fit in 256 KiB. Exact comparison
includes line endings. `--ignore-line-endings` treats CR, LF and CRLF alike
and ignores a missing final newline. Spaces, blank lines and a UTF-8 byte
order mark still count. Use `--ignore-timestamps` (pipe field `ignore_timestamps`)
to skip leading timestamps with explicit time zones, as in `compare-text-files`.
This option applies to each frame checked during `--wait` and the final result.
`exact_output_matches` reports whether the original bytes match.

The JSON result contains `matches`, `view`, `ignore_line_endings`, `before`,
`after` and `first_difference`. Each side reports its byte and line counts.
The first difference is null for a match or gives a one-based `line` and
`reason` of `content`, `line-ending`, `missing-line` or `extra-line`. The
reply omits the text. Add `--save-comparison PATH` to keep both exact captures
in a new file for **Open saved file comparison…**. Existing files are protected.

Open either a pane or file comparison in a standalone window, or send it to
an existing window by ID. Both use the archived snapshots without contacting
the original hosts. The standalone viewer skips the startup profile and
closes with the comparison.

```powershell
w11term --open-file-comparison .\check.w11diff
& $ctl --pid 12345 open-diagnostic --window 1 --kind file-comparison --file .\check.w11diff
```

The control request waits for the viewer to load the file. It returns
`comparison: true` on success and an error for invalid files or a busy viewer.
These opens add the path to **Recent files** in Diagnostics. List those paths
offline with `w11term-cli list-saved-diagnostics --kind file-comparison`.

By default a completed comparison exits 0. Add `--require-match` for exit 2
on a difference. A failed capture, read or save exits 1. The exit policy is
local to the CLI. Raw requests use absolute file paths.

```json
{"verb":"compare-pane-text","pane":2,"against":{"kind":"pane","pane":1,"connection_generation":7},"connection_generation":4,"view":"screen"}
{"verb":"compare-pane-text","pane":2,"against":{"kind":"file","path":"C:\\tests\\expected.txt"},"ignore_line_endings":true,"save_comparison":"C:\\tests\\check.w11diff"}
{"verb":"compare-pane-text","pane":3,"against":{"kind":"comparison","path":"C:\\tests\\check.w11diff","side":"after"},"wait_seconds":15}
```

### Wait for a pane to match

Add `--wait SECONDS` (1–3600) to capture the reference once, check the
target immediately and then wait for committed frame changes on the target.
The wait works while the pane is in the background. Changing the file or
the reference pane after capture leaves the expected text unchanged.

```powershell
& $ctl --pid 12345 compare-pane-text --pane 2 --against-file .\ready.txt --ignore-line-endings --wait 30
& $ctl --pid 12345 compare-pane-text --pane 2 --against-pane 1 --wait 15 --save-comparison .\observed.w11diff
```

The wait implies `--require-match`. A match exits 0. If the timeout expires
with different text, the CLI exits 2 and reports the last observed difference.
In either case `--save-comparison` saves the frozen reference and that target
frame. The result adds `wait.timed_out`, `wait.elapsed_ms` and
`wait.frames_checked`. Rapid updates may coalesce, so the count describes
the frames checked by this request.

A blank target may fill in while waiting. A target still blank at timeout,
a closed pane, a changed login or a credential prompt fails with exit 1
and no saved comparison. Use `wait-ssh-connected` first if a new login is
still in progress. Raw requests use `"wait_seconds":30`.

### Compare text files offline

Use `compare-text-files` to check two saved outputs without a running
w11term process. Supply the reference first and the observed file second.
Use `check-file-comparison` to repeat a check from a saved pane or file
comparison, even after the originals have changed or disappeared.
For saved command comparisons it checks both the text and the recorded
exit codes. Add `--output-only` to ignore status differences. Older archives
without structured exit codes still compare text alone.

```powershell
w11term-cli compare-text-files .\expected.txt .\actual.txt --save-comparison .\build.w11diff --require-match
w11term-cli check-file-comparison .\build.w11diff --ignore-line-endings --require-match
w11term --open-file-comparison .\build.w11diff
```

Each text file can contain up to 256 KiB of UTF-8 without NUL bytes.
Empty files are allowed. The optional archive keeps both filenames and
the exact original text, even with `--ignore-line-endings`. Choose a new
destination for each run. Both CLI commands report the input `kind` (`file`
or `pane`), byte and line counts for each side, `matches` and the same
`first_difference` as a live check. They omit source labels and contents
from the JSON result.

Both commands compare exactly by default. Use `--ignore-line-endings`
to ignore CR, LF, CRLF and a missing final newline. Blank rows and spaces
still count. When reviewing the archive in Windows, choose **Ignore line
endings** to repeat that comparison. The viewer shows this option when it
changes the visible differences.

For timestamped logs, add `--ignore-timestamps` to either command. This skips a
valid leading timestamp with a time zone, optional surrounding brackets and one
following space or tab. For example, `[2026-11-01T01:30:00-07:00] ready` matches
`2026-11-01 01:30:00-0800 ready` or plain `ready`. Embedded times, invalid dates
and times without a zone remain significant. Line endings are independent.
`exact_output_matches` reports byte equality even when the selected options
allow a match. Saved comparisons retain the original text. Pass the flag again
when rechecking an archive.

A completed check exits 0 unless you add `--require-match`,
which returns 2 on a difference. Invalid input or an unsuccessful save
returns 1 and writes the JSON error to stderr.

## File Explorer menu

`w11term-cli explorer-menu [status|install|remove]` works without a running GUI. The default action, `status`, is read-only. The reply includes the expected path to `w11term.exe`, the paths registered for `folder`, `background` and `drive` (null when absent), whether all three point to this build (`installed`), and whether the action changed anything (`changed`).

- Run `install` beside `w11term.exe` to register **Open w11term here**. This also repairs missing entries and updates paths left by a previous installation. Keep the application folder free of percent signs, which Explorer uses in command templates.
- Run `remove` before deleting the portable installation. It removes the three w11term entries, including entries pointing at an older copy. Both operations check the existing entries first and refuse to change a customized command.

The [static Explorer verbs](https://learn.microsoft.com/en-us/windows/win32/shell/context) live under `HKEY_CURRENT_USER\Software\Classes` in the `Directory`, `Directory\Background` and `Drive` branches, each under `shell\w11term.OpenHere`. Explorer launches the GUI directly with a quoted `--directory` argument. The integration runs no installer at startup and needs no elevation.

## Offline command reference

`command-reference QUERY` reads the bundled or cached catalog and private pages without connecting to a w11term instance. Exact lookup prefers the selected platform and falls back to Common. The default platform is Windows. Pass `--search` to match partial command names or task descriptions.

For a local example, try `w11term-cli command-reference Get-Process --format text`. The Windows pages include examples for process memory, service status and recent event logs. The JSON `source` is `built-in` for a w11term supplement, `tldr` for a catalog page or `private` for a local override.

To discuss an example, open **Command reference → Edit example → Ask…**. This prepares a separate analysis with the platform label and a copy of your single line. The model instructions identify an unexecuted example and ask about options, substitutions and side effects. The analysis has no link to the terminal. The page title, other examples, shell text and connection details stay out of this draft. Review and approve the request separately. Redacting or editing the analysis leaves the original example unchanged.

When **Command reference** is beside an analysis, **Attach example** adds a copy to your first terminal question or a follow-up. Your question and terminal text stay editable separately. A blank follow-up offers **Compare example**. Attaching or removing the example requires another review. If the question already has an attachment, remove it first.

`--format text` shows the manual and its examples, or a short list for a search. The default JSON includes `schema_version`, `query`, `preferred_platform`, `catalog_status`, and `matches`. Each match includes the command name, title, platform, source, description, documentation URL when present, related commands, and examples. A missing exact manual exits with code 1. A search without matches returns an empty array.

```powershell
.\target\release\w11term-cli.exe command-reference 'git checkout' --platform linux --format text
.\target\release\w11term-cli.exe command-reference 'comparative benchmark' --platform linux --search
```

`open-command-reference QUERY [--window ID] [--platform PLATFORM]` opens an exact manual in the side panel of a running instance. Use `list-windows` to find the target ID. With no `--window`, the request uses the instance's most recently active window. With no `--platform`, it prefers the target window's selected pane's platform, with a Common fallback. It keeps the active tab and desktop focus in place and sends no shell input. A missing manual or an open Command reference editor produces a failed reply.

```powershell
& $ctl --pid 12345 open-command-reference 'git checkout' --window 2 --platform linux
```

The pipe verb is `open-command-reference`. Its fields are `query` and optionally `window_id` and `platform`. The JSON result includes the resolved `window_id`, canonical `command`, and actual `platform`.

## Pipe protocol, version 1

Each GUI owns `\\.\pipe\w11term-<pid>` and publishes `%LOCALAPPDATA%\w11term\instances\<pid>.json`:

```json
{"version":1,"pid":12345,"pipe":"\\\\.\\pipe\\w11term-12345"}
```

The pipe accepts only the process's Windows user and SYSTEM, and rejects remote clients. Treat access as permission to type into that user's SSH and local sessions and save screenshots with that user's filesystem permissions. Discovery records are removed on normal exit; stale records from a crash are ignored when the pipe cannot be opened.

Open a new pipe connection for each command. Write one UTF-8 JSON object followed
by LF. Replies are UTF-8 JSON objects followed by LF. `follow-ssh-group-output`
sends a sequence of replies on the same connection. Maximum request size is
2 MiB. The server allows eight ordinary requests and sixteen waits or followers
concurrently. The initial read and each reply write time out after ten seconds.
Input and snapshot requests have a ten-second execution timeout, and the CLI
allows thirty seconds for a reply to accommodate rendering.

Keep the connection open while waiting for replies. Disconnecting cancels a
pending wait or output follower and releases its slot. A screenshot write that
already started after a text match can still finish.

```json
{"verb":"list"}
{"verb":"send-text","pane":1,"no_paste":true,"data_base64":"Qk9BUkQN"}
{"verb":"send-text","pane":1,"no_paste":true,"connection_generation":2,"data_base64":"Qk9BUkQN"}
{"verb":"get-text","pane":1}
{"verb":"inspect","pane":1}
{"verb":"save-text","pane":1,"path":"C:\\tests\\shell-transcript.txt","overwrite":false}
{"verb":"save-text","pane":1,"view":"screen","connection_generation":2,"path":"C:\\tests\\live.txt"}
{"verb":"save-text","pane":1,"view":"viewport","path":"C:\\tests\\as-shown.txt"}
{"verb":"screenshot","pane":1,"path":"C:\\tests\\frame.png"}
```

Direct protocol screenshot paths, including `wait-for-text.screenshot_path`, must be absolute. The CLI resolves relative paths in the caller's working directory.

```json
{"version":1,"ok":true,"result":{"pane":1,"bytes_written":6}}
{"version":1,"ok":false,"error":"unknown pane 99"}
```

`list.result` contains `pid` and a `sessions` array. Use each entry’s `id` as the argument to `--pane`. Its `tab_id` identifies the containing tab. Both IDs are local to the running process. The `active` flag identifies the selected terminal pane, and `visible` reports whether the layout displays it. Selecting a utility tab leaves every terminal inactive. A script can address any pane independently of visibility or native keyboard focus.

Each entry’s `label` is its launch label and `title` is the application-reported terminal title when a capture is available. Explicit user names appear in separate optional fields. `pane_name` belongs to that individual pane and `tab_title` belongs to its group. Resetting either name removes its field from subsequent replies.

Each entry also has a `label` and `status`. Available sessions report `title`, `cols`, `rows`, `connection_generation`, and `prompt`. An unavailable session retains its IDs and flags and reports an `error`. Prompts expose public challenge metadata only. The connection generation increases after each new SSH login. `get-text.result` adds `generation`, `lines`, `text`, and `alternate_screen`. Screenshot replies contain `pane`, `generation`, absolute `path`, `width`, and `height` in pixels.

For an SSH authentication prompt, `prompt.question.endpoint` identifies the server requesting the credentials, including a jump host when applicable. It includes the numeric `port`, display-safe `host`, bounded display `account`, and the boolean `additional_factor`. Use these fields to identify the prompt. The `name` string remains available for display.

Available SSH entries also report the current `ssh_connection` and
`restart_token` using the same fields as `events`. One `list` request can
show the lifecycle state of all SSH panes in a process.

## Live pane inspection

`inspect --pane ID` reads the selected pane’s local terminal parser once. It works on background and read-only panes and preserves keyboard focus. During a synchronized update, `inspect` can already show the new modes while `get-text` still returns the last committed screen.

```powershell
$reply = & $ctl --pid 12345 inspect --pane $pane | ConvertFrom-Json
if (!$reply.ok) { throw $reply.error }
$modes = $reply.result
"$($modes.cols) × $($modes.rows) cells, $($modes.pixel_width) × $($modes.pixel_height) pixels"
if ($modes.in_band_resize) { 'This pane has subscribed to resize reports.' }
```

The reply includes `pane`, `connection_generation`, `cols`, `rows`, `pixel_width`, `pixel_height` and `dpi`. Pixel dimensions describe the drawable text area. An unavailable measurement is zero. The booleans `alternate_screen`, `bracketed_paste`, `synchronized_output` and `in_band_resize` reflect the modes at the time of the read.

When the current shell has reported a directory, `inspect` includes its latest
`reported_directory` URI, such as `file://host.example/srv/build%20work`.
The field is absent before the first report, after the report clears, or
after the shell disconnects. This is parser data and can identify a different
host, contain percent escapes or precede the committed screen. Treat it as
untrusted text. To start another shell on the same login, use
`open-ssh-shell --current-directory` with the pane ID and connection generation
so w11term checks the reported host and path.

For a live shell that emits supported integration markers, `running_command`
appears after the command start marker. It contains `id`, `start_token`, `command`,
`reported_directory`, `started_unix_ms`, and `elapsed_ms`. The command line
and initial directory can be `null`. Elapsed time uses the local monotonic
clock. The command remains visible through alternate-screen programs and the
field clears when completion, a new prompt, reset, or disconnect ends the
observation. When the shell finishes normally, the capture uses the same ID
in `list-commands` for this pane and connection generation.

SSH panes also include `ssh_connection`, with the same phase and optional reason or retry attempt as `list`. While a shell is opening, `ssh_progress` reports the current `step`, `host`, `port` and `user`. A one-based `jump` identifies a ProxyJump hop. Its absence identifies the destination. A connection that ends in failure during an endpoint operation retains that step. Steps are `opening-tcp`, `opening-jump-channel`, `key-exchange`, `authenticating`, `opening-session-channel`, `requesting-terminal` and `preparing-remote-program`. Each observed step also appears in the pane's event journal as `ssh-step`. Local and replay panes omit these SSH fields.

After an established SSH session ends, `inspect` includes `ssh_interruption`. Its `count` is the number of disconnects for this pane, including manual ones. For the most recent interruption, `connection_generation` identifies the connection that ended and `started_unix_ms` gives the time of the disconnect. The monotonic `elapsed_ms` increases while `in_progress` is true, including any retries or time waiting for a manual restart. It freezes at the next successful connection. Initial login failures do not count.

A connected SSH pane also reports `ssh.destination` and `ssh.jump_hosts`, ordered from the first jump toward the destination. Each peer contains `host`, `user`, `port`, the verified SHA256 `key_fingerprint`, and `host_key_alias` when configured. The `ssh` object is available only while that pane has an authenticated connection.

Each peer's `initial_algorithms` reports `key_exchange`, `host_key`, `cipher`, and the boolean `strict_key_exchange` from the first key exchange on that transport. `host_key` includes the SSH certificate algorithm suffix when a certificate was presented. Panes that share a transport report the same initial algorithms. Reopening the transport uses the next connection's negotiation.

Each peer's `authentication` reports the completed user authentication. The `method` is `none`, `password`, `keyboard-interactive`, or `public-key`. With `public-key`, `source` is `file` or `agent`, and `key_fingerprint` identifies the accepted user key. An OpenSSH user certificate adds `certificate_authority_fingerprint`. The optional `additional_methods` array lists successful password or keyboard-interactive steps in order. These fields describe the authenticated transport and are shared by all panes that use it.

While the pane has an active SSH transport, `inspect` reports `ssh_transport` with its numeric `id` and a sorted `pane_ids` list, including the inspected pane. Match it to `ssh_transport_id` in `list` to find other panes on the same authenticated connection across the process's windows. Independent logins have different IDs, even for the same profile. A fresh transport gets a new ID. These fields are omitted when the pane has no active SSH transport.

For a connected SSH pane, `inspect` also reports `ssh_setup` for this pane’s current login. The snapshot uses local observations and sends nothing to the host. For example, this login updated the dotfiles, found the tool bundle current and skipped the managed PATH change.

```json
{"connection_generation":7,"dotfiles":{"status":"updated"},"tools":{"status":"current","path":"skipped"},"shell_markers":"command"}
```

- `connection_generation` matches the enclosing inspection. A reconnect starts a new set of results. Disconnected, local and replay panes omit `ssh_setup`.
- `dotfiles.status` and `tools.status` describe login sync. Each can be `updated`, `current`, `held` (paused by a manual change), `skipped`, `unconfirmed` or `not-run` (an alternate startup path). An absent section means this login recorded no result for that bundle. Later manual installations do not change these outcomes.
- `tools.path` reports `updated`, `current` or `skipped` when a managed PATH outcome was recorded. Inspect omits bundle names, file paths and diagnostic text from `ssh_setup`. For failure details, check the matching generation of the `dotfiles-sync` or `tool-bundle-sync` event.
- `shell_markers` reports the strongest evidence since the shell’s last reset. Values are `absent`, `reset`, `regex-only`, `partial`, `prompt` and `command`. A prompt regex alone does not enable command history. `command` means the shell marked the start of command output. Use `wait-command` to verify completion. Panes without shell tracking omit this field.

`mouse` contains the booleans `click`, `drag` and `motion`, and an `encoding` of `x10`, `utf8`, `sgr` or `sgr-pixels`. `keyboard.encoding` is `xterm`, `csi-u`, `win32` or `kitty`. `keyboard.flags` is the numeric kitty keyboard protocol bitmask, or zero for other encodings.

When xterm modified-key reporting or its alternate format is enabled, `keyboard.modify_other_keys` is the active level from 0 through 3 and `keyboard.format_other_keys` is `xterm-27` or `csi-u`.

## Waiting for pane activity

Use `wait-for-activity` on a connected SSH or local pane. A state filter matches the current report immediately or waits for the first matching change. Only `--state waiting` accepts `--request permission|question|auth`. The timeout defaults to 30 seconds and accepts 1–3600 seconds.

```powershell
& $ctl --pid 12345 wait-for-activity --pane $pane --state waiting --request permission --timeout 60

# Take a baseline before starting work. Even a brief error can then be observed.
$session = (& $ctl --pid 12345 list | ConvertFrom-Json).result.sessions | Where-Object id -eq $pane
# Start work in that pane here.
& $ctl --pid 12345 wait-for-activity --pane $pane --state error `
    --after-activity $session.activity_id --connection-generation $session.connection_generation
```

With `--after-activity N`, the command searches changes strictly after N in order before waiting for new reports. Omit `--state` to get the next change of any kind, including a clear. The result contains `pane`, `connection_generation`, `activity_id` and `activity` (null on a clear). Pass the returned ID to the next wait. A pipe request can look like this.

```json
{"verb":"wait-for-activity","pane":7,"state":"waiting","request":"auth","after_activity":12,"connection_generation":3,"timeout_seconds":60}
```

Each pane keeps the last 128 changes to its effective status, separate from the event journal. Repeated identical reports and changes to free-form messages do not advance the cursor. Updates within a single terminal output batch can coalesce. A wait stays on one connection and fails on disconnect or closure. `--connection-generation` also guards against reconnects before the wait starts. A future, expired or previous-connection cursor returns an error. Read `list` again to get a fresh baseline. These reports are program hints. Use `wait-command` for shell command completion.

## Running command output

`get-running-output --pane ID --start-token TOKEN` reads a bounded sample from
one active command. Take the token from `inspect.result.running_command.start_token`
or from the same pane's `command-started` event. The token is valid only for that
capture in the running w11term process. A capture can reuse its history ID after
an abandoned or repeated start marker. A new start has a new token. Use
`inspect` to find the current token after a replacement.

```powershell
$inspection = & $ctl --pid 12345 inspect --pane $pane | ConvertFrom-Json
$token = $inspection.result.running_command.start_token
if ($inspection.ok -and $token) {
    & $ctl --pid 12345 get-running-output --pane $pane --start-token $token
}
```

The reply includes `pane`, `id`, `connection_generation`, `start_token`, and
`state`. With `state: "ready"`, `text` contains up to six primary-screen rows
joined with LF, including the current unfinished line. An empty string means
there is no text in the sample. `earlier_omitted` marks rows outside the sample,
and a trailing ellipsis marks a shortened line. `"updating"` indicates an
uncommitted synchronized update. `"alternate-screen"` indicates that an
application is using the alternate screen. `"unavailable"` indicates that
the active capture's output range could not be located. Those three states
omit `text`. A finished, replaced, wrong-pane, or disconnected token returns
an error. Use `get-command` for a completed capture's retained output.

The read preserves focus and scroll position, including on background and
read-only panes. The equivalent pipe request is
`{"verb":"get-running-output","pane":2,"start_token":27}`.

`wait-running-output --pane ID --start-token TOKEN [--regex] [--match-case]
[--timeout SECONDS] [--] TEXT` waits for a completed logical line in that
same active command. It checks retained output first, then watches lines as
the parser receives them. Soft wraps are joined, and the shell's completion
marker makes the final line eligible even without a newline. Matching is a
case-insensitive literal search by default. It runs on parsed primary-screen
output independently of when a synchronized update is painted.

The timeout defaults to 30 seconds and accepts 1–3600. A match returns
`pane`, `id`, `connection_generation`, `start_token`, and the matched line
as `text` without its newline. If the capture ends without a match, is
replaced, or disconnects, the wait fails immediately. An already stale token
is rejected. Each scan can read at most 128 physical rows and 1,024 UTF-8 bytes
per logical line. Dropped or reflowed rows and overlong lines return an
incomplete-output error. Alternate-screen contents are excluded.

The pipe request uses `verb: "wait-running-output"` with `pane`,
`start_token`, and `pattern`. Optional fields are `regex`, `match_case`,
and `timeout_seconds`. It uses the same wait capacity as `wait-for-text` and
leaves focus, scroll position, and shell input in place.

`interrupt-command --pane ID --start-token TOKEN` sends Ctrl+C to that
observed running command on native SSH or local ConPTY. Take the token from
`inspect` or `command-started`. It works on a background pane and uses the
pane's negotiated keyboard encoding. The worker checks that the pane accepts
input, then the transport rechecks the queued interrupt against the client's
latest observed capture before writing. A newer interrupt request for the same
pane supersedes an older request still waiting to write.

The result contains `pane`, `start_token`, and `sent: true`. This confirms
the transport write. Use `wait-command --start-token` to check whether the
shell reports completion and which exit status it returns. Read-only panes,
authentication prompts, stale tokens, and disconnections produce errors.
The equivalent pipe request is
`{"verb":"interrupt-command","pane":2,"start_token":27}`.

## Completed shell commands

`list-commands --pane ID` reads the pane’s OSC 133 or OSC 633 command history. It
returns `pane`, `connection_generation`, `latest_id`, and a `commands` array,
newest first. Use `latest_id` as the wait cursor even if a filter or terminal
reset leaves the listing empty. It starts at zero. Each entry
contains `id`, `command`, `reported_directory`, `exit_code`, and `output_available`. The array is empty
until the shell marks a completed command. A missing command line or exit status
is JSON `null`. Listing transfers only this metadata and preserves keyboard focus
and the scroll position.

The command comes from the shell’s OSC 133 C `cmdline_url` field when
available, including whitespace and line breaks. Otherwise it comes from
visible text between the B and C markers. When those input cells contain
concealed text (SGR 8), the fallback command is unavailable. An explicit
command line reported by the shell remains unchanged. Both running and
completed output omit concealed cell contents and preserve the column
spacing between visible characters.

Both `list-commands` and `get-command` include `reported_directory`. This is the
shell’s file URI from the start of that command, or JSON `null` if unavailable.
The value is the original shell report, including its authority and escapes.
To inspect the most recent command's folder on a direct SSH connection, let
the GUI check and decode that report by command ID.

```powershell
$listing = & $ctl --pid 12345 list-commands --pane 42 | ConvertFrom-Json
if (!$listing.ok) { throw $listing.error }
$entry = $listing.result.commands[0]
if (!$entry) { throw 'No retained commands' }
& $ctl --pid 12345 open-ssh-shell --pane 42 --connection-generation $listing.result.connection_generation --command-directory $entry.id
```

Both commands also include `started_unix_ms`, `finished_unix_ms`, and
`duration_ms`. The timestamps use the Windows client's clock. Duration uses
monotonic time between the observed shell markers, through the next prompt
when it closes a capture without an explicit finish marker. Start time and
duration are JSON `null` when there is no command start marker.

Use `--status failed` for nonzero exit codes, `--status succeeded` for zero, or
`--status unknown` when the shell omitted the exit code. The default is `all`.
Filtered listings keep the original IDs, generation, latest ID, and newest-first order.

Use `find-command-output` to search the retained output of completed commands,
including captures whose original text has since left scrollback. To find the
first ten lines containing an error or timeout from failed commands, run

```powershell
$report = & $ctl --pid 12345 find-command-output --pane 42 --status failed --regex --limit 10 'error|timed out' | ConvertFrom-Json
if (!$report.ok) { throw $report.error }
$report.result.matches | Format-Table id, exit_code, line, text
```

The default search is case-insensitive literal text. Add `--match-case` for
case sensitivity or `--regex` for a regular expression. A pattern can contain
up to 4,096 UTF-8 bytes. Place `--` before a pattern that begins with dashes.
Matching runs separately on each logical output line. A line appears once
even if several words match. The reply orders commands newest first and
lines within each command from the start, with one-based line numbers.
Blank lines count. Command names and directories are excluded from the search.

The reply includes `pane`, `connection_generation`, `latest_id`, the counts
`searched_commands`, `matched_commands` and `total` matching lines, plus
`unavailable_ids` for commands whose output could not be captured. The same
`--status` filters apply. Pass `--connection-generation N` to reject a changed
login. Add `--id ID` with that generation to search just one retained command.

`--limit` accepts 1–64 matching lines and defaults to 32. Each page contains
up to 256 KiB of line text. If one line alone exceeds that limit, use
`get-command --output-file` for the indicated ID. To continue, pass
`next_offset` as `--offset` until it is null. Each page reads a fresh snapshot.
Keep the same generation and restart at offset zero if `latest_id` changes.

Add `--context N` (0–50 lines on each side) for a `context` array in
the same reply. Each row carries its command `id`, one-based `line`, full
`text` and a `selected` flag. Only matches on this page are selected.
The result joins overlapping ranges, keeps blank lines and stops at each
command boundary. Paging still counts matching lines. The 256 KiB text
budget covers both arrays. Reduce the page size or context on a size error.

```powershell
$report = & $ctl --pid 12345 find-command-output --pane 42 --context 2 'timed out' | ConvertFrom-Json
if (!$report.ok) { throw $report.error }
$report.result.context | Format-Table id, line, selected, text
```

To get the latest command’s output, pass its ID and the generation from the same
listing. A generation of zero is valid.

```powershell
$historyReply = & $ctl --pid 12345 list-commands --pane $pane | ConvertFrom-Json
if (!$historyReply.ok) { throw $historyReply.error }
$history = $historyReply.result
if ($history.commands.Count -gt 0) {
    $id = $history.commands[0].id
    $reply = & $ctl --pid 12345 get-command --pane $pane --id $id --connection-generation $history.connection_generation | ConvertFrom-Json
    if (!$reply.ok) { throw $reply.error }
    if ($null -ne $reply.result.output_error) { throw $reply.result.output_error }
    $reply.result.output
}
```

### Compare retained command output

`compare-command-output` compares completed captures without running a command.
Choose the pane, ID and connection generation from one `list-commands` reply.
Generation zero is valid. Pick one reference from the following options.

| Reference | Selection |
| --- | --- |
| `--previous` | Previous run of the exact same command in the same reported directory on this connection |
| `--previous-success` | Most recent earlier run matching those conditions with exit code zero |
| `--against-id ID` | Specific retained capture on the same pane and connection |
| `--against-id ID --against-pane P --against-connection-generation N` | Specific retained capture from a separate listing, including a different host |
| `--against-comparison PATH --side before\|after` | Reference or current capture in an existing command comparison, even after its pane closes |
| `--against-file PATH --expect-exit-code N` | Local UTF-8 reference and the expected numeric shell exit code |
| `--against-file PATH --output-only` | Local UTF-8 reference, comparing the text alone |

For automatic selection, two missing directory reports match each other.
The full command must be present, including its original case and whitespace.
Both captures must have retained output. An empty capture is valid.

```powershell
$history = & $ctl --pid 12345 list-commands --pane 42 | ConvertFrom-Json
if (!$history.ok) { throw $history.error }
$latest = $history.result.commands[0]
if (!$latest) { throw 'No retained commands' }
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --previous-success --require-match
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --against-comparison .\known-good.w11diff --side after --require-match --save-comparison .\today.w11diff
& $ctl --pid 12345 compare-command-output --pane 42 --id $latest.id --connection-generation $history.result.connection_generation --against-file .\expected.txt --expect-exit-code 0 --ignore-line-endings --require-match
```

The JSON reply identifies live captures by pane, generation and command ID,
with exit status, timing, line count and byte count. For a saved reference,
`before` reports `kind: "comparison"`, the selected `side`, its recorded exit
code and counts. It omits the source path and labels. Both forms exclude command lines
and output text. `first_difference` is null or the first differing line number
and reason. Use `--ignore-line-endings` to ignore line ending differences.
Add `--ignore-timestamps` (pipe field `ignore_timestamps`) to compare messages
without leading zone-qualified timestamps, as in `compare-text-files`.
`exact_output_matches` checks the original bytes. Both options leave exit
status checks and the saved output unchanged.
`matches` normally requires both `output_matches` and `exit_codes_match`. Two missing
exit codes compare equal and provide no evidence of success.

Use `--output-only` to ignore exit codes. The reply still reports any
known status difference and sets `exit_codes_compared` to false. Older
command archives and plain pane comparisons have no structured exit codes.
They require `--output-only`, report a null `exit_codes_match` and produce
a text-only archive if saved again. File comparisons cannot supply command
references. For pipe requests, use an absolute path and `"output_only":true`
when appropriate.

A local text reference must be a regular UTF-8 file of up to 256 KiB
without NUL bytes. Empty files are allowed. Supply exactly one of
`--expect-exit-code N` or `--output-only`. The reply identifies the
reference with `before.kind` set to `file`, its byte and line counts and
the expected exit code, or null for text alone. It omits the input path.
An unknown shell status never matches a numeric expectation. If you save
the comparison, it keeps the original file text and any explicit exit
expectation for offline checks.

With `--require-match`, a completed comparison exits 0 for a match or 2 for a
difference. Without the flag, both results exit 0. An unavailable capture,
changed generation or other error exits 1.

Add `--save-comparison PATH` to keep both full outputs as a reopenable
`.w11diff` file, including when `--require-match` reports a difference.
The CLI requires a new path. The pipe accepts an absolute `save_comparison`
path and returns `saved_comparison` after the file is published. Each side
can contain up to 256 KiB. Larger captures still support direct comparison
without an archive. Use `get-command --output-file` to save them separately.

The file contains the original output text, which can be sensitive. Labels
identify the pane, connection generation, capture ID and reported exit code.
The file omits separate command, directory and host fields. Open it with
`w11term --open-file-comparison run.w11diff` or recheck it offline
with `w11term-cli check-file-comparison run.w11diff --require-match`.
The offline check uses the saved `command_exit_codes` pair, never the labels.
It reports `output_matches`, `exit_codes_match` and each side's `exit_code`.
Two unknown statuses match each other. An unknown status differs from any
known status. A status-only difference leaves `first_difference` null.
`exit_codes_compared` is false with `--output-only` or when the pair is
absent. In the latter case `exit_codes_match` is null.

```json
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"previous-success"}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"capture","pane":7,"connection_generation":3,"id":5}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"comparison","path":"C:\\checks\\known-good.w11diff","side":"after"}}
{"verb":"compare-command-output","pane":42,"connection_generation":2,"id":11,"against":{"kind":"file","path":"C:\\checks\\expected.txt","expected_exit_code":0}}
```

### Wait for a completed command

To wait for a new completion, read the cursor before triggering the command.
`wait-command` returns the first completed capture after that cursor in the
same generation, with the same fields as `get-command`. A command that has
already finished since the cursor was read is returned immediately. The shell
exit code is in `result.exit_code`, and a successfully retrieved capture
returns CLI exit code zero even when the shell command failed.

```powershell
$cursor = & $ctl --pid 12345 list-commands --pane $pane | ConvertFrom-Json
if (!$cursor.ok) { throw $cursor.error }
# Trigger the shell command here.
$completion = & $ctl --pid 12345 wait-command --pane $pane --after-id $cursor.result.latest_id --connection-generation $cursor.result.connection_generation --timeout 60 | ConvertFrom-Json
if (!$completion.ok) { throw $completion.error }
$completion.result.exit_code
```

Add `--command TEXT` to wait for the first capture with that exact recorded
command line. Matching is case-sensitive and preserves spacing and line
breaks. Captures whose shell integration supplied no command line are skipped.
The cursor still advances past inspected captures, and a gap in uninspected
history remains an error.

To wait for a specific command, use the `start_token` from `inspect` or the
pane's `command-started` event.

```powershell
& $ctl --pid 12345 wait-command --pane $pane --start-token $token --timeout 60
```

This form returns the exact capture when the parser receives its completion
marker. If it already completed, the reply comes from retained history and
is available even after the shell exits. The result includes `start_token`
along with the usual command fields. Replacement, reset, disconnection before
completion, and expired history produce errors. Use `--start-token` on its own
as the command selector. It is exclusive with `--after-id`,
`--connection-generation`, and `--command`.

Use `--require-success` to make the CLI exit 0 for shell exit code zero,
2 for a nonzero or unknown shell exit status, and 1 if the wait or file save
fails. The JSON reply and any requested output file are available for exit 2.
This flag affects the CLI process and is independent of the pipe request.

Both forms default to 30 seconds and accept 1 to 3600 seconds. The cursor-based
wait fails if the pane closes, its SSH connection ends, or the next capture has already fallen
out of the retained history. After a gap or reconnect, take a new cursor with
`list-commands`. Use a pane dedicated to the script if it needs to attribute
the next completion to a particular input.

Add `--output-file PATH` to either `get-command` or `wait-command` to save
the captured text as UTF-8 without a BOM. The file preserves the capture's
line endings and trailing whitespace. The CLI resolves relative paths from
its current directory. The destination directory must already exist.

The reply still includes the command metadata and exit code. It sets
`output` to `null` and returns `output_file` with the absolute `path` and
`bytes` saved. An empty capture produces a zero-byte file. A failed or
unavailable capture leaves the destination untouched. Pass `--overwrite`
to replace an existing file with the complete new capture.

Direct pipe clients use these JSON requests.

```json
{"verb":"list-commands","pane":2}
{"verb":"list-commands","pane":2,"status":"failed"}
{"verb":"find-command-output","pane":2,"status":"failed","pattern":"timeout","limit":10,"context":2}
{"verb":"get-command","pane":2,"id":5,"connection_generation":1}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"timeout_seconds":60}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"command":"make test"}
{"verb":"wait-command","pane":2,"after_id":5,"connection_generation":1,"output_file":{"path":"C:\\Logs\\capture.txt"}}
{"verb":"wait-command-capture","pane":2,"start_token":27,"timeout_seconds":60}
```

For either command, direct pipe clients send an absolute `output_file.path`
and may set `output_file.overwrite` to `true`.

`get-command` returns `pane`, `connection_generation`, `id`, `command`,
`exit_code`, `output`, and `output_error`. Output preserves Unicode text,
joins soft wraps, and uses CRLF between hard lines. A successful capture sets
`output_error` to `null`. A silent command can have an empty output string and
`output_available: true` in the listing. If capture failed, the command still
has a record with `output: null` and an explanation in `output_error`.

Each pane retains up to 64 completed commands within a 4 MiB text budget.
Capture limits are 4,096 UTF-8 bytes per command line and 1 MiB per command’s
output. Keep the pane ID, command ID and connection generation together. A lookup
fails if its record has been evicted or its connection generation has changed.
After a reconnect, list again to see the new session’s history.

<a id="retained-ssh-group-runs"></a>

## SSH group rosters and runs

`list-ssh-groups` lists live SSH group tabs across the selected process. The
reply includes `pid` and a `windows` array with `window_id` and `groups` for
each window. A group has `tab_id`, `label`, and `runs` in submission order,
oldest first. A tab retains the eight newest runs. A group can have an empty
run list.

`list-saved-ssh-groups --window ID` reads the selected window's current
profile catalog from disk and returns `window_id` and `groups`, ordered by
saved name. Each group contains its exact `name`, the `members` in saved
order, and the effective saved roster `defaults`. A member has `profile`
and `available`. A group has `launchable: true` when its saved definition
passes launch validation. Otherwise, `launch_error` explains the first
problem. Discovery leaves the window and saved catalog in place.

`open-ssh-group --window ID --name NAME` opens a fresh copy of a saved SSH
group in an existing window from that list. Pass the exact saved name as one
argument. The new SSH tabs follow the saved member order. The group applies
its saved defaults, including the parallel login limit, and starts with all
of its members checked. The current tab and window focus
stay in place. An unknown group or a group with an unavailable profile is
rejected before any tabs or sessions are created.

The reply contains `window_id`, the new group's `tab_id`, its saved `name`,
and a `members` array in saved order. Each member has `profile`, `pane_id`,
and `tab_id`. A successful reply acknowledges the launch while connections
may still be queued or in progress. Pass the group ID to
`wait-ssh-group-ready` to wait for fresh prompts. If the launch is
unacknowledged, check `list-ssh-groups` before retrying.

`get-ssh-group-roster --window ID --tab ID` returns the current roster for
those IDs. The reply includes `window_id`, `tab_id`, and a `roster` object
with `schema_version: 1`, `label`, `scope` (`group` or `window`), `sort`,
`filter`, and `hosts` in roster sort order. The filter reports its `query`,
`wildcards`, `state`, and any pattern `error`. Each in-scope host has
`pane_id`, `name`, `profile`, `address`, `state`, `connected`, `checked`,
and `shown`. A checked host hidden by the current filter stays in the reply
with `shown: false`. Ready hosts include `prompt_verification` as
`shell_markers` or `pattern`. Reconnecting hosts can carry `reconnect_attempt`.
Host states are `ready`, `waiting`, `unverified`, `queued`, `connecting`,
`reconnecting`, `disconnected`, `failed`, `stopped`, `host_key`,
`authentication`, `read_only`, and `alternate`. The state filter also
supports `all`.

The `counts` object includes `hosts`, `shown`, `checked`, `checked_shown`,
and `ready_checked_shown`. `selection_ready` reports whether the shown
checked hosts meet the group's `require_all_ready` prompt rule. The Send
button also depends on the current draft and review.
The query leaves the group's selection and window focus in place.

`wait-ssh-group-ready --window ID --tab ID [--pane ID ...] [--timeout SECONDS]`
returns the roster once shell markers or a configured prompt pattern report a
fresh prompt for every selected recipient. After a shell marker reports a
command start, its pane waits for a matching explicit end and a fresh prompt,
including after a display reset.
With repeated `--pane` flags, it waits for those distinct panes in the
group's roster scope even if the UI hides or unchecks them. A pane outside
the scope, including one that leaves during the wait, returns an error.
The explicit reply adds `ready_pane_ids` in request order. The roster's
selection fields still describe its current UI state.

Omit `--pane` to wait for the initially checked, shown hosts. An empty or
changed checked-and-shown set returns an error in this mode. Both modes
require every requested prompt, including when the group allows partial
sends. A closed tab or timeout returns an error. The wait defaults to
30 seconds, accepts 1 through 3600, and works in the background.

Each run summary has `run_id`, `label`, `kind` (`command` or `environment`),
`recipient_count`, `settled_count`, and `outcomes` counts for `waiting`,
`running`, `succeeded`, `attention`, and `skipped`. Both commands can read a
background tab or window without changing selection or keyboard focus.

`submit-ssh-group-command --window ID --tab ID --pane ID [--pane ID ...] [--dry-run] [--canary PANE] [--parallel N] [--interval-ms MS] [--queue-expiry-ms MS] [--on-failure stop|continue] [--expect-output TEXT [--regex] [--match-case]] [--record-output PATH [--record-max-bytes BYTES]] [--] COMMAND`
sends one shell line of up to 4,096 UTF-8 bytes to explicitly named panes.
Pass the command as one quoted argument to preserve spaces. Use `--` before
a command beginning with two hyphens. The panes must be distinct, belong
to the group's current roster scope, and each have a fresh prompt.
The host filter and checkboxes in the group UI have no bearing on this
explicit recipient list. If a recipient fails validation, the entire request
is rejected before dispatch. If a prompt changes after validation, the
affected pane's run result records that delivery was withheld.

The group applies its configured queue policy. Use `--canary PANE` to
select the canary for this run. The pane must be one of the named
recipients, and there must be at least one other ready recipient. If
`--canary` is omitted, the group uses its configured canary, if any, with
the same recipient requirements. Approve the canary after a verified
successful exit to release the remaining hosts. The
response returns `window_id`, `tab_id`, and a new `run_id` as soon as the
run is accepted. Use the run ID below to confirm delivery, check shell exit
status, or follow output. A background submission preserves the window focus,
group draft, and roster selection. If the submission is unacknowledged, check
the retained runs before retrying.

Use `--parallel N` to set the maximum number of in-flight recipients for
this submission. `N` must be a positive integer. In-flight commands hold
their slots until execution settles. Other queue settings follow the
group defaults and any explicit options in the same submission. Later
runs keep their configured parallel limit.

Use `--interval-ms MS` to set the minimum time between dispatches for
this submission. The first eligible dispatch has no initial delay.
`0` disables pacing for the run. Omit the option to use the group's
configured interval.

Use `--queue-expiry-ms MS` to expire unsent recipients after that many
milliseconds from dispatch setup. The deadline continues while the queue
is paused or waiting for canary approval. Already dispatched commands
continue normally. Use `0` for no expiry or omit the option to use the
group's configured deadline.

Use `--on-failure stop` to withhold unsent commands after an unsuccessful
host. If the run has no parallel limit or pacing interval, it dispatches
one host at a time. `--on-failure continue` allows the queue to proceed
after an ordinary recipient fails. A canary still requires a verified
successful exit and approval under either policy. Omitting the option
keeps the group's policy.

Use `--dry-run` to validate the same request and return `window_id`,
`tab_id`, and a `plan` containing the command, effective dispatch policy,
and recipients in planned dispatch order. When a canary is configured
for the run, it is first, followed by the other panes in argument order.
`plan.command` preserves the original text. When it contains invisible
characters or backslashes, `plan.command_preview` shows their escapes for
human review.
A preview creates no run, recording, or output alert and sends no bytes.
The real submission revalidates the live roster and prompt state and
opens any requested recording file.

Use `--expect-output TEXT` to check captured lines from each named pane.
The check is armed before dispatch and defaults to case-insensitive literal
matching. `--regex` and `--match-case` change how the pattern is matched.
The pattern must be nonempty and at most 4,096 UTF-8 bytes. An invalid
pattern rejects the request before any command is sent. The settled run
reports each pane as matched, missing, or unverified. Missing or unverified
output also appears in the Attention inbox.

Use `--record-output PATH` to create a UTF-8 transcript with host labels,
output, and final outcomes. The CLI resolves relative paths from its working
directory. Raw requests require an absolute path. The destination must be a
new file in an existing directory. If preparation fails, no command is sent.
If the request expires or a recipient changes after the file is prepared,
the file may contain only `[No command was sent]`.

Use `--record-max-bytes BYTES` with `--record-output` to set the maximum file
size, including the footer. The raw request field is `record_max_bytes` and
requires `record_output`. The inclusive range is 4,096 to 268,435,456 bytes.
All SSH group recording modes default to 268,435,456 bytes (256 MiB).

Run replies include an optional `recording` object for CLI-started recordings.
It has `path`, `state` (`opening`, `recording`, `saved`, or `failed`), and
`error`, which is null unless the writer failed. The recorder starts before
dispatch. At the size limit it stops writing output and flushes a notice, then
waits for the run to settle or for the user to stop recording in the GUI. The
file reserves room for the outcome footer. A saved recording that reached its
limit includes `limit_reached: true`. An explicit stop, closing the group, or
retiring the run ends the recording early and marks the footer. Manual GUI
recordings also finish at settlement after reaching the limit. SSH commands
and the live output view continue after the recording reaches the limit.

`get-ssh-group-run --window ID --tab ID --run ID` takes the three IDs from
the listing. An evicted run or closed tab or window returns a lookup error.
The reply includes `window_id`, `tab_id`, and a `run` object with
`schema_version: 1`, `summary`, `command`, `dispatch_policy`,
`queue_activity`, and `recipients` in the original dispatch order. Recipient
rows carry the same pane identity, delivery, execution, and interrupt
statuses as saved group reports. Environment assignments appear in their
recipient rows.

`get-ssh-group-retry-plan --window ID --tab ID --run ID` returns the
original shell command and recipients whose delivery was rejected before
sending. Each row includes its original rejection reason, current
readiness, and any blocker. `plan.ready_pane_ids` lists the currently
eligible recipients in submission order. The plan excludes sent,
unconfirmed, and deliberately skipped commands. It leaves the group
draft and terminal sessions alone. Pass the reviewed command and panes
to `submit-ssh-group-command`, which rechecks current prompt readiness
and applies the effective queue policy.

`retry-ssh-group-run --window ID --tab ID --run ID --pane ID [--pane ID ...]`
submits the retained run's original command to explicitly chosen unsent
recipients. It rejects the entire request if any pane is ineligible. Each
pane must still be in the group, on the original SSH destination, and at
a fresh prompt. A source run with an unapproved canary is ineligible.
The new run uses the current group queue policy and returns
`source_run_id` and `run_id`.

Each source pane can be retried once with this command. Its plan row
reports `retry_run_id` after acceptance. Check that field if a retry was
unacknowledged. If the new run also withholds a host, inspect the new run's
retry plan.

`interrupt-ssh-group-command --window ID --tab ID --run ID --pane ID`
requests Ctrl+C for one verified running command on a named recipient.
The target must still be running the command from that retained run on
the same direct SSH connection. The terminal rechecks the connection,
command identity, and input mode immediately before the write. The
action works in background tabs and uses the explicit pane ID regardless
of the roster selection. It returns a run snapshot. Check the recipient's
`interrupt.state` for `pending`, `sent`, `rejected`, or `unconfirmed`.
A `sent` receipt confirms delivery to the SSH channel. The command's
final outcome is recorded separately under `execution`.

When a per-recipient expected-output check resolves, `run.output_expectation`
contains its `query`, `regex`, and `match_case` settings. Each checked
recipient has its own `output_expectation` field with the value `matched`,
`missing`, or `unverified`. Missing means capture completed with adequate
coverage and no match. Unverified means delivery or capture could not establish
whether the text appeared. Saved JSON reports use the same fields, with the
check settings at the document root. An unresolved check has no result fields.

The detail reply carries metadata. To read a completed recipient's retained
output, use `get-command` with its `pane_id` and the
`execution.command_id` and `execution.connection_generation` in the reply.
The usual pane history retention rules apply.

`ssh-group-queue --window ID --tab ID --run ID pause|resume|stop`
controls unsent commands in a retained run. Pause holds further dispatch.
Resume allows dispatch under the run's existing limits and prompt checks.
Stop marks the remaining queued commands cancelled before sending.
Commands already dispatched to an SSH pane continue through delivery
and execution. Pause and resume require an
ungated queue. Stop is available while a canary is pending. Actions on
an expired queue or a run with no unsent commands return an error.

`ssh-group-queue --window ID --tab ID --run ID approve-canary --pane ID`
releases the run's canary gate after that pane reports a verified exit
code of zero. Read `queue.canary_pane_id` from the same run before
approving. Approval requires the exact canary pane and a queue in
`canary_approval`. Remaining recipients still pass the existing prompt
checks, dispatch limits, and queue deadline.

`ssh-group-queue --window ID --tab ID --run ID skip --pane ID` withholds
one unsent recipient and reports its delivery state as `skipped`.
The rest of the queue keeps its current dispatch policy. The pane must
belong to the run and still be queued. An active canary cannot be skipped.

The action returns the same detail reply as `get-ssh-group-run`. When a
run uses a queue, the reply has a `queue` object with `unsent` and `state`.
The state is `dispatching`, `paused`, `canary_running`, `canary_approval`, or
`drained`. Both canary states include `canary_pane_id`. Drained means there
are no unsent recipients. Check
`queue_activity` and the recipient states for dispatch and cancellation
outcomes. Queue actions work in a background tab or window.

`save-ssh-group-report --window ID --tab ID --run ID [--format json|text] [--overwrite] [--] PATH`
saves the same full-run report available from the group results view. JSON
is the default. Both formats include all recipients, their current status,
and available captured output. Use `wait-ssh-group-run` before exporting
if you need final outcomes. An unknown or evicted run returns an error
before any file is created.

The CLI resolves relative paths from its working directory. Raw requests
require an absolute path. A completed report is published in one operation
and requires `--overwrite` to replace an existing file. The reply returns
`window_id`, `tab_id`, `run_id`, `path`, and `format`. The export works while
the group is in the background.

`wait-ssh-group-run --window ID --tab ID --run ID [--timeout SECONDS] [--require-success]`
returns the same detail reply once all recipients settle, including the result
of any active per-recipient expected-output check. For CLI-started recordings,
it also waits for the file writer's final status. It handles running, paused,
and canary-gated queues in the background. The timeout defaults to
30 seconds and accepts 1 through 3600. A settled run returns immediately.
Timeout, a closed window or tab, or an evicted run returns an error. A timeout
leaves the original run in progress.

With `--require-success`, the CLI exits **0** when every recipient reports a
verified exit code of zero and every configured output check matches. It
exits **2** when the run settles with any other recipient outcome, including
a skipped host or missing exit status. In either case the JSON reply still
has `ok: true` and the full run. Request errors and timeouts exit **1**.
Without the flag, any successfully retrieved run exits **0**.

`wait-ssh-group-approval --window ID --tab ID --run ID [--timeout SECONDS]`
returns the run snapshot when the canary reports a verified zero exit and
unsent hosts are waiting for approval. Use `run.queue.canary_pane_id` with
`ssh-group-queue ... approve-canary --pane ID` after reviewing the result.
The wait leaves the gate in place and works from the background. A failed
canary, drained or expired queue, previously approved run, or retired
run returns an error. The timeout defaults to 30 seconds and accepts 1
through 3600.

`wait-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--regex] [--match-case] [--timeout SECONDS] [--] TEXT`
returns the first matching line from the selected run. It searches the retained
combined feed in arrival order, then listens for new output. With `--pane ID`,
it searches that recipient's retained feed and subsequent lines from that
pane. It uses case-insensitive literal matching by default. Patterns are
limited to 4,096 UTF-8 bytes. The timeout defaults to 30 seconds and accepts
1 through 3600. Use `--` before a pattern beginning with two hyphens.

The result includes `window_id`, `tab_id`, `run_id`, and a `line` with
`line_id`, `pane_id`, `label`, `address`, `text`, `elapsed_ms`, and
`shortened`. The line ID identifies its arrival order within the run.
Elapsed time uses the local run clock. Matching uses the available marked
output, including any truncation recorded in `shortened`. The view can
be paused or in a background tab. A timeout, settled run without a match,
retired run, or overrun of the incoming buffer returns a distinct error.

Pass the reply's `line_id` as `--after-line ID` to continue after that line
in the same run. Use 0 to start before the first line. The cursor uses the
run's line IDs, including when the wait is scoped to one pane. A cursor
beyond the latest line returns an error. If any newer lines from the
selected feed have already left retention, the wait reports the last
missing line ID as a history gap. Omit the cursor to search the available
retained feed from its oldest line.

`get-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--limit LINES]`
returns a snapshot of retained lines in arrival order. The pane selector and
cursor use the same run scope as the wait command. The limit defaults to 128
and accepts 1 through 128. A page can be empty.

The result contains the window, tab, and run IDs, `pane_id` (null for the
combined feed), and a `lines` array with the same line fields as the wait
command. It also includes these fields.

- `settled` indicates that the run has finished tracking all recipients.
- `latest_line` is the newest line ID captured in the run, or 0 before any output.
- `evicted_through` is the last line ID lost from the selected feed, or 0.
- `gap` is true when lines after the supplied cursor have been evicted. With no cursor, it reports whether the beginning of the selected feed was lost. The page still contains the available lines.
- `has_more` means the snapshot has more retained lines after this page.
- `next_after_line` is the last returned line ID when more retained lines are available. Once the page drains the feed, it advances to `latest_line`, including when the selected pane was quiet.

Pass `next_after_line` to the same read command until `has_more` is false.
You can then use that cursor in a wait command for the next marker.

`follow-ssh-group-output --window ID --tab ID --run ID [--pane ID] [--after-line ID] [--timeout SECONDS]`
emits retained and live output from one run over a single pipe connection.
Each line of stdout is a standard JSON reply with the window, tab, and run
IDs. A successful stream can include these records.

- `kind: "line"` includes the same `line` object as the wait command.
- `kind: "gap"` precedes available lines if the beginning of the selected feed was evicted and no cursor was supplied. It includes `pane_id` and `evicted_through`.
- `kind: "settled"` is the last success record. It includes `pane_id` and `next_after_line`, the newest captured run line considered by the stream.

Supplying a cursor requires complete retained output after that cursor.
A missing interval, retired run, stream overrun, or timeout ends the stream
with an error reply and exit code 1. A dropped control connection before
settlement also returns an error and exit code 1. If the program consuming
stdout closes it early, the CLI ends that subscription successfully. The
timeout defaults to 30 seconds and accepts 1 through 3600. Read the run
result for recipient exit statuses after receiving the settled record.

```powershell
w11term-cli --pid 12345 list-ssh-groups
w11term-cli --pid 12345 list-saved-ssh-groups --window 1
w11term-cli --pid 12345 open-ssh-group --window 1 --name "Fleet Ops"
w11term-cli --pid 12345 get-ssh-group-roster --window 1 --tab 9
w11term-cli --pid 12345 wait-ssh-group-ready --window 1 --tab 9 --timeout 60
w11term-cli --pid 12345 wait-ssh-group-ready --window 1 --tab 9 --pane 17 --pane 19 --timeout 60
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 -- "uname -a"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --canary 19 -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --canary 19 --dry-run -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --parallel 1 -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --interval-ms 1200 -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --queue-expiry-ms 1800 -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --on-failure stop -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --expect-output '^READY$' --regex --match-case -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --pane 19 --record-output "service check.txt" -- "check-service"
w11term-cli --pid 12345 submit-ssh-group-command --window 1 --tab 9 --pane 17 --record-output "bounded service check.txt" --record-max-bytes 1048576 -- "check-service"
w11term-cli --pid 12345 get-ssh-group-run --window 1 --tab 9 --run 3
w11term-cli --pid 12345 ssh-group-queue --window 1 --tab 9 --run 3 pause
w11term-cli --pid 12345 ssh-group-queue --window 1 --tab 9 --run 3 approve-canary --pane 17
w11term-cli --pid 12345 ssh-group-queue --window 1 --tab 9 --run 3 skip --pane 19
w11term-cli --pid 12345 interrupt-ssh-group-command --window 1 --tab 9 --run 3 --pane 17
w11term-cli --pid 12345 get-ssh-group-retry-plan --window 1 --tab 9 --run 3
w11term-cli --pid 12345 retry-ssh-group-run --window 1 --tab 9 --run 3 --pane 19
w11term-cli --pid 12345 save-ssh-group-report --window 1 --tab 9 --run 3 "group report.json"
w11term-cli --pid 12345 wait-ssh-group-run --window 1 --tab 9 --run 3 --timeout 60
w11term-cli --pid 12345 wait-ssh-group-run --window 1 --tab 9 --run 3 --require-success
w11term-cli --pid 12345 wait-ssh-group-approval --window 1 --tab 9 --run 3 --timeout 60
w11term-cli --pid 12345 wait-ssh-group-output --window 1 --tab 9 --run 3 --pane 17 --regex '^ready for traffic$'
w11term-cli --pid 12345 wait-ssh-group-output --window 1 --tab 9 --run 3 --pane 17 --after-line 42 --regex '^ready for traffic$'
w11term-cli --pid 12345 get-ssh-group-output --window 1 --tab 9 --run 3 --pane 17 --after-line 42 --limit 20
w11term-cli --pid 12345 follow-ssh-group-output --window 1 --tab 9 --run 3 --after-line 42 --timeout 120
```

Direct pipe clients use these JSON requests.

```json
{"verb":"list-ssh-groups"}
{"verb":"list-saved-ssh-groups","window_id":1}
{"verb":"open-ssh-group","window_id":1,"name":"Fleet Ops"}
{"verb":"get-ssh-group-roster","window_id":1,"tab_id":9}
{"verb":"wait-ssh-group-ready","window_id":1,"tab_id":9,"timeout_seconds":60}
{"verb":"wait-ssh-group-ready","window_id":1,"tab_id":9,"pane_ids":[17,19],"timeout_seconds":60}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"command":"uname -a"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"canary_pane_id":19,"command":"check-service"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"canary_pane_id":19,"command":"check-service","dry_run":true}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"parallel_limit":1,"command":"check-service"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"interval_ms":1200,"command":"check-service"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"queue_expiry_ms":1800,"command":"check-service"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"stop_on_failure":true,"command":"check-service"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"command":"check-service","expect_output":{"query":"^READY$","regex":true,"match_case":true}}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"command":"check-service","record_output":"C:\\Reports\\service check.txt"}
{"verb":"submit-ssh-group-command","window_id":1,"tab_id":9,"pane_ids":[17,19],"command":"check-service","record_output":"C:\\Reports\\bounded service check.txt","record_max_bytes":1048576}
{"verb":"get-ssh-group-run","window_id":1,"tab_id":9,"run_id":3}
{"verb":"ssh-group-queue","window_id":1,"tab_id":9,"run_id":3,"action":"pause"}
{"verb":"ssh-group-queue","window_id":1,"tab_id":9,"run_id":3,"action":{"approve_canary":{"pane_id":17}}}
{"verb":"ssh-group-queue","window_id":1,"tab_id":9,"run_id":3,"action":{"skip":{"pane_id":19}}}
{"verb":"interrupt-ssh-group-command","window_id":1,"tab_id":9,"run_id":3,"pane_id":17}
{"verb":"get-ssh-group-retry-plan","window_id":1,"tab_id":9,"run_id":3}
{"verb":"retry-ssh-group-run","window_id":1,"tab_id":9,"run_id":3,"pane_ids":[19]}
{"verb":"save-ssh-group-report","window_id":1,"tab_id":9,"run_id":3,"path":"C:\\Reports\\group report.json","format":"json","overwrite":false}
{"verb":"wait-ssh-group-run","window_id":1,"tab_id":9,"run_id":3,"timeout_seconds":60}
{"verb":"wait-ssh-group-approval","window_id":1,"tab_id":9,"run_id":3,"timeout_seconds":60}
{"verb":"wait-ssh-group-output","window_id":1,"tab_id":9,"run_id":3,"pane":17,"pattern":"^ready for traffic$","regex":true}
{"verb":"wait-ssh-group-output","window_id":1,"tab_id":9,"run_id":3,"pane":17,"after_line":42,"pattern":"^ready for traffic$","regex":true}
{"verb":"get-ssh-group-output","window_id":1,"tab_id":9,"run_id":3,"pane":17,"after_line":42,"limit":20}
{"verb":"follow-ssh-group-output","window_id":1,"tab_id":9,"run_id":3,"after_line":42,"timeout_seconds":120}
```

## Waiting, geometry, tabs, and events

`find-text` searches each selected pane’s retained scrollback and visible screen once. Use `--pane ID` for one pane or `--all-panes` for every pane in the process, across all its windows. The default is a case-insensitive Unicode literal. Use `--regex` for Rust regex syntax and `--match-case` to select case-sensitive matching. Both modes join soft wraps and stop at hard line breaks. Patterns can be up to 4,096 UTF-8 bytes. Use `--` before a pattern beginning with two hyphens. An alternate-screen pane searches its current screen.

Add `--whole-word` (JSON `"whole_word": true`) to exclude matches next to a Unicode word character. For example, `error` matches `error: denied` and skips `errors` and `error_count`. This works with literal text, regular expressions and `--match-case`. Counts and occurrence numbers include only the matches that pass the filter.

The JSON `panes` array is sorted by pane ID. Each row includes `pane`, `tab_id`, `window_id`, `count`, `truncated`, and `first`. A match includes a plain-text `excerpt`, a stable buffer `row` and a zero-based cell `column`. An empty result has a count of zero and `first: null`. A count of 10,000 with `truncated: true` means there are additional matches. The coordinates describe the buffer at search time and can go stale after output, resize or reconnection.

Use `--occurrence N` (JSON `occurrence`, 1 through 10,000) to request a specific match in each pane. By default, matches are numbered from the oldest retained text toward the bottom of the screen. The same scan returns `first`, `count` and an additional `occurrence` object with `number`, `row`, `column`, `excerpt` and `match`. The `match` field preserves the original spelling and omits the surrounding context. It is null if the match itself exceeds the 16 KiB preview limit. If a pane has fewer than N matches, `occurrence` is null. Without the option the original response shape is unchanged.

Use `--newest-first` (JSON `newest_first: true`) to count backwards from the bottom of each pane. The last match on the last matching line is number 1. This applies to `first`, `--occurrence` and pages, even when the oldest 10,000 hits would otherwise hide newer ones. The pane order stays the same. Each result row includes `newest_first: true` in this mode. On a growing log, new hits can shift the offset between requests.

For a list of matches from one pane, use `--limit N` (1 through 64) and optionally `--offset M` (0 through 9,999, default 0). The corresponding JSON fields are `limit` and `offset`. The offset skips that many matches. Each entry in `matches` has the same fields as `occurrence` and keeps its one-based number in the full search. The original `first` and `count` still describe the whole search.

Use `next_offset` for the next request. It is null at the end of the retained results, including at the 10,000-match cap. Check `truncated` and, for regexes, `incomplete` to see whether any results were omitted. A page and its count come from one scan. New output, resizing or lost history can change numbering between requests. Paging requires `--pane` and cannot be combined with `--occurrence`.

For one pane, add `--context N` (JSON `context`, 0 through 50) to include up to N complete logical lines before and after the first hit, the requested occurrence, or each hit on the requested page. Zero returns only the matching lines. The worker reads this text from the same buffer as the search. Without this option, replies omit `context`.

The pane’s `context` array follows screen order even with `--newest-first`. Overlapping ranges share lines. Each item contains the stable physical `row` and `last_row` (inclusive), plain `text` with soft wraps joined and concealed text masked, and `occurrences` listing the requested one-based hits that start on this line. A neighboring line can have an empty list. A missing occurrence or empty page returns an empty array. Context text is limited to 256 KiB across the request. If it or the encoded 2 MiB reply limit is exceeded, reduce `--context` or `--limit`.

Successful regex rows also include `incomplete`. It is true when the scan skipped a logical line larger than 64 KiB. An invalid pattern fails the entire request before any panes are searched.

All-pane results retain a row with an `error` for a closed, timed-out or mid-synchronized-frame pane. Other panes still return their results. A failure for an explicitly selected pane returns a CLI error. Searching preserves focus, scroll positions and any open Find queries.

```powershell
& $ctl --pid 12345 wait-for-text --pane $pane --regex --timeout 15 'fps=\d+'
& $ctl --pid 12345 resize --pane $pane --cols 170 --rows 48
$opened = & $ctl --pid 12345 open --profile play-6792 --cols 170 --rows 48 | ConvertFrom-Json
& $ctl --pid 12345 events --pane $pane --since 0
& $ctl --pid 12345 events --pane $pane --since 42 --timeout 30
```

`wait-for-text` waits on published live-screen changes; it does not poll or move
the user's scrollback. Patterns are literal UTF-8 unless `--regex` is supplied.
Regex uses Rust's regex syntax, is capped at 4096 pattern bytes and bounded compiled
size, and can match across LF-separated rows. It does not search scrollback or OCR
images. Timeout defaults to 30 seconds, range 1–3600; no match is a JSON error.
Success returns `pane`, `matched`, `generation`, `cols`, `rows`, and matching screen
`text`. It observes screen state, not every transient byte that may have appeared
between snapshots. Closing the target pane ends a pending text wait with
an error.

Pass `--screenshot PATH` to save the exact matched frame as a PNG, even if the
pane has already repainted. The reply includes `screenshot` with the absolute
`path`, `width`, and `height` in pixels. The same file replacement and rendering
rules as `screenshot` apply. A text match timeout leaves the destination
untouched. If the text matches but saving fails, the request returns a JSON error.

Pass `--after-frame N` to consider only committed frames with a generation
greater than `N`. Use the `generation` from `get-text` or a previous match
for the same process and pane. A cursor ahead of the pane's current frame is an
error. A later frame can satisfy the pattern with text that was also visible in
the baseline. Synchronized output becomes eligible when its frame commits.

Pass `--connection-generation N` to match frames from a particular live SSH
session or local process. Use the generation from `list` or
`wait-ssh-connected` with the same process and pane ID. A scoped wait fails as
soon as that connection ends or changes. On success, the reply includes
`connection_generation` as well as the frame's `generation`. Use the regular
unscoped wait to observe a pane across reconnects or to read its final screen.
`get-text` returns both generations from the same screen snapshot.

```powershell
$screen = (& $ctl --pid 12345 get-text --pane $pane | ConvertFrom-Json).result
& $ctl --pid 12345 wait-for-text --pane $pane --connection-generation $screen.connection_generation --after-frame $screen.generation --screenshot .\cockpit.png --regex 'fps=\d+'
```

`resize` accepts the launch grid ranges. In a visible split it adjusts available dividers to reach the requested cell grid. Unzoom the focused pane before resizing it. A dimension fixed by the tab bounds, or a grid that leaves too little space for a sibling, produces a geometry error. The command keeps keyboard focus on its current pane.

Fullscreen and drop-down mode fix the outer window size. Exit that mode before resizing a visible single pane or using `open --activate` with an explicit grid. Split dividers and background panes remain available.

For a single pane it resizes an active pane's window or a
background pane's PTY without selecting the pane or activating the window. Changes
to the active grid require leaving fullscreen first. A grid that cannot fit the
current display/window constraints fails clearly; geometry may
already have changed. A resize applies to that pane. Switching to a different
profile can still restore its saved placement when tab restoration is enabled.
For a visible pane, success means the measured viewport and terminal grid both
match the request. For a background pane, success means its terminal model
accepted the new grid. A remote TUI can redraw afterward.

`open` creates an independent tab in the existing process from a saved profile.
Without `--activate`, the current tab stays selected. `--activate` selects the new
tab inside the app without requesting OS keyboard focus. Omitted dimensions use
the current window grid for the initial PTY. Activation can then restore a saved
profile size unless you specify `--cols` or `--rows`. Replies return `pane`,
`cols`, `rows`, and `active`. New
tabs may still be connecting or awaiting a native trust/authentication prompt;
scripts can inspect `list`. No command starts a new GUI process.

`close-pane --pane ID` closes one terminal pane and acknowledges after it has
been removed from `list`. It can close a background tab without selecting it, or
remove a split while keeping a surviving active pane selected. The reply contains
`pane` and `tab_closed`, which is true when the pane was alone in its tab. A
single-pane tab must be unpinned and have another tab in the same window. Closing
discards the pane's scrollback and shuts down its local process or SSH shell
channel. As with closing through the UI, an eligible closed layout can be reopened
with a fresh session. Use the pane ID returned by `open` to clean up a script's tab.

`wait-ssh-connected --pane ID [--after-generation N] [--timeout SECONDS]`
waits until an existing SSH pane reports a successful connection. The reply
contains `pane` and `connection_generation`. An already connected pane returns
immediately unless its generation is at or below `--after-generation`.
For an automatic reconnect or a manual `restart`, use the previous generation
from the same pane. A settled disconnect, a failed or stopped login, or a closed
pane returns an error. A pending login or scheduled retry can continue until the
timeout, which defaults to 30 seconds and accepts 1–3600 seconds. Use
`wait-for-text` separately when a script needs a specific remote shell prompt.

```powershell
& $ctl --pid 12345 wait-ssh-connected --pane 2 --after-generation 1 --timeout 60
```

The same pipe request is
`{"verb":"wait-ssh-connected","pane":2,"after_generation":1,"timeout_seconds":60}`.

`wait-ssh-disconnected --pane ID --connection-generation N [--timeout SECONDS]`
waits for a specific live SSH connection to end. Pass the generation from
`wait-ssh-connected` for the same pane. This works during automatic retries
and does not require enabling inbox notifications. It never initiates a disconnect.

```powershell
$login = (& $ctl --pid 12345 wait-ssh-connected --pane 2 | ConvertFrom-Json).result
$generation = $login.connection_generation
& $ctl --pid 12345 wait-ssh-disconnected --pane 2 --connection-generation $generation --timeout 600
& $ctl --pid 12345 wait-ssh-connected --pane 2 --after-generation $generation --timeout 60
```

The pipe request is
`{"verb":"wait-ssh-disconnected","pane":2,"connection_generation":1,"timeout_seconds":600}`.
The reply identifies the original `pane` and `connection_generation`, plus
the current `ssh_connection` and `current_connection_generation`. The latter
is `null` while offline. If a newer generation has already connected, the
wait returns immediately with that generation and the connected phase.
The generation is a boundary, not proof that every lower number was used.
A generation beyond the last successful login, a closed pane or a non-SSH
pane returns an error. The timeout defaults to 30 seconds and accepts
1–3600 seconds. Use `wait-pane-exit` when you need a settled exit token.

`events` returns `{"pane":1,"journal":{"events":[...],"next":42,"oldest":1,"lost":false},"restart_token":null}`.
Each event has `sequence`, Unix `timestamp_ms`, `kind`, and JSON `data`. Use the
returned `next` for the next request. `--timeout` long-polls until an event arrives
(default 0, range 0–3600). Cursors are per pane and process; a future cursor fails.
The journal retains 4096 entries and truncates data larger than 4096 serialized
bytes. `lost=true` reports eviction. Events include `bell`, `title`, `notification`,
`sound`, connection/reconnection, assets, and recording. A bell event does not imply
audible playback; inspect the `sound` outcome. See [the game protocol](docs/game-client-protocol.md).
The CLI allows the requested wait timeout plus 15 seconds for these replies.

Use `--kind KIND` to wait for an exact, case-sensitive kind. For example, after
saving the pane's current `journal.next` and triggering a bell, run
`events --pane 1 --since 42 --kind bell --timeout 15`. Unrelated events do not
complete the wait. Use `--kind sound` and check `data.outcome` for `played`
when playback is what the test needs to verify. With no match at the deadline,
the reply has an empty `journal.events` array. An unread history gap returns
`lost=true` immediately, with any matching retained events.

The cursor always follows the full pane journal and advances past skipped
events. Keep separate cursors if you also need to read those skipped kinds.
Closing the target pane ends a pending event wait with an error.

For SSH panes the reply also includes `ssh_connection`, an object with a
`phase` of `queued`, `connecting`, `connected`, `reconnecting`, `disconnected`,
`stopped`, or `failed`. Reconnecting includes an `attempt` number for an
automatic retry and `null` for an explicit restart. A queued pane is waiting for
a slot in a group launch. Failed includes a short
`reason`. The journal adds an `ssh-connection` event on each phase change
with the same data shape. The connection snapshot and restart token describe
the pane at reply time, including when recorded transitions have aged out.

With **Notify on SSH disconnect** enabled for that pane, the first
`ssh-connection` event leaving an established connection also has
`"alert":"disconnected"`. Retries do not repeat it. The next successful
connection has `"alert":"restored"` if the watch stayed on. Closing a pane
disarms the watch. These optional fields belong to journal events only.

The `reconnecting` journal event records the scheduled wait's `attempt`,
`delay_seconds`, `retry_remaining_seconds`, and `will_retry`. The two time
values round up to whole seconds. When `will_retry` is false, the wait ends
at the retry deadline and the client starts no further automatic attempt.

While a direct SSH login or retry is pending, `list` and `events` also include
`ssh_attempt_token` for its pane. The `ssh-attempt` journal event carries
`attempt_token` and a `pending` flag whenever the token is offered or retired.
Use the token with the same process ID and pane ID.

```powershell
& $ctl --pid 12345 stop-ssh-attempt --pane 2 --attempt-token 4
```

An accepted stop returns `pane`, `attempt_token`, and `accepted: true`. Wait
for the pane's `stopped` phase or a `restart_token` before restarting it. A
retired token returns an error. The pane, its history, and desktop focus stay in place.

During an automatic retry wait for a direct SSH pane, `list` and `events`
include `ssh_retry_token`. Use it to start that specific retry early.

```powershell
& $ctl --pid 12345 retry-ssh-now --pane 2 --retry-token 3
```

A successful reply includes `pane`, `retry_token`, and `accepted: true`.
The `ssh-retry-wait` journal event records when each token becomes available
or retires. A successful early request retires the token with `requested: true`.
Each wait has its own token. The retry window and input behavior are the same
as for a scheduled retry.

To end a connected direct SSH shell, use the `connection_generation` from
`list` for the same process and pane.

```powershell
& $ctl --pid 12345 disconnect-ssh-shell --pane 2 --connection-generation 4
```

The reply includes `pane`, `connection_generation`, and `accepted: true`.
The pane journals `ssh-disconnect-requested` with that generation. Wait for
its `restart_token` with `wait-pane-exit` before starting a fresh shell. A
stale generation is rejected. Deliberate disconnect leaves the pane, scrollback, and focus in
place and skips automatic reconnect. Other shells on the same authenticated
transport can continue.

A live shell's integration start marker adds a `command-started` event to the pane's
journal. Its data contains `id`, `connection_generation`, `start_token`, and
`started_unix_ms` from the first observed start. Wait for it with
`events --pane ID --since CURSOR --kind command-started --timeout SECONDS`.
The journal records starts even when a command starts and finishes in one
read. Duplicate markers during the same capture produce one event. The ID
identifies the completed capture in that generation if the shell finishes it.
If the capture is abandoned before completion, the next command can reuse
that ID. Event data contains metadata only.

A command completion watch armed in the GUI adds one `command-finished` event to
the originating pane. Its data is `{"exit_code":17}` for a reported status or
`{"exit_code":null}` when the shell supplied none. Command lines and output stay
out of this event.

With **Notify for long commands** on, the same event also includes integer
`duration_ms` for commands that ran for at least 10 seconds. If the one-shot
watch is also armed, that completion produces a single event.

A one-shot **Panes → Notifications → Output notifications** watch adds `pane-output` with
`{"connection":1}` on the next nonempty chunk, or `pane-quiet` with
`{"connection":1,"seconds":10}` after the selected interval without terminal
bytes. The connection number identifies the source generation. Neither event
contains terminal text. Cancellation and disconnect discard a pending watch.

The program input and completion choices in **Output notifications** emit one
`pane-program` event, for example `{"connection":1,"status":"needs-approval"}`.
Input requests use `needs-approval`, `needs-answer`, `needs-sign-in` or `waiting`.
Completion uses `done` or `error`. These reflect the pane's OSC 7501 status.
The event omits application names, titles and messages.

The bell in **Find** records one `pane-match` event with `{"connection":1}`
when a completed line matches. The event omits the query and terminal text.

When an SFTP drawer transfer or batch ends, the originating pane records one
`sftp-transfer` event. The data includes `transfer_id`, `outcome`, the
`message` describing the result, and a `background` flag. Results with `background: true` also appear
in the Attention inbox.

When a direct SSH shell or local program finishes, a restartable pane emits
`pane-exited` with `{"exit_token":1}`. The top-level `restart_token` in the
events result identifies its current exit, even if the event has aged out.
Use that token with the same process and pane ID to restart the program in
place. Each exit can be claimed once. Live and reconnecting panes have a
null token. The restart reply acknowledges the request. Use
`wait-ssh-connected` for the new SSH generation or `wait-for-text` for an
application prompt.

`wait-pane-exit --pane ID [--after-exit-token N] [--timeout SECONDS]` waits for
an SSH session or local program to end and publish its final screen.
The reply contains `pane`, `exit_token`, and `restart_token`, plus the final
`ssh_connection` phase for SSH panes. A `null` restart token means the
program cannot restart in that pane. An already ended pane returns immediately
unless its exit token is at or below `--after-exit-token`. That option lets
scripts wait for a later exit after a restart. Automatic SSH retries keep the
wait pending. Replay and demo panes, closed panes, and a request for a newer
exit from a pane that cannot restart return errors. The timeout defaults to
30 seconds and accepts 1–3600 seconds.

```powershell
$exitReply = & $ctl --pid 12345 wait-pane-exit --pane $pane --timeout 60 | ConvertFrom-Json
if ($exitReply.ok -and $null -ne $exitReply.result.restart_token) {
    & $ctl --pid 12345 restart --pane $pane --exit-token $exitReply.result.restart_token
}
```

```json
{"verb":"wait-for-text","pane":1,"pattern":"fps=\\d+","regex":true,"timeout_seconds":15}
{"verb":"wait-for-text","pane":1,"connection_generation":2,"after_frame":35,"screenshot_path":"C:\\tests\\ready.png","pattern":"ready","timeout_seconds":15}
{"verb":"resize","pane":1,"cols":170,"rows":48}
{"verb":"open","profile":"play-6792","cols":170,"rows":48,"activate":false}
{"verb":"close-pane","pane":3}
{"verb":"events","pane":1,"since":42,"kind":"bell","timeout_seconds":30}
{"verb":"wait-pane-exit","pane":1,"after_exit_token":1,"timeout_seconds":30}
{"verb":"restart","pane":1,"exit_token":1}
```

## Manage SSH local port forwards

Use the pane ID from `list` or `open`. You can target a background SSH pane while you work in another pane or application.

```powershell
$connection = (& $ctl --pid 12345 wait-ssh-connected --pane 2 | ConvertFrom-Json).result
$started = (& $ctl --pid 12345 start-local-forward --pane 2 --remote-port 8000 --connection-generation $connection.connection_generation | ConvertFrom-Json).result
$started.forward.local_address
& $ctl --pid 12345 list-local-forwards --pane 2
& $ctl --pid 12345 stop-local-forward --pane 2 --forward $started.forward.id --connection-generation $started.connection_generation
```

`start-local-forward` opens a Windows IPv4 loopback listener for the current SSH connection and forwards its clients to the given IPv4 loopback port on the SSH host. Omit `--local-port` to let Windows assign a port, or pass a port from 1 through 65535. The reply includes `pane`, `connection_generation`, and `forward`. The `forward` object contains `id`, `name`, `local_port`, `remote_port`, `local_address`, `remote_address`, `stopping`, `active_clients`, and `last_error`. The `name` field holds the optional name of the matching saved port pair.

`list-local-forwards` returns the active listeners owned by the requested pane in `forwards`, together with `pane`, `connection_generation`, and any `automatic_errors` for that generation. Each automatic error identifies the local and remote ports and why the listener could not start. An open listener can report an SSH channel error from a forwarded client in `last_error`.

Use `wait-local-forward --pane ID --local-port PORT [--connection-generation N] [--timeout SECONDS]` after `wait-ssh-connected` when a script needs a saved listener to be ready. The wait returns the same `forward` object as a successful start once the Windows listener is accepting connections. A known automatic-start error for that port ends the wait with its reason. The wait stays on the initial authenticated connection, including when you omit `--connection-generation`. Disconnecting or closing that pane ends the wait. The timeout defaults to 30 seconds and accepts 1–3600 seconds.

Use `--name NAME` with `start-local-forward` or `wait-local-forward` to select a saved port pair from the pane's launch profile. Names are case-sensitive, and the command reports an ambiguity if two different pairs share a name. Starting a saved pair returns its existing listener when it is already running. Waiting matches both ports of the saved pair.

Panes with matching automatic port pairs and verified SSH routes share one listener. Moving its owner to another window preserves the listener and its clients. If the owner closes or disconnects, another matching pane can bind the port after the old listener releases it. A shared `wait-local-forward` or named `start-local-forward` reply identifies the actual owner in `pane` and `connection_generation`. The generation supplied in the request still belongs to the requesting pane.

```powershell
$ready = (& $ctl --pid 12345 wait-local-forward --pane 2 --name 'Dev dashboard' --connection-generation $connection.connection_generation | ConvertFrom-Json).result
$ready.forward.local_address
```

`stop-local-forward` waits for the listener and its clients to close, then returns `pane`, `connection_generation`, `forward_id`, and `stopped: true`. For a shared forward, pass the owner pane, owner generation, and forward ID from the ready reply. An explicit stop suppresses automatic takeover by connections that were already authenticated. You can start the saved forward again manually, or let a newly authenticated SSH connection start it.

Send the same commands as JSON objects over the pipe. In a numeric start request, omit `local_port` to assign an available Windows port. Omit `connection_generation` to use the pane's current authenticated connection.

```jsonl
{"verb":"list-local-forwards","pane":2}
{"verb":"start-local-forward","pane":2,"connection_generation":4,"remote_port":8000}
{"verb":"start-local-forward","pane":2,"connection_generation":4,"name":"Dev dashboard"}
{"verb":"wait-local-forward","pane":2,"connection_generation":4,"name":"Dev dashboard"}
{"verb":"wait-local-forward","pane":2,"connection_generation":4,"local_port":15432,"timeout_seconds":10}
{"verb":"stop-local-forward","pane":2,"connection_generation":4,"forward_id":9}
```

## VT recording

The command palette and the tab menu’s **Recordings** submenu share the
recorder with the control pipe. **Start timed recording…** selects a new
destination for the current SSH or local shell pane. The capture stays with
that pane if another one becomes active while the picker is open. Its recording
indicator shows the active path, including a capture started from the CLI.
**Stop recording** finishes that pane’s capture. If the recorder hits a size
limit or a disk error, the window’s notification inbox shows the reason.

**Open recording…** opens a `.vt` file in a new tab and selects timed
playback when its `.vt.jsonl` index is present. A raw capture uses its saved
initial grid when available, or the measured pane size. Both modes in this
viewer suppress historical desktop clipboard, sound and notification requests.

```powershell
& $ctl --pid 12345 record --pane $pane .\bug.vt
# Reproduce the problem, or request a repaint from the remote application.
& $ctl --pid 12345 record --pane $pane --stop
.\target\release\w11term.exe --replay .\bug.vt
```

Recordings contain the incoming terminal output, including image data and escape
sequences, starting at the moment the recorder opens. A server may echo typed
text or display sensitive information. Review the output before sharing it.
When starting mid-session, request a full repaint from the application. The
capture begins with a fresh parser on replay, and SSH reconnects do not
reconstruct a previous session's state.

Use a timed recording for a bug involving animation, synchronized output, or a
window resize.

```powershell
& $ctl --pid 12345 record --pane $pane --timed .\cockpit.vt
# Reproduce the bug, including any pane resizes.
& $ctl --pid 12345 record --pane $pane --stop
.\target\release\w11term.exe --replay-timed .\cockpit.vt
```

| File | Contents |
|---|---|
| `cockpit.vt` | Exact output bytes for either replay mode. Keyboard input and SSH authentication answers are excluded. |
| `cockpit.vt.json` | Initial columns and rows for ordinary `--replay`. |
| `cockpit.vt.jsonl` | The timed recording's initial geometry, output byte counts and resize events at elapsed microseconds, and a completion record with the raw file's SHA-256. |

Keep the three files together when attaching a timed capture. Ordinary
`--replay` renders the raw output in one pass. Timed replay verifies the raw
file and timing index, then reproduces the recorded grid, pixel dimensions and
DPI at each resize. `--cols` and `--rows` choose the initial viewing window.
Changing that window leaves the recorded grid intact. Titles remain available
to the pane picker and event journal. Recorded clipboard writes, desktop
notifications and sounds are suppressed during timed playback.

The destination directory must exist. Recording creates new files exclusively.
Stopping flushes them to disk and returns the raw path and byte count. Closing
the pane also finishes the recording. A disk error or the 256 MiB raw limit
stops recording and emits `recording-error`. The timing index is limited to
64 MiB and one million events. After an interrupted recording, a partial raw
stream can still be opened with `--replay`.

```json
{"verb":"record","pane":1,"path":"C:\\tests\\bug.vt"}
{"verb":"record","pane":1,"path":"C:\\tests\\cockpit.vt","timed":true}
{"verb":"record","pane":1,"path":null}
```

### Inspect one recorded update at a time

Choose **Open recording paused…** in the command palette or the tab menu’s
**Recordings** submenu to start before the first output. **Next recorded update**
applies all output and resizes at the next distinct capture timestamp in file
order. **Resume replay** runs at the recorded pace. **Pause replay** freezes
the playhead, the synchronized-output timeout and kitty image animation.

```powershell
.\w11term.exe --replay-timed .\cockpit.vt --paused
# Use the replay window's process ID and its pane ID from w11term-cli list.
& $ctl --pid $replayPid playback --pane $pane --step
& $ctl --pid $replayPid get-text --pane $pane
& $ctl --pid $replayPid screenshot --pane $pane .\cockpit-update.png
& $ctl --pid $replayPid playback --pane $pane --resume
```

`playback --pane ID` returns the pane ID, `state`, `position_us` and
`duration_us`. The times are microseconds from the beginning of the capture.
The duration is available after validation. States are `loading`, `playing`,
`paused`, `complete` and `failed`. A failed replay includes an `error`.
Control operations address a background pane without activating its tab.

A step returns after its timestamp group has been processed. During a
synchronized update, `get-text` and `screenshot` keep showing the previous
committed screen until an end marker or the 150 ms presentation timeout.
An interval with several recorded writes can therefore take several steps
to produce a visible change. Stepping over trailing silence reaches the end
of the capture.

```json
{"verb":"playback","pane":1}
{"verb":"playback","pane":1,"action":"step"}
```

## SFTP

SFTP is available through a pane's **existing authenticated SSH connection**, on a separate, lazily opened subsystem channel. It never starts a local shell, opens a second SSH login, or changes window/tab focus. A server must offer the `sftp` subsystem; a rejected subsystem leaves the terminal usable. Remote paths are evaluated by the server, independently of the shell's current directory. Use `realpath .` to discover the SFTP working directory, and prefer absolute remote paths in scripts.

### Control drawer transfers

```powershell
$active = & $ctl --pid 12345 sftp list-transfers | ConvertFrom-Json
$active.result.transfers
& $ctl --pid 12345 sftp list-transfers --pane 7
& $ctl --pid 12345 sftp cancel-transfer $active.result.transfers[0].transfer_id
& $ctl --pid 12345 sftp wait-transfer $active.result.transfers[0].transfer_id --timeout 30
```

`list-transfers` samples active drawer transfers across the selected process.
Each row has `transfer_id`, `pane`, `window_id`, `tab_id`, `label`, `operation`,
`state`, `remote`, `progress`, and `batch`. Operations are `prepare-upload`,
`upload-file`, `upload-folder`, `download-file`, and `download-folder`.
A transfer is `preparing`, `running`, or `cancelling`. When available,
`progress` has `bytes`, the estimated `total`,
and the number of completed `files`. A multi-item batch has one-based `item`
and `total` in `batch`. Progress and batch data can be `null`.

Pass the exact `transfer_id` from the same process to `cancel-transfer`. The ID
stays with the batch across items and pane moves. An accepted cancellation
returns `cancelling`, `already-cancelling`, or `cancelled-before-start` in
`result.state`. An in-flight transfer may still need to close its remote
handle. A finished transfer or one from an earlier connection on a live pane
fails with a stale ID error. A closed pane returns an unknown-pane error.
The commands leave the selected pane and window focus alone.

`wait-transfer` takes the same ID and waits for that transfer's final journal
result, or returns it immediately if retained. The reply's `result` contains
`pane`, `sequence`, `timestamp_ms`, and `transfer` with the same fields as the
`sftp-transfer` event data. Inspect `outcome` for `completed`, `cancelled`,
`failed`, or `interrupted`. Any recorded outcome is a successful wait.
The default timeout is 30 seconds. The transfer keeps running if the wait times
out. A closed pane or an unknown or evicted ID returns an error.

Direct pipe clients send
`{"verb":"list-sftp-transfers","pane":7}` or
`{"verb":"cancel-sftp-transfer","transfer_id":"7:2:11"}`. To wait, send
`{"verb":"wait-sftp-transfer","transfer_id":"7:2:11","timeout_seconds":30}`.

### Capture one file across an SSH group

Use `list-ssh-groups` to find a window and group tab, then `get-ssh-group-roster` to review the selection. Capture the same absolute file path on 2–64 checked, shown SSH hosts.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /opt/app --timeout 60 --output-file .\snapshot.json
w11term-cli check-ssh-group-files .\snapshot.json --local-file .\build\app --require-address ops@east:22
```

The capture pins the pane senders and SSH connection generations together, without activating the tab, editing the group, or sending shell input. It streams up to 64 MiB per host over SFTP with four reads at a time. A missing, oversized, disconnected or replaced file source appears as `unavailable`. The group timeout is 1–3600 seconds, default 600, with a separate 600-second limit per read. A group timeout fails the request and cancels pending reads.

Without `--output-file`, `result.snapshot` contains the same SHA-256 report as **Save full report as JSON**. With a new file path the reply identifies `result.snapshot_path`. A successful capture can contain differing versions and unavailable hosts. Use `check-ssh-group-files` for a pass or fail decision. The report includes host identities, the remote path and digests. Keep it private.

Direct pipe clients send `{"verb":"ssh-group-file-snapshot","window_id":1,"tab_id":9,"path":"/opt/app"}`. Optional fields are `timeout_seconds`, an absolute local `output_file`, and `expected_addresses`. Supply the last field as an array of unique `user@host:port` strings to require an exact roster match before SFTP starts.

### Check a live file across an SSH group

`check-live-ssh-group-files` collects the snapshot through the control pipe and checks it in memory. Provide `--local-file PATH` to hash a Windows build once before capture, or `--expected-sha256 HEX` to supply its digest. Without an explicit expectation or baseline, every selected host must have the same file.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app --require-address ops@east:22 --require-address ops@west:22
```

`--require-address` checks coverage after capture. Each specified address must be present. The check includes all checked, shown hosts, including additional hosts. The timeout and transfer limits match `ssh-group-file-snapshot`.

Add `--exact-roster` to the example above to allow only East and West. List 2 to 64 distinct `--require-address` values, including each SSH username and port. The GUI checks the selected, visible panes before starting SFTP. A missing host, an extra host or two panes for the same address stops the check with exit 1. Changing the pane order is fine. The CLI checks the returned addresses again. A verdict records `exact_roster` and `required_addresses` when this option is enabled.

The same option works offline with `check-ssh-group-files`. A roster mismatch leaves the verdict file unwritten. If you also give `--baseline`, the saved roster must match the address list too.

The CLI writes a JSON verdict to stdout or a new `--output-file PATH`. A successful check exits 0. A confirmed difference exits 2 even if coverage is incomplete. Incomplete evidence without a confirmed difference exits 1, as do invalid options and capture errors. Check `complete`, `missing_addresses` and the per-host results before treating a failed rollout as fully inventoried. A saved verdict is separate from a snapshot that can be checked again.

### Wait for a rollout

`check-live-ssh-group-files` runs once by default. Use `--attempts` to wait for a known build on a fixed set of hosts.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /opt/app --local-file .\build\app --exact-roster --require-address ops@east:22 --require-address ops@west:22 --attempts 6 --interval 10
```

This makes up to six checks, waiting ten seconds after each unsuccessful check. The local build is hashed once. Alternatively, use `--expected-sha256` with the exact roster or a `--baseline` that contains a readable file for every host. The checker resolves the GUI process once and checks the SSH address list before each round. A changed roster, malformed reply, timeout or control error stops the command with exit 1.

The limit is 20 attempts. The interval defaults to five seconds and accepts 1 to 300 seconds. Each round has its own `--timeout` and reads the file again on every host, up to 64 MiB per host per round. A file difference or incomplete reading allows another round. The first complete match ends the wait.

With multiple attempts the final verdict includes `attempt_limit`, `interval_seconds` and an `attempts` array with each round's completion time, status, completeness and number of versions. Host details and the exit code describe the last round. Only the final verdict is written to `--output-file`.

### Check files against a per-host baseline

Use `--baseline` with a trusted snapshot when hosts have different configurations. For example, capture a known-good configuration, then check it against the running group or another snapshot.

```powershell
w11term-cli --pid 12345 ssh-group-file-snapshot --window 1 --tab 9 --path /etc/app.conf --output-file .\before.json
w11term-cli --pid 12345 check-live-ssh-group-files --window 1 --tab 9 --path /etc/app.conf --baseline .\before.json
w11term-cli check-ssh-group-files .\after.json --baseline .\before.json
```

The baseline must be a full report for the same remote path with exactly one entry per address and the same addresses on both sides. Both checks pair by address, ignoring pane IDs and order. The live check validates the saved file and path locally and the checked, shown group before SFTP reads. It checks the addresses again when the snapshot arrives.

The baseline replaces the single expected digest and host agreement criteria. It uses the latest recorded size and SHA-256 for each host. The verdict includes `baseline_completed_at` and each host’s `baseline_bytes`, `baseline_sha256` and `change_since_baseline`. The possible changes are `unchanged`, `changed`, `lost`, `recovered` and `unavailable`. An unreadable file on either side makes coverage incomplete. The usual exit codes apply, including exit 2 for a confirmed difference even when another pair is incomplete.

### Check a saved SFTP folder comparison

Export a folder comparison with **Save comparison as JSON…** in Files or capture one with [`compare-sftp-folders`](#capture-a-live-sftp-folder-comparison). Run a check against that file from Windows PowerShell or another shell. The command reads the captured report offline.

In the app, open **Open saved folder comparison…** from the command palette and choose **Check policy…** in the report. Select a [folder comparison policy](#reuse-a-folder-comparison-policy). The viewer shows whether the policy passed, exceeded its limits, or had inconclusive evidence. Use **Show policy findings** to inspect changed paths, missing evidence, source expectations, or SHA-256 results. The comparison and check use the saved files locally.

```powershell
w11term-cli check-sftp-folder-comparison .\comparison.json --path-prefix config --exclude-path-prefix config/generated --require-matching-sha256 config/service.toml
```

The default budget allows zero changed paths. Set `--max-changed-paths N` to allow up to N. A path counts once if it has a recorded metadata change, is present on only one side, has a different type, or has differing SHA-256 digests. A metadata change still counts when the captured bytes match.

Repeat `--path-prefix` to include several paths or subtrees and `--exclude-path-prefix` to omit paths or subtrees. Each prefix matches the full path or a descendant on a `/` boundary. Use case-sensitive paths relative to the compared roots, without a trailing slash. Each include needs at least one recorded difference, matching file, or SHA-256 check in the selected scope. Earlier schema 1 reports omit individual matching files, and equal directories have no separate rows.

Repeat `--require-matching-sha256` for exact file paths that need a recorded SHA-256 match. A digest mismatch or evidence that either side lacks a regular file fails the requirement independently of the path budget. A missing check with no such evidence is inconclusive, even when the metadata matches.

The version 1 `w11term-sftp-folder-comparison-check` JSON includes the sources, criteria, changed paths, paths needing inspection, unobserved include prefixes, and required SHA-256 outcomes. Exit code 0 means the check passed. Exit code 2 means at least one limit or requirement was exceeded. Exit code 1 means the evidence was inconclusive or the command failed. Add `--output-file PATH` to write the JSON to a new file and return its path on standard output.

Deployment evidence with a recorded policy uses that policy when you open the report in Files or run `check-sftp-folder-comparison REPORT` without criteria. Pass `--policy` or inline criteria to apply a different policy to the same capture.

### Reuse a folder comparison policy

Use **New policy…** in the saved folder comparison or live deployment review to set the changed path limit, included and excluded prefixes, and required SHA-256 checks. **Use displayed sources** adds exact expectations for the recorded roots and SSH destinations. To revise an existing policy, select it and choose **Edit policy…**. **Save policy as…** writes a new file and selects it for the live check or applies it to the saved report.

Use `save-sftp-folder-check-policy` to write the same criteria from the CLI. Pass `--policy` on later checks in place of inline criteria. The policy uses the version 1 `w11term-sftp-folder-check-policy` JSON format and holds only the criteria.

```powershell
w11term-cli save-sftp-folder-check-policy --path-prefix config --exclude-path-prefix config/generated --require-matching-sha256 config/service.toml --current-destination 'ops@deploy.example:22' --output-file .\deployment-policy.json
w11term-cli check-sftp-folder-comparison .\comparison.json --policy .\deployment-policy.json
```

Use `--reference-root` and `--current-root` to require exact captured folder paths. Use `--reference-destination` and `--current-destination` to require exact `ssh_destination` labels from a comparison result, including any host-key details present in the label. These options also work in inline checks. A mismatching source fails the check with exit code 2. A required destination absent from the report is inconclusive unless another requirement already fails. Any source issues appear in `source_issues` with their expected and recorded values.

### Capture a live SFTP folder comparison

Use two folders on open SSH panes in the same w11term process. The panes can be in the background or use the same connection. Use `sftp realpath` on each pane to find the canonical absolute remote paths.

```powershell
w11term-cli --pid 12345 compare-sftp-folders --reference-pane 7 --reference-root /opt/releases/before --current-pane 9 --current-root /opt/releases/current --verify-sha256 config/service.toml --output-file .\comparison.json
w11term-cli check-sftp-folder-comparison .\comparison.json --require-matching-sha256 config/service.toml
```

The capture reads each inventory on its original authenticated SFTP connection and leaves the terminal focus alone. Pass `--reference-connection-generation` or `--current-connection-generation` to require an exact generation from `inspect`. Otherwise the command captures both generations when it starts.

Repeat `--verify-sha256` for exact relative paths with `/` separators. Each must be a regular file on both sides and fit the 32 MiB per-file limit. The report records both digests even if they differ. Missing files, changed metadata during verification, incomplete scans, and connection failures abort the capture. Both remote scans and all hash reads share the `--timeout` budget of 1 to 3600 seconds, which defaults to 600.

Folder comparisons, reference saves, and deployment checks use the control pipe's wait capacity. Closing the client connection requests cancellation of any remote scans or hash reads still in progress.

The command saves a new version 1 folder comparison JSON file and returns `result.report_path`, the two captured sources and generations, and the number of digest checks. Open the file with **Open saved folder comparison…** or evaluate it with the offline checker. Direct pipe clients use `"verb":"compare-sftp-folders"` with `reference` and `current` objects containing `pane`, `path`, and optional `connection_generation`. Pass the absolute Windows path as `output_file`, the relative paths as `sha256_paths`, and the optional deadline as `timeout_seconds`.

### Compare against a saved SFTP folder baseline

Use `save-sftp-folder-reference` to keep a known-good folder in a new `.w11folder` file. The archive holds the inventory, source endpoint, capture time, and any SHA-256 digests selected with `--verify-sha256`. It records no file contents. The source pane can close after the capture.

In Files, capture a remote folder with **Set folder as comparison reference…**. Choose **Save folder reference with SHA-256…** under **Compare folders**, select the regular files to include, then calculate and save. The path filter keeps selections from other views. Each file is checked against the captured inventory before it is hashed. If a selected file has changed since the scan, capture a fresh reference before retrying.

In Files, choose **Open saved folder reference…** and **Compare folder with reference…**. Select **Verify SHA-256…** on a paired file with a saved digest, or **Verify files on this page…** to check the eligible rows in the current view. A report saved with **Save comparison as JSON…** includes the completed digest checks. Use the offline viewer filters or `check-sftp-folder-comparison` to inspect those results.

```powershell
w11term-cli --pid 12345 save-sftp-folder-reference --pane 7 --root /opt/releases/current --verify-sha256 config/service.toml --output-file .\known-good.w11folder
w11term-cli --pid 12345 compare-sftp-folders --reference-file .\known-good.w11folder --current-pane 9 --current-root /opt/releases/current --output-file .\comparison.json
w11term-cli check-sftp-folder-comparison .\comparison.json --require-matching-sha256 config/service.toml
```

With `--reference-file`, the comparison scans the current pane and checks every stored digest by default. Repeat `--verify-sha256` to select a subset of the stored paths. Earlier references and references saved without digests support metadata comparisons. When a previously hashed file is missing or has become a different entry type, the report records the metadata change. If a selected regular file cannot be hashed, the command fails without publishing a report.

For the save command, `--connection-generation` matches the generation from `inspect`. The comparison accepts `--current-connection-generation` as usual. Direct pipe clients use `"verb":"save-sftp-folder-reference"` with a `source` object and the same `output_file`, `sha256_paths`, and `timeout_seconds` fields. The reply includes `result.reference_path`, the captured source, and `result.sha256_files`. To compare through the pipe, use `"reference":{"file":"ABSOLUTE_WINDOWS_PATH"}` with `"verb":"compare-sftp-folders"`.

### Check a live SFTP deployment

Use `check-sftp-deployment` to compare a saved folder baseline with the current folder on an open SSH pane and evaluate a saved policy in one invocation.

In Files, load a baseline with **Open saved folder reference…**. Open **Compare folders → Check deployment policy…**, select a policy, and review the reference and current SSH folder before choosing **Run check**. The check uses the selected connection and leaves a captured report you can inspect or export with **Save deployment evidence…**. Closing the dialog stops an in-progress scan.

```powershell
w11term-cli --pid 12345 check-sftp-deployment --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-pane 9 --current-root /opt/releases/current --report-file .\deployment-evidence.json
```

The command binds the read to the current pane's authenticated connection. Pass `--current-connection-generation` from `inspect` to require that generation. The metadata scan follows the policy's path prefixes and skips excluded subtrees. With no path filters it scans the full inventory. It hashes only stored baseline paths within the policy scope. If a required digest was omitted from the baseline, the check reports missing evidence or a known missing or retyped file.

Deployment evidence uses schema version 3 and includes the policy filename and criteria in `deployment_policy`. Scoped scans also record the scanned include and exclude prefixes in `inventory_scope`. When checking saved evidence, `scope_covered` reports whether it covers the requested policy. A request that extends beyond the saved scope is inconclusive unless the observed evidence already proves a violation. The viewer and CLI still accept schema 1 full comparison reports and schema 2 scoped reports.

The reply includes the regular policy result in `result.check`. Exit code 0 means the policy passed, 2 means a violation, and 1 means inconclusive evidence or a capture error. With `--report-file`, a completed capture publishes a new comparison JSON file even when the policy fails. Reopen that file in Files or pass it to `check-sftp-folder-comparison` to replay the result from the evidence alone.

Direct pipe clients use `"verb":"check-sftp-deployment"` with absolute Windows paths in `reference_file`, `policy_file`, and optional `report_file`. The `current` selection accepts `pane`, canonical absolute remote `path`, and optional `connection_generation`. Use `timeout_seconds` for the shared SFTP timeout.

### Check several SFTP deployments

Use `check-sftp-deployments` to apply one baseline and policy to a shared folder path on up to 16 open SSH panes in the same w11term process. Repeat `--current-pane ID` for each target or use `ID:GENERATION` to require the generation from `inspect`. The command captures the selected generations up front, checks up to three folders at a time, and uses one `--timeout` for the batch.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --current-pane 9:2 --current-pane 11 --report-directory .\rollout-evidence
```

To check an SSH group, use `list-ssh-groups` to find its window and tab IDs. Pass both `--window` and `--tab` in place of `--current-pane`. The batch snapshots the checked hosts shown by the roster's current scope and filter, in its current sort order. A selected host disconnected at the time of the snapshot produces an error row. Connected targets stay bound to the captured connection generations, even if the selection later changes. Reading the roster leaves the active tab and window focus in place.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --window 1 --tab 9
```

The reply includes a compact check or an error for each target in the requested order. Exit code 2 takes precedence when any target exceeds the policy. Exit code 1 covers inconclusive evidence and check or export failures. Exit code 0 means every target passed and the requested evidence was saved. Pane errors leave the other checks running.

With `--report-directory`, use an existing directory. The command checks for name collisions before scanning and writes a new `pane-ID.json` for each completed capture. Open a report in Files or pass it to `check-sftp-folder-comparison` to inspect the individual findings and replay the recorded policy. Use a policy without a current SSH destination expectation to allow different destinations across the batch.

Direct pipe clients can use `"verb":"check-sftp-deployments"` with `reference_file`, `policy_file`, optional `report_directory`, and a `targets` array. Each target carries a `pane`, its canonical SFTP folder `path`, and an optional `connection_generation`. All local paths are absolute.

For an SSH group, use `"verb":"check-ssh-group-deployments"` with a `roster` object containing `window_id`, `tab_id`, and the shared SFTP folder `path` in place of `targets`. The batch reply includes `result.roster` with those window and tab IDs and the group's `label`.

### Reuse deployment check settings

Save the local baseline and policy paths, remote folder, and timeout together. Both `check-sftp-deployment` and `check-sftp-deployments` accept `--settings PATH` in place of `--reference-file`, `--policy`, `--current-root`, and `--timeout`. Choose the live panes or roster and any evidence output on each invocation.

```powershell
w11term-cli save-sftp-deployment-settings --reference-file .\known-good.w11folder --policy .\deployment-policy.json --current-root /opt/releases/current --timeout 90 --output-file .\rollout-settings.json
w11term-cli --pid 12345 check-sftp-deployments --settings .\rollout-settings.json --window 1 --tab 9 --report-directory .\rollout-evidence
```

The versioned JSON file resolves relative baseline, policy, and earlier evidence paths from its own directory. The writer uses relative paths for inputs under that directory and keeps other inputs absolute. Use the SSH group review's **Deployment settings** menu to load or save the same format. Loading fills the review for the currently selected hosts. Choose **Run deployment check** to start.

Files referenced by loaded settings must be regular files on a local Windows drive, with no symbolic links or junctions in their paths. Use the review's file pickers to replace individual inputs, or pass the baseline and policy explicitly at the command line. Offline verification, packaging, and live checks apply the same rule to settings references.

Select an earlier ZIP before **Save settings…**, or pass `--compare-with EARLIER_ZIP` to `save-sftp-deployment-settings`. Saving verifies the archive and records its SHA-256 in version 3 settings. The roster and CLI verify that SHA-256 against the same open ZIP they use for comparison before scanning any hosts. If the archive was replaced, restore the original bytes or explicitly choose the new archive and save new settings.

Version 1 covers plain checks. Existing version 2 settings still load by path and gain a SHA-256 when saved again. Use `check-sftp-deployments` with comparison settings, including for a single pane. `--compare-with` on the check selects an earlier ZIP for that invocation. Add `--require-no-regressions` when the comparison should determine the exit code. Keep referenced files with the settings file when moving a review that uses relative paths.

Run `w11term-cli verify-sftp-deployment-settings .\rollout-settings.json` to check the saved setup offline. The command resolves the paths, validates the baseline and policy, verifies any earlier ZIP and its SHA-256 pin when present, and reports policy source conflicts or required digests missing from the baseline. For a comparison, it checks the baseline archive and policy criteria against the earlier run and counts unambiguous reports with a conclusive outcome for the selected folder and any host specified by the policy.

The JSON reply includes the resolved options and `result.check`. Exit 0 means the local checks passed, exit 2 reports findings with `result.check.ready: false`, and exit 1 means a file could not be read or verified. The live check still verifies the selected SSH hosts, folder contents, and whether the earlier reports cover the whole roster.

In the Windows review, choose **Deployment settings → Verify local inputs** to check the current selections in the background. Expand the result to see baseline and policy matches, eligible earlier reports, and local findings. **Cancel input verification** stops the check. Editing the inputs clears its result. Verification leaves completed rollout results in place.

### Move deployment check inputs

Package deployment settings and the exact baseline, policy, and optional earlier evidence ZIP into a single `.w11rollout` file. Packaging and restore work offline and require new destinations. Restore verifies each input's SHA-256 and writes `deployment-settings.json` with relative paths. An earlier ZIP is pinned to its packaged digest.

In the Windows review, choose **Deployment settings → Save settings package…** to bundle the current inputs. Choose **Restore settings package…**, then select the package and a parent folder. For example, `fleet.w11rollout` creates a new `fleet-settings` folder. The review loads those inputs, shows the local verification result, and waits for you to start the deployment check. The selected roster and evidence output stay available.

Diagnostics remembers packages after a successful save, restore, or inspection. Open one from **Open saved diagnostic**, **Find saved diagnostic**, or the recent files list to verify its inputs and review the folder and timeout. Inspection uses temporary storage. Use `list-saved-diagnostics --kind deployment-settings-package` to list them or `open-diagnostic --window ID --kind deployment-settings-package --file BUNDLE` to open one from a script. The control reply includes `ready`.

In the deployment review, **Deployment settings → Restore package from Diagnostics…** searches recent and pinned settings packages. Choose a package and a parent folder to verify the current file and load its inputs into the open review. Escape in the search returns to the current draft.

```powershell
w11term-cli bundle-sftp-deployment-settings .\rollout-settings.json --output-file .\fleet.w11rollout
w11term-cli inspect-sftp-deployment-settings-package .\fleet.w11rollout
w11term-cli compare-sftp-deployment-settings-packages .\fleet.w11rollout .\candidate.w11rollout
w11term-cli unpack-sftp-deployment-settings .\fleet.w11rollout --output-directory .\restored-fleet
w11term-cli verify-sftp-deployment-settings .\restored-fleet\deployment-settings.json
```

The package keeps the remote folder and timeout. Its versioned ZIP uses fixed input names and a manifest with byte counts and SHA-256 digests. You can share settings with preflight findings, which appear in the review and in the CLI's `result.check`. Invalid input files, changed pins, and failed checksum checks stop publication. Reopen the restored JSON from **Deployment settings → Load settings…** or pass it to `check-sftp-deployments --settings`.
The inspection command exits with 0 for ready inputs, 2 for a verified package with preflight findings, and 1 if verification fails.

To run a live check straight from a package, use `--settings-package` with either deployment check command. The CLI verifies the package locally, keeps the inputs available through the check and evidence processing, and removes the temporary files afterward. Use `check-sftp-deployments` for a package with earlier evidence. The batch uses that ZIP for comparison, with `--compare-with` available to select a different one explicitly.

```powershell
w11term-cli check-sftp-deployment --settings-package .\single.w11rollout --current-pane 3
w11term-cli check-sftp-deployments --settings-package .\fleet.w11rollout --window 1 --tab 2 --require-no-regressions
```

Compare two packages before switching a deployment review to a new baseline or policy. The comparison verifies both files and reports changes to the remote folder, timeout, baseline archive, policy file, policy criteria, and earlier evidence. Each side includes its own preflight report. The comparison command exits with 0 when the settings and packaged inputs match, 2 when they differ, and 1 if verification fails. In Windows, use **Compare saved diagnostics…** to browse two packages or **Compare from Diagnostics history…** to choose remembered files. The control verb `open-diagnostic` accepts a second package with `--compare-with` and returns `identical`, `before_ready`, and `after_ready`.

With an editable SSH group deployment review open, choose **Restore reviewed candidate…** in the comparison, or **Restore reviewed package…** in a single package preview. Choose a parent folder for the extracted inputs. The restore verifies the reviewed folder, timeout, and payload digests before publishing the folder and filling the draft. The draft retains its SSH host selection. If the package changes or you cancel, the current draft is kept.

Expand **Policy rule changes** to see the before and after limit and the source constraints that changed. Added and removed include prefixes, exclude prefixes, and SHA-256 requirements are listed by page. The comparison command returns all rule changes in `result.policy_changes` when the criteria differ. A null source value means the corresponding policy allows any value.

The policy assessment flags an increased change limit, reduced path coverage, fewer required path observations, removed SHA-256 checks, and removed source constraints. Replacing a pinned source requires review. Diagnostics and Markdown reports show the assessment. CLI JSON includes `result.policy_assessment` and the control receipt includes `policy_preserved`.

```powershell
w11term-cli compare-sftp-deployment-settings-packages .\approved.w11rollout .\candidate.w11rollout --require-preserved-policy
```

With `--require-preserved-policy`, exit 0 means the candidate preserves the existing checks, exit 2 means the checks weakened or a pinned source changed, and exit 1 means verification or export failed. The gate uses the policy criteria. The before and after preflight reports and differences in evidence remain available in the comparison.

When the baseline archives differ, expand **Baseline inventory changes** to review recorded source and path changes, file metadata, and changes to SHA-256 coverage. Hash changes are checked for paths captured in both inventories, including files whose metadata still matches. The CLI includes the full path list in `result.baseline_changes`. Each changed path includes `before_sha256` and `after_sha256` for the sides that recorded a digest. Baselines can have different archive hashes after recapture while reporting the same inventory.

Use **Filter paths** for a case-insensitive literal search across all changed relative paths. Combine it with a change type, such as **SHA-256 changed** for differing recorded hashes or **SHA-256 coverage** for hashes added or removed from an existing path.
Select a path to see the recorded type, byte size, modification time in the Windows client's time zone, and SHA-256 for each package. **Back to baseline paths** returns to the same filter and page.

Choose **Save comparison as Markdown…** in Diagnostics to share the verified inputs, preflight findings, policy criteria changes, and all recorded path changes. The report uses package file names and payload digests to identify its inputs. File modification times use the Windows client's time zone.

On the CLI, add `--format markdown` to print the report. Add `--output-file` to write it to a new file and return a JSON receipt. The default comparison still returns JSON. Either format exits with 0 for matching package inputs, 2 for changed inputs, and 1 if verification or export fails.

```powershell
w11term-cli compare-sftp-deployment-settings-packages .\fleet.w11rollout .\candidate.w11rollout --format markdown --output-file .\review.md
```

### Share deployment batch evidence

Use `--evidence-bundle ZIP` on `check-sftp-deployments` to save the batch as one portable ZIP. The manifest records the ordered outcomes, including panes that could not be checked. The archive contains the original comparison report for each captured pane. The destination must be new. Choose either `--evidence-bundle` or `--report-directory` for a run.

```powershell
w11term-cli --pid 12345 check-sftp-deployments --settings .\rollout-settings.json --window 1 --tab 9 --evidence-bundle .\rollout.zip
w11term-cli summarize-sftp-deployment-evidence .\rollout.zip
w11term-cli extract-sftp-deployment-report .\rollout.zip --pane 9 --output-file .\pane-9.json
```

The summary verifies every bundled report's SHA-256 and replays its recorded policy and outcome. It exits 0 when verification succeeds and reports the original batch status in JSON. Extraction verifies the selected report before writing it to a new local file. The live batch retains its normal exit codes. A ZIP publication error appears as `result.evidence_bundle_error` and changes an otherwise successful exit to 1.

In the SSH group deployment review, select **Evidence output → Choose evidence ZIP…** before running the check. Once the archive is saved, choose **Open evidence ZIP** in the results. For an existing archive, choose **Open deployment evidence…** in the command palette. The viewer verifies the bundle before showing its target outcomes in the original order and the completion time in your Windows time zone. Open a pane's captured report to see its findings with the recorded policy, then return to the batch summary. The viewer works offline and reads reports directly from the ZIP.

### Compare a live roster check

In **Check deployments**, choose **Evidence output → Choose earlier deployment ZIP…**. The earlier run stays selected for reruns in that review. The check verifies it before scanning the selected SSH hosts. When the check finishes, the roster shows the regression gate alongside the current policy outcome. Use **Review deployment comparison** to see which hosts regressed, recovered, or could not be paired, and open captured reports from either side.

Choose **Evidence output → Choose earlier ZIP from Diagnostics…** to search pinned and recent evidence ZIPs by filename or path. Enter fills the earlier-run field in the current review. Escape keeps the current selection and any completed results. Run or save the updated review when ready.

You can keep exporting the current run to a ZIP or folder. Without a ZIP destination, w11term keeps the current comparison evidence in temporary storage for that result. Use **Clear earlier deployment ZIP** to run without comparison.

Run the same comparison from a script in one command.

```powershell
w11term-cli --pid PID check-sftp-deployments --settings .\fleet.json --window WINDOW --tab TAB --compare-with .\before.zip --require-no-regressions --evidence-bundle .\after.zip
```

Both the roster and explicit `--current-pane` selectors support `--compare-with EARLIER_ZIP` or an earlier ZIP loaded through `--settings`. The CLI verifies the earlier ZIP before requesting the live scan. The reply includes the current policy status in `result.status` and the full comparison in `result.comparison`. If current evidence could not be packaged or verified, the reply includes `result.comparison_error` and the command exits 1. ZIP and folder output remain optional.

`--require-no-regressions` bases the process exit on the regression gate. Exit 0 requires complete paired evidence and no newly exceeded policy, exit 2 indicates a verified regression, and exit 1 indicates inconclusive or failed verification. A violation present in both runs still appears in the current policy outcome. With `--compare-with` alone, a completed comparison uses the current policy's usual exit code.

### Compare saved deployment runs

In the command palette, choose **Compare deployment evidence…** and select the before ZIP followed by the after ZIP. The comparison shows each run's completion time in your Windows time zone. **Changes only** hides matching verified results by default. Open a target's report from either run to review its recorded policy and file details offline.

```powershell
w11term-cli compare-sftp-deployment-evidence .\before.zip .\after.zip --changes-only --format text
```

The comparison verifies the reports in both ZIPs and pairs targets by the exact recorded SSH destination and SFTP folder. It includes pane IDs from both runs. A passing check that now exceeds the policy is a regression when both runs recorded the same baseline archive SHA-256 and used the same policy criteria. The reverse is a recovery. Reports with different inputs, older ZIPs without a baseline digest, duplicate destinations for the same folder, and incomplete checks have separate outcomes. A pane whose destination was unavailable is listed with its original run.

JSON is the default format. Use `--format text` for a table, `--changes-only` to omit matching verified check results, and `--output-file PATH` to save the comparison to a new file. Both formats report the original run outcomes. The command exits 0 for a successfully verified comparison.

Add `--require-no-regressions` to use the comparison as a rollout gate. The app shows the same gate above the comparison rows. The gate uses all evidence, including rows hidden by **Changes only**. JSON adds a `regression_gate` object with `status`, `verified_pairs`, `regressions`, and `unresolved_entries`. An unresolved entry counts once per unverified, ambiguous, or unmatched destination and folder, plus once per pane with an unknown destination.

| Exit code | Gate result |
| --- | --- |
| 0 | `passed`. At least one verified pair, matching baseline and policy, complete target matching, and no transition from policy passed to policy exceeded. An existing violation present in both runs can still pass this regression gate. |
| 1 | `inconclusive` when a comparison has unresolved evidence and no confirmed regression. Invalid input or a report write failure also exits 1 and prints an error. |
| 2 | `regressed`. At least one verified target went from passed to exceeded, even if other targets are unresolved. |

The gate writes the requested text or JSON report for all three valid outcomes. Use the report for details about each target and the original policy outcomes.

### Share a deployment comparison bundle

Choose **Save comparison bundle…** in the comparison view to keep both original evidence ZIPs in one `.w11deployment` file. This works for an offline comparison or a live roster check. To reopen it with no SSH connection or source files, choose **Open deployment comparison bundle…** in the command palette. w11term checks both embedded ZIPs against their recorded digests and verifies their captured reports before showing the comparison.

```powershell
w11term-cli compare-sftp-deployment-evidence .\before.zip .\after.zip --format archive --output-file .\rollout.w11deployment
w11term-cli compare-sftp-deployment-evidence --archive .\rollout.w11deployment --changes-only --require-no-regressions
```

Archive output retains all captured evidence and uses a new destination. Use `--changes-only` with JSON or text output when reading the bundle.

In the comparison view, choose **Save ZIP…** under **Before** or **After** to recover a standalone run. The app saves the exact verified ZIP and adds it to Diagnostics history. This works from a live comparison or a reopened bundle, even after the original files have moved. Choose a new destination for each export.

```powershell
w11term-cli extract-sftp-deployment-run .\rollout.w11deployment --side after --output-file .\verified-after.zip
```

The CLI verifies the bundle before writing the selected run. Use the recovered ZIP with `--compare-with` for a future deployment check, or reopen it as standalone deployment evidence.

### Reopen deployment evidence from Diagnostics

**Recent files** in **Diagnostics overview** remembers reviewed deployment evidence ZIPs and `.w11deployment` bundles. Open or drop either file type in Diagnostics, pin a file from its actions menu, or find it by name with **Find saved diagnostic…**. **Recent comparisons** remembers the Before and After ZIP paths in order. Use **Compare saved diagnostics…** to select two deployment evidence ZIPs, or choose **Use as baseline** and **Compare with baseline** on remembered ZIPs.

To launch the app directly, use `w11term --open-deployment-evidence EVIDENCE_ZIP` or `w11term --open-deployment-comparison BUNDLE`. Use `--compare-with AFTER_ZIP` with the evidence option to open two saved runs. In a running app, use `w11term-cli open-diagnostic --window ID --kind deployment-evidence --file EVIDENCE_ZIP` or choose kind `deployment-comparison-bundle` with the bundle path. The control reply waits for verification and preserves desktop focus.

Find the original ZIPs for offline automation with [List saved diagnostics](#list-saved-diagnostics).

### Preview and apply SSH dotfiles

From a connected SSH pane, open **More → Command reference → Apply SSH dotfiles**. The panel starts with the profile's bundle and shell if set. You can also choose a local bundle and Bash, Zsh, or Fish as the target. Zsh accepts an optional startup directory. Select **Review dotfiles changes** to see the account, resolved SFTP home, planned file changes, and any conflicts. Check that the resolved directory is the shell account's home, then select **Apply reviewed dotfiles** on the same connection. A changed bundle or remote startup file requires another review. Applying updates the managed startup files for future shells and leaves the profile's login-sync settings in place.

Expand **Environment fragment changes** or **Prompt fragment changes** to review the lines that will be added and removed. Expand a proposed **Startup hook** to see the generated block in context of its target path. The review omits unrelated startup-file contents. If the active managed fragments cannot be verified, the review identifies that condition and shows the proposed lines. A verified active fragment that changes after review makes the confirmation stale.

`sftp --pane ID preview-dotfiles BUNDLE.json --shell bash|zsh|fish` shows how a Windows bundle would fit into the startup files for an open SSH pane. The preview reads the remote filesystem over the pane's SFTP connection. Use it when the SFTP starting directory is the login shell's home, and check the returned `home`. Pass `--zdotdir RELATIVE_DIR` for a custom Zsh directory or `--fish-config-dir RELATIVE_DIR` for a custom Fish directory. Use the same option for the reviewed apply, hook repair, and version switch.

Save a UTF-8 JSON bundle with `version` set to `1`. The optional `environment` fragment is shared by Bash and Zsh. Set `bash`, `zsh`, or `fish` for the prompt, aliases, and interactive setup specific to that shell. Fish reads its own `fish_environment` fragment and uses Fish syntax in both sections. Each fragment supports up to 16 KiB. The preview computes planned file hashes with LF line endings and a final newline on nonempty fragments.

```json
{
  "version": 1,
  "environment": "export EDITOR=vim\n",
  "bash": "PS1='ops \\u@\\h> '\n",
  "zsh": "PROMPT='ops %n@%m> '\n",
  "fish_environment": "set -gx EDITOR vim\n",
  "fish": "function fish_prompt\n    printf 'ops> '\nend\n"
}
```

```powershell
$bundle = '.\Fleet dotfiles.json'
$preview = & $ctl --pid 12345 sftp --pane $pane preview-dotfiles $bundle --shell bash | ConvertFrom-Json
$preview.result.sftp
# Review the home, files, and proposed hooks before running apply.
$review = $preview.result.sftp.review
& $ctl --pid 12345 sftp --pane $pane apply-dotfiles $bundle --shell bash --review $review
```

In `result.sftp`, `directories_to_create` names missing managed directories and `files` gives the absolute paths, proposed actions, and before/after SHA-256 hashes. For Bash, the preview selects the first existing login file in the order `.bash_profile`, `.bash_login`, `.profile`, and plans a new `.profile` if none exists. It also previews `.bashrc`. Zsh previews `.zprofile` and `.zshrc`. Startup entries include the exact `hook` block. A changed or duplicated marker block is a `hook-conflict`, and modified version files or selectors get their own conflict status. The `supports_atomic_replace` field reports whether the server offers the OpenSSH atomic replacement extension.

Fish defaults to `~/.config/fish/config.fish`. In the Fish configuration directory field, enter the existing directory holding `config.fish`, relative to the SSH home. For example, if `XDG_CONFIG_HOME` is `$HOME/settings`, enter `settings/fish`. A review can create the default startup directories or add `config.fish` to an existing custom directory. The hook loads the Fish environment on startup and loads the prompt fragment in interactive shells. [Fish configuration files](https://fishshell.com/docs/current/language.html#configuration-files)

Pass the returned `review` token to apply on the same pane with the same bundle, shell and optional `--zdotdir`. If either the plan or the SFTP connection changed, preview again. Apply checks for conflicts and atomic replacement support before writing. It stages fragments in a directory named for `bundle_sha256` under `~/.config/w11term/dotfiles/`, installs the startup hooks, then switches the shell’s active bundle with a single file rename. New shells use that version. A failed activation can leave staged files, which a fresh preview can reuse. Older bundle directories are retained.

Apply replies with `shell`, `home`, `bundle_sha256` and the ordered `changed_files`. An unchanged bundle returns an empty list. A missing fragment becomes an empty managed file. Direct pipe clients can send `{"op":"preview-dotfiles","shell":"bash","bundle":{"version":1,"bash":"PS1='ops> '"}}` with the normal SFTP request fields. Use `"op":"apply-dotfiles"` plus the returned `"review"` for the reviewed installation.

Install and switch previews include `fragment_changes`. Its `baseline` is `verified`, `inactive`, or `unavailable`, and each entry in `fragments` includes its `role` and complete managed `before` and `after` text. A null side has no verified text for that state. An empty string is an empty managed fragment. Disable previews have null proposed text, and resuming a held version shows matching before and after text.

To recover an edited or missing startup hook, choose **Review startup hook repair** in the dotfiles installer and confirm **Repair reviewed startup hooks**. The review shows changed lines inside a replaced block and the full block for a missing hook. Repair uses the selected shell and Zsh startup directory, preserves the surrounding file text, and keeps the active version and update policy. Duplicate, incomplete, or nested w11term markers block repair. Changes to existing files require the server's atomic rename support.

Scripts use `preview-dotfile-hooks --shell bash|zsh|fish [--zdotdir RELATIVE_DIR]` and `repair-dotfile-hooks --shell bash|zsh|fish --review TOKEN` with the same optional `--zdotdir` for Zsh. The preview includes `ready` and `files`, with the old managed block in `replaced_hook` and replacement in `hook`. Repair returns `changed_files`. A failed or interrupted repair requires a fresh review.

### Restore or disable SSH dotfiles

In **Command reference → Apply SSH dotfiles**, choose the shell and its startup directory, then open **Dotfile versions**. Select a retained version and choose **Review dotfile restore** followed by **Restore reviewed dotfiles**. To disable managed fragments, use **Review disabling managed dotfiles** followed by **Disable reviewed dotfiles**. Both actions pause automatic dotfile sync for that shell on the remote account.

Choose **Review resuming automatic dotfile sync** and then **Resume automatic dotfile sync** to allow an approved profile to sync on its next SSH connection. After a restore, the currently selected version stays active. After disabling, managed fragments stay inactive until a bundle is installed. To apply a particular local bundle immediately, return to the installer and review it there.

Use `list-dotfile-versions --shell bash|zsh|fish` to get a shell's SFTP home, active hash, selector state and up to 64 retained versions. The active version appears first, followed by the most recently modified directories. After resuming from disabled, the selector state is `awaiting-sync` until a bundle is installed. The listing identifies candidate directories. **Review dotfile restore** verifies the selected bundle's contents and startup hooks.

Use `preview-dotfiles-switch SHA256|disabled|automatic --shell bash|zsh|fish` to review a switch on the pane's SFTP connection. The preview includes the current `active_bundle_sha256` and the proposed `bundle_sha256`. A null value represents disabled or inactive dotfiles. Pass the same `--zdotdir` used to install Zsh hooks in a custom directory.

```powershell
$versions = & $ctl --pid 12345 sftp --pane $pane list-dotfile-versions --shell bash | ConvertFrom-Json
$preview = & $ctl --pid 12345 sftp --pane $pane preview-dotfiles-switch $previousBundle --shell bash | ConvertFrom-Json
$preview.result.sftp
# Review the currently active and proposed bundles.
& $ctl --pid 12345 sftp --pane $pane switch-dotfiles $previousBundle --shell bash --review $preview.result.sftp.review
```

Use the same two commands with `disabled` to stop loading managed dotfiles in new shells, or with `automatic` to lift a hold from a restore or disable. Switching only changes the selector. The startup hooks and retained files stay available for the next review. Restoring a version or lifting its hold checks that the retained fragments match their bundle hash and that both startup hooks are installed. A stale token or edited fragment prevents the change. The reply reports `shell`, `home`, `target`, the selected `bundle_sha256` or null, and `changed`.

Direct pipe clients use `{"op":"list-dotfile-versions","shell":"bash"}` to list the versions and `{"op":"switch-dotfiles","shell":"bash","target":{"kind":"disabled"}}` for preview. To target a bundle, provide `"target":{"kind":"bundle","sha256":"SHA256"}`. To lift a hold, use `"target":{"kind":"automatic"}`. Include the returned `"review"` to publish the switch.

Select an active or older version in **Dotfile versions** and choose **Save selected dotfile bundle** to write a new Windows JSON manifest. The manifest contains the verified environment and prompt fragments for the selected shell. Choose that shell when reviewing the saved manifest for another SSH account. The destination must be a new file.

For the profile that opened the connected pane, choose **Review saved dotfiles in this SSH profile** after saving. The profile editor shows the saved digest, verified host-key fingerprint, SFTP home, shell, and optional Zsh startup directory. **Approve dotfiles sync** checks that the manifest still reproduces the saved version. This handoff selects **Pin approved dotfile version** by default. Choose **Save profile changes** to use it on the next connection.

Scripts use `sftp --pane ID export-dotfile-bundle SHA256 LOCAL.json --shell bash|zsh|fish`. The result includes `shell`, `home`, `bundle_sha256`, and the saved `local` path. Direct pipe clients send `"op":"export-dotfile-bundle"` with `shell`, `bundle_sha256`, and an absolute Windows `local` path.

### Sync dotfiles on SSH connect

In **Settings → Edit profile → SSH dotfiles**, choose **Create…** under **Dotfiles bundle** and fill in the fragments you want to manage. Use the shared environment for Bash and Zsh and the separate Fish environment and startup fields for Fish. **Save dotfiles bundle** writes a new local file and selects it in the profile. To change an existing bundle, select it and choose **Revise…**. Save the revision to a new file. Profiles that use the original file continue to use it until you approve and save the revision for those profiles. The two icons on the right open **Roll out to saved profiles** and **Review rollout receipt**. In a narrow editor, hover over each icon for its label.

In either editor, **Import shell fragment** appends a local UTF-8 file to the section you choose, including extensionless files such as `.profile`, `.bashrc`, and `.zshrc`. It accepts a UTF-8 BOM and converts CRLF to LF. Review or edit the combined text before saving. Each combined fragment can be up to 16 KiB.

Use **Add shell setup** to append the bundled Bash, Zsh, or Fish setup after the existing startup fragment. Choose **Directory reporting only** when your prompt already emits semantic markers, or choose **Directory and prompt integration** to enable directory reporting, prompt navigation, command history, and completion alerts. The inserted code stays editable. Selecting another mode for the same shell replaces an intact generated block. Saving writes a new bundle that you can review and approve for SSH sync.

Use `save-dotfiles-bundle` to build the same bundles offline. `--environment-file` imports into the shared Bash and Zsh environment. `--bash-file`, `--zsh-file`, `--fish-environment-file`, and `--fish-file` import into the corresponding fragments. Repeat a file option to append multiple files to that fragment in order. The importer accepts UTF-8 with an optional BOM, normalizes CRLF to LF, and applies the same combined 16 KiB limit as the editor.

Pass `--from-bundle PATH` to start from an existing bundle. Imports append to its selected fragments, and the command preserves untouched fragments. You can also request `--shell bash|zsh|fish --setup directory|full` with or without imports. The CLI inserts or updates that setup block after reading the requested files. With `--output-file PATH` it saves a new file and returns its absolute path. Omit that option to print the bundle JSON. Review the result before approving it for an account.

```powershell
& $ctl save-dotfiles-bundle --environment-file '.\.profile' --bash-file '.\.bashrc' --zsh-file '.\.zshrc' --output-file '.\fleet.json'
& $ctl save-dotfiles-bundle --fish-file '.\config.fish' --shell fish --setup full --from-bundle '.\fleet.json' --output-file '.\fleet-with-fish-setup.json'
```

Use `inspect-dotfiles-bundle BUNDLE` to validate a local bundle and list its available shells and their `bundle_sha256` values in `result.shells`. These are the per-shell digests used for profile pins and retained remote versions. The reply contains no shell fragment text. Add `--shell bash|zsh|fish` to check one shell. With `--sha256 HEX` it exits with code 1 if that shell’s digest differs from the expected value.

```powershell
$before = & $ctl inspect-dotfiles-bundle '.\fleet.json' --shell bash | ConvertFrom-Json
$digest = $before.result.shells[0].bundle_sha256
& $ctl inspect-dotfiles-bundle '.\candidate.json' --shell bash --sha256 $digest
```

Use `compare-dotfiles-bundles BEFORE AFTER` to compare two local bundles. It reports `result.changed` and lists the shells present in either file in `result.shells`. Each entry has a `change` of `added`, `removed`, `changed`, or `unchanged` and the `before_bundle_sha256` and `after_bundle_sha256` values. A null digest means the bundle has no fragments for that shell. `changed_fragments` names the affected roles, `environment` and `prompt`.

The comparison uses the normalized text w11term would install. JSON formatting, CRLF versus LF, and a missing final newline on nonempty text produce the same result. Select one shell with `--shell`. Add `--include-text` to see the exact normalized `before` and `after` text of each changed fragment. A successful comparison exits with code 0 even when it finds changes.

```powershell
$comparison = & $ctl compare-dotfiles-bundles '.\fleet.json' '.\candidate.json' --shell bash | ConvertFrom-Json
$comparison.result.shells
```

From the full text preview of an SSH file, **Use in dotfiles editor** brings a snapshot into the connected profile's draft. It opens a new bundle draft if there is no editor open for that profile. Choose the first and last lines and use **Append SSH lines** to select the destination fragment. Select lines outside existing w11term startup blocks. Saving creates a local bundle. Using the bundle on login still requires profile approval and saving.

For just command history and directory tracking, open **Settings → Edit profile → SSH dotfiles**. With no bundle selected or approved, select your shell and choose **Set up Bash integration**, **Set up Zsh integration** or **Set up Fish integration**. The button creates a local JSON file under `shell-integration` beside the profiles file. It reuses an identical file, refuses a changed file, and selects **Pin approved dotfile version**. The draft can use a matching SSH connection to fill missing account details. Review the proposed script with **Preview locally**. Creating the preset changes only the local draft and bundle file.

**Review on SSH…** and **Apply reviewed dotfiles** preserve verified managed settings with a built-in starter, including in the full profile editor. Login sync always uploads the selected local bundle. If you approve the starter alone, **Replace settings on login** confirms that the local script will replace the managed environment and prompt for the displayed account once you save the profile and reconnect. To keep your managed settings, choose **Cancel replacement**, review and apply the integration on SSH, then choose **Save installed bundle…** when offered.

You can also start from **Command history → Review script…** on a direct writable SSH login with no dotfile sync. Choose the shell, then **Review Bash startup files…**, **Review Zsh startup files…**, or **Review Fish startup files…**. This uses a separate one-time draft even on a saved login. Reviewing the script this way leaves the clipboard and the current shell alone. If sync is enabled, edit the profile’s bundle instead.

In **SSH setup** on an unsaved connection, choose a shell and select its **Review integration** action. For example, **Review Bash integration…** prepares the local bundle, fills the verified key and SFTP home and opens the startup plan on this login. Choosing a shell alone leaves the disk and server unchanged. To use your own bundle, browse for it first.

With no bundle selected, **Check login shell** suggests the account’s default Bash, Zsh or Fish in either SSH setup or the full profile editor. It appears only with a matching live, writable SSH login. A previous connection test alone cannot run the check. It uses one separate SSH exec channel with a four-second limit and no terminal input. The command asks Linux for the login shell associated with the current user ID. Only a supported shell name or an unsupported result comes back. This can differ from a shell you started by hand. If the host denies exec, lacks `getent` or returns unexpected text, choose the shell manually. Changing the selection cancels any pending suggestion. The check performs no installation or SFTP review.

If an active w11term version already exists for that shell, the built-in action verifies its fragments, keeps the environment and adds or updates just the shell integration block in the prompt. Review shows the resulting version. The local starter file contains only the built-in script. Apply checks both the starter and the remote version again. The shortcut stops if updates are paused, disabled or awaiting sync, if the active files fail verification, or if the hook block is ambiguous or too large. Check **Dotfile versions** or revise the source bundle in the full profile editor.

After **Apply reviewed dotfiles**, **Save installed bundle…** appears when the installed version contains more than the starter. Choose a new Windows JSON file before opening a fresh shell or leaving the review. w11term reads the exact installed version again over SFTP, verifies its contents and refuses to overwrite an existing file. The managed environment and prompt may include secrets in plain text. Choose a private location. Cancelling leaves the starter selected.

The new file is selected and pinned in the current draft. To use it at login, choose **Back to profile**. In compact SSH setup, choose **Show full profile**. Review the file and approve sync separately before saving the profile. Saving the bundle alone leaves sync off.

If another drawer hides a dotfile or tool installation in progress, return to the original setup or profile tab and choose **Resume SSH review**. This brings the same review back so you can see progress or read the result. It does not repeat the installation.

Selecting a manifest manually or using profile sync installs a complete bundle. If another profile already syncs this account, add the same setup to its bundle before reconnecting to keep the change.

For a one-time installation, choose **Review on SSH…** beside the local preview. Choose the bundle and shell first. If the draft matches a verified SSH login, review can fill the missing server key and SFTP home for you. A different key or home blocks the installation. Editing the bundle while the home lookup runs cancels the pending review. The side panel checks the actual startup files on that login over SFTP. You can correct a field and choose **Review on SSH…** again without closing the panel. Changing only a startup directory keeps a checked version pin on the same bundle and shell. Check the account, home and changes, then choose **Apply reviewed dotfiles** to install them for new shells. **Back to profile** closes the review and keeps your edits. Applying sends no terminal input, leaves the running shell alone and does not save or enable profile sync. If an older bundle is already approved for login, update or disable that approval before reconnecting if you want to keep the one-time change.

After a successful Apply, choose **Open fresh SSH shell** to try a new tab on the reviewed login. This requests the account’s default shell and leaves the original pane and unsaved editor open. The tab has no saved profile, automatic reconnect, bundle sync, startup directory override or new profile forwards. If the SSH server refuses another shell, w11term does not fall back to a new login. The server selects the shell and which startup files it reads. Run `echo marker-test` in the new tab to check command history.

After a built-in shell setup, the fresh pane checks its own marker stream. A prompt or a command start alone cannot confirm history. Once a command with a recorded start and readable command text completes, choose **View history**. This reuses any existing history tab for the pane, preserving its search. The check hides in the alternate screen and during scrollback. It does not follow a new login or run a test command for you.

With the **Dotfiles bundle** field empty, **Reuse…** lists saved SSH profiles that use this shell. Pick a profile to select its local file. The editor keeps the destination profile’s home, key, and startup directories. It checks any saved version against the selected fragments and defaults to pinning the reviewed content. The two profiles share a file, and each needs its own approval.

For a custom setup, choose your own bundle and shell in **SSH dotfiles**. When both the key and home are missing, the account lookup appears beside **Approve dotfiles sync**. Fill those fields first, then approve separately. If the account is disconnected and **Remote SFTP home** is blank, choose **Verify SSH account and home** to sign in once and fill the verified host key and home directory. This asks SFTP to resolve its starting directory. It opens no shell and changes no remote files. If you already entered a home and the key is missing, **Verify SSH host key** signs in to fill just the key. It leaves your path unchanged and skips SFTP. If SFTP is unavailable, the verified key is still available and you can enter the home manually. With a matching SSH session in this window, **Use connected SSH account** uses the authenticated server key and asks SFTP for the home directory. It fills empty fields without approving or saving. When the home is already set or only **Test connection** has verified the server, **Use verified host key** fills just the key. To enter it manually, use the destination **Host key** from **More → Terminal → Terminal inspector**. Put that SHA256 value in **Dotfiles host-key fingerprint** below **Remote SFTP home**. This binds startup file changes to the intended server and account. The dotfiles fingerprint field can stay blank when the profile already has that fingerprint pinned. Review the displayed account and host, select **Approve dotfiles sync**, then save the profile. To stop syncing on future connects, select **Disable sync** and save. Use the manual `switch-dotfiles` command to select `disabled` on the server as well.

Setting up both dotfiles and tools on a disconnected profile only requires one account check. In the second section, choose **Reuse verified SSH account** or **Reuse verified SSH account for tools** to fill the blank fields from that check. The result stays in the open draft until you change the connection or run another test. Each bundle still needs its own approval. A regular **Test connection** verifies the SSH login without requesting an SFTP home.

Use **Preview locally** to see the selected shell’s proposed digest and line changes. The preview compares with that shell’s currently approved local bundle when available. For a pinned approval, the old file must still match its pin. If the original cannot be verified, the preview shows the proposed fragments. Once you preview a bundle, approval checks that the selected shell still matches the previewed digest, even if you leave the pin checkbox clear.

Use `audit-dotfiles-profiles` to check all saved SSH profiles offline. It uses the normal profile catalog and resolves bundle paths beside that catalog. Use `--profiles PATH` for a different catalog or `--profile NAME` for one saved SSH profile. Entries in `result.profiles` report `matches-pin`, `pin-mismatch`, `follows-file`, `bundle-error`, `invalid-settings`, `disabled`, or `not-run`. The last status covers durable and RustMUSH profiles, which use their own shell startup. The report checks local files and configuration. The authenticated account, remote home, and startup hooks are checked on the SSH connection.

Add `--candidate BUNDLE` to compare a proposed revision with the local file for each configured direct SSH profile. The candidate comparison identifies equivalent content, changed content, unavailable shells, or a missing current baseline. `candidate.matches_pin` is true or false when the profile has a pin and the candidate supplies its shell. The audit returns digests and metadata and leaves profiles untouched.

```powershell
$audit = & $ctl audit-dotfiles-profiles --candidate '.\fleet-revision.json' | ConvertFrom-Json
$audit.result.profiles | Where-Object status -eq 'pin-mismatch'
```

Use `rollout-dotfiles-profiles` to adopt a reviewed local revision in one or more saved SSH profiles with existing dotfile approval. Select each profile explicitly with `--profile`. The preview lists the previous approval, the candidate digest for that shell, and the pin that would be saved. It preserves the configured shell, account, host key, home, and startup directory. Pinned profiles receive the new digest and profiles that follow the file keep that policy.

```powershell
$rollout = @('rollout-dotfiles-profiles', '--candidate', '.\fleet-revision.json', '--profile', 'East', '--profile', 'West')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.profiles
```

After reviewing the result, repeat the same selection with `--review` and the returned token.

```powershell
& $ctl @rollout --review $preview.result.review
```

Both steps use the normal profile catalog unless you supply `--profiles PATH`. The report identifies each baseline as a matching pinned version, an unpinned file on disk, or unavailable. It includes the digest for a readable baseline. The apply step rechecks the selected approvals, baseline digests, and candidate shell digests and writes all updates in a single catalog replacement. Changes to those inputs require a new preview. Profiles without an existing valid approval and revisions missing any selected shell cannot be applied. The rollout edits the local catalog. Sync runs when a new ordinary SSH session opens with the updated profile.

In the Windows editor, select the revision under **SSH dotfiles** and choose **Roll out to saved profiles**. Check the saved profiles you intend to update. **Review selected rollout profiles** shows their accounts, previous bundle paths and pins, proposed shell digests, and expandable environment and prompt line changes. If the baseline is missing or no longer matches its pin, the review shows the proposed lines. **Apply reviewed rollout** saves that selection with the same stale-input checks as the CLI.

While the Windows rollout result is open, **Review rollback** lists the bundle paths and pins the rollback would restore. **Apply reviewed rollback** restores the batch together. Each selected approval must still match the completed rollout. If a bundle changes after the rollback preview, review it again before confirming.

Choose **Save rollout receipt** in the Windows result to keep a JSON file you can use after closing the editor. The receipt includes the local catalog and bundle paths and the profile names and approval metadata. For a CLI rollout, save the JSON reply from the successful apply for the same purpose.

The Windows editor and CLI authenticate the receipt against the w11term data directory and Windows account that created it. Use that directory and account when reopening the receipt for a new rollback review. Older receipts without authentication and receipts from another data directory or account remain readable as JSON. To restore prior approvals from those receipts, select each original dotfile bundle and its affected profiles, then review and apply a new rollout.

To reopen either receipt in Windows, go to **Settings → Edit profile → SSH dotfiles → Review rollout receipt**. Choose a receipt for the profile catalog the window uses. Review the previous paths, pins, and bundle status, then choose **Apply reviewed rollback** to restore the listed approvals.

`rollback-dotfiles-profiles` accepts either receipt and previews the previous bundle paths and pins for the profiles that rollout changed. It uses the catalog recorded in the reply and rejects the whole batch if any of those approvals have since changed. The preview reports whether each previous bundle is available and whether it matches its saved pin. Rollback restores the prior approvals even if a previous bundle is missing. Login sync checks the restored approval and bundle when a new SSH session opens.

```powershell
# For a Windows rollout, use the saved receipt and skip the first line.
& $ctl @rollout --review $preview.result.review | Set-Content -Encoding utf8 '.\rollout-reply.json'
$rollback = & $ctl rollback-dotfiles-profiles '.\rollout-reply.json' | ConvertFrom-Json
$rollback.result.profiles
```

After reviewing the restored approvals, apply the rollback with its own token.

```powershell
& $ctl rollback-dotfiles-profiles '.\rollout-reply.json' --review $rollback.result.review
```

Select **Pin approved dotfile version** before approving to record the digest of the selected shell's environment and startup fragments. If the local bundle later produces a different digest, login sync skips the update and the SSH shell still opens. Approve and save the revised bundle to update the pin. Clear the checkbox, approve, and save to follow future edits to the local bundle. Existing approvals keep following the file until you pin them.

The same approval can be set in the profile's `dotfiles` object in `profiles.json`. A relative bundle path resolves beside the profile catalog. An optional `bundle_sha256` field stores the pin shown in the editor. Set `zdotdir` for a custom Zsh directory or `fish_config_dir` for a custom Fish directory under the approved home. If you move an existing configuration, review startup hook repair at the new location before resuming automatic updates.

```json
{
  "bundle": "Fleet dotfiles.json",
  "shell": "bash",
  "host": "dev.example.net",
  "user": "operator",
  "port": 22,
  "fingerprint": "SHA256:REPLACE_WITH_VERIFIED_HOST_FINGERPRINT",
  "home": "/home/operator"
}
```

On an ordinary SSH shell launch or reconnect, w11term checks that the verified host, account, port, fingerprint, and SFTP home match this approval. It then reads the local bundle and stages updates before requesting the shell. Sync verifies the currently active files and hooks before replacing their selection. The operation has a ten-second deadline, and a skipped or timed-out sync leaves opening the SSH shell available.

**More → Command reference** shows the dotfile sync outcome for the active SSH connection. Open **Apply SSH dotfiles** for the reason when sync is skipped or unconfirmed. A rollback or disabled selector appears as **Paused by manual selection** on the next login. The `dotfiles-sync` event remains available to scripts. Game sessions, durable attachments, and explicit workspace startup commands use their own startup paths, and the installer explains why login sync was skipped for those sessions.

A reviewed manual switch holds the chosen bundle on later logins, including when you choose `disabled`. Use a fresh manual preview and `apply-dotfiles` with the bundle you want to return to automatic sync.

### Download a pinned SSH tool bundle

In **Settings → Edit profile → SSH tools**, select a preset or pick individual utilities under **Custom tools**. Choose **Download** to prepare Linux builds for both x86-64 and ARM64 on Windows. The arrow beside **Download** lets you choose a single architecture instead. The download runs in the background and selects the prepared manifest when it finishes. Choose **Review on SSH…** to install once, or review locally, approve sync and save the profile. Each selection and preset revision has its own local manifest, so earlier approvals keep their pins until you select and approve a new version.

If you don’t know which build a server needs, open the arrow and choose **Select manifest only**. This selects the full manifest on Windows without downloading any tools. With a matching SSH tab connected, choose **Review on SSH…** and inspect the proposed builds before choosing **Download missing Linux builds**. Each option uses the same manifest and checks its original bytes in local and connected reviews. Review and download never approve login sync.

Below the manifest, choose **Create…** to build a manifest from raw Linux executables on Windows. Give the bundle and each command a name, then pick the local executable. You can add an x86-64 and an ARM64 build under the same command name. w11term detects the architecture and computes the SHA-256 pin. The launcher directory defaults to `.local/bin` under the remote home. Save to a new manifest file, then review and approve it in the profile. Keep the source executables at their saved locations so installation can verify the pins.

Choose **Revise…** to load the current manifest. When the editor is narrow, the Browse, Create and Revise buttons show icons with tooltips. Add or remove a build, or use **Replace** to pin a new local executable of the same architecture in the same fallback position. A revision keeps the other entries and their existing pins and download sources. **Save bundle revision** writes a separate manifest. Review and approve it, then save the profile to use the revision on connect.

**Linux essentials** includes `rg`, `jq`, `dust`, and `hyperfine`. **Linux admin tools** adds `bandwhich`, `diskwatch`, `mdd` (mddog), `ncdu`, and `netwatch`. The presets and custom selections share the `linux-essentials` bundle name and `.local/bin` launchers for updates and rollback. Profiles that connect to the same account update the same active set. Omitted launchers become dormant and can be restored by rollback. Linux `x86_64` and `aarch64` are supported. Omit `--architecture` to fetch both. Use manual preview and apply for a first transfer that needs more than the login sync deadline.

```powershell
& $ctl fetch-tool-bundle --example '.\Linux essentials.json'
& $ctl fetch-tool-bundle '.\Linux essentials.json' --architecture x86_64
& $ctl fetch-tool-bundle --example '.\Linux admin tools.json' --preset admin
& $ctl fetch-tool-bundle '.\Linux admin tools.json' --architecture x86_64
& $ctl fetch-tool-bundle --example '.\My Linux tools.json' --tools 'rg,jq,mdd'
& $ctl fetch-tool-bundle '.\My Linux tools.json'
```

Each build in a version-1 manifest can use a `download` object in place of `path`. Set `format` to `raw` for a single executable. For `tar-gz` or `zip`, also set `member` to its path inside the archive and `archive_sha256` to the hash of the complete archive. The build's top-level `sha256` always pins the executable, and the client verifies its Linux ELF architecture before caching it. [Essentials pins](examples/tool-bundles/essentials.json) · [Admin additions](examples/tool-bundles/admin-additions.json)

Fetch the builds on Windows before using the manifest in a preview or SSH profile. w11term caches verified executables by SHA-256 in `%LOCALAPPDATA%\w11term\tools\cache\v1`. Preview and profile sync reverify the cached bytes and use them offline. To update a pin, edit the manifest and run the fetch command again.

### Preview a managed SSH tool bundle

Use a downloaded bundle or keep the Linux executables on Windows and point a version-1 bundle at them. Relative local build paths resolve beside the manifest. Pin the SHA-256 of each executable. Use the optional `release` URL to record its source. Supply an `x86_64` build, an `aarch64` build, or both. The default `bin_directory` is `.local/bin` under the remote home.

```json
{
  "version": 1,
  "name": "my-tools",
  "tools": [
    {
      "name": "rg",
      "builds": [
        {
          "architecture": "x86_64",
          "path": "linux-x86_64/rg",
          "sha256": "e62198eb19b136b88c330af83647b5a962cb99b6b1f066758568f12de1974849",
          "release": "https://github.com/BurntSushi/ripgrep/releases/download/15.2.0/ripgrep-15.2.0-x86_64-unknown-linux-musl.tar.gz"
        },
        {
          "architecture": "aarch64",
          "path": "linux-aarch64/rg",
          "sha256": "c14cdb389f34e504d69e386cfc67d5c5d9a730a990de03ca6910b2a15e30386a",
          "release": "https://github.com/BurntSushi/ripgrep/releases/download/15.2.0/ripgrep-15.2.0-aarch64-unknown-linux-musl.tar.gz"
        }
      ]
    }
  ]
}
```

```powershell
& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle '.\Fleet tools.json'
```

The preview uses the pane's verified SSH connection. A read-only SSH exec probe identifies Linux, architecture, home, and the exec environment's `PATH`. The preview checks the same home over SFTP, verifies local file hashes and ELF headers, and selects the first verified self-contained build for each command. For dynamic builds it reports the interpreter, linked libraries, and glibc requirements it could read, including a missing loader or insufficient glibc when detectable. The report shows planned destinations, directory and launcher conflicts, and executable files found earlier in the probed `PATH`. Interactive shell startup files can change that search order.

A build reports `download_needed: true` when it matches this host and its cached executable is missing or differs from its SHA-256 pin. The flag is absent for a local path, a different architecture, an unreadable file or a verified executable that cannot run on this host.

### Install or roll back a reviewed SSH tool bundle

From a connected SSH pane, open **More → Command reference → Install SSH tools**. Choose a Windows manifest or use the bundle from the pane's profile. Select **Review bundle** to see the resolved home, architecture, launcher paths, PATH status, and any blocking conflicts. **Install reviewed bundle** applies that review on the same connection. The installation runs alongside the SSH shell and uses the manual SFTP deadline.

If a download can resolve every missing command, check the listed URLs, archive members and hashes, then choose **Download missing Linux builds**. This also works from **Review on SSH…** in the profile editor. w11term fetches only the first eligible build per missing command for this server’s architecture. It verifies the Windows cache and reviews the full bundle again on the same SSH connection. Editing the manifest invalidates the review. Downloading leaves remote files and profile settings alone. Confirm installation separately once the new review is ready.

The progress line shows the current command, architecture and build number, including checks of cached files. **Cancel tool download** stops preparation or dismisses a pending SSH recheck. A late reply cannot authorize installation. Already verified files remain in the Windows cache for the next review. Leaving the installer also cancels a pending download.

To repair an installed release, select the Windows manifest with the same bundle and executable pins. **Review bundle** identifies missing, changed, and non-executable files. **Repair from reviewed bundle** restores the verified Windows builds. Repairing the active release keeps its update policy. Repairing a retained release also activates it. A missing or invalid release manifest and unexpected file types block repair. Replacing an existing file requires OpenSSH atomic rename. Run a fresh review to continue after an interrupted repair.

From the manual for a built-in Linux tool such as `jq` or `rg`, choose **Review installing jq** or the corresponding action for that tool. The review shows the SSH account, launcher, retained tools, and the pinned build for the host's architecture. Choose **Download pinned Linux build** if the Windows cache needs the executable, then confirm **Install reviewed jq**. The install adds the command to the shared built-in bundle and preserves its active binaries. A new release pauses that bundle's automatic updates until you resume them from **Bundle versions**.

After a manual install or a review of an already installed built-in tool, choose **Manage PATH for new shells**. Pick Bash, Zsh, or Fish. For a custom `ZDOTDIR` or Fish configuration location, enter the directory relative to the remote home. **Review PATH setup** shows the startup files, managed blocks, and any default Fish startup directories it would create. **Apply reviewed PATH setup** appends the verified bundle's launcher directory after your existing PATH entries for new shells. This is a one-time change to the connected account and requires no profile approval.

To undo it, choose **Review PATH removal** and then **Remove reviewed PATH blocks**. The review shows exactly which managed blocks will be removed. Other startup content, the files themselves, and the installed tools are preserved. An edited, duplicate, or incomplete block stops the reviewed removal. Profiles configured to manage this directory can add it again during their next connection.

Open **Bundle versions** to see the releases still stored under the SSH account, with the active version marked. Choose a retained release and select **Review rollback** to verify its binaries and compare it with the active release. The review shows which commands would return, become inactive, change their pinned build, or keep their pin. It includes the SHA-256 and size of each relevant executable. **Restore reviewed version** switches to that release and pauses automatic updates for the bundle. Launchers for commands absent from the restored release become dormant.

Select the active release and choose **Save pinned bundle on Windows** to use those exact builds in a profile. w11term verifies the executables against the installed release and saves them with a manifest in `tool-bundle-snapshots` beside the profile catalog. The manifest contains the installed architecture. **Review in this SSH profile** opens the original pane's saved profile and reviews the manifest against the authenticated account. Choose **Approve tool sync** and **Save profile changes** to use it on the next login. You can also copy the manifest path and select it under **Edit profile → SSH tools**. If updates are paused, review and resume them from **Bundle versions** after saving the profile. Keep the manifest and its sibling executables together.

Review the destinations, PATH status, and selected builds. When the report has `ready: true`, pass its `review` token back to the same pane. The commands below use the default JSON response from `w11term-cli`.

```powershell
$plan = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle '.\Fleet tools.json' | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane apply-tool-bundle '.\Fleet tools.json' --review $plan.review
```

Installation verifies the uploaded files over SFTP and publishes the version under `~/.local/share/w11term/tools/<name>/versions/<sha256>/`. It adds launchers to the bundle's `bin_directory`, preserving entries already owned by the account. Add that directory to the shell's `PATH` if the preview reports it missing. Keep the bin directory fixed across versions of one named bundle. The installer reuses a verified copy when the requested version is already present and copies unchanged tools from the active version when building a new one. The `previous_bundle_sha256` in an update reply identifies the version to restore.

The same CLI commands review and apply repairs. The preview adds `repairs` with each executable's expected `pin`, observed `before` state, and `reason`. The apply reply lists `repaired_tools` and reports `automatic_sync_paused`. A repair can succeed with `changed: false` when the active selector already chose the repaired version.

Use `preview-tool-bundle-add BUNDLE.json` and `add-to-tool-bundle BUNDLE.json --review TOKEN` to add tools to the named bundle. The review shows the retained executables and checks their hashes. The addition keeps the active bundle's launcher directory and each existing tool's exact binary, including when the input names an existing tool. It uses the manifest's launcher directory when creating a bundle. A new version pauses automatic sync for that bundle so an older profile manifest cannot remove the added tools on reconnect. Use **Bundle versions** to review a rollback or resume automatic updates.

From **Installed SSH tools**, select a command and choose **Review removing** for its bundle. **Remove reviewed SSH tool** activates a release that keeps the other commands and their exact executable pins. The removed command's managed launcher becomes dormant, including when you remove the last tool. Previous releases remain available for rollback, and automatic sync pauses until you resume it. User-owned launcher paths are left in place. Scripts can use `preview-tool-bundle-remove NAME TOOL` and `remove-from-tool-bundle NAME TOOL --review TOKEN`.

```powershell
$addition = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-add '.\Extra tools.json' | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane add-to-tool-bundle '.\Extra tools.json' --review $addition.review
```

Direct pipe clients use `"op":"add-to-tool-bundle"` with a `bundle` object and include the returned `review` to apply the addition on the same SFTP connection.

w11term keeps up to 32 SFTP writes in flight while uploading a tool. Before publishing a staged version or activating a retained one, it checks the manifest and file metadata through SFTP and verifies each executable against its approved SHA-256. It can calculate those hashes on the verified SSH host with `head` and `sha256sum`. When that command is unavailable or returns an unusable report, w11term reads the files over SFTP to calculate the hashes. A mismatched executable blocks activation.

```powershell
$restore = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-rollback my-tools $previousSha256 | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane rollback-tool-bundle my-tools $previousSha256 --review $restore.review
```

Rollback uses the retained remote files. The client checks their hashes and executable permissions before activating them. Launchers for commands omitted from the active version remain dormant so older versions can restore them. Installation and rollback require the host's `flock` command and SFTP symlinks. Switching an active version requires OpenSSH's atomic rename extension. Run a fresh preview after changing the manifest, moving to another pane or connection, or retrying an interrupted operation.

The rollback preview includes `changes` in command-name order. Each row has an `action` of `add`, `remove`, `change`, or `keep`, plus `before` and `after` pins with `sha256` and `bytes`. A missing pin is `null`. The before pins come from the active release manifest so the review is available even if an active executable needs repair. `changes` is `null` if the active selector is invalid.

To remove an inactive release permanently, select it in **Bundle versions**, choose **Review release deletion**, and confirm **Delete reviewed release**. The review lists the managed files and their total size. The active release and unrecognized files are protected. If cleanup is interrupted, refresh the versions and review the remaining files again. An inactive release that has lost its manifest can only be deleted if its directory is empty.

For scripts, use `preview-tool-bundle-prune NAME SHA256` followed by `prune-tool-bundle-release NAME SHA256 --review TOKEN`. The preview reports `files`, `remaining_bytes`, and `incomplete`. The result reports `removed_bytes`.

### Sync a tool bundle on SSH connect

Open **Settings → Edit profile → SSH tools**. Choose the manifest. If the editor offers an account lookup beside **Review locally**, use it first or enter the missing fields. Local review never signs in for you. With this account connected in the same window, **Use connected SSH account for tools** fills the server key and asks SFTP for the home directory. When disconnected, choose **Verify SSH account and home for tools** to sign in and read the SFTP home without launching a shell. A successful **Test connection** also lets you choose **Use verified host key for tools** and enter the home manually. A pinned profile fingerprint still works. Check the destination before review. Filling these fields does not install tools or approve changes. Select **Manage Bash PATH**, **Manage Zsh PATH**, or **Manage Fish PATH** to append the launcher directory after the shell's existing PATH entries. Then select **Review locally**, confirm the account and launcher directory, choose **Approve tool sync**, and save.

With the manifest field empty, **Reuse…** lists tool bundles from other saved SSH profiles. The editor checks the saved tool bundle name, launcher directory and any pinned manifest hash in local and SSH reviews. A change as small as one extra space can invalidate a manifest pin. The new profile defaults to pinning the reviewed file and retains its own SSH account, home and PATH settings.

From a writable direct SSH pane you can also choose **Set up SSH tools…** or **Set up SSH dotfiles…** in the command palette. These shortcuts reuse the selected pane’s connection. Finish existing profile edits before using a shortcut. On an unsaved login, **SSH setup** opens just the selected section using the authenticated route. The read-only **Verified SSH host key** comes from this login. You can select the fingerprint to copy it. Review checks the SFTP home automatically. **Show full profile** restores both editable fields with any values collected during review. The one-time draft omits forwarding, sync approvals and startup commands. Check the proposed changes before installing once. Finish the review before choosing **Close setup** or **Show full profile**. The full editor retains the account and your selected bundle and lets you name the profile and approve future sync. If the original session reconnects, return to the pane and open setup again.

For tools on an unsaved login, choose a preset and select **Review on SSH…**. This creates or reuses a pinned Windows manifest and checks the connected Linux host. **Download missing Linux builds** fetches the missing builds for that architecture. Check the refreshed plan before choosing **Install reviewed bundle**. The menu beside **Review on SSH…** also lets you select the manifest alone or download builds for one or both architectures. To use a custom manifest, choose its file first. Clear the path to see the presets again.

For a connected review, choose **Review on SSH…** with the matching writable SSH tab open. This fills missing account fields from the verified login, probes Linux on a separate channel, and checks the SFTP home. Check the architecture, executable hashes, launcher paths and conflicts. If the plan is ready, the full editor also enables **Approve tool sync** for that manifest. Choose **Back to profile**, check the sync and PATH settings, approve and save. A missing build or a conflict keeps the connected review from enabling approval. After editing the manifest or destination, review it again.

For a one-time installation, **Install reviewed bundle** can replace the active release. It leaves the profile and startup files alone. An existing login sync policy can restore a different release later. **Back to profile** returns to your edits.

After installation, **Manage PATH for new shells** starts with the draft’s shell and startup directory, or Bash if PATH setup was manual. Confirm that the shell actually uses that directory. Choose **Review PATH setup** to see the startup files for this installed release. Only **Apply reviewed PATH setup** writes those changes. You can also review removal of the managed blocks. Both actions leave profile sync settings unchanged. Changes take effect in new shells.

Choose **Open fresh SSH shell** in the installer to try the tools in a new tab. If you reviewed PATH, choose **Back to tool installer** first. This requests the account’s default shell on the same authenticated connection. The profile editor and original shell stay open. w11term sends no test command and does not rerun profile setup. Choose a startup file that your default shell reads.

If the manifest changes, review it again. Changing an approved name, launcher directory or pinned file requires local review and new approval. Switching SSH connections or editing the destination also requires a new SSH review.

The review lists the commands and their available architectures. Expand a command to see each build's local path or download URL, executable SHA-256, and archive member and SHA-256 when applicable.

New approvals pin the exact manifest file by default. If the file changes, w11term skips tool and PATH sync and still opens the SSH shell. Review, approve, and save again to sync a revision. Choose **Follow changes to the tool manifest** before review to let this profile follow edits to the file. Existing approvals with no pin already follow the file.

Profiles can store the same approval under `tool_bundle`. Paths to local manifests resolve beside the profile catalog. The approved `name` and `bin_directory` come from the manifest and bind later updates to that destination. Use `add_to_path.shell` with `bash`, `zsh`, or `fish`. For a custom startup directory, use `add_to_path.zdotdir` for Zsh or `add_to_path.fish_config_dir` for Fish.

Set the optional `manifest_sha256` to the SHA-256 of the entire manifest file to pin it. In PowerShell, use `(Get-FileHash '.\Fleet tools.json' -Algorithm SHA256).Hash`.

```json
{
  "bundle": "Fleet tools.json",
  "name": "my-tools",
  "bin_directory": ".local/bin",
  "host": "dev.example.net",
  "user": "operator",
  "port": 22,
  "fingerprint": "SHA256:REPLACE_WITH_VERIFIED_HOST_FINGERPRINT",
  "home": "/home/operator",
  "add_to_path": { "shell": "bash" }
}
```

In Windows, open **Settings → Profiles → Audit SSH tool profiles**. Filter by profile name or SSH address, or choose **Show only tool sync issues**. Expand a profile's manifest details to see the path and any current and pinned digests. **Edit SSH tools** opens that profile's SSH tools editor. Use **Refresh audit** after saving changes.

Under **Audit scope**, choose one architecture or **Verify all manifest architectures** to check local executable files and the download cache. Expand the build details for each architecture to see verified and missing files, hash or ELF errors, and commands that have no build for that architecture. The issues filter includes profiles where an architecture has a command with no verified local build. **Refresh audit** repeats the selected check.

Run `audit-tool-profiles` to check saved SSH tool approvals offline. It uses the normal profile catalog unless you pass `--profiles CATALOG`. Add `--profile NAME` to check one saved SSH profile. The report includes the pinned and current manifest digests. Its statuses are `matches-pin`, `pin-mismatch`, `follows-file`, `manifest-error`, `manifest-scope-mismatch`, `invalid-settings`, `disabled`, and `not-run`. A separate `path_error` flags locally detectable errors in the optional Shell PATH approval. The command exits successfully when it can produce a report, even when rows contain problems. The audit reads the catalog and manifests. Login checks the authenticated account, remote home, executable builds, and startup files.

```powershell
$audit = & $ctl audit-tool-profiles | ConvertFrom-Json
$audit.result.profiles | Where-Object status -eq 'pin-mismatch'
```

Add `--verify-builds` to verify the pinned SHA-256 and Linux ELF format and architecture of local executables and cached downloads. It checks the architectures declared in each approved manifest. Add `--architecture x86_64` or `--architecture aarch64` to target one architecture, including one absent from the manifest. Each `build_checks` entry reports whether every command has at least one verified build for that architecture. An empty build list means that command has no matching build. Individual builds report `verified`, `missing`, or `error` in manifest order. The check uses the installation budget of 256 MiB per architecture per manifest. It opens no SSH connections and fetches no assets. Login checks remote interpreter and library availability.

```powershell
$audit = & $ctl audit-tool-profiles --verify-builds --architecture aarch64 | ConvertFrom-Json
$audit.result.profiles | Where-Object {
    $_.build_checks | Where-Object { !$_.locally_available }
}
```

In the Windows audit, select a build verification scope and choose **Prepare pinned downloads** on a profile. This caches its HTTPS builds for that scope before you connect, including downloads in custom manifests. w11term rechecks the saved approval and the manifest shown in the audit before fetching, then refreshes the local readiness results. Local executable entries can be checked separately in the same audit.

Use `prepare-tool-profiles` to cache the approved downloads for several saved profiles without launching w11term or connecting to SSH. Name each profile explicitly. Omit `--architecture` to prepare every declared download architecture.

```powershell
& $ctl prepare-tool-profiles --profile East --profile West --architecture aarch64
```

The command reports each profile in request order, with a status of `prepared`, `no-downloads`, or `failed`. A failed profile makes the command exit with code 1 and the JSON report is still available on stdout. Verified downloads remain in the shared cache for retry. The profile catalog stays read-only during preparation.

Use `rollout-tool-profiles` to adopt one revised manifest in multiple saved SSH profiles. Select each profile explicitly. Each must already approve the candidate's bundle name and launcher directory. The preview lists the candidate's SHA-256 and any detectable additions, removals, and build changes. A missing or changed baseline is marked separately. Pinned profiles receive the new manifest hash, and profiles that follow the file keep that setting.

In Windows, open **Settings → Profiles → Audit SSH tool profiles → Roll out tool manifest**. Pick the revision, check the profiles you want to update, and choose **Review selected tool rollout**. **Apply reviewed tool rollout** updates the reviewed selection.

By default, the Windows review checks local files and cached executables for every declared architecture. Expand an architecture to see which commands have verified builds. When a pinned download needs preparation, choose **Prepare candidate x86-64 downloads** or **Prepare candidate ARM64 downloads** to fill the Windows cache and refresh the results. **Check candidate builds** refreshes the review after you repair a local file. The separate apply step saves the profile bindings.

Set **Candidate build requirement** before opening the review to require verified builds for x86-64, ARM64, or every declared architecture. The review shows why Apply is unavailable until each required command has a verified build. Apply rechecks the required files before saving the batch.

From the rollout result, choose **Review tool rollback** to see the manifest paths, pin policies, and file status for each profile. **Apply reviewed tool rollback** restores the previous approvals together. Choose **Save tool rollout receipt** to keep a receipt for later, then reopen it from **Open tool rollout receipt** in the audit. The Windows audit and CLI use the same receipt format. The audit opens receipts for its current profile catalog.

Use the w11term data directory and Windows account that created the receipt to authenticate it and start a new rollback review. Older receipts without authentication and receipts from another data directory or account remain readable as JSON. To restore prior approvals from those receipts, select each original manifest and its affected profiles, then review and apply a new rollout.

```powershell
$rollout = @('rollout-tool-profiles', '--candidate', '.\Fleet revision.json', '--profile', 'East', '--profile', 'West')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.profiles
& $ctl @rollout --review $preview.result.review | Set-Content -Encoding utf8 '.\tool-rollout-reply.json'
```

Use `--profiles CATALOG` to select another catalog. The apply step rechecks the candidate, readable baselines, and selected approvals before writing the entire batch. It changes the manifest bindings in the catalog. The revised tools sync when those profiles open a new ordinary SSH connection.

Add `--verify-builds` to include local executable and cache readiness under `candidate_builds`. Use `--require-ready` to make apply require at least one verified build per command in the chosen scope. Omit `--architecture` to check every architecture declared by the candidate. Pass the same policy and architecture flags for preview and apply. If a build needs repair, prepare its bytes and retry with the same review token while the manifests and saved approvals still match.

```powershell
$rollout += @('--require-ready', '--architecture', 'x86_64')
$preview = & $ctl @rollout | ConvertFrom-Json
$preview.result.candidate_builds
if ($preview.result.candidate_builds.ready) {
    & $ctl @rollout --review $preview.result.review
}
```

To undo the batch, pass the saved apply reply to `rollback-tool-profiles`. It previews only the profiles the rollout changed and uses the catalog recorded in the receipt. The review lists the previous manifest and pin and shows whether the file is available, still matches its pin, and names the approved launcher destination. A reviewed rollback can restore a binding whose old file is missing. The command rejects the batch if a selected approval no longer matches the applied rollout or a reviewed manifest changes before confirmation.

```powershell
$undo = & $ctl rollback-tool-profiles '.\tool-rollout-reply.json' | ConvertFrom-Json
$undo.result.profiles
& $ctl rollback-tool-profiles '.\tool-rollout-reply.json' --review $undo.result.review
```

On an ordinary SSH connect or reconnect, w11term checks the verified endpoint and SFTP home, syncs the approved bundle, and then opens the shell. An unavailable or unconfirmed sync still allows login. The 20-second deadline covers the bundle and PATH work together. The `tool-bundle-sync` event reports the bundle outcome and, when configured, the PATH outcome. Bash and Zsh use the login and interactive startup files. Fish uses one block in the selected `config.fish` and retains the command order of the existing PATH list. An edited block requires a fresh review. Game sessions, durable attachments, and explicit workspace startup commands use their own startup paths. [Fish PATH variables](https://fishshell.com/docs/current/tutorial.html#path)

**More → Command reference** shows the last login sync for the selected SSH connection. Open **Install SSH tools** for the PATH result and any error detail. Manual installs and rollbacks show their own results in the installer and version history.

When the login PATH update is skipped, **Review PATH repair** checks the approved startup files over the current SSH connection. The review shows each file and the current and proposed text for any managed block it would replace. **Apply reviewed PATH repair** validates the review and writes the changes for new shells. Replacement requires one complete marker pair and preserves the text around it. Duplicate or incomplete marker pairs require manual correction.

A manual rollback, addition, or removal pauses automatic bundle updates. To hold the current release, select it in **Bundle versions**, choose **Review update pause**, and then **Pause automatic updates**. The same release stays installed and future SSH logins skip sync for that bundle on the account. To re-enable sync, select the active release marked **Updates paused**, choose **Review update resumption**, and then **Resume automatic updates**. Approved profiles can sync the bundle on their next SSH connection. Installing a different release manually or repairing the current one preserves the pause. This applies to the profile editor, Command reference and CLI. **Disable tool sync** stops automatic updates from that profile.

For scripts, use `preview-tool-bundle-pause NAME SHA256` followed by `pause-tool-bundle-updates NAME SHA256 --review TOKEN`. The pause review applies to the reviewed active release and reports `automatic_sync_paused`. The corresponding resume commands are `preview-tool-bundle-resume` and `resume-tool-bundle-updates`.

```powershell
$resume = (& $ctl --pid 12345 sftp --pane $pane preview-tool-bundle-resume my-tools $activeSha256 | ConvertFrom-Json).result.sftp
& $ctl --pid 12345 sftp --pane $pane resume-tool-bundle-updates my-tools $activeSha256 --review $resume.review
```

### View SSH Health

Open **More → SSH Health** or find **SSH Health** in the command palette while using a connected Linux SSH pane. The sidebar shows the verified endpoint, load averages, and uptime. Expand **CPU** for per-logical-CPU utilization, **Memory** for usage and swap, and **Disk** for the SSH session's mountpoints. CPU utilization appears after two readings. Local filesystem capacity appears when the host can report it.

Select a single numeric PID in a Linux SSH terminal and choose **Find selected PID in SSH Health** in the command palette. The **Processes** view filters the current sample to that exact number. Clear the filter to see other processes. A number can be reused after a process exits, so check the row before choosing **Inspect**. The lookup sends no terminal input and starts no trace.

To see what a supervisor started, select its numeric PID in the terminal and choose **Find children of selected PID in SSH Health**. You can also enter `ppid:42` in **Processes** to show the direct children of PID 42. Add words such as `ppid:42 worker` to narrow the results by name. The tree keeps ancestors visible for context and restores collapsed branches when you clear the filter. If a sample omits parent information, the filter shows the available coverage. Only a reported parent of zero matches `ppid:0`.

In **Services**, type `unit:worker@blue.service` to match a complete systemd unit name. In **Containers**, use `name:web` for an exact Docker name or `id:a1b2` for a full ID or prefix. Names are case-sensitive. An ID prefix shows every match. Combine these filters with ordinary search words, such as `name:web running`. Filtering runs locally on the current list and stays in effect when you refresh it.

If you use **Back** and reopen **Services** on the same SSH connection, Health fetches a fresh list and reapplies your search, status filter and sort order. Closing Health, changing panes or reconnecting resets these choices. Searches in the journal and in Containers stay separate.

The following Docker filters work in **Containers**, including project and service views, and in live usage snapshots and recordings. Combine terms with spaces to require all of them. Type the field names in lowercase.

| Search | Matches |
| --- | --- |
| `state:running` | The exact lifecycle state, independent of the image or container name |
| `health:healthy` | Containers reporting healthy. Other values are `unhealthy`, `starting` and `none` (no health status shown) |
| `attention:true` | Dead, restarting or unhealthy containers. Use `attention:false` for the rest |
| `name:web id:A1B2` | The exact name and a case-insensitive hexadecimal ID prefix |
| `state:running health:unhealthy nginx` | Running containers reporting unhealthy whose inventory text contains nginx |

You can also select a service instance such as `worker@blue.service` or a 12- or 64-digit hexadecimal Docker ID on one visible terminal row. Choose **Find selected service in SSH Health** or **Find selected container in SSH Health** in the command palette. This opens the matching list with an editable filter. Service lookup includes stopped units and keeps your sort order. The selected text stays local. Opening logs, inspecting a row, and changing service state are separate actions.

Select any row under **Top CPU processes** or **Top memory processes** to see that live process’s executable, owner, working directory and arguments. The row stays bound to the SSH pane, connection, PID and process start time. A refresh can change the order without changing the target. **Back to Health** restores the expanded charts. Opening the same inspector from **Processes** still returns to the filtered list.

Use **Refresh process details** in the Health toolbar to take a new reading or retry a failed lookup. Health checks the original connection, PID and process start time on each read. If that PID now belongs to another process, return to the list to inspect it. Refresh keeps the same Back destination.

From process details, **Open process service journal** checks the process start time while resolving its owning systemd system service and opens that unit’s journal. **Back to process details** restores the inspector, including after a failed lookup. If you arrived through **Inspect main process** in a service, return to that service to see its journal.

Health refreshes every five seconds on a separate channel of the pane's existing SSH connection. **Refresh SSH Health** requests another sample. If a probe fails, the last good values remain marked stale. Closing Health or changing panes retires the previous probe and its readings.

Expanding **CPU** or **Memory** also collects process details. Each ranking shows up to ten processes visible to the SSH account. CPU ranks activity between consecutive samples, where 100% is one logical CPU. Memory ranks reported resident memory, which can include pages shared by several processes. Closing both sections stops process collection. A limited scan labels its ranking as partial.

In **Disk**, select a mount to scan its allocated space and rank the immediate directories by size. Select a directory to drill down one level, use **Up** to return to its parent, or choose **Mounts** to switch filesystems. Scans use Bash, GNU coreutils, and `findmnt` on the host. They use the SSH account's read access, stay on the selected filesystem, and run only on request. **Stop disk scan** cancels the request. When a time, output, or access limit interrupts the scan, completed directory results remain visible with a **Partial disk scan** label.

After a complete or partial scan in **Disk** or **Disk I/O**, choose the folder icon **Open scanned directory in Files** to browse it over SFTP. Close Files to return to the same scan and continue navigating. This action is available when Files can use the exact remote path on the same SSH connection.

### Open SSH diagnostics

You can also drop a `.w11diff` onto **Diagnostics overview** or use
**Open saved diagnostic…** to [review a file or pane comparison](#compare-pane-text).

**Recent files** in **Diagnostics overview** remembers the last 12 Linux triage reports, folded CPU profiles, packet captures, or syscall trace sets opened or saved in the Windows app. The list survives app restarts. Use the file actions menu to **Pin** up to 12 entries in a separate section. **Unpin** moves an entry back to recent files. **Copy path** copies the full Windows path. For split syscall traces, **Copy paths** copies one path per line in the original selection order, and reopening loads the same set. Packet captures reopen in the capture panel, where you can choose **Open in Wireshark**. **Forget** removes the entry from the list and leaves the artifact on disk.

**Recent comparisons** remembers the last eight comparisons of saved sources across app restarts. Choose a comparison to reopen its original Before and After files or Working and Failing trace sets. The viewer verifies any associated capture reports when reopening. Open the row's **Comparison actions** and choose **Forget comparison** to remove it from the list and keep its files and their individual history entries.

Choose **Find saved diagnostic…** in the command palette to search pinned and recent files by name, path, artifact type, or pin state. Names support fuzzy abbreviations. The palette's search operators also apply, so `pinned .pcapng$` finds pinned captures or pairs with a matching member. Enter reopens the selected artifact with its saved report or comparison when available. Escape returns to the current view.

Choose **Compare from Diagnostics history…** in the command palette to select two saved files by search. Enter chooses the baseline, then the next search shows other files of that type. Enter opens the comparison and verifies any remembered reports. A split syscall trace stays together as one choice. Escape cancels either step.

When you save a syscall capture report in the viewer, verify a report, or launch with one, the trace's history entry remembers the report path. Reopening the trace or comparing it from history checks the report again. If a remembered report is missing or differs from the trace, the trace opens with a warning and the comparison export records it for that run. Restoring the report or verifying a new one makes its coverage available again.

Choose **Use as baseline** on a saved CPU profile, triage report, or syscall trace. Then choose **Compare with baseline** on another entry of the same kind to open the two files directly in their comparison viewer. The baseline is the Before or Working side. The selection stays in the current window until you replace it, choose **Clear baseline**, or remove the entry from the list.

Open **More → Diagnostics → Diagnostics overview** or search for **Diagnostics overview** in the command palette. The overview shows the connected SSH endpoint for the focused pane and updates when you switch panes. Use its entries to open Linux performance triage, CPU flame graph, packet capture, or the syscall trace viewer. The tools retain their direct command-palette entries.

Use **Back** in the triage, flame graph, or packet capture panel to return to the overview. Open saved reports, folded stacks, and syscall traces even when you have no active SSH connection. Each live capture still has its own target review and start action.

In **Diagnostics overview**, choose **Open saved diagnostic…** or drop files into the labelled area. The overview recognizes `.folded`, `.collapsed`, triage `.json`, `.pcap`, `.pcapng`, `.cap`, `.strace`, and split `name.PID` traces. Select one saved file or all the parts of a single split trace. Each viewer validates the file before adding it to recent diagnostics.

Choose **More diagnostic file actions → Compare saved diagnostics…** to browse for two CPU profiles, Linux triage reports, packet captures, or syscall traces. Pick the baseline first. It becomes **Before** in a CPU, triage, or packet comparison and **Working** in a syscall comparison. For a split trace, select all the files for that run in its dialog. Cancel either dialog to return to the overview. For files already in **Recent files** or **Pinned files**, choose **Use as baseline** on one file, then **Compare with baseline** on another of the same type.

Recent and pinned CPU profiles remember capture reports you save or successfully verify, including reports verified from a comparison. Reopening a profile or comparing it from the list checks the report against the loaded folded stacks again. If the report is missing or no longer matches, the graph or comparison still opens and shows a warning for the affected recording. Use **Verify capture report…** or the corresponding comparison button to associate a replacement report.

Recent and pinned packet captures also remember saved or verified reports. Reopening or comparing entries rechecks each report against the capture before displaying the verified details. If verification fails, the viewer opens the capture and explains which report failed. Open the affected capture and choose **Verify capture report…** to remember a replacement.

Use `w11term.exe` to launch directly into the corresponding offline viewer. Paths can be relative to the working directory or absolute. Repeat `--open-syscall-trace` for all parts of a split trace. A diagnostics-only window uses the full width and starts without opening a terminal or applying the startup profile.

```powershell
.\w11term.exe --open-cpu-profile '.\worker profile.folded'
.\w11term.exe --open-triage-report '.\linux-triage.json'
.\w11term.exe --open-triage-report '.\linux-triage.json' --check pidstat --line 161
.\w11term.exe --open-triage-report '.\linux-triage.json' --check dmesg --stream stderr --line 1
.\w11term.exe --open-health-snapshot '.\ssh-health.json'
.\w11term.exe --open-packet-capture '.\capture.pcapng'
.\w11term.exe --open-syscall-trace '.\run.321' --open-syscall-trace '.\run.322'
```

To start in the comparison view, supply the Before or Working files with the `--open-*` option and the After or Failing files with `--compare-with`. For split syscall traces, repeat the option for each side independently. The viewer adds both sources to recent diagnostics. Use **Back to flame graph**, **Back to report**, **Back to capture**, or **Back to working trace** to return to the baseline.

```powershell
.\w11term.exe --open-cpu-profile '.\before.folded' --compare-with '.\after.folded'
.\w11term.exe --open-triage-report '.\before.json' --compare-with '.\after.json'
.\w11term.exe --open-packet-capture '.\before.pcap' --compare-with '.\after.pcapng'
.\w11term.exe --open-syscall-trace '.\working.321' --open-syscall-trace '.\working.322' --compare-with '.\failing.411' --compare-with '.\failing.412'
```

Use `open-diagnostic` to open files in a running instance. Get the target ID with `list-windows`. The control command preserves desktop focus and returns the window ID, artifact kind, and whether it loaded a comparison. A load error produces a failed reply. Repeat `--file` or `--compare-with` for the parts of a split syscall trace.

#### List saved diagnostics

`w11term-cli list-saved-diagnostics` reads the current user's Diagnostics catalog while the app is open or closed. The JSON reply contains `result.entries` and `result.comparisons`. Each entry gives its `kind`, absolute `paths`, an optional `capture_report`, and `pinned: true` for a pin. Each comparison gives its `kind`, two sets of paths in `sides`, and the corresponding optional paths in `capture_reports`. Index 0 is Before or Working and index 1 is After or Failing. Split traces retain every member path.

Use `--section pinned`, `--section recent`, or `--section comparisons` to select one part of the catalog. Combine it with `--kind KIND` from `open-diagnostic --help` and `--path-contains TEXT` for a case-insensitive literal match on any source or associated capture report path. Each section retains the catalog order. A new or unmatched catalog returns empty arrays. Entries remain listed if their files moved. Opening or comparing the source files performs the normal verification.

```powershell
$reply = w11term-cli list-saved-diagnostics --kind deployment-evidence --section comparisons | ConvertFrom-Json
$comparison = $reply.result.comparisons | Select-Object -First 1
if ($comparison) {
    w11term-cli compare-sftp-deployment-evidence ($comparison.sides[0][0]) ($comparison.sides[1][0])
}
```

For saved SSH Health readings, use `open-diagnostic --window ID --kind health-snapshot --file PATH`. Add `--compare-with AFTER` to compare two snapshots offline. The viewer shows the recorded SSH endpoints and converts the sample times to the viewing machine's Windows time zone.

For a self-contained file from **Save reopenable SSH Health comparison…**, use `open-diagnostic --window ID --kind health-comparison --file PATH` or launch `w11term --open-health-comparison PATH`. The file contains both readings.

For a two-minute history from **Save SSH Health history…**, use `open-diagnostic --window ID --kind health-history --file PATH` or launch `w11term --open-health-history PATH`. The viewer restores the saved charts offline.

Add `--compare-with AFTER` to either command to open a Before and After comparison of two histories. Select a measurement to see local peak times, sample counts, gaps, and both series on a shared scale. Each series ends at its own latest recorded interval.

To open a self-contained comparison, use `open-diagnostic --window ID --kind health-history-comparison --file ARCHIVE` or launch `w11term --open-health-history-comparison ARCHIVE`.

Use `open-diagnostic --window ID --kind health-process-handles --file REPORT` or launch `w11term --open-health-handles REPORT` to inspect a saved open-handle snapshot or a report with an embedded baseline.

Add `--compare-with AFTER` to either command to compare two independently saved handle snapshots offline, with `REPORT` as Before. The recorded SSH endpoint, user, PID, and process start ticks must match. When both samples record a `boot_id`, it must match too. Missing boot IDs are accepted and flagged in the comparison view.

Use `open-diagnostic --window ID --kind health-process-memory --file REPORT` or launch `w11term --open-health-process-memory REPORT` to reopen a **Save process memory report…** file offline. The version 1 `w11term-ssh-process-memory` JSON contains the verified SSH endpoint, PID, Linux start tick, original sample timestamp with its Windows offset, and a `stale` flag. The `reading` field embeds the versioned probe response, preserving its units, unavailable counters, exact cgroup path bytes, and measured zero values.

To capture the same report from a connected Linux pane, run `w11term-cli ssh-process-memory-snapshot --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS [--output-file PATH]`. Get the generation, PID and `start_ticks` from `ssh-health-snapshot --pane ID --processes`. The capture uses the SSH tool channel and leaves the interactive shell and pane focus alone. A changed SSH connection or reused PID fails the capture.

The direct request uses `verb: "ssh-process-memory-snapshot"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, and an optional absolute `output_file`. The reply identifies the pane and connection generation. It includes `report` when no destination is supplied, or `report_path` when it writes a new file. The capture refuses an existing destination.

Use `w11term-cli ssh-process-memory-record` with the same arguments plus `--seconds N` for a history. The direct request uses `verb: "ssh-process-memory-record"` and adds `seconds`. Durations are multiples of five from 5 through 115 seconds. The recording starts immediately and includes a slot at the requested end time. A slot that passes its five-second deadline is saved as `null`. If the process disappears or its PID is reused after a reading, earlier samples are saved and the remaining slots are empty. The report and CLI reply include `termination` with the zero-based `sample_index` and `reason`. Other probe failures and changes to the SSH connection abort the recording before publication. Only one timed Health recording can run per SSH transport. The reply reserves a new file when `output_file` is supplied.

Run `w11term-cli summarize-ssh-process-memory-history FILE [--format json|markdown] [--output-file PATH]` offline. The summary reports the first, peak, and last measured values with scheduled offsets and counts of available readings. Group memory and swap are summarized separately for each exact cgroup path. JSON preserves the offsets in the capture, and Markdown displays the sample times in the viewing machine’s Windows time zone.

Open the same recording in the GUI with `open-diagnostic --window ID --kind health-process-memory-history --file FILE` or launch `w11term --open-health-process-memory-history FILE`. The control reply has `comparison: false`. The viewer shows coverage, first, peak, and last values, and the original counters for a selected sample.

Add `--compare-with AFTER` to either GUI command to compare two saved histories. The control reply has `comparison: true`. Use `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER [--format json|markdown] [--output-file PATH]` for the same comparison offline in a script. Changes use the first, peak, or last measured value on each side. A missing measurement leaves the change unavailable. Group deltas require an exact path and matching SSH endpoints.

To save both histories in one file, choose **Save reopenable memory history comparison…** or run `w11term-cli compare-ssh-process-memory-histories BEFORE AFTER --archive --output-file FILE`. The version 1 archive embeds the two histories, their file names, and the displayed Before/After order. Open it with `open-diagnostic --window ID --kind health-process-memory-history-comparison --file FILE`, launch `w11term --open-health-process-memory-history-comparison FILE`, or supply it as the sole input to the CLI comparison. The control reply has `comparison: true`.

**Export memory history comparison as Markdown…** writes the same report as `compare-ssh-process-memory-histories ARCHIVE --format markdown --output-file FILE`. It includes Before and After source names, recorded endpoint and process identity, sample coverage, and all metric and cgroup sections in the displayed order.

Run `w11term-cli check-ssh-process-memory-histories (BEFORE AFTER | ARCHIVE)` to enforce a maximum increase in peak or ending RSS, PSS, or private swap. Supply at least one whole-byte limit with `--max-rss-peak-increase-bytes` or `--max-rss-last-increase-bytes`. Substitute `pss` or `private-swap` for `rss` to check those measurements. An increase exactly at the limit passes, and a decrease counts as zero increase.

Peak checks use each recording’s maximum measured value. The default requires the selected metric in every scheduled bucket on each side. Use `--min-peak-samples N` with a count from 1 to 24 to compare observed peaks with partial coverage. Ending checks require the metric in the final scheduled bucket on both sides. Earlier gaps are allowed for ending checks.

The versioned `w11term-ssh-process-memory-history-check` JSON includes the readings, source identities, coverage, original sample offsets, and per-limit outcome. Use `--output-file PATH` to save it. Exit **0** means all checks passed, **2** means a sufficiently measured increase exceeded a limit, and **1** means the result was inconclusive or the command failed. A measured breach takes precedence over other inconclusive limits.

In a process memory history comparison, expand **Memory budgets** to enter peak and ending limits in bytes. Leave **Minimum peak samples per recording** blank to require every scheduled sample. Swapping Before and After recalculates the results with the same limits. Each reopened comparison starts with empty fields. **Save memory budget report…** writes the same JSON for passed, exceeded, and inconclusive results.

To compare two readings in a completed or saved recording, choose **Use memory sample as baseline**, select a different measured reading, then choose **Compare memory samples**. The pinned reading is Before, even if it happened later. Gaps cannot be compared. The comparison labels show the scheduled slot number and offset. Swap, filter, or save the displayed pair as a process memory comparison archive. **Back to memory samples** restores the original pin and selection.

With an active SSH pane matching the recording’s host, account and port, **Journal between memory samples…** opens the system, kernel or service journal for the two observation times. The query includes both boundary seconds. It follows the recording order even if you reverse the comparison. The option stays hidden if the clock went backward between those samples, the range exceeds five minutes, or the reports were opened separately. **Back to memory history** returns to the comparison.

In a process memory recording or comparison, **Journal around memory peak…** opens a five-minute system, kernel or service journal window centered on the recorded RSS, PSS, or private swap peak. A comparison lists the matching Before and After peaks separately. The menu requires an active SSH pane with the recorded host, account, and port. **Back to memory history** returns to the same recording or comparison.

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

Add `--compare-with AFTER` to either command to compare two reports with `REPORT` as Before. A successful control reply includes `comparison: true`. Process bytes can be compared across different recorded identities. A cgroup delta requires the same recorded endpoint and the same cgroup or parent path. Unavailable readings and unlimited settings keep their own labels. Local memory events and reclaim counts remain cumulative totals.

Run `w11term-cli compare-ssh-process-memory (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only] [--output-file PATH]` to compare the reports offline. JSON is the default. `--changes-only` hides unchanged rows in either format. `--output-file` writes a new file and returns its path. Markdown uses the viewing machine’s Windows time zone. JSON keeps the original sample offsets.

The JSON kind is `w11term-ssh-process-memory-comparison`, schema version 1. Each section has a stable `id`. Row `metric` values use kernel counter names where available. For example, section `resident` uses `VmRSS` for resident memory, and `cgroup-pressure` uses `some.avg10` for the ten-second stall average. Row observations carry a `kind`, such as `bytes`, `count`, `percent`, or `unlimited`. Missing observations and unavailable deltas are JSON `null`. Byte deltas use an exact integer `magnitude` and a `negative` flag. Pressure deltas use the `percentage-points` unit with a signed `value`. Parent rows include `cgroup_path.base64` to identify the group even when multiple rows share a metric or a path contains non-UTF-8 bytes.

Run `w11term-cli check-ssh-process-memory BEFORE AFTER` or `w11term-cli check-ssh-process-memory ARCHIVE` with one or more limits to check for regressions offline. An increase exactly at a limit passes. If the After value falls, the observed increase is zero.

- `--max-rss-increase-bytes N` and `--max-pss-increase-bytes N` check resident and proportional memory, including samples from different process instances.
- `--max-cgroup-memory-increase-bytes N` and `--max-cgroup-swap-increase-bytes N` check cgroup usage. Both readings must use the same recorded SSH endpoint and exact cgroup path.
- `--max-cgroup-full-increase-pp N` checks the ten-second full memory stall average for the same cgroup scope. It accepts 0 through 100 percentage points with up to two decimal places. The JSON records these check values in hundredths of a percentage point.

The JSON kind is `w11term-ssh-process-memory-check`, schema version 1. It includes both reports’ metadata, their cgroup paths if available, and each check’s limit, readings, observed increase, and outcome. A stale report makes every check inconclusive. An unavailable measurement or a different cgroup scope makes the affected check inconclusive. Exit 0 means all checks passed, exit 2 means an observed increase exceeded a limit, and exit 1 means the result was inconclusive or the command could not read the inputs or write the result. An observed breach takes precedence over other inconclusive checks. Use `--output-file PATH` to write the same JSON to a new file and return its path.

Use **Save reopenable process memory comparison…** in Diagnostics or `w11term-cli compare-ssh-process-memory BEFORE AFTER --archive --output-file PATH` to keep both reports in one file. The `w11term-ssh-process-memory-comparison-archive` JSON (schema version 1) has `before` and `after` entries with a display `name` and a complete validated `report`. The GUI saves the displayed order and includes the full reading even when **Changes only** is active.

Open the archive in Diagnostics, use `open-diagnostic --window ID --kind health-process-memory-comparison --file ARCHIVE`, or launch `w11term --open-health-process-memory-comparison ARCHIVE`. The control reply includes `comparison: true`. Both CLI comparison and budget checks accept the archive in place of the original files.

Use `open-diagnostic --window ID --kind health-process-storage-history --file REPORT` or launch `w11term --open-health-process-storage-history REPORT` to reopen a **Save storage history…** report. It contains the verified SSH endpoint, PID and Linux start time, and 24 five-second buckets. Each observed bucket records the Windows-local sample timestamp, actual elapsed Linux seconds, and separate read and write rates in bytes per second. JSON `null` preserves gaps and unavailable rates. The viewer restores both charts and displays the sample times using the viewing machine’s Windows time zone.

Add `--compare-with AFTER` to either command to show Before and After on a common chart scale. The comparison keeps each report’s process identity, displays the number of measured buckets for each direction, and shows the change between the observed peaks when both exist. Interval rows align by age within each report and keep their individual sample times.

Choose **Save reopenable process storage comparison…** on either comparison view to write both histories in order in one `w11term-ssh-process-storage-comparison-archive` JSON file. The archive embeds the histories and their display names, so it opens after the original files move. Open it from Diagnostics, use `open-diagnostic --window ID --kind health-process-storage-comparison --file ARCHIVE`, or launch `w11term --open-health-process-storage-comparison ARCHIVE`. The control reply includes `comparison: true`.

For a text report from **Save log snapshot**, use `open-diagnostic --window ID --kind health-log --file PATH` or launch `w11term --open-health-log PATH`. The read-only viewer restores the saved scope, pages through the captured log offline, and supports literal or regex search.

Add `--line N` to either command to open one SSH log snapshot at a specific original line. Numbering includes any earlier entries dropped from retained live output. The control request uses a positive integer `line` and echoes the resolved line in a successful reply. If the requested line is unavailable, the command fails with the available range. Open a single snapshot when specifying a line.

Use `--at-time TIME` with either command to open the earliest captured timestamp at or after that instant. The lookup uses absolute timestamps, even when entries are out of order. Equal timestamps select the first entry in file order. Use RFC 3339 or Windows-local `YYYY-MM-DD HH:MM[:SS]`. Include an offset when the local hour repeats. The command skips entries without a recognized leading timestamp and offset, and fails if the snapshot has no qualifying entry.

Send the time as the optional `at_time` string on a direct control request. Specify one snapshot and choose between `line` and `at_time`. A successful timed open returns the resolved original `line` and its `timestamp` in RFC 3339 with the Windows client's offset at that instant.

For a reopenable SSH log comparison saved as one `.w11log` file, use `open-diagnostic --window ID --kind health-log-comparison --file PATH` or launch `w11term --open-health-log-comparison PATH`. The control reply reports `comparison: true`. The file includes both original snapshots in the saved Before and After order.

To open a source directly, launch `w11term --open-health-log-comparison pair.w11log --side after --line 42`. Choose `before` or `after` from the saved order. Use the original line number returned by `search-ssh-log`, substitute `--at-time TIME` for a timestamp, or omit both to browse the complete source. **Return to SSH log comparison** restores the pair. Recent diagnostics keeps the archive path.

In an existing window, use `w11term-cli open-diagnostic --window ID --kind health-log-comparison --file pair.w11log --side after --line 42`. A successful reply includes `side` and, for a targeted entry, the resolved original `line`. With `--at-time TIME` the reply also includes the resolved `timestamp` with the Windows client's UTC offset at that instant. Pass an explicit offset to select a repeated local hour.

For a Linux triage comparison bundle, use `open-diagnostic --window ID --kind triage-comparison-bundle --file PATH` or launch `w11term --open-triage-comparison PATH`. The control reply reports `comparison: true`.

#### List and inspect systemd timers

Select a timer instance such as `backup.timer` on a single row of a Linux SSH terminal and choose **Find selected timer in SSH Health** in the command palette. The timer list opens with an editable `unit:backup.timer` filter. The name stays on the client. The lookup reads the inventory without inspecting or running the timer.

Use `unit:` for an exact, case-sensitive timer name. Other words match the name, activated units or file state without regard to case. Combine them to narrow the list, for example `unit:backup.timer disabled`. Clear the filter to see all available timers.

Use `w11term-cli ssh-health-timers --pane ID` to read the loaded schedule and installed timer files on a connected Linux pane. Add `--loaded-only` for just the schedule. The reply includes the pane, verified SSH `endpoint`, `connection_generation`, and `timers`. Each timer provides its `unit`, `listed_in_schedule`, `inspectable`, `unit_file_state`, `next`, `last`, and configured `activates` when reported by the manager. `installed_complete` is true for a complete installed listing, false if only the loaded list could be retrieved, and null when you requested just the loaded list.

Run `w11term-cli ssh-health-timer --pane ID --timer UNIT` for the exact unit's runtime state, rules, settings, and configuration paths. The reply includes `calendar_rules` in selection order. Add `--calendar-rule NUMBER` for up to five upcoming matches of one rule, numbered from 1. The timer host evaluates the rule and the reply reports its `expression` and `occurrences` in `calendar_preview`. All timestamps use RFC 3339 with the Windows client's offset at each instant. A missing schedule timestamp is null.

Both commands accept `--connection-generation N` to pin the authenticated connection. They use separate SSH channels and leave terminal focus and the sidebar alone.

```powershell
$reply = w11term-cli ssh-health-timers --pane 4 | ConvertFrom-Json
if ($reply.ok) {
    w11term-cli ssh-health-timer --pane 4 --connection-generation $reply.result.connection_generation `
        --timer apt-daily.timer --calendar-rule 1
}
```

Direct requests use `verb: "ssh-health-timers"`, `pane`, and optional `connection_generation` and `loaded_only`. The `ssh-health-timer` request takes `pane`, `unit`, and optional `connection_generation` and `calendar_rule`.

#### List systemd service runs

Run `w11term-cli ssh-health-service-runs --pane ID --service UNIT` to discover invocation IDs on a connected Linux SSH pane. Use a literal `.service` name or a specific instance such as `worker@blue.service`. An optional `--connection-generation N` pins the query to the authenticated connection returned by `wait-ssh-connected`. The query uses a separate SSH channel and leaves the terminal and sidebar alone.

The reply gives `pane`, `unit`, `connection_generation`, and up to 20 `runs`, newest first. Each run has an `invocation_id` and `first_entry` and `last_entry` timestamps with microsecond precision and the Windows client's offset at each instant. These are journal entry times. `scanned_records` is null for systemd's invocation index or the number of journal records searched on hosts that use the bounded metadata scan. A `limited` value of true means earlier runs or entries may be available. An empty `runs` array means no invocation was found in the queried records.

```powershell
$reply = w11term-cli ssh-health-service-runs --pane 4 --service worker.service | ConvertFrom-Json
if ($reply.ok -and $reply.result.runs.Count -gt 0) {
    $runs = $reply.result
    w11term-cli ssh-health-log --pane 4 --connection-generation $runs.connection_generation --service $runs.unit --invocation $runs.runs[0].invocation_id --output-file latest-run.txt
}
```

The direct request uses `verb: "ssh-health-service-runs"`, `pane`, `unit`, and optional `connection_generation`.

#### Compare live systemd service runs

Pass two invocation IDs to `compare-ssh-service-runs`. By default both reads use the pane and unit named by `--pane` and `--service`. Select another connected pane with `--after-pane ID` and, when the unit names differ, use `--after-service UNIT`. Both reads use the same severity threshold. Each side defaults to the latest 200 matching entries with a 256 KiB output limit.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before 89abcdef0123456789abcdef01234567 --after 0123456789abcdef0123456789abcdef `
  --connection-generation 7 --severity warning --output-file worker-runs.w11log
w11term-cli compare-ssh-logs worker-runs.w11log --category all
```

To compare a working host in pane 4 with a peer host in pane 9, supply the generation from each pane's own `ssh-health-service-runs` or `wait-ssh-connected` reply. Omit either generation to use that pane's current authenticated connection. When both sides use one pane, the command pins both reads to the same connection.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker@blue.service `
  --before $baselineId --connection-generation $baselineGeneration `
  --after-pane 9 --after-service worker@green.service --after $peerId `
  --after-connection-generation $peerGeneration --severity warning --output-file hosts.w11log
```

Use `--before-from TIME --before-until TIME` and `--after-from TIME --after-until TIME` to set either side's window independently. Each window includes its start and excludes its end at whole-second resolution. Plain dates and times use the Windows client's time zone. Include an explicit offset for a repeated hour. Each ranged capture has a 30-second deadline and a 128 MiB output limit. You can compare the same invocation in two different windows. If the pane, service, and window all match, choose distinct invocation IDs.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before $baselineId --after $peerId --severity warning `
  --before-from '2026-11-01T01:30:00-07:00' --before-until '2026-11-01T01:35:00-07:00' `
  --after-from '2026-11-01T01:30:00-08:00' --after-until '2026-11-01T01:35:00-08:00' `
  --output-file repeated-hour.w11log
```

Use `--first 1m` to capture equal-length windows starting at each invocation's first listed journal second. Durations accept positive whole seconds, minutes, hours, or days, such as `30s`, `5m`, or `1h`. Both invocations must appear in the bounded listings returned by `ssh-health-service-runs`. Journal retention or the listing scan can make the first listed entry later than the service start. For older invocations outside the listing, use explicit windows. Use either `--first` or explicit bounds.

```powershell
w11term-cli compare-ssh-service-runs --pane 4 --service worker.service `
  --before 0123456789abcdef0123456789abcdef --after ffffffffffffffffffffffffffffffff `
  --first 1m --output-file worker-startup.w11log
w11term-cli check-ssh-logs worker-startup.w11log --filter 'dependencies ready' --max-delay-ms 250 --max-missing 0
```

The command saves a new `.w11log` bundle atomically once both captures succeed. Its JSON receipt includes `pane`, `connection_generation`, `unit`, `before`, `after`, `after_pane`, `after_connection_generation`, `after_unit`, `severity`, and the absolute `path`. For `--first`, it also includes `first_seconds` and the resolved `before_range` and `after_range`. The bundle records each SSH endpoint and can be opened in Diagnostics or checked offline with `compare-ssh-logs` and `check-ssh-logs`.
The receipt includes `before_range` or `after_range` for each side with an explicit window. The saved comparison displays that side's bounds in the Windows client's time zone.

The direct request uses `verb: "compare-ssh-service-runs"`, `pane`, `unit`, `before`, `after`, and an absolute `output_file`. It also accepts `connection_generation`, `after_pane`, `after_connection_generation`, `after_unit`, and `severity`, which defaults to `all`. Use optional `before_range` and `after_range` objects with `from` and `before` in absolute Unix seconds. For matched windows, send a positive `first_seconds` and omit both explicit ranges.

#### Capture SSH log snapshots

Run `w11term-cli ssh-health-log --pane ID --output-file PATH` against an already connected Linux SSH pane. It reads through a separate SSH channel and leaves focus and the sidebar alone. Use `--connection-generation N` to pin the request to the authenticated connection from `wait-ssh-connected`. The command writes a new UTF-8 snapshot atomically and returns `pane`, `connection_generation`, `endpoint`, `source`, and `snapshot_path`. Existing files are protected.

A recent SSH journal or Docker container snapshot retains up to 256 KiB from the newest lines within a 16 MiB transfer limit. The saved header records omissions so searches and comparisons can account for the reduced coverage. When lines were omitted, the reply also includes `dropped_lines` for earlier lines and `some_lines_shortened` for omissions at the end. A failed or interrupted command still returns an error.

The default source is the system journal. Use `--kernel` for kernel records, `--service UNIT` for a specific systemd service, `--timer UNIT` for a concrete systemd timer, or `--container FULL_ID` for Docker. All journal sources accept `--boot BOOT_ID` and `--severity all|notice|warning|error|critical`. Supply the 32-digit hexadecimal ID from the journal or the hyphenated `boot_id` from an SSH Health capture. The snapshot records the ID in hexadecimal without hyphens.

Add `--invocation ID` to `--service UNIT` to capture one systemd service run. Use the nonzero 32-digit hexadecimal invocation ID from SSH Health service details. Boot, severity, and time or command ranges also apply to an invocation capture. The saved snapshot and its receipt identify the unit and invocation.

The default query asks for the latest 200 entries. Supply both `--from` and `--before` for an inclusive start and exclusive end. A range has a 30-second deadline and a 128 MiB output limit. Plain dates and times use the Windows client's time zone. Include an offset for an hour that occurs twice. Recognized log timestamps and both range bounds carry the offset Windows applied at each instant. Use `--original-timestamps` to keep the server's log entry timestamps.

Use `--last DURATION` for an elapsed window such as `30s`, `15m`, `2h`, or `1d`. Days are 24 elapsed hours. Use `--today` to start at the beginning of the Windows client's local calendar day. Both options include the current second and save the resolved range in the snapshot. Choose one range option per capture.

For a completed shell command, use `--command-id ID` with the pane and connection generation returned by `list-commands` or `wait-command`. w11term captures the whole seconds containing the command's recorded start and finish and includes `command_id` in its receipt. It uses the Windows client's observed command times, so its clock and the server's log clock should agree. The command must still be retained and have a recorded start time. Use either a command ID or explicit range bounds.

```powershell
w11term-cli ssh-health-log --pane 4 --journal --severity warning --output-file recent.txt
w11term-cli ssh-health-log --pane 4 --journal --severity warning --last 15m --output-file last-15m.txt
w11term-cli ssh-health-log --pane 4 --kernel --severity error --last 15m --output-file kernel.txt
w11term-cli ssh-health-log --pane 4 --timer apt-daily.timer --last 1h --output-file timer.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --today --output-file today.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --invocation 0123456789abcdef0123456789abcdef --severity warning --output-file run.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --boot 9bad41f7-3825-4cc5-b7e9-28eba53a1615 --output-file previous-boot.txt
w11term-cli ssh-health-log --pane 4 --service worker.service --from '2026-11-01 01:30:00 -07:00' --before '2026-11-01 01:30:00 -08:00' --output-file fallback.txt
w11term-cli ssh-health-log --pane 4 --connection-generation 2 --command-id 37 --service worker.service --output-file deploy-37.txt
```

The direct request uses `verb: "ssh-health-log"` with `pane`, optional `connection_generation`, an absolute `output_file`, and `options`. The `options.source` object has a `kind` of `journal`, `kernel`, `service`, `timer`, or `container`. The `service` and `timer` sources require `unit`. A service also accepts optional `invocation`. The `container` source requires `id`. All journal sources accept optional `boot` and `severity`. The optional `options.range` object takes absolute Unix seconds in `from` and `before`. The CLI resolves `--last` and `--today` into this same object. To use a command, pass `command_id` and `connection_generation` on the request and omit `options.range`. The optional `options.original_timestamps` defaults to false.

#### Wait for a new SSH log line

`w11term-cli wait-for-ssh-log --pane ID [--connection-generation N] [--journal | --kernel | --service UNIT | --timer UNIT | --container FULL_ID] [--severity LEVEL] [--invocation ID] [--regex] [--match-case] [--original-timestamps] [--timeout SECONDS] [--output-file PATH] [--] PATTERN`

Use this for a new event on an already connected SSH pane. The request opens a separate tool channel with zero initial history. It never types into the terminal. Use `ssh-health-log` to check for an event that may already have happened. A wait can only observe events after the remote follow command starts.

```powershell
$hit = w11term-cli wait-for-ssh-log --pane 4 --service worker.service --regex --timeout 90 --output-file job.txt 'started job [0-9]+' | ConvertFrom-Json
if (!$hit.ok) { throw $hit.error }
$hit.result.line
w11term --open-health-log $hit.result.snapshot_path --line $hit.result.line_number
```

With `--output-file`, the snapshot ends at the first matching entry, even when more lines arrived in the same packet. It includes preceding lines received during the wait, up to 2,000 lines and 256 KiB in total. It uses the regular SSH log snapshot format for offline search, comparison and bookmarks. Choose a new file in an existing directory. A timeout creates no snapshot. Direct pipe requests use an absolute `output_file`. The reply adds `snapshot_path`, `dropped_lines` and `some_lines_shortened`.

The default source is the system journal. Journal sources accept the severity levels used by `ssh-health-log`. Only a service accepts an invocation ID. Boot IDs, completed commands and historical time ranges are excluded. For a container use its full ID. Timestamped Docker standard error counts as log output. The pattern stays on Windows. Search uses Windows local timestamps and case-insensitive literal matching by default. It skips entries shortened at the 16 KiB live line limit.

The pipe verb is `wait-for-ssh-log`. Supply `pane`, `source` (as in `ssh-health-log`) and `pattern`. Optional fields are `connection_generation`, `regex`, `match_case`, `original_timestamps` and `timeout_seconds` (1–3600, default 30). The reply includes the pane, connection generation, source, timestamp preference, first matching `line`, one-based `line_number` since this wait started and zero-based `match_start_byte` in that UTF-8 line. Timeout, stream failure and a changed connection return an error.

#### Search a saved SSH log

`w11term-cli search-ssh-log FILE [--side before|after] [--exact-message [--group-regex PATTERN | --clear-grouping]] [--regex] [--match-case] [--original-timestamps] [--from TIME] [--before TIME] [--after-line N] [--limit N] [--context N] [--] TEXT` reads one saved SSH log offline, including Compose snapshots and snapshots from the SFTP full-log viewer. It searches the same text as the viewer, using case-insensitive literal matching and the Windows client's local time zone by default. Use `--original-timestamps` to search the timestamps as saved in the file. Use `--` before search text that starts with `--`.

For a saved comparison, run `w11term-cli search-ssh-log pair.w11log --side after --context 3 'request failed'`. Choose `before` or `after` in the order stored in the archive. This works even if both snapshots have the same filename or the originals are unavailable. The result adds `archive.side`, `archive.file_name` and `archive.grouping_regex`. Searches use the selected snapshot’s original entries. Neither matching nor context crosses into the other snapshot or an attached watch. Use the same side when resuming with `--after-line`.

To view the first match in an open window, set `$windowId` from `list-windows` and run

```powershell
$pair = 'pair.w11log'
$search = w11term-cli search-ssh-log $pair --side after --limit 1 'request failed' | ConvertFrom-Json
if ($search.ok -and $search.result.matches.Count) {
    w11term-cli open-diagnostic --window $windowId --kind health-log-comparison --file $pair `
        --side $search.result.archive.side --line $search.result.matches[0].line
}
```

Use `--exact-message` with the `message` from a comparison row. It removes recognized leading timestamps, applies the comparison’s grouping rule to each source entry, and compares the entire result case-sensitively. A `*` in the supplied message is literal. Returned lines and context keep the original values that grouping replaced. You can use an empty string for an empty message.

```powershell
$pair = w11term-cli compare-ssh-logs pair.w11log --category frequency | ConvertFrom-Json
$key = $pair.rows[0].message
w11term-cli search-ssh-log pair.w11log --side after --exact-message --context 2 -- $key
```

For a standalone snapshot or to override the saved rule, add `--group-regex PATTERN`. Use `--clear-grouping` to ignore a saved rule. The response records the applied rule in `exact_message.grouping_regex`, or `null` when grouping is off. Omit `--regex` and `--match-case` in this mode. `--original-timestamps` controls how returned lines look and leaves message matching unchanged.

```powershell
$search = w11term-cli search-ssh-log journal.txt --regex 'request .* failed' | ConvertFrom-Json
if ($search.result.match_count -gt 0) {
    w11term --open-health-log journal.txt --line $search.result.matches[0].line
}
```

The JSON reply's `result` gives the source `endpoint` and `source`, `retained_lines`, `dropped_lines`, and `shortened` from the saved capture. `oversized_lines` counts the retained lines over the viewer's 64 KiB search limit. Those lines are skipped. Each row in `matches` has `line` and `text`. Line numbers include earlier omitted lines when the snapshot has an exact dropped count. The rows run in original file order.

`match_count` counts all matching lines after the optional exclusive `--after-line` cursor. The response returns up to 50 rows by default. Set `--limit` between 1 and 200. If more rows remain, pass `next_after_line` as `--after-line` with the same file and search options. Otherwise the cursor is null. A search with zero matches exits successfully. Input and read errors exit with code 1 and a JSON error on stderr.

Use `--context N` to include 1 to 20 lines before and after each returned match. The optional `context` array contains excerpts with `first_line`, `last_line`, and ordered `lines`. Excerpts on the same results page are combined when they overlap or touch. Each line includes `line`, `text`, `matched`, and `shortened`. Only matches returned in this page's `matches` array have `matched: true`. Surrounding lines can extend across the paging cursor and may reappear on another page. Excerpts stop at the edges of the capture.

Excerpt text uses the selected timestamp format and is limited to 2 KiB per line, with an ellipsis and `shortened: true` if clipped. Lines over the search limit can appear as shortened context. The `matches` array and `next_after_line` keep their usual format. A search without matches returns an empty `context` array when requested.

Use an inclusive `--from TIME`, an exclusive `--before TIME`, or both to limit matches to an incident window. Enter a Windows-local time such as `2026-11-01 03:15`, or give an offset to distinguish repeated local hours. Each entry is compared by its leading timestamp with an explicit offset, regardless of its display format. Lines without a recognized timestamp can still appear in context, as can surrounding lines outside the window.

With either bound, the per-file result includes `time_window`. Its `from` and `before` fields give the resolved bounds in Windows local time, with `null` at an open end. `lines_in_window` and `untimestamped_lines` describe the full retained capture, including any oversized lines. The match count and cursor still apply to searchable lines after the cursor within the window.

#### Find gaps between matching entries

Use `--gaps` with `search-ssh-log` or `search-ssh-logs` to rank intervals in file order. For example, look for the longest pauses between heartbeats and open the entry where the longest pause ended.

```powershell
$log = 'service.txt'
$report = w11term-cli search-ssh-log $log --gaps --limit 5 'heartbeat' | ConvertFrom-Json
$gaps = $report.result.gaps.longest
$gaps | Format-Table from_line, to_line, from_time, to_time, elapsed_ms
if ($gaps.Count) { w11term --open-health-log $log --line $gaps[0].to_line }
```

The optional `gaps` section covers **all** matches in the search scope, including those beyond the returned page. `--limit` bounds both the normal match list and the separate `longest` ranking. `--after-line` starts a new scope. Each gap includes the one-based `from_match` within that scope, both original line numbers, both timestamps in the Windows time zone and the elapsed whole milliseconds. Ties favor the earlier pair. The regular match rows, context and cursor stay in file order.

`measured` counts usable intervals. The search counts intervals containing a skipped oversized line as `interrupted`, intervals with an untimed endpoint as `missing_timestamps` and those where the second time is earlier as `reversed_timestamps`, in that order of precedence. These intervals never enter the ranking. Other messages between matches can still occur during a gap. A batch search ranks each file separately. The chronological `--timeline` mode cannot be combined with `--gaps`.

#### Exchange saved SSH log bookmarks

The bookmark commands work offline and share the Windows viewer's local bookmark store. Share a `.w11bookmarks` file alongside the saved log.

```powershell
w11term-cli list-ssh-log-bookmarks 'web journal.txt'
w11term-cli export-ssh-log-bookmarks 'web journal.txt' --output-file incident.w11bookmarks
w11term-cli import-ssh-log-bookmarks 'copied journal.txt' incident.w11bookmarks
```

Use `--side before` or `--side after` with a saved comparison. The CLI reads only the selected snapshot for the digest and line count. A bookmark file for a standalone snapshot works with its identical copy in the archive, even if both logs have the same filename. The reply adds `archive.side`, `archive.file_name` and `archive.grouping_regex`.

```powershell
w11term-cli import-ssh-log-bookmarks pair.w11log --side after incident.w11bookmarks
w11term-cli list-ssh-log-bookmarks pair.w11log --side after
w11term-cli export-ssh-log-bookmarks pair.w11log --side after --output-file review.w11bookmarks
```

Successful JSON replies include the snapshot's SHA-256 as `snapshot_sha256`. The list returns `bookmarks` with each original `line` and `label`. An empty list succeeds. Export requires at least one bookmark and returns the new file's `path` and `bookmark_count`. An existing destination is preserved.

Import accepts byte-identical copies under different filenames. Its receipt reports `added`, `unchanged`, `conflicts`, and the resulting `bookmark_count`. A conflicting local label stays in place. A mismatched snapshot or bookmark outside the retained line range fails before updating the local store.

#### Build a timeline from saved SSH log bookmarks

In **Diagnostics → More diagnostic file actions**, choose **Build SSH log bookmark timeline…**, select up to 32 saved snapshots, and save the timeline. The CLI builds the same report offline.

```powershell
w11term-cli build-ssh-log-bookmark-timeline 'web journal.txt' 'database journal.txt' --output-file incident.w11timeline
w11term --open-health-log-timeline incident.w11timeline
```

The report includes labels, excerpts, and original line numbers for the bookmarks that match the selected snapshots' SHA-256 fingerprints. Byte-identical copies contribute one set of bookmarks. Timestamped entries run in chronological order. Entries without a timestamp follow in source and line order. The receipt includes `path`, `bookmark_count`, `source_count`, and `untimestamped`.

Choose **Open original log line** to see the entry in context. Opening or relinking a source verifies its saved fingerprint. Choose **Export → Save as Markdown…** to share the recorded bookmark entries, or **Save portable bundle…** in the same menu to share the timeline with its source snapshots.

#### Search several saved SSH logs

`w11term-cli search-ssh-logs SNAPSHOT... [--regex] [--match-case] [--original-timestamps] [--from TIME] [--before TIME] [--limit N] [--context N] [--timeline [--after-entry TOKEN] [--output-file PATH]] [--] TEXT` applies a single search to up to 32 saved logs offline. List the snapshot paths before the search options. In file order, the match limit and context apply separately to each capture.

```powershell
$search = w11term-cli search-ssh-logs 'web journal.txt' 'app-log.txt' --from '2026-11-01 03:15' --before '2026-11-01 03:45' --regex --limit 5 --context 2 'request .* failed' | ConvertFrom-Json
$hit = $search.result.files | Where-Object { $_.matches.Count -gt 0 } | Select-Object -First 1
if ($hit) {
    w11term --open-health-log $hit.path --line $hit.matches[0].line
}
```

`result.files` lists each supplied `path` in input order, with the same matches, context, and coverage fields as the single-file search. A failed file has a `path` and an `error`. The command keeps searching later files. The completed report is written to stdout with `result.failed_files` and the total `result.match_count` from successful searches. Any failed file sets `ok` to false and exits with code 1. An invalid query or option exits with code 1 and reports the error on stderr before opening files.

To continue a truncated result, run `search-ssh-log` on that file with its `next_after_line` as `--after-line`.

Use `--timeline` to merge the matches chronologically across the captures. The limit applies to the merged result. `result.timeline` contains the Windows-local `timestamp`, source `path`, zero-based `file_index` into `result.files`, original `line`, and displayed `text` for each hit. Entries with equal instants follow input file order and then original line order, even when the source file itself is out of order.

`result.files` gives coverage and match counts for the timeline search. Entries without a recognized timestamp are counted in each file's `time_window.untimestamped_lines`. Use the reported path and line to reopen a hit with its surrounding entries. If more results remain, repeat the command with the same file order and search options and pass `result.next_after_entry` verbatim to `--after-entry`.

Combine `--timeline` and `--context N` to include excerpts around the current timeline page in each file's `context` array. Nearby entries stay in original line order, including stack traces without timestamps and lines outside the incident window. Overlapping or adjacent excerpts from the same file are combined. Only hits on the current timeline page have `matched: true`. A file with no hits on that page has an empty `context` array.

Add `--output-file incident.w11timeline` to save the current timeline page and its requested context as a reopenable report. The command prints a JSON receipt with the absolute `result.path` and preserves any existing file at that destination. If some sources failed, the report contains their errors and the command exits with code 1.

Open the report with `w11term --open-health-log-timeline incident.w11timeline`, **Open saved diagnostic…**, or the control command `open-diagnostic --kind health-log-timeline --file incident.w11timeline`. You can inspect the saved context without the original snapshots. **Open original log line** uses the recorded source path and line number.
Reports with stored search options offer **Continue SSH log search** when more hits remain. Continuation uses the
original source order, query, match options, time bounds, and context size. It verifies the last saved line's
position and timestamp in the original snapshot before returning later hits. In **Timeline sources**, use
**Locate…** to select a moved snapshot. w11term checks its SSH source, retained coverage, and the report's
saved entries for that file. **Export → Save relinked copy…** saves the updated locations in a separate report.

Use `resume-ssh-log-timeline REPORT [--limit N] [--output-file PATH]` to continue a saved search from a script.
It uses the same cursor and source checks as Diagnostics and defaults to 50 hits per page. Without an output
path, stdout is the full versioned JSON report. With a new output path, the JSON receipt includes
`result.path`, `result.returned_hits`, and `result.has_more`.

```powershell
$next = w11term-cli resume-ssh-log-timeline 'incident.w11timeline' --limit 50 --output-file 'incident-next.w11timeline' | ConvertFrom-Json
if ($next.ok -and $next.result.has_more) {
    w11term-cli resume-ssh-log-timeline $next.result.path
}
```

An unavailable non-cursor source is recorded as a file error, and the partial page is returned with exit code 1.
An exhausted report, unusable saved settings, or an unverifiable cursor produces an error before a new report
is written.

Reopening a timeline keeps its saved entries available. To read a file linked by the report, w11term requires a
regular file on a local Windows drive with no symbolic links or junctions in the path. The same check covers
adjacent bookmark files. Use **Locate…** or the CLI relink command to select a local copy of a missing snapshot.

Use `relink-ssh-log-timeline REPORT --source INDEX SNAPSHOT [--source INDEX SNAPSHOT ...] --output-file PATH`
to update moved snapshot paths before continuing from a script. Use the zero-based index from `result.files`
or `file_index` on a timeline hit. Every replacement must pass the SSH source, coverage, and saved-hit
checks before the command publishes the new report. The receipt includes the updated source indices and paths
in `result.sources`, the report's `result.failed_files`, and `result.has_more`.

```powershell
$linked = w11term-cli relink-ssh-log-timeline 'incident.w11timeline' --source 0 'new location/journal.txt' --source 1 'new location/application.txt' --output-file 'incident-relinked.w11timeline' | ConvertFrom-Json
if ($linked.ok -and $linked.result.has_more) {
    w11term-cli resume-ssh-log-timeline $linked.result.path
}
```

Choose **Export → Save as Markdown…** in the timeline header to write a report with entry times, bookmark labels, original line numbers, and any saved context. The report identifies snapshots by filename and source number. It uses the Windows client's time zone for entry times and identifies when the saved search has more results.

```powershell
w11term-cli export-ssh-log-timeline-markdown incident.w11timeline --output-file incident.md
```

Omit `--output-file` to print Markdown to stdout. With a destination, the CLI saves a new report and returns its path in JSON.

Pass `--filter QUERY` for the same matching entries and source references as the viewer's **Save matching entries as Markdown…**. Combine terms, abbreviate bookmark labels and source names, use `^` for a prefix, or exclude a term with `!`. The filter runs over every entry saved in the report. A filter with zero matches produces a valid Markdown report showing a count of zero.

```powershell
w11term-cli export-ssh-log-timeline-markdown incident.w11timeline --filter 'timeout !retry' --output-file incident-timeouts.md
```

Use `correlate-ssh-log-timeline REPORT --entry N` to check every saved source at a timestamped hit. Pass the displayed one-based entry number, including the offset in a continued report. The command verifies each source and searches its full saved capture for the earliest timestamp at or after the selected hit.

```powershell
$related = w11term-cli correlate-ssh-log-timeline 'incident.w11timeline' --entry 13 | ConvertFrom-Json
$related.result.sources | Select-Object source, status, line, timestamp, delta_ms, text
```

`result.anchor` identifies the selected entry. `result.sources` follows the report's source order. A `matched` source includes the original line number, the timestamp, the elapsed milliseconds from the anchor, and up to 2 KiB of captured text. Timestamp fields use the Windows client's time zone. A `no_entry` source includes its latest recognized timestamp, or `null` if it has no timestamped entries. An `unavailable` source includes an error. The CLI returns exit code 1 and includes the partial results when any source is unavailable.

Choose **Export SSH log source comparison as Markdown** in the comparison header to share the anchor, matched excerpts, timing offsets, and coverage. The Markdown lists source filenames, SSH endpoints, and log names. For a script, use `--format markdown`. The optional `--output-file PATH` saves either format and returns a JSON receipt, including for a partial comparison.

```powershell
w11term-cli correlate-ssh-log-timeline 'incident.w11timeline' --entry 13 --format markdown --output-file 'source-comparison.md'
```

Choose **Export → Save portable bundle…** to save a report and its original snapshots.
Select **Include saved bookmarks** in the Save dialog to include local bookmark labels and original line numbers for the bundled snapshots.
Open the bundle with **Open saved diagnostic…** or drop it in Diagnostics, then choose a folder. w11term creates a
new subfolder there and opens the restored timeline. The window shows verification and copy progress. Choose
**Cancel** before the finishing step to stop the operation and discard its temporary files.

Use `pack-ssh-log-timeline` to carry the timeline and its original snapshots in one `.w11timelinebundle` file.
Packing requires the full set of original snapshots or verified replacements. Unpacking checks the stored
checksums and restores the snapshots in source order with a timeline that can be opened in Diagnostics.

```powershell
w11term-cli pack-ssh-log-timeline incident.w11timeline --output-file incident.w11timelinebundle
$restored = w11term-cli unpack-ssh-log-timeline incident.w11timelinebundle --output-dir 'restored incident' | ConvertFrom-Json
w11term --open-health-log-timeline $restored.result.report
```

The unpack receipt includes the new `result.directory`, `result.report`, and the ordered `result.sources`
paths. Choose a new directory in an existing parent folder.

Use `--include-bookmarks` after the output path to include saved bookmarks in a CLI export. Restore verifies each bookmark file against the corresponding snapshot's SHA-256 and retained lines, then writes it next to that snapshot as `snapshot-NN.w11bookmarks`. When bookmarks are included, `result.bookmark_files` lists each `snapshot`, bookmark file `path`, and `bookmark_count`. In the saved timeline, expand **Timeline sources** and choose **Import bookmarks** for a snapshot with a matching bookmark file. Import reports added bookmarks, matching labels, and local labels kept. Scripts can add the same labels with the offline import command. [Offline bookmark commands](#exchange-saved-ssh-log-bookmarks)

#### Find the first difference in SSH log order

Use `w11term-cli compare-ssh-logs before.txt after.txt --first-difference` or `w11term-cli compare-ssh-logs incident.w11log --first-difference` to check the sequence of retained entries, including repeats. The scan stops at the first mismatch or the end of either sequence. It strips recognized leading timestamps and applies the comparison's message grouping before comparing messages exactly. Reordering can produce a difference even when all message counts match.

The JSON report gives `matched_pairs` and `equal`. Each of `before` and `after` includes the source filename, dropped line count, original `previous_line` of the last matched pair if any, and the first mismatched `entry` with its original `line`, saved `text` and normalized `message`. A null entry means that side ran out of matching lines. Both are null for equal sequences. The result covers retained lines only. A line over 64 KiB encountered during the scan fails the comparison.

Use `--filter TEXT` with optional `--regex` and `--match-case` to select messages independently in each log. The report records the filter and `grouping_regex`. You can override grouping with `--group-regex PATTERN`, clear saved grouping with `--clear-grouping`, reverse the roles with `--swap`, or save the JSON with `--output-file PATH`. Archive members keep their stored `archive_side` even when swapped. Use that side and the original line when opening the source.

```powershell
$file = 'incident.w11log'
$diff = w11term-cli compare-ssh-logs $file --first-difference | ConvertFrom-Json
if ($diff.after.entry) {
    w11term --open-health-log-comparison $file --side $diff.after.archive_side --line $diff.after.entry.line
}
```

#### Compare elapsed time between matching log entries

The `--first-difference` report also includes `step_timing`. It measures gaps between consecutive matching entries up to the first difference, even when both logs have the same message counts and order. Each gap uses the timestamps in its own log, so the two runs can start on different dates. This also works with snapshots that have no recorded capture start time.

Step 1 runs from matched pair 1 to pair 2. A filter selects the entries before numbering the steps. The reported gaps include any time spent between the selected entries. An interval between two log lines does not establish the duration of a particular function.

- `comparable_steps` counts steps with four recognized timestamps and no backward clock movement within either log. `missing_timestamps` and `reversed_timestamps` count excluded steps, with missing timestamps taking precedence. The scan never bridges an excluded interval.
- `largest_delay` and `largest_speedup` give the greatest positive and negative changes, or `null` when none qualify. Ties keep the earliest step. Each has a one-based `step`, normalized `from_message` and `to_message`, and `before` and `after` objects with original `from_line`, `to_line` and `elapsed_ms`. Each interval is truncated to whole milliseconds. The signed `delta_ms` is After minus Before.

```powershell
$diff = w11term-cli compare-ssh-logs baseline.txt incident.txt --first-difference | ConvertFrom-Json
$diff.step_timing.largest_delay
```

#### SSH log comparison JSON

Generate the same report without a running window using `w11term-cli compare-ssh-logs BEFORE AFTER` or `w11term-cli compare-ssh-logs ARCHIVE`. Output goes to stdout by default. `--output-file PATH` saves a new file atomically and prints a JSON receipt. Exit code `1` reports errors on stderr.

```powershell
w11term-cli compare-ssh-logs before.txt after.txt --filter 'request .* failed' --regex --category all --sort change --output-file report.json
```

Use `--category all|new|missing|frequency|timing`, `--sort message|change|last`, and `--filter TEXT` with optional `--regex` and `--match-case` to select rows. A saved bundle supplies its grouping rule. `--group-regex PATTERN` applies a rule to either input form, and `--clear-grouping` clears an archive's rule. `--swap` exchanges Before and After before applying the category and reporting signed deltas.

Use `--sort last` to list changes from the bottom of the After file up. Messages absent from After follow in reverse order of their last Before line. Swapping the inputs reverses their roles. This order uses original line numbers even for grouped messages and ignores timestamps. The JSON view reports `order` as `last_occurrence`.

Select **JSON report** when exporting all changes or current results from the log comparison. The report has `kind` equal to `w11term-ssh-log-comparison` and an integer `version` of `1`. Its `metadata` contains the Before and After source names and capture coverage, totals for the comparison, the applied grouping regex if present, and the export scope, sort order, and filter.

Each entry in `rows` contains `category`, `message`, numeric `before_count` and `after_count`, and a signed numeric `delta` equal to After minus Before. `before_line` and `after_line` give the first original line numbers. `before_last_line` and `after_last_line` give the final occurrence in each snapshot, in file order. Both numbers on a side are the same for a single match and `null` for no match. Grouped rows use the first and last entries that matched the group. Count-change category values are `new`, `missing`, and `frequency`. Time range endpoints use ISO 8601 timestamps with the viewing machine’s Windows offsets. **Export current results** includes every matching page in the displayed order.

For journal comparisons captured from saved watch rounds, the Before and After metadata include a `watch_round` object with `watch_name`, `watch_sha256`, `round`, and `completed_at`. The completion uses the viewing machine’s Windows time zone. The SHA-256 covers the watch JSON after removing leading and trailing whitespace. For a paired watch archive, each side fingerprints its own embedded watch.

Comparisons captured from Docker recording trends or regression peaks include a `docker_sample` object for each side. It contains the recording basename in `recording_name`, the selection `kind` of `trend` or `observed_peak`, scheduled `offset_seconds`, observed `sampled_at` in UTC RFC 3339, and the `metric` of `cpu`, `memory_used`, or `memory_limit`. The optional `value` is in bytes for memory used and hundredths of a percent for CPU and memory limit usage. The viewer displays the sample time in the Windows time zone.

Evidence captured from a budget verdict can also include `docker_sample.recorded_verdict` on both sides. Its `original_side` is `before` or `after`, and `binding_sha256` ties the decision to the two recorded samples. The nested `verdict` contains the selected container’s `maximum`, `observed_increase`, `outcome`, and optional `reason`. Increases and limits use bytes for memory used and hundredths of a percentage point for the two percentage metrics. Swapping changes the display order while each sample keeps its original role in the decision.

When both captured sides agree on the recorded verdict, `metadata.docker_peak_verdict` includes the `metric`, `verdict`, and `original_before`. The last field names the displayed side, `before` or `after`, that was the original baseline.

Use `--category timing` on two ranged captures for messages whose first captured occurrence moved, including messages with the same count. `--sort change` sorts this category by the absolute timing shift. Timing rows have category `timing`; `first_entry_timing` gives `before_ms` and `after_ms` measured from the start of their respective windows, and signed `delta_ms` equal to After minus Before. Both first entries must have recognized timestamps inside their windows. The default report keeps count changes in `rows` and includes a separate `timing_rows` array for two ranged inputs. Count-change rows also include `first_entry_timing` when both paired timestamps are available.

#### Save an SSH log comparison bundle

Use `--archive --output-file PATH` to package two SSH log snapshots into a single `.w11log` file. The command checks both snapshot headers and copies the full files byte for byte. It keeps their names and Before and After order, saves atomically to a new path, and prints a JSON receipt.

```powershell
w11term-cli compare-ssh-logs before.txt after.txt --archive --output-file comparison.w11log
w11term --open-health-log-comparison comparison.w11log
```

Use `--group-regex` to save a message grouping rule and `--swap` to reverse the inputs. You can also use an existing bundle as input. Its grouping is preserved by default, and `--clear-grouping` removes it from the new bundle. Apply category, filter, and sort options when reading the bundle with `compare-ssh-logs`. The bundle also works with `check-ssh-logs`.

Run `w11term-cli unpack-ssh-logs comparison.w11log --output-dir recovered` to recover the two original files byte for byte. Choose a new directory inside an existing parent. w11term validates the bundle and both snapshot headers before publishing `before.txt` and `after.txt` together. The JSON result contains the directory `path`, `before` and `after` objects with each snapshot's original `name` and extracted `path`, and `grouping_regex` when present or `null` otherwise.

Watch provenance is stored in each captured snapshot and follows it when the bundle is swapped or unpacked. Open snapshots containing watch provenance with a w11term build that supports this metadata.

In a reopened comparison, choose **Open source watch…** on either capture. Select a saved watch or a paired watch comparison archive, including a copy that has moved or been renamed. w11term verifies the stored SHA-256, the round's completion time, and the captured SSH endpoint, then opens that round under its recorded policy with the captured host first. **Back to SSH log comparison** restores the comparison's displayed order and filters. This lookup uses local saved evidence.

#### Verify the source watches from the CLI

```powershell
w11term-cli verify-ssh-watch-journals comparison.w11log --watch rollout-comparison.json
w11term-cli verify-ssh-watch-journals before.txt after.txt --before-watch old-watch.json --after-watch new-watch.json --output-file verification.json
```

Use `--watch` for one saved watch or paired watch archive that supplies both rounds. Use `--before-watch` and `--after-watch` to supply evidence separately. The command runs offline and reads the snapshot headers in their saved order. For each side it checks the source watch SHA-256, the round completion, and whether the recorded round identifies the captured SSH endpoint uniquely.

The versioned `w11term-ssh-watch-journal-verification` JSON report has an overall `verified` field and a `before` and `after` result with the snapshot name, SSH endpoint, evidence path, recorded watch round, and any error. A readable snapshot without watch provenance fails verification. Exit `0` means both sides verified, and exit `1` means verification failed or an input could not be read. With `--output-file`, the report is saved to a new file and stdout contains a JSON receipt.

#### Share journals with their source watches

After comparing journals from one watch or a pair of saved watches in Windows, choose **Export log comparison → Save with source watches…**. The bundle uses the source watches held when the journals were captured and follows the displayed Before and After order.

```powershell
w11term-cli pack-ssh-watch-journals comparison.w11log --watch rollout-comparison.json --output-file incident.w11log
w11term-cli verify-ssh-watch-journals incident.w11log
w11term --open-health-log-comparison incident.w11log
```

Use `pack-ssh-watch-journals` with a comparison bundle or two exported snapshots. It verifies both sources before saving a new file with the original log snapshots and watch evidence. A shared source is stored once. Use `--before-watch` and `--after-watch` to attach separate sources. The new bundle preserves the saved order and any grouping rule.

Choose **Open attached source watch** on either side to inspect its recorded round and host without selecting another file. Running `verify-ssh-watch-journals` without watch options checks the attachments offline. An attached result sets `watch_attached` to `true` and uses the comparison file as `watch_path`. Swapping and saving a comparison keeps each attachment with its snapshot. Unpacking also recovers the original evidence and returns a `watch_path` for each snapshot. Open bundles with attachments using a build that supports version 3 of the log comparison format.

#### Check SSH log limits

Use `w11term-cli check-ssh-logs BEFORE AFTER` or pass a `.w11log` bundle. Use `--max-new N` for the number of distinct matching messages that first appear in After and `--max-missing N` for those that disappear from After. Use `--max-increase N` or `--max-decrease N` for the largest change in occurrences of any one matching message in that direction. A message that disappears counts toward both the missing-message total and the largest decrease. Specify a limit or use `--require-same-order`. Each limit is inclusive and follows the same filter, grouping, swap, and output-file options as `compare-ssh-logs`.

```powershell
w11term-cli check-ssh-logs before.txt after.txt --filter '^ERROR' --regex --max-new 0 --max-increase 2 --output-file check.json
w11term-cli check-ssh-logs worker-runs.w11log --filter 'dependencies ready' --max-delay-ms 250 --max-missing 0
w11term-cli check-ssh-logs deploy.w11log --filter '^deployment ready' --regex --max-missing 0 --max-decrease 0
w11term-cli check-ssh-logs startup.w11log --filter '^(loaded|listening|ready)' --regex --require-same-order
w11term-cli check-ssh-logs before.txt after.txt --max-step-delay-ms 250 --require-same-order
```

Use `--require-same-order` alone or alongside the count and timing limits to catch reordered messages, repeated steps, and extra or missing entries. This check follows the same normalized sequence as [the first difference scan](#find-the-first-difference-in-ssh-log-order). The `order_mismatch` check reports 0 for equal sequences and 1 for a difference. Its maximum is 0.

The `message_order` section reports `status` and the count of `matched_pairs` for `equal` or `different` sequences. A difference includes the first mismatched `before_line` and `after_line`. A null line means that side ended. These are the original retained line numbers, including any dropped prefix. Use `compare-ssh-logs --first-difference` to see their contents.

If neither side has a match (`no_matches`) or either capture skipped a line over 64 KiB (`oversized_lines`), the order check is inconclusive even with `--allow-partial`. That flag allows comparison of retained sequences when earlier lines were dropped or entries were shortened.

Use `--max-step-delay-ms N` to limit the increase in elapsed time between consecutive matching entries, including repeated messages. A gap of 700 ms in Before and 950 ms in After passes a 250 ms limit. A 951 ms gap exceeds it. Use `--filter` to select the milestones to time. Each measurement uses only the timestamps from its own capture, so the two files can have different start times and clock offsets.

The check reports `largest_step_delay_ms` and includes `message_order` and `step_timing`. The observed value is zero if no measured gap grew. When a gap grew, `step_timing.largest_delay` gives its one-based step, `delay_ms` and both sets of line numbers and durations. The step check omits message text. Use [the comparison report](#compare-elapsed-time-between-matching-log-entries) to see the matching messages.

A difference in message order, missing timestamps or a clock moving backward makes the timing check inconclusive by default. With `--allow-partial`, the check uses measurable intervals up to the first difference. A skipped oversized line or no measurable interval always gives an inconclusive result. Add `--require-same-order` to check for sequence changes independently. If any requested check is inconclusive the overall exit code is 1.

The versioned `w11term-ssh-log-check` report records the outcome, each limit and observed value, source coverage, and the largest increase. When a missing-message or decrease limit is requested and a matching count went down, `largest_decrease` gives the message, counts, and decrease. Both `largest_increase` and `largest_decrease` include first and last line numbers using the same fields as comparison rows. Both After lines are `null` if the message disappeared. Exit code `0` passes, `2` means a limit was exceeded, and `1` means the check was inconclusive or an error occurred. If either snapshot reports dropped or shortened lines, or the comparison skips oversized entries, the default outcome is inconclusive. Use `--allow-partial` to apply the limits to the captured rows with the coverage details still present.

Use `--max-delay-ms N` to limit how much later a shared message first appears in After, measured from the start of each capture window. The limit is inclusive and accepts zero. Use `--max-missing` alongside it to catch messages that disappear. The timing check needs two ranged captures and at least one matching shared message with valid first-entry timestamps in both windows. It is inconclusive by default if a matching shared message has an unusable first-entry timestamp. `--allow-partial` applies the budget to the measurable messages when at least one remains. The JSON `first_entry_timing` object reports timing coverage and the largest positive delay with both original line numbers and their elapsed times. The observed value is zero if all measurable messages appeared at the same time or earlier in After, and `null` when timing could not be measured.

Add `--compare-with AFTER` to either command to compare two saved SSH logs offline. The comparison shows new and missing messages and frequency changes after removing valid leading timestamps.

Use `w11term-cli compare-ssh-health BEFORE AFTER` to compare saved snapshots from the command line. One self-contained comparison file is also accepted as input. The default output is Markdown. Add `--changes-only` to keep just changed readings and coverage changes, or use `--format json` to create a self-contained file for the viewer. Use `--output-file PATH` to save to a new file.

### Capture a Docker usage snapshot

Use `ssh-docker-usage-snapshot` with an already connected SSH pane. The command reads the current container list and samples full container IDs on bounded SSH tool channels. It can use a background pane and leaves the active terminal and Health drawer alone.

```powershell
w11term-cli --pid 12345 ssh-docker-usage-snapshot --pane 7 --connection-generation 2 --compose-project edge --filter web --sort memory --output-file before.json
```

Use `--compose-project` to restrict the capture to an exact project, and `--compose-service` with a project to select the service replicas. The optional `--filter` uses the [Health inventory filters](#view-ssh-health). Free text is case-insensitive. For example, `--filter "name:web state:running"` excludes `web-shadow`. The requested scope must match between 1 and 32 containers. Containers that return no stats are present with a missing usage reading. The default order is CPU usage, with `memory` and `memory-limit` also available through `--sort`.

Without `--output-file`, the reply includes `result.snapshot`. Saving writes the same JSON format as **Save Docker usage snapshot…** to a new file and returns `result.snapshot_path`. Both replies include the pane and its connection generation. Direct control clients use `"verb":"ssh-docker-usage-snapshot"` with `pane`, optional `connection_generation`, `sort`, an absolute `output_file`, and an optional `scope` object with `filter`, `compose_project`, and `compose_service`. The wire sort values are `cpu`, `memory_used`, and `memory_limit`.

### Compare saved Docker usage

Give `compare-docker-usage` two JSON snapshots from **Save Docker usage snapshot…** with the same recorded SSH endpoint. The command runs offline and matches rows by full container ID.

```powershell
w11term-cli compare-docker-usage before.json after.json --sort memory --filter worker --changes-only --output-file report.md
```

The default sort is largest absolute CPU change. Use `--sort memory` for bytes used or `--sort memory-limit` for percentage points of the memory limit. `--filter QUERY` requires every space-separated term to match the Before name, After name, or container ID, ignoring case. `--changes-only` keeps renames, one-sided rows, and changes in numeric readings or their availability. Missing readings are marked unavailable in the report.

The command writes Markdown to stdout by default. `--output-file PATH` saves a new file atomically and prints a JSON receipt with `result.path`. Exit code `1` reports an error on stderr.

Use `--archive` to produce the same portable JSON as **Save reopenable Docker usage comparison…**. Give `compare-docker-usage ARCHIVE` a single archive to render it after the source files move. The saved order, sort, filter, and changes-only setting are the defaults. Use `--all` to include unchanged rows and `--filter ""` to clear the saved filter.

### Record Docker usage over time

Use `ssh-docker-usage-record` on a connected pane with the same scope and sort options as a single snapshot. Specify a multiple of five seconds from 5 through 115. The recording schedules a sample at the start and every five seconds through the requested endpoint. It lists and matches the containers again at each sample, so replacements and disappearances remain visible as changes in full container IDs.

A filter such as `--filter "state:running health:unhealthy"` tracks the containers that meet those conditions at each sample. To follow the same container through changes in health, use its full `id:` alone. To follow a replacement with the same name, use `name:` instead.

```powershell
w11term-cli --pid 12345 ssh-docker-usage-record --pane 7 --seconds 30 --compose-project edge --output-file incident.json
w11term-cli summarize-docker-usage-recording incident.json
w11term-cli extract-docker-usage-sample incident.json --at-seconds 25 --output-file sample-25.json
```

Samples use the same SSH connection throughout and run one at a time. A later failed or missed sample leaves a gap. The last read can finish after its scheduled time. The recording is saved to a new file after the capture completes. A failed initial sample, a changed connection, or a canceled capture before completion prevents publication of a recording.

Direct control clients use `"verb":"ssh-docker-usage-record"` with the same fields as a live snapshot, plus `seconds` and a required absolute `output_file`. The reply includes `result.recording_path`, the connection generation, and the scheduled and captured sample counts.

The versioned summary reports captured and scheduled counts, gap reasons, and per-container sample coverage and peaks. Peak offsets identify scheduled sample positions, and each saved sample also records its actual Windows-local completion time. CPU and memory-limit values use hundredths of a percent, and memory used is in bytes. Extract a successful slot as a normal Docker snapshot for comparison or budget checks. Use `--output-file` with either offline command to save a new JSON file.

Open a recording with **Diagnostics → Open saved diagnostic…** or `w11term-cli open-diagnostic --window ID --kind docker-usage-recording --file incident.json`. Select a scheduled sample, jump to a container’s peak, or save the selected capture as a standard Docker usage snapshot. A gap shows its reason in the sample selector.

### Compare peaks across Docker recordings

Use `compare-docker-usage-recordings` with two saved recordings from the same SSH endpoint. The report compares each container’s peak CPU, memory used, and memory-limit usage across the two recordings and includes the offset and actual capture time of each peak.

```powershell
w11term-cli compare-docker-usage-recordings before.json after.json --sort memory --filter worker --output-file comparison.json
w11term-cli compare-docker-usage-recordings before.json after.json --match-replacements-by-name
```

Containers match by full ID, including across renames. With `--match-replacements-by-name`, an unmatched Before container can pair with an unmatched After container that has the same latest name and a different ID. The name must identify only one recorded ID on each side, including earlier aliases. The report identifies name matches explicitly and includes both IDs. Unpaired containers appear on their recorded side.

The versioned `w11term-docker-usage-recording-comparison` JSON reports observed change as a direction and an exact magnitude. CPU and memory-limit changes use hundredths of a percentage point. Memory changes use bytes. The `comparable` flag requires matching capture scopes and schedules, every scheduled sample captured, and readings for the metric whenever each paired container was present. Observed changes from partial evidence remain visible with that flag cleared. A metric lacking a measured peak on either side has no change.

The default sort ranks the largest absolute observed CPU changes first. `--sort memory` and `--sort memory-limit` rank the other metrics. Each term in `--filter` must occur in a recorded name or full ID on either side, ignoring case. The command writes JSON to stdout or saves it to a new file and prints a JSON receipt with `--output-file`.

Use `--archive` or **Save reopenable Docker recording comparison…** to embed both complete recordings alongside the filter, sort, and matching mode. Diagnostics can reopen the archive and navigate to either peak after the source files move. The CLI also accepts a single archive as input and restores its saved settings. Override them with `--sort`, `--filter`, or either matching flag, including `--match-by-id` to restore strict ID matching.

```powershell
w11term-cli compare-docker-usage-recordings before.json after.json --sort memory --archive --output-file portable.json
w11term-cli compare-docker-usage-recordings portable.json
w11term-cli open-diagnostic --window 1 --kind docker-usage-recording-archive --file portable.json
```

### Extract a full Docker recording

In **Export Docker recording comparison**, choose **Save Before recording…** or **Save After recording…**. Each action saves the complete recording with its original scope, samples, and gaps, including containers outside the comparison filter. It works with embedded recordings after the original files move.

```powershell
w11term-cli extract-docker-usage-recording portable.json --side after --output-file next-baseline.json
```

Choose `--side before` or `--side after` for a saved comparison archive, including a checked repeat archive. The command writes the recording JSON to stdout by default. Pass `--output-file` to save to a new path and print a JSON receipt. The extracted recording is ready for Diagnostics, offline checks, or a new baseline repeat.

### Check Docker usage budgets

Run `check-docker-usage` with two snapshots or one portable archive and at least one limit. Each limit applies to the increase of every selected, recorded container matched by full ID. Decreases count as zero. CPU and memory-limit increases are percentage points with up to two decimal places. CPU budgets can exceed 100 points on multicore hosts. Memory used is measured in bytes.

```powershell
w11term-cli check-docker-usage before.json after.json --filter worker --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864 --output-file verdict.json
w11term-cli check-docker-usage incident.json --max-memory-limit-increase-pp 10
```

The archive's saved filter is used by default, and `--filter ""` selects all recorded containers. Checks include unchanged containers. The versioned `w11term-docker-usage-check` JSON records the capture scopes and timestamps, measured coverage, IDs with missing readings, and the largest observed increase and IDs over each limit. Each limit is inclusive. The command writes JSON to stdout or saves a new file atomically with `--output-file` and prints a JSON receipt.

Exit code `0` means every selected container has readings for the requested metrics and meets every limit. Exit code `2` reports a measured breach across fresh captures with identical capture scopes. Exit code `1` covers errors or inconclusive results, including stale snapshots, differing capture scopes, an empty selection, or missing readings without a measured breach.

### Check peak Docker usage in a recording

Use `check-docker-usage-recording` with a saved recording and at least one peak limit. The check uses every captured sample. CPU and memory-limit ceilings are percentages with up to two decimal places. CPU ceilings can exceed 100% on multicore hosts. Memory used is measured in bytes. A reading equal to the ceiling passes.

The recording viewer exposes the same check under **Docker peak budgets**. It uses the current container filter and can jump from each metric to its peak sample. **Save Docker budget report…** exports the versioned verdict.

```powershell
w11term-cli check-docker-usage-recording incident.json --filter worker --max-cpu-percent 175.25 --max-memory-bytes 67108864 --output-file verdict.json
w11term-cli check-docker-usage-recording incident.json --max-memory-limit-percent 85
```

Each space-separated filter term must occur in the full ID or a recorded name, ignoring case. Readings stay grouped by full ID through renames, and replacements with new IDs are evaluated separately. A container absent from a successfully captured slot has no expected reading for that slot.

The versioned `w11term-docker-usage-recording-check` JSON includes the recording's scope and gaps and, for every selected container and metric, the number of present and measured samples and the observed peak. The peak includes its scheduled offset and actual recorded timestamp. The command writes JSON to stdout by default or saves it to a new file and prints a JSON receipt with `--output-file`.

Exit code `2` reports a measured breach, including when the recording has gaps. Exit code `0` requires at least one selected container, all slots captured, and each requested measurement present and within budget whenever a selected container appears. Exit code `1` covers inconclusive results and errors.

### Check peak regressions between Docker recordings

Run `check-docker-usage-recordings` with two saved recordings or one portable recording comparison archive. Set at least one inclusive limit on peak increase. CPU and memory-limit increases use percentage points with up to two decimals, and memory used is measured in bytes. Decreases count as zero.

```powershell
w11term-cli check-docker-usage-recordings before.json after.json --filter worker --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864
w11term-cli check-docker-usage-recordings portable.json --max-memory-limit-increase-pp 10 --output-file verdict.json
```

An archive supplies its saved filter, sort, and matching mode. Use `--filter`, `--sort`, `--match-replacements-by-name`, or `--match-by-id` to override them. The versioned JSON contains the comparison evidence and each container and metric outcome, with reasons for inconclusive results. Use `--output-file` to save the verdict to a new file and print a JSON receipt.

Exit code `0` requires matching scopes and schedules, at least one selected container, both recordings fully captured, and every requested metric measured and within its limit for each pair. An unpaired container makes that check inconclusive. Exit code `2` means at least one measured After peak exceeds the allowed increase from a complete Before baseline in matching captures. That breach remains decisive if the After capture has gaps or missing readings. Exit code `1` covers inconclusive results and errors, including an incomplete Before baseline.

In Diagnostics, expand **Docker peak increase budgets** in the recording comparison. Enter any of the limits and review the result for the filtered containers. **Save Docker regression verdict…** saves the versioned JSON with the comparison evidence.

### Repeat a Docker baseline and check its budget

Use `ssh-check-docker-usage-repeat` with a saved baseline recording, a verified SSH pane, and one or more peak increase limits. The new recording uses the baseline's Compose scope, container filter, sort, and sample schedule. Use `--connection-generation` to select a particular authenticated connection and `--match-replacements-by-name` to match unambiguous replacements.

```powershell
w11term-cli ssh-check-docker-usage-repeat baseline.json --pane 7 `
  --max-cpu-increase-pp 20 --max-memory-increase-bytes 67108864 `
  --output-file checked-deploy.json
w11term-cli check-docker-usage-recordings checked-deploy.json
```

The command atomically publishes a new comparison archive with both recordings, the limits, and the evaluated outcome. The receipt includes `outcome`, `budgets`, the scope and schedule, and the published `path`. Exit code `0` means passed, `2` means exceeded, and `1` means inconclusive or failed. A successfully evaluated inconclusive result includes the saved archive and receipt. A capture or validation failure returns an error.

Diagnostics restores the saved limits when opening the checked archive. The offline check uses them when given the archive without limit flags. Explicit limits take precedence. Saving a checked comparison again evaluates its limits with the comparison settings being saved.

The control verb is `ssh-check-docker-usage-repeat`. Send `pane`, optional `connection_generation`, absolute `baseline` and `output_file` paths, and a `budgets` array. Each entry has a `metric` of `cpu`, `memory_used`, or `memory_limit` and a `maximum` in bytes or hundredths of a percentage point. Set `match_replacements_by_name` to enable name matching.

### Capture Docker peak evidence from a script

Use `compare-ssh-docker-peak-evidence` with two saved Docker usage recordings or one recording comparison archive. Select a positive SSH pane ID, a full lowercase hexadecimal Before container ID, and one budget flag from the recording check. Choose `--logs` or `--events` and a new output file. Omit `--after-id` to use the same container ID on both sides. When the IDs differ, they must form an unambiguous replacement pair in the recordings.

```powershell
w11term-cli compare-ssh-docker-peak-evidence before.json after.json --pane 7 `
  --before-id $beforeId --after-id $afterId --events --max-cpu-increase-pp 20 `
  --output-file peak-events.w11log
w11term-cli compare-ssh-logs peak-events.w11log --category all
```

The selected pane must match the recorded SSH endpoint. Use `--connection-generation` to require a particular authenticated connection. Both reads use that connection's sibling tool channels and center separate five-minute windows on the two actual peak sample times. A successful capture exits zero and publishes the complete bundle, including any exceeded or inconclusive verdict. Use `check-docker-usage-recordings` when the verdict should determine the exit code.

The control verb is `compare-ssh-docker-peak-evidence`. Send `pane`, optional `connection_generation`, absolute `before` and optional `after` paths, `before_id`, optional `after_id`, `metric`, `maximum`, `source`, and absolute `output_file`. A single path is a comparison archive. The source is `logs` or `events` and the metric is `cpu`, `memory_used`, or `memory_limit`. The maximum is in bytes or hundredths of a percentage point, following the metric.

The receipt includes the verified `pane`, `connection_generation`, `endpoint` with `host`, `user`, and `port`, `source`, `metric`, recorded `verdict`, and published `path`. Each side gives `container_id`, `offset_seconds`, the UTC RFC 3339 `sampled_at`, and a `range` with inclusive `from` and exclusive `before` in Unix seconds. Open the bundle in Diagnostics or read it offline with `compare-ssh-logs`.

### Collect an SSH group Health snapshot

Use `list-ssh-groups` to find the window and tab IDs, then collect a snapshot from the checked hosts shown by that group's current roster filter. The command captures the roster order and connection generations at launch and leaves the active pane in place.

```powershell
w11term-cli --pid 12345 ssh-group-health-snapshot --window 1 --tab 9 --output-file .\current-health.json
```

Without `--output-file`, the control reply includes the report in `result.snapshot`. Saving returns `result.snapshot_path` and requires a new destination. Both forms produce the same versioned report as **Save Health report…**. The command samples up to four hosts at once. Use `--timeout SECONDS` to set the shared collection deadline from 1 to 300 seconds. The default is 30 seconds. Failed or unfinished hosts appear as error rows alongside completed readings.

Direct clients can send `"verb":"ssh-group-health-snapshot"` with `window_id`, `tab_id`, optional `timeout_seconds`, and an optional absolute Windows `output_file`.

An inline reply also includes `result.roster_token`. Send that value as `expected_roster` on a later request to require the same selected panes and SSH endpoints before probes begin. A token is scoped to the running process and survives a change in display order or host labels.

The setup-aware CLI also sends `expected_rollout_roster`. It is the SHA-256 of the compact JSON array of unique SSH endpoint tuples `[user, host, port]`, sorted by username, normalized host, and numeric port. ASCII hostname letters are lowercased, and IPv6 addresses are normalized. The server checks this value against the selected endpoints before collecting any readings.

### Compare saved SSH group Health reports

Use saved reports from **Save Health report…** or `ssh-group-health-snapshot`. Run the command with the baseline file first.

In Windows, choose **Compare saved diagnostics…** and select the baseline first, then the current report. Use **Open saved diagnostic…** to review a single report. Both work without an SSH session. To open the comparison directly or target a running window, use either of these commands.

~~~powershell
w11term --open-group-health-report .\before.json --compare-with .\after.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-report --file .\before.json --compare-with .\after.json
~~~

```powershell
w11term-cli compare-ssh-group-health .\before.json .\after.json
w11term-cli compare-ssh-group-health .\before.json .\after.json --format markdown --output-file .\health-comparison.md
```

JSON is the default. The versioned comparison lists hosts in the current report's order, followed by baseline-only hosts. For matched readings, it reports `cpu_delta_percent_points`, `memory_used_delta_bytes`, and `load_one_minute_delta` as current minus baseline. A missing CPU measurement produces `null`. Separate statuses identify failed readings, ambiguous endpoints, and hosts present on only one side. Markdown displays completion times in Windows local time. `--output-file` requires a new path and returns it in a JSON reply on success.

### Check saved SSH group Health reports

Use `check-ssh-group-health` to apply limits to two saved group Health reports offline. Provide at least one inline limit or use a saved policy. The same limits apply to each matched SSH endpoint.

```powershell
w11term-cli check-ssh-group-health .\before.json .\after.json --max-cpu-increase-pp 10 --max-ram-increase-mib 512 --max-load-increase 0.250 --output-file .\group-health-check.json
```

CPU limits are in percentage points, RAM limits are in whole MiB of used memory, and load limits accept up to three decimal places. The check treats a decrease as zero increase and rounds load increases to the nearest thousandth. An increase equal to its limit passes.

Exit code 0 means every requested measurement was present and met its limit. Exit code 2 means a limit was exceeded, even if some other readings were inconclusive. Exit code 1 covers an inconclusive check or an input or output error. Checks are inconclusive when a requested measurement is missing, an endpoint occurs more than once in either input, or a host appears in only one input. A valid check always emits a JSON report, including per-host limits, observations, and outcomes. With `--output-file`, the report goes to a new file and the JSON reply identifies its path.

### Check a live SSH group against a baseline

Use `list-ssh-groups` to find the window and tab. Select the hosts in that group's roster, then run the check against a previously saved group Health report.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --max-cpu-increase-pp 10 --max-load-increase 0.250 --output-file .\rollout-check.json
```

The command validates the baseline, limits, and any output path before asking w11term to sample the checked, shown hosts. Use `--timeout SECONDS` to change the shared sampling deadline from its default of 30 seconds. The check uses the same report and exit codes as the offline command. It writes JSON to standard output by default or saves it to a new file with `--output-file`.

### Watch a live SSH group after a rollout

In Windows, finish a group Health check before the rollout and choose **Rollout baseline → Capture current readings**. Return to the roster to work on the rollout. **Check against rollout baseline…**, available from the roster or Health report, takes fresh readings from the same checked, shown SSH panes and opens the comparison. Apply a policy and choose **Watch Health…** to continue sampling. Replace or clear the retained baseline from the Health report.

Use **Save Health report…** to keep the readings for scripts or a later app session. In the later session, select the matching SSH addresses in the roster and choose **Roster actions → Restore rollout baseline…**. Restoration uses SSH username, host and port to match the report to the checked, shown panes. It requires one pane per address and completes from the saved report before any new probes run.

**Choose rollout policy…** keeps the selected file's validated limits with the current baseline. Each fresh check against that baseline applies the retained limits automatically. **Watch Health…** uses the comparison's applied policy. **Change rollout policy…** and **Clear rollout policy** control what future checks use. A replacement baseline starts with its own policy choice.

With a policy selected, choose **Rollout baseline → Save rollout setup…** to save both inputs in one JSON file. **Restore rollout baseline…** accepts this file and applies its limits to the first fresh comparison. The `w11term-ssh-group-health-rollout-setup` version 1 document contains the ordinary group Health report in `baseline` and the display `name` and exact `limits` in `policy`. It embeds the readings and limits so reopening it does not require either source file.

Use **Diagnostics → Open saved diagnostic…** to review the setup's baseline readings, sampled host count, and policy limits before connecting. Setups opened or saved in Windows appear in Recent Diagnostics and can be pinned there.

When an SSH group tab is open in the same window, choose **Use in SSH group…** in the setup viewer. The roster review identifies addresses missing from the checked, shown roster and any extra checked addresses. With an exact match, **Apply rollout setup** opens the selected group and retains the reviewed baseline and policy. **Refresh roster review** checks the current selection again if the group changes. Fresh probes start when you choose **Check against rollout baseline…**.

If every saved address has one matching pane in the group's roster, **Match roster and apply setup** can check the setup's hosts and uncheck the others. The review shows the changes and tells you if roster filters need clearing to reveal all matching panes. If several panes share a required address, choose one in the roster before applying the setup.

Choose **Open new SSH group…** to resume a saved rollout after restarting w11term. Review each address, choose a profile where several match, and use **Refresh local profiles** after adding or changing a profile. **Open group with setup** starts the reviewed SSH sessions in a new group tab and loads the saved baseline and policy. Choose **Check against rollout baseline…** when you want fresh readings.

```powershell
w11term --open-group-health-rollout-setup .\rollout.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-rollout-setup --file .\rollout.json
```

Create the same setup offline from a saved report and either a policy file or inline limits. The output path must be new. Inspection verifies the setup and reports the exact limits, every baseline address and its sample status, the baseline SHA-256 used in later check reports, and the address roster SHA-256 used for live checks.

```powershell
w11term-cli save-ssh-group-health-rollout-setup --baseline .\before.json --policy .\rollout-policy.json --output-file .\rollout.json
w11term-cli save-ssh-group-health-rollout-setup --baseline .\before.json --max-load-increase 0.250 --output-file .\rollout-inline.json
w11term-cli inspect-ssh-group-health-rollout-setup .\rollout.json
```

To reopen a setup from a script, get the target window ID with `list-ssh-groups`. A `--dry-run` reply includes `launchable` and a `hosts` list with each `endpoint`, its eligible `candidates` and its selected `profile`. A unique profile is selected automatically. A null `profile` means the address needs a match or a choice. Repeat `--profile NAME` to choose one profile for each ambiguous address.

```powershell
w11term-cli --pid 12345 open-ssh-group-health-rollout-setup --window 1 --setup .\rollout.json --dry-run
w11term-cli --pid 12345 open-ssh-group-health-rollout-setup --window 1 --setup .\rollout.json --profile 'West backup'
```

The launch validates the file and current profiles before opening a new background group. It returns the group tab ID and ordered members with their profile, endpoint, tab and pane IDs. The group starts with the saved baseline and policy. Use the returned group tab ID with `check-live-ssh-group-health` or `watch-live-ssh-group-health` when you want fresh readings.

Direct clients send `"verb":"open-ssh-group-health-rollout-setup"` with `window_id`, an absolute `setup` path, an optional array of `profiles` and optional `dry_run`.

Use `--setup` to reuse the same file in scripts. The setup supplies both the baseline and the limits. For a live check or watch, use the GUI and CLI from the same build. The checked, shown roster must match the setup's SSH usernames, hosts, and ports before any probes run. For an offline check the current report must contain the same addresses. Each address must occur once. A setup cannot be combined with a separate baseline, a policy file, or inline limits. The watch records the setup's policy name in its evidence.

```powershell
w11term-cli check-ssh-group-health --setup .\rollout.json .\after.json
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --setup .\rollout.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --setup .\rollout.json --samples 12 --evidence-file .\watch.json
```

Use `--retained-setup` when the group already has a baseline and policy. Each command copies the baseline and policy attached to the group when the command starts, so you can move the original files. The first sample and each watch round verify that the same retained panes are checked and shown. If the selection changes during a watch, it stops and keeps the completed rounds in the requested evidence file.

```powershell
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --retained-setup
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --retained-setup --samples 12 --evidence-file .\watch.json
```

Direct clients can send `"verb":"get-retained-ssh-group-health-rollout-setup"` with `window_id` and `tab_id`. The reply returns the `baseline`, `policy` and `roster_token` without taking a reading. Pass that token as `expected_roster` on each `ssh-group-health-snapshot` request to check the same pane selection.

In a live group's Health comparison, apply a policy and choose **Watch Health…**. Set the sample count and interval and choose **Start watch**. The watch uses the loaded baseline and policy, and each round has a 30-second deadline. Switching tabs leaves it running. Choose a completed round to inspect and save its report. **Cancel watch** or **Back to Health comparison** stops collection. Completed rounds remain available when you reopen the watch from the same comparison.

A native watch posts one **Attention inbox** entry if it exceeds a limit or ends inconclusively. Open it to review the breached round, the first incomplete round, or the error that stopped collection. The inbox keeps the alert summary when its watch is replaced or closed.

Choose **Save watch…** from the native watch to keep its schedule, policy limits, baseline digest, and completed verdicts as one JSON evidence file. An export taken while collection is running freezes the completed rounds and records its in-progress state. Canceled or failed watches carry the same round evidence and their stop state. Open the evidence with **Open saved diagnostic…** or one of these commands.

```powershell
w11term --open-group-health-watch .\ssh-group-health-watch.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch --file .\ssh-group-health-watch.json
```

Watch evidence uses kind `w11term-ssh-group-health-watch`. The `watch` object records the captured state, and `rounds` contains the individual check reports in sampling order. New version 2 archives also include the original `baseline_report`. Diagnostics checks that the embedded report matches the baseline digest and that the rounds agree with the archived baseline, limits, and aggregate verdict. Existing version 1 evidence remains readable. The evidence file is limited to 128 MiB.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --policy .\rollout-policy.json --samples 12 --interval 5 --output-directory .\rollout-health --evidence-file .\rollout-health\watch.json
```

The watch starts immediately and takes 2 to 60 snapshots against the same baseline and limits. `--interval` waits 1 to 60 seconds after each completed round and defaults to 5. `--timeout` sets the deadline for each round. The watch ends if the next snapshot would target different checked, shown panes or SSH endpoints. It leaves terminal focus where it is.

Standard output is JSON Lines. Each `sample` record includes its one-based `index` and the complete check `report`. The final `finished` record includes `samples_completed`, `samples_requested`, `outcome`, and `reason`. The watch reports `all_samples` when it reaches its sample count and `limit_exceeded` when it stops at a breach. A snapshot failure reports `snapshot_failed`. A local check or sample output failure reports `collection_failed` with the round error. Use Ctrl+C to stop collecting.

Exit 0 requires every requested round to pass. A breach stops collection with exit 2. A missing reading is retained as inconclusive and subsequent rounds still run. A watch with an inconclusive round or a snapshot failure exits 1 unless a breach has already settled the result. With `--output-directory`, the command creates a new directory and writes each completed verdict as `sample-01.json`, `sample-02.json`, and so on. These files remain available for Diagnostics or `compare-ssh-group-health-checks` after the watch stops.

Add `--evidence-file` to publish a new evidence file at settlement. It can sit beside the per-round files. Snapshot and collection failures save the completed rounds with status `failed` and exit 1. A round counts as complete after its requested per-round file and JSON Lines record have been written. If stdout fails, the CLI still attempts to save the evidence and reports the failure on stderr. Ctrl+C saves the completed rounds with status `canceled`, emits a final record with reason `canceled`, and exits 130 when output succeeds.

```powershell
w11term-cli summarize-ssh-group-health-watch .\rollout-health\watch.json
w11term-cli extract-ssh-group-health-watch-round .\rollout-health\watch.json --round 2 --output-file .\round-02.json
```

Both commands validate the complete evidence file offline. The summary lists the saved state, schedule, limits, and each round's completion time and host verdict counts. Extraction uses one-based round numbers and emits a standalone Health check report on standard output or writes it to a new file.

Choose **Host history…** on a host in a saved or rechecked watch round to follow that SSH endpoint across all recorded rounds. The view shows the current review policy, completion times in your Windows time zone, and measured changes from the baseline. Select a round to open it with the host first. **Back to watch round** restores the round you were already viewing.

Choose CPU, RAM used, or one-minute load in the history chart. Each column represents a recorded round in order. Bars show the change from the zero baseline, blank columns indicate missing measurements, and a separate line marks the selected metric's limit when the active policy sets one.

```powershell
w11term-cli ssh-group-health-watch-host-history .\watch.json --host ops@web:22
w11term-cli ssh-group-health-watch-host-history .\comparison.json --side after --host 'ops@[::1]:2200' --output-file .\host-history.json
```

The CLI reports the recorded policy, original timestamp offsets, and exact measurement deltas. A round with no entry for that endpoint has `"host":null`. A recorded host with an unavailable reading keeps its status and errors. The history includes completed rounds only and also reports how many rounds were requested.

Use `check-ssh-group-health-watch` to apply the recorded policy, a different saved policy, or inline limits to the measurements already collected. It evaluates every recorded round, including metrics the original policy did not check, and reports the first breach plus the checked host results for each round. Exit 0 requires that all requested rounds were recorded and pass. Exit 2 means a recorded round breaches the chosen policy. Exit 1 covers incomplete evidence, inconclusive readings, and errors. A looser policy cannot establish that rounds skipped after an early stop would have passed. The JSON report keeps the original watch summary and the policy used for this check.

```powershell
w11term-cli check-ssh-group-health-watch .\watch.json --policy .\revised-policy.json
w11term-cli check-ssh-group-health-watch .\comparison.json --side after --max-load-increase 0.3 --output-file .\review.json
```

In Windows Diagnostics, open a saved watch or inspect either watch in a comparison. Choose **Check with another policy…**, then edit the limits or use **Open policy…** to load a policy file. **Check recorded rounds** shows the verdict, opens the first breach when one exists, and lets you inspect the other rounds. **Save recheck report…** exports the same JSON as the CLI. **Back to saved watch** restores the recorded policy and the round you were viewing.

To investigate a saved round, use the active matching SSH pane or choose a connected pane under **Journal around this round**. A round opened from a host's breach or peak lists only panes with that host's verified SSH account, address, and port. Choose **System journal**, **Kernel journal**, or **Service journal**. A separate SSH channel reads the window centered on the recorded round completion. **Window length** defaults to five minutes and offers presets from one second to 15 minutes. **Back to watch round** restores the round, host order, policy, source choice, and window length. An explicitly selected connection stays in use as you switch panes. Losing the journal's connection returns to the watch.

**Service journal** starts with the services found in the round's journal entries. Filter by unit name and choose a service to open its journal for the same window. Use **Severity** to narrow the entries. **Current services** lets you look up an installed unit while keeping the original round window for its log.

Expand **Compare journals** to compare the current round against an earlier round on the same host or another host in the current round. **Before watch journal** offers earlier rounds containing the selected SSH endpoint and connected panes whose distinct endpoints appear in the current round. It starts on the nearest earlier round when one is available. Choose the journal source and severity, then select **Compare round journals**. Both sides use the visible **Window length**. You can save the result as a `.w11log` bundle and use **Back to watch round** to restore your selection.

For a service journal, choose **Find services in watch windows** to scan up to 2,048 entries per side. The picker indicates where each service appeared and fills the exact unit when you choose one. Editing the service field narrows the suggestions. Changing the round, selected connection, or window length clears results for the old scope.

In **Compare host history…**, select a pair by round number or elapsed time. The journal pane picker starts on the active SSH pane if its verified account, host, and port match both rounds. You can choose another matching connected pane in the same window. Service discovery and journal capture use the chosen connection without moving terminal focus. If that connection ends, select a connected pane again. Choose a system, kernel, or service journal plus the minimum severity, then select **Compare watch journals**. Service comparisons take an exact systemd service instance such as `worker@demo.service`. The two windows default to five minutes, each centered on its own recorded completion. The comparison shows new, missing, and changed messages. Save a reopenable `.w11log` archive to keep both snapshots, round labels, and journal filters. **Back to watch host history** restores the selected rounds, alignment, metric, and journal settings.

Choose **Window length** to adjust both windows. If they overlap, the comparison view warns that the same entries may appear on both sides. For a service journal, choose **Find services in watch windows** to scan the newest 2,048 journal entries on each side. The picker labels every service as seen in Before, After, or both and shows unavailable or capped windows. Changing the window length clears the scan results. Type in the service field to narrow the suggestions or enter an exact unit yourself. Choosing a suggestion fills that field. Select **Compare watch journals** to capture the filtered logs.

To capture a comparison from a script, pass a saved watch comparison archive and one recorded round number from each side. The authenticated SSH account, host, and port of each pane must appear uniquely in its corresponding round. Both sides use `--pane` by default. Set `--after-pane` and optionally `--after-connection-generation` to use a second connection. Each capture is centered on that round's completion. Use `--window DURATION` to set both window lengths from `1s` through `15m`. The default is `5m`. Use `--kernel`, `--service UNIT`, or `--timer UNIT` to select the source, and `--severity all|notice|warning|error|critical` to filter both sides. The command preserves the current pane and Diagnostics view, and saves a new `.w11log` bundle only after both reads succeed.

```powershell
w11term-cli compare-ssh-watch-journals --pane 4 --watch-comparison .\watch-comparison.json --before-round 2 --after-round 1 --window 30s --service worker.service --severity warning --output-file .\watch-logs.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --watch .\saved-watch.json --before-round 1 --after-round 2 --window 30s --kernel --output-file .\same-watch-logs.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --after-pane 7 --watch .\saved-watch.json --before-round 2 --after-round 2 --window 30s --severity warning --output-file .\same-round-hosts.w11log
w11term-cli compare-ssh-watch-journals --pane 4 --watch-comparison .\watch-comparison.json --before-round 2 --after-round 1 --include-source-watches --output-file .\incident.w11log
w11term-cli verify-ssh-watch-journals .\incident.w11log
w11term-cli compare-ssh-logs .\watch-logs.w11log --category all
```

Use `--watch PATH` to take both round numbers from one saved watch. Supply distinct endpoints when both sides select the same round.

Use `--include-source-watches` to embed the exact watch or paired watch archive used to choose the journal windows. Verify the result offline with `verify-ssh-watch-journals` and no separate watch paths. This option creates a version 3 `.w11log`.

The control verb is `compare-ssh-watch-journals`. It accepts `pane`, optional `connection_generation`, `after_pane`, and `after_connection_generation`, an absolute path in either `watch_comparison` or `watch`, an absolute `output_file` path, positive `before_round` and `after_round` numbers, and a `source` with `kind` set to `system`, `kernel`, `service`, or `timer`. Service and timer sources also require `unit`. The optional `severity` defaults to `all`. The optional `window_seconds` is an integer from 1 to 900 and defaults to 300. The optional boolean `include_source_watches` defaults to `false`. The receipt includes `pane`, `connection_generation`, and `endpoint` for Before, plus `after_pane`, `after_connection_generation`, and `after_endpoint` for After. It also records the source, severity, both round numbers, both resolved ranges in Unix seconds, the window length, whether the time ranges overlap, `source_watches_attached`, and the bundle path.

With an embedded baseline, choose **Repeat with this policy…** from the recheck result to preview a fresh watch under the checked limits. Review the archived roster in an existing group or choose profiles for a new group. The repeat keeps the original baseline, sample count, interval, and round timeout. Closing the roster review returns to the recheck result.

Choose **Review rollout setup…** in a saved watch with an embedded baseline to reuse its baseline and policy directly. The review can apply the setup to an open SSH group or start a new group from local SSH profiles. Connections and roster changes require approval. **Back to saved watch** restores the selected round, including when you opened the watch from a comparison archive.

Choose **Save rollout setup…** to keep a separate file, even when collection stopped before the first round. The CLI can also recover a setup from version 1 evidence when you supply the original baseline report. The report must match the archived digest.

```powershell
w11term-cli extract-ssh-group-health-watch-setup .\watch.json --output-file .\rollout.json
w11term-cli extract-ssh-group-health-watch-setup .\older-watch.json --baseline .\before.json --output-file .\rollout.json
```

Use `--repeat-watch` to run the archived baseline, limits, sample count, interval, and timeout again. The checked, shown hosts must match the addresses sampled in the saved watch. For evidence without completed rounds, use the baseline's addresses. A repeat needs one pane per address and a consistent archived roster across completed rounds. Use `--baseline` with the digest-matching original report for version 1 evidence.

Add `--repeat-policy PATH` to apply a saved Health policy while keeping the archived baseline, SSH roster, and timing. It works in an existing tab or with `--open-group`. A fresh-group `--dry-run` includes the policy it would use. A saved comparison shows any changed limits so the original and revised repeat can be reviewed together.

To repeat directly from a comparison archive, pass `--side before` or `--side after` with `--repeat-watch`. The selected watch supplies the baseline, roster, timing, and recorded policy. Use `--use-shared-policy` to apply the comparison's saved shared policy instead. It requires a saved shared policy and cannot be combined with `--repeat-policy`. If you save a new comparison with `--comparison-file`, Before contains the selected watch as originally recorded, After contains the fresh repeat, and the new archive carries the shared policy when you used it for the repeat.

In Windows, open a saved watch with an embedded baseline and choose **Repeat watch…**. Select an open SSH group. When its checked, shown addresses match the archive, choose **Start repeated watch**. If the group contains the archived hosts and the selection differs, the review previews the checkbox and filter changes. Choose **Match roster and repeat** to apply those changes and start the watch. Missing addresses and addresses with multiple candidate panes need manual review. Refresh the review if the group changes. The watch uses the archived settings while keeping the group's retained rollout baseline, and can be saved as separate evidence.

After a repeated watch stops, choose **Compare with original…**. Before shows the saved watch and After shows the repeat. You can inspect either watch, export Markdown, or save a comparison archive containing both watches. The comparison uses the original watch as it was when you opened it, so you can still compare after moving the source file. Choose **Back to repeated watch** to return to the live watch results.

To repeat after restarting w11term, choose **Open new watch group…** in that review. Choose one local profile per archived address, then select **Open group and repeat**. The new group waits up to two minutes for all those SSH connections before taking its first reading. You can switch tabs or complete SSH prompts while it waits. **Cancel queued watch** leaves the opened sessions available. Changing the group's checked, shown panes before the first reading stops the queued watch.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\watch.json --evidence-file .\repeat.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\watch.json --comparison-file .\comparison.json
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --tab 9 --repeat-watch .\comparison.json --side after --use-shared-policy --comparison-file .\next-comparison.json
```

Use `--comparison-file` with either repeat mode to save Before and After in a single archive. To also save the repeat on its own, pass `--evidence-file` with a separate new destination. The archive keeps the original as read at startup and the completed rounds even if the repeat stops early, collection fails, or you press Ctrl+C. The CLI attempts the requested evidence and comparison outputs independently. The final record lists only published paths. A publication failure exits 1 and reports the error, with reason `publication_failed` when collection had no prior failure. Open the archive in Diagnostics or use the CLI to compare or extract its watches offline.

Use **`--open-group`** to repeat from the CLI when the original group is gone. Omit `--tab`. Use `--dry-run` to preview the matching local profiles and `--profile NAME` to resolve an ambiguous address. The actual run opens only the archived addresses in a background group, emits a `group_opened` JSON record with the new tab and panes, then waits for their SSH connections before the first sample. Set `--connect-timeout` to change the 120-second wait. The archived round timeout still applies to each sample. A connection timeout ends the watch with zero rounds and preserves the opened group so you can inspect its sessions.

```powershell
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --repeat-watch .\watch.json --open-group --dry-run
w11term-cli --pid 12345 watch-live-ssh-group-health --window 1 --repeat-watch .\watch.json --open-group --profile 'West backup' --evidence-file .\repeat.json
```

Direct control clients can send `open-ssh-group-health-watch-roster` with `window_id`, `name`, an `addresses` array, optional `profiles`, and optional `dry_run`. Use the launch reply's `roster_token` as `expected_roster` on each `ssh-group-health-snapshot` request. Set `wait_connected_seconds` on the first snapshot to wait for every connection in that roster before measuring it.

The CLI compares two completed or partial watch archives offline and writes JSON or Markdown.

```powershell
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json --format markdown --output-file .\watch-comparison.md
w11term --open-group-health-watch .\before-watch.json --compare-with .\after-watch.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch --file .\before-watch.json --compare-with .\after-watch.json
```

The comparison matches SSH endpoints by account, host, and port. It counts passed, exceeded, inconclusive, and absent host results across each watch's completed rounds. An absent round has no check row for that endpoint. A zero-round watch records no observations. Each side includes the first breach's round number, completion time, and original checks if a breach was observed. JSON keeps the recorded timestamp offset. Diagnostics and Markdown display the client machine's local time. The comparison reports whether the baseline SHA-256 and policy limits match, and shows each watch's results under its own limits. A valid comparison exits 0 even when a watch recorded a breach.

Add `--require-passing-repeat` to use a comparison as a rollout gate. Before supplies the baseline, numeric limits, sample count, interval, round timeout, and SSH roster. If Before recorded no rounds, the gate can use its embedded baseline roster or a verified matching baseline from After. After must sample the same roster in every round. Each After round must finish later than Before's last round, or later than Before's save time when Before recorded no rounds. A completed passing repeat exits 0. A comparable repeat that stopped on a breach exits 2. The gate exits 1 when the inputs changed, After has rounds that finished too early, the roster could not be verified, or the repeat is incomplete or inconclusive. The comparison shows the gate in Diagnostics and Markdown and includes a `repeat_gate` object in JSON. The flag also works with a portable comparison archive.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --require-passing-repeat
```

Use `--require-no-regressions` to gate on newly exceeded hosts. This gate requires the same inputs, matching verified SSH rosters, and later After rounds. A host with a recorded breach on both sides can still pass this gate. Exit 2 means a host went from passing every planned Before round to exceeding a limit in After, even if evidence for another host is incomplete. Exit 0 requires at least one verified pair and conclusive outcomes for every host in the verified roster. Exit 1 covers mismatched inputs or order, unresolved hosts without a verified regression, and command errors. The **Regression gate** in Diagnostics and Markdown uses the same verdict. JSON includes `regression_gate` with `outcome`, `verified_pairs`, `regressions`, and `issues`. It includes `unresolved_hosts` when roster-wide counts can be verified. Choose one rollout flag per invocation. Both work with portable archives.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --require-no-regressions
```

Pass `--policy PATH` or inline Health limits to recheck both sides under the same policy. The comparison shows the recorded verdicts alongside the rechecked verdicts. Host counts, peaks, and both rollout gates use the shared policy. An archive restores its saved shared policy when opened. Pass different limits to override it, or use `--recorded-policies` to compare the original verdicts. Either choice can be saved as a new archive.

In Windows Diagnostics, use **Choose shared policy…** in the watch comparison toolbar to open a saved Health policy. Breach and peak links open the matching round and host under that policy. **Use recorded policies** restores each watch's saved verdicts. Markdown export includes the active policy and its verdicts.

Choose **Swap Before and After watches** to exchange the sides and recalculate both gates in that order. The view keeps the current search, evidence filter, and shared policy. Round links and exports follow the new order, and a swapped archive can be saved as a new comparison. Use `--swap` on the CLI with two watch files or a comparison archive.

Use **Host evidence** to find hosts with breaches in After only, Before only, or both watches. **No observed breach** can also include hosts with missing or inconclusive results. **Gaps in Before**, **Gaps in After**, and **Gaps in either watch** find hosts with inconclusive outcomes, missing host entries in recorded rounds, or a watch with zero recorded rounds. The watch summary shows how many planned rounds completed. Each filter uses the active policy and combines with host search. Both rollout gates evaluate the full comparison regardless of the shown host count.

Choose **Regressed** for hosts that passed every planned Before round and exceeded at least one After round. **Recovered** requires a Before breach and a pass in every planned After round. The watch baselines, effective policy limits, sample count, interval, and timeout must match. A breach is conclusive even when it stops the watch early. An unrecorded round, missing host, or inconclusive reading prevents a passing result for that host. Other hosts' coverage does not affect this comparison. Swapping Before and After reverses the direction of the change.

Use **Host order** to sort the shown hosts by SSH address, host name, most After breaches, or most After gaps. The last two orders rank counts across recorded After rounds. Equal values follow SSH address order. The selected order applies to the shown-host report and uses the current After watch after a swap.

In the CLI, use `--host-query TEXT` for case-insensitive words in the host name or SSH address and `--host-evidence FILTER` for the same evidence choices. Values are `all`, `any-breach`, `after-only`, `before-only`, `both-breached`, `no-breach`, `regressed`, `recovered`, `either-gap`, `after-gap`, and `before-gap`. Use `--sort ssh-address|host-name|after-breaches|after-gaps` for the same ordering options. Choose comparison JSON or Markdown for these options. Each JSON host row includes `before_outcome`, `after_outcome`, and `change`. Reports with a host filter or sort also add `host_selection` with the query, evidence filter, sort order, shown and total host counts, source names, and the scope of both gates. Markdown uses the same format as **Export shown hosts as Markdown…**.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --host-evidence after-gap --sort after-gaps --format markdown
```

Use **Repeat watch** in the comparison and choose **Repeat Before watch…** or **Repeat After watch…**. The selected watch needs an embedded baseline. The review shows the policy, schedule, and matching SSH hosts before you start in an open group or choose profiles for a new group. A shared policy active in the comparison applies to the repeat and to the next **Compare with original…**. With recorded policies selected, the repeat uses the chosen watch's recorded policy. In either case the next comparison keeps that watch as its original evidence.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --policy .\revised-policy.json --format markdown
```

**Show peak increases** in Diagnostics displays each host's highest observed increase for every metric covered by the watch's policy. The JSON `peaks` object and Markdown report include the same data. A zero is a measured result. An unmeasured metric shows a null peak and its zero coverage. Each peak records how many of the completed rounds measured that metric, the earliest round that reached the peak, and that round's completion time. Select a peak in Diagnostics to inspect its original round, even if the host passed that round.

Choose **Compare host history…** on a host in the comparison to view its Before and After readings on the same scale. Select CPU, RAM used, or one-minute load, then choose a round to read both local timestamps and verdicts. Columns align by recorded round number. Each watch keeps its own baseline and schedule, and a missing round or reading leaves a gap. An active shared policy applies to both charts. With recorded policies selected, each chart marks its own limit.

Choose **Save host comparison as JSON…** to export both watch histories for that host. In the CLI, add `--host` to the comparison command. The report includes both schedules, original timestamps, exact measurement deltas, and the effective policy for each watch. With a shared policy, each host entry also includes its recorded verdict. A recorded round with no matching host has `"host":null`. Use `--require-passing-repeat` on the whole group comparison to evaluate the rollout gate.

```powershell
w11term-cli compare-ssh-group-health-watches .\comparison.json --host ops@web:22 --output-file .\host-comparison.json
```

Use **Export watch comparison** on a pair of watches or a reopened archive. **Export full comparison as Markdown…** includes all hosts. **Export shown hosts as Markdown…** includes the filtered host rows, source labels, active policy, search and evidence filter, and the number of shown hosts. The Markdown identifies the repeat gate as a result for the full comparison.

Choose **Save watch comparison…** in the same menu to keep both original watches and any active shared policy in one archive. Saving checks that the source still matches the comparison you opened. After saving, **Open saved diagnostic…** reopens the archive independently of the original files. Choose another shared policy or **Use recorded policies** to save a new copy with that choice. Archives with a shared policy use format version 2 and require a build that supports it.

```powershell
w11term-cli compare-ssh-group-health-watches .\before-watch.json .\after-watch.json --format archive --output-file .\watch-comparison.json
w11term-cli compare-ssh-group-health-watches .\watch-comparison.json --format markdown
w11term-cli extract-ssh-group-health-watch .\watch-comparison.json --side after --output-file .\after-watch.json
w11term --open-group-health-watch-comparison .\watch-comparison.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-watch-comparison --file .\watch-comparison.json
```

Version 1 archives use kind `w11term-ssh-group-health-watch-comparison-archive`. They keep Before and After in the chosen order, carry the source file names, and preserve the embedded watch documents and exact number tokens. Each watch is still limited to 128 MiB. The archive reader validates both watches, including when extracting a single side.

From either comparison view, inspect the Before or After watch to browse its original rounds. A host’s breach button opens the corresponding round and puts that host first. Back restores the comparison and its host filter. If a source file or the comparison archive changes while the comparison is open, reopen it before drilling into the new data.

### Save and reuse group Health policies

Use `save-ssh-group-health-policy` to write limits to a new JSON file. Both the offline and live checks accept the same file through `--policy`. Each invocation accepts either a policy file or inline limits.

~~~powershell
w11term-cli save-ssh-group-health-policy --max-cpu-increase-pp 10 --max-ram-increase-mib 512 --max-load-increase 0.250 --output-file .\rollout-policy.json
w11term-cli check-ssh-group-health .\before.json .\after.json --policy .\rollout-policy.json
w11term-cli --pid 12345 check-live-ssh-group-health --window 1 --tab 9 --baseline .\before.json --policy .\rollout-policy.json
~~~

Version 1 policies use the kind `w11term-ssh-group-health-policy`. The policy file and the resulting check report both record the effective `limits` in hundredths of a CPU percentage point, bytes of used memory, and thousandths of one-minute load.

The Windows group Health comparison also accepts this file through **Open policy…**. It evaluates the two reports already shown and displays each metric's limit and outcome. Choose **Change policy…** to apply a different saved policy to the same comparison.

Use **New policy…** or **Edit policy…** in the comparison to create or revise a policy. The editor accepts CPU percentage points with up to two decimals, whole MiB or exact bytes for RAM, and load with up to three decimals. Leave a field blank to skip that metric. **Save and apply…** saves a policy that the CLI can also read with `--policy` and applies it to the reports already shown.

In the comparison, **Save check report…** writes the displayed policy result in the `w11term-ssh-group-health-check` JSON format described above. It uses the readings and limits that were in view when you opened the Save dialog.

### Reopen a saved group Health check

Choose **Open saved diagnostic…** and select a check report from Windows, `check-ssh-group-health`, or `check-live-ssh-group-health`. Diagnostics shows the overall verdict, baseline and current scope, effective limits, and per-host checks. The outcome filter lets you inspect failures and missing readings separately. The report opens independently of its sources and policy file.

~~~powershell
w11term --open-group-health-check .\group-health-check.json
w11term-cli --pid 12345 open-diagnostic --window 1 --kind group-health-check --file .\group-health-check.json
~~~

### Compare saved SSH group Health checks

In Diagnostics, choose **Compare saved diagnostics…** and select two check reports in Before and After order. Recent diagnostics keeps the pair. **Changes only** shows changes in verdict or roster membership. The same comparison is available offline from the CLI.

~~~powershell
w11term-cli compare-ssh-group-health-checks .\before-check.json .\after-check.json --changes-only
w11term-cli compare-ssh-group-health-checks .\before-check.json .\after-check.json --format markdown --output-file .\review.md
w11term --open-group-health-check .\before-check.json --compare-with .\after-check.json
~~~

Hosts are matched by SSH username, host, and port. With matching limits and baseline, Passed to Exceeded is a regression and Exceeded to Passed is a recovery. Inconclusive transitions and missing or added hosts have their own statuses. When either the baseline or limits differ, matched hosts show both verdicts with a **Not comparable** status.

New check reports include the SHA-256 of the baseline data serialized by w11term. Whitespace in the source file does not affect the digest. When either saved check predates that digest, the comparison uses the recorded baseline group name and completion time and labels this match in the output.

The **Memory** section compares saved host swap-in, swap-out, and major page fault rates. **Process major page faults** ranks the measured process groups by the largest rate seen on either side. A group combines the processes with that exact name, with coverage shown for each snapshot. A partial rate is labeled **At least** and the comparison gives a delta only when both scans and matching groups are complete. In a single snapshot, the section ranks measured PIDs.

#### Check saved SSH Health snapshot budgets

Run `w11term-cli check-ssh-health BEFORE AFTER` with one or more of `--max-cpu-increase-pp N`, `--max-memory-drop-mib N`, and `--max-io-full-increase-pp N` to enforce regression budgets. A single self-contained comparison file also works. CPU checks aggregate utilization. Memory checks the loss of available memory. I/O checks the increase in the 10-second full-stall average. Percentage-point limits accept up to two decimals. Memory limits use whole MiB.

For process storage I/O, collect both snapshots with `ssh-health-snapshot --process-io` or save them while the **Storage I/O** sort is active. Use `--max-process-read-increase-bps 'worker name=1048576'` or `--max-process-write-increase-bps 'worker name=524288'`. Each limit uses whole bytes per second and sums all processes whose name exactly matches, including case. Repeat a flag for another process. A lower After rate counts as zero increase.

For major page faults, collect process readings with `ssh-health-snapshot --processes` or save a live snapshot while SSH Health is sampling processes. Use `--max-process-major-fault-increase-per-second 'worker name=0.625'` to check the group’s fault rate increase. The inclusive limit takes up to three decimal places. The JSON report expresses it in millifaults per second.

For a process budget to pass, both reports need complete scans of the processes visible to the SSH account and a measured rate for every matching process. An absent group, missing interval, or partial Before reading leaves the budget inconclusive. A partial After rate can prove an exceedance when its measured increase already exceeds the limit. Process checks include the exact name in `process`. When applicable, `before_lower_bound` or `after_lower_bound` marks a reported group sum as a lower bound and `minimum_observed` gives the increase established by a complete Before reading and a partial After reading.

Exit code 0 means all requested readings were available and within their limits. Exit code 2 means at least one measured change exceeded its limit. A stale snapshot gives exit code 1. Missing data gives exit code 1 when no available reading proves an exceedance. The JSON report includes the before and after readings, observed increase or loss, and each check outcome. Values use bytes for memory, bytes per second for process storage, and hundredths of a percentage point for CPU and I/O pressure. Add `--output-file PATH` to save the report on any of these outcomes.

With `--kind syscall-trace`, use `--working-report PATH` to attach the capture report for a single `--file` trace. Use `--failing-report PATH` for a single `--compare-with` trace. The viewer checks each report against the bytes it loads and includes the capture outcome and preset from the first view. Direct `open-diagnostic` requests use `working_report` and `failing_report` with absolute paths. The same flags work with `w11term --open-syscall-trace` when launching a diagnostic window directly.

For a CPU profile, pass `--before-report PATH` with `--open-cpu-profile` or `open-diagnostic --kind cpu-profile --file PATH`. Pass `--after-report PATH` with the profile supplied to `--compare-with`. Direct `open-diagnostic` requests use absolute `before_report` and `after_report` paths. The viewer opens with the verified sampling settings and remembers the report paths in Recent Diagnostics. If a supplied report fails verification, the open fails and a control request returns the verification error.

The same `--before-report` and `--after-report` options work with `--open-packet-capture` and `open-diagnostic --kind packet-capture`. The packet viewer verifies each supplied report before showing the capture or comparison. It remembers the verified report paths. If verification fails, the control request returns the error and the current capture or comparison stays in place.

```powershell
& $ctl --pid 12345 list-windows
& $ctl --pid 12345 open-diagnostic --window 1 --kind cpu-profile --file '.\before.folded' --compare-with '.\after.folded'
& $ctl --pid 12345 open-diagnostic --window 1 --kind packet-capture --file '.\before.pcap' --compare-with '.\after.pcapng'
& $ctl --pid 12345 open-diagnostic --window 1 --kind syscall-trace --file '.\before.strace' --working-report '.\before.json' --compare-with '.\after.strace' --failing-report '.\after.json'
```

**Activity** shows jobs started from the app in this window, with the original SSH endpoint, current state, and the latest result still available in each tool. Packet and syscall captures report their stop reason and saved path. Select an activity to return to the running job or its result even after switching panes. Linux performance triage shows the live count of checks that have finished, including checks that returned an error. **Stop and keep report** ends the collection early. The report retains collected output, labels unfinished checks as incomplete, and records that you stopped the collection.

### Capture Linux packets and open Wireshark

In the Windows app, select a connected Linux SSH pane and open **More → Diagnostics → Packet capture** or search for it in the command palette. Choose the interface, optional BPF filter, snap length, duration, and byte budget. Turn on **Use RAM-backed scratch storage** to require tmpfs. **Review packet capture** shows the verified host, effective packet limit, scratch location, and tcpdump arguments. **Capture and save…** starts the capture after you choose a new Windows file. **Stop and save** asks the running tcpdump to finish writing its capture, then transfers the verified file. The result reports why the capture ended and how many packets the kernel dropped when tcpdump reports that count.

Expand **Capture settings files** to save the current inputs as a new JSON file or load settings from an earlier run. Loading fills the editable fields and clears the previous review. Select the SSH pane and review the settings for that connection before capturing. The file contains `schema_version: 1` and `options`, using the packet capture request's option fields. It carries the interface, filter, duration, snap length, packet and file limits, byte budget, and scratch settings.

Use `--settings PATH` in place of the capture option flags in both CLI commands. Pass the pane, review ID, connection generation, and output path as usual. Both commands read the settings file when called. If its capture options change after preview, run the review again.

Use `save-packet-capture-settings` to create the same JSON from the capture flags without launching w11term or connecting to SSH. With `--output-file`, it saves a new file and returns its path in the JSON reply. Omit the option to print the settings to stdout.

```powershell
$settings = '.\packet-capture-settings.json'
& $ctl save-packet-capture-settings --interface lo --filter 'udp and port 4321' --seconds 15 --output-file $settings
$plan = (& $ctl --pid 12345 preview-packet-capture --pane 1 --settings $settings | ConvertFrom-Json).result.plan
& $ctl --pid 12345 capture-packets --pane 1 --settings $settings --connection-generation $plan.connection_generation --review-id $plan.review_id --output-file '.\after.pcap'
```

Choose **Save capture report…** on a completed capture to keep a JSON report alongside the PCAP. It is available from the completed result after the SSH pane closes. The report includes the filename, byte count, SHA-256, stop reason, available packet counters, and rolling-buffer outcome. Its `reviewed` section records the verified SSH endpoint and host key fingerprint, the settings, the resolved scratch location, and the effective tcpdump arguments.

Choose **Reuse capture settings** on a completed capture or after verifying a report with recorded settings. The command fills the editable capture form and leaves the displayed capture available. Select the SSH pane for the new run, review the interface and limits, and choose a new output file to start it.

After the new run is saved, **Compare with original capture** opens the source as **Before** and the new capture as **After**. w11term checks the saved sizes and SHA-256 values before comparing. **Back to capture** returns to the new capture.

Pass `--report-file '.\after.pcap.json'` to `capture-packets` to save the report automatically. The reply includes `result.report_path` after export. If the report destination becomes unavailable during capture, the verified PCAP remains saved and the reply includes `result.report_error` alongside `result.capture`. Choose a new path for each file.

Open the capture and choose **Verify capture report…**, or use `verify-packet-capture-report CAPTURE REPORT` from a shell. Either check compares the file's byte count and SHA-256 with the selected report and works offline. You can verify a moved or renamed capture. Windows shows the recorded host and host key, interface, filter, snap length, stop reason, and available drop and rotation counts after a match. The CLI returns the two absolute paths, byte count, digest, and the report's descriptive metadata in `result.details`. A digest-only report returns `details: null`. Invalid digests and mismatches return a nonzero exit code and a JSON error. The digest checks the capture file itself. The host, settings, and counters are the values recorded in the selected report.

```powershell
& $ctl verify-packet-capture-report '.\after.pcap' '.\after.pcap.json' --save-settings '.\packet settings.json'
```

Use `--save-settings PATH` to write the recorded capture options to a new settings file after verification. The reply includes `result.settings_path`. Load the file in the Windows panel or pass it to `preview-packet-capture --settings PATH` for a fresh review.

Choose **Open in Wireshark** after saving. w11term looks in the standard Windows Program Files folders. Use **Choose Wireshark executable…** for another installation. The saved capture stays available after you disconnect the SSH pane or close the packet capture panel.

Choose **Open capture file…** in the same panel to reopen a local PCAP or PCAPNG file from an earlier session. This works without SSH. The panel shows the format, file size, packet count, captured bytes, truncated packets, and interface link types. The timestamp span uses the earliest and latest timestamps and shows how many packets were timestamped. The scan stops after one million records or blocks and reads only a bounded prefix of each packet. A partial summary shows the reason it stopped. **Open in Wireshark** opens the original file for packet analysis. [PCAP format](https://datatracker.ietf.org/doc/draft-ietf-opsawg-pcap/) · [PCAPNG format](https://datatracker.ietf.org/doc/draft-ietf-opsawg-pcapng/) · [Link types](https://www.iana.org/assignments/pcap)

Use `inspect-packet-capture` to read the same summary as schema-version-1 JSON without a running w11term instance. The report records the local filename, numeric link types, and the timestamp span in nanoseconds as a decimal string. A missing span is `null`. An incomplete scan returns the verified prefix with `complete: false` and the reason in `issue`. A file with an invalid capture header returns a nonzero exit code. Use `--output-file` to save the report to a new file and get its absolute path in the CLI reply.

The capture and interface summaries show captured bytes and original packet bytes. Original bytes sum each observed record's packet length before snap-length truncation. For legacy records with a shorter original length field, the total uses the captured length. Use the interface and OS drop counters to check for capture loss when a file provides them. JSON includes `original_bytes` in the overall and per-interface totals. [PCAP packet records](https://ietf-opsawg-wg.github.io/draft-ietf-opsawg-pcap/draft-ietf-opsawg-pcap.html#section-5) · [PCAPNG packet blocks](https://ietf-opsawg-wg.github.io/draft-ietf-opsawg-pcap/draft-ietf-opsawg-pcapng.html#section-4.3)

Add `--all-conversations` to include every tracked IP and transport pair, or use `--filter-conversations 'udp 443 192.0.2.0/24'` to search both lists with the same terms as the app. The optional `conversation_results` object contains `ip` and `transport` arrays ranked by captured bytes. A search with no matches returns empty arrays. The existing top-ten arrays and scan coverage remain available in the same report.

Use **Saved capture interfaces** when a capture contains multiple interfaces. Each entry shows the recorded name when available, link type, snap length, packet count, bytes, truncation, and timestamp coverage. The JSON `interface_details` array includes the same breakdown. PCAPNG sections are numbered starting at one, and interface IDs start at zero within each section. A classic PCAP file has one implicit interface with a `null` section. A `null` snap length means the PCAPNG interface has no limit.

If a PCAPNG file records interface statistics, the panel shows the newest timestamped counter snapshot for that interface. These cumulative counters can report packets received, accepted by the filter, delivered, dropped by the interface, or dropped by the OS. The JSON `capture_statistics` object includes the snapshot time as `timestamp_unix_ns`, a decimal nanosecond string. Missing counters are `null`. Each snapshot is reported once, and the packet-record totals still describe the packets stored in the file. [PCAPNG Interface Statistics Block](https://datatracker.ietf.org/doc/html/draft-ietf-opsawg-pcapng-06#section-4.6)

Expand **Packet timeline** to see packet activity across the whole capture, with the peak bucket and its captured bytes. The timeline uses up to 64 equal-width buckets of at least one microsecond, including empty intervals, and counts packets that have usable timestamps. The JSON `timeline` object gives the start and bucket width as decimal nanosecond strings, followed by packet and byte counts for each bucket. Bucket intervals include their start and exclude their end. A capture without usable timestamps has a `null` timeline. The timeline covers the scanned prefix when the report is partial.

Hover to read packet and captured byte counts. Click one interval or drag in either direction to select a range. The highlight previews your selection until you release the pointer. For keyboard selection, choose **Start interval** and then **Range ends at**. Changing the start resets the selection to that one interval. The default selection is the earliest interval with the most packets.

Switch between **Packets** and **Captured bytes** to rescale the chart without moving the selection. **Go to peak** selects the earliest interval with the highest value for that measure. If all values are zero, the button is disabled. To ask about the selection, choose **Review interval with OpenRouter…** and [review the aggregate figures](#review-terminal-text-with-openrouter) before sending.

The selection includes any empty intervals between its endpoints and skips packets without usable timestamps. A range with zero packets disables opening and saving that range. **Open interval in Wireshark** uses a UTC display filter with the exact start and exclusive end. **Open in Wireshark** opens the full capture. [Wireshark display filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html)

The packet capture panel shows the first and last packet times and the selected interval in the viewing machine's Windows time zone. The comparison shows how the selected elapsed range maps to the local clock for each capture. Each endpoint includes the date and the offset in effect at that instant, including across midnight or a daylight-saving transition.

Expand **IP protocols** for packet and captured-byte counts by outer IP protocol. IPv4 uses its protocol field. IPv6 follows supported extension headers within the first 256 captured bytes and counts unresolved protocol chains separately. The panel also reports unclassified records and identified fragments. It counts observed SYN without ACK, SYN-ACK, RST, and FIN flags when the full TCP header is available, including its options. Later fragments contribute protocol counts when the protocol can be identified. The JSON `ip_protocols` object exposes the same data, with numeric protocol keys in `by_number`. The counts describe captured packets and may include retransmissions. [IANA protocol numbers](https://www.iana.org/assignments/protocol-numbers) · [IPv6 extension headers](https://www.rfc-editor.org/rfc/rfc8200.html#section-4) · [TCP header](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.1)

Expand **IP conversations** to browse tracked outer IPv4 or IPv6 address pairs ranked by captured bytes, with totals and bytes in each direction. This works offline with Ethernet (including up to four 802.1Q or 802.1ad tags), Linux cooked v1 and v2, raw IP, and BSD or Npcap loopback captures. Each captured record contributes once, across all interfaces, with the link header included in its recorded byte count. The panel reports packets without classifiable IP headers and packets omitted after the first 4,096 distinct pairs. A tracked pair continues to accumulate traffic after that limit. JSON lists coverage and the top ten pairs under `ip_conversations`, with packet and byte counts in both `a_to_b` and `b_to_a`. [Link types](https://www.iana.org/assignments/pcap)

Expand **TCP and UDP conversations** to browse tracked address-and-port pairs ranked by captured bytes. Each row combines both traffic directions for one protocol and endpoint pair. The scan tracks the first 4,096 distinct transport pairs independently of the IP conversation list. The coverage count includes classified TCP or UDP packets whose port header could not be used, such as later fragments or truncated transport headers. Packet and byte totals include only records with a usable port header. JSON lists coverage and the top ten pairs under `transport_conversations`. [TCP header](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.1) · [UDP header](https://www.rfc-editor.org/rfc/rfc768.html)

Use **Previous** or **Next** to browse ten pairs at a time. **Filter IP conversations** and **Filter port pairs** search every tracked pair in their respective lists. Enter an exact IP address, address prefix, or CIDR. The transport filter also accepts TCP or UDP, ports, and exact address-and-port endpoints. Separate terms with spaces to require all of them. Select any matching row to open it in Wireshark or save its packets as a capture excerpt.

Select a TCP or UDP row and choose **Open port pair in Wireshark** to open the original capture at that protocol and both address-and-port endpoints, in either direction. The filter selects the transport associated with the outer IP header. Wireshark uses its own dissection and reassembly preferences when displaying the packets. [Wireshark layer filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html#_the_layer_operator)

Select a ranked pair and choose **Open conversation in Wireshark** to open the original capture with both directions of that outer IP pair. The filter uses the layer operator in Wireshark 4.0 or later. [Wireshark layer filters](https://www.wireshark.org/docs/man-pages/wireshark-filter.html#_the_layer_operator) · [Wireshark 4.0 release notes](https://www.wireshark.org/docs/relnotes/wireshark-4.0.0.html)

Turn on **Limit to timeline interval** to apply the selected packet interval as well. The checkbox shows the start and end relative to the timeline start. The interval includes its start and excludes its end. Choose a different interval in **Packet timeline** to change those bounds. The selection remains in effect when the timeline is collapsed. The checkbox starts off for each opened capture.

In **TCP and UDP conversations**, **Limit port pair to timeline interval** controls the same time limit for both conversation views in that capture.

Choose **Compare captures…** to use the displayed capture as **Before** and choose a second PCAP or PCAPNG as **After**. The comparison shows each capture's packet totals, timestamp span, and coverage. It lists changes across all tracked IP pairs, with packet and byte counts in each direction. Deltas subtract **Before** from **After** and describe the two capture windows as recorded. Partial scans withhold deltas, and pairs whose counts could be hidden by a scan or tracking limit show unavailable coverage. Pair counts describe decoded outer IP headers. Non-IP or undecodable packets contribute to capture totals and the unclassified count.

Choose **Swap captures** to reverse Before and After. The conversation filter, selected conversation, and elapsed interval stay in place. Capture reports, clip criteria, and the selected Wireshark source follow their files. If either source changed since an active elapsed comparison was scanned, w11term keeps the current comparison and shows the error. With the order reversed, **Back to capture** opens the new Before capture.

**Average rates over each recorded timestamp span** shows packets, captured bytes, and original packet bytes per second for each file. Each rate divides the observed total by the time between that file's earliest and latest packet timestamps. Original bytes and their rates help compare files recorded with different snap lengths, including comparisons limited to an elapsed interval. A side needs a complete scan, timestamps on every packet, and a positive span. Conversation averages for packets and captured bytes use the same full-file spans, so a pair with identical packet and byte counts can appear if its average rate changed. Transport averages also require usable TCP and UDP port coverage. JSON reports each scope's `average_rates` with `before`, `after`, and the difference when both rates are available. Capture-wide and elapsed-interval rates include `original_bytes_per_second`. It lists pairs whose counts stayed the same under `rate_only_changes`.

Expand **Elapsed packet timeline** to compare bursts on two charts with the same interval widths and vertical scale. Choose **Packets** or **Captured bytes** for both charts. **Combined peak** selects the earliest interval with the largest observed total across both files. Changing the scale alone keeps the selected range and any attached evidence intact.

For ordinary captures, each file's first timestamped record marks zero. Out-of-order records can appear at negative offsets. Hover over either chart to read the same interval on both sides. Click to select one interval or drag in either direction to preview a range. Release to apply the selection. You can also choose a **Start interval**, then use **Range ends at** to include more consecutive intervals. Dots mark missing coverage. The charts highlight the range and show the observed packet and byte totals for both files. The charts count timestamped records from the scanned portion. Intervals between a side's occupied buckets can show zero, and intervals outside its occupied span show unavailable coverage. The Before and After Wireshark buttons open the selected range on each file's original clock when that side has packets in it. Text and JSON exports include the aligned intervals. JSON `timeline` gives the two Unix timestamp origins, shared start offset and bucket width as decimal nanosecond strings. Each bucket contains both observations and uses `null` for a side outside its timestamped coverage.

Expand **IP protocol changes** to see which decoded protocols account for changed packet or byte totals. TCP flag observations show counts and decoded-header coverage for each file. TCP flag deltas require complete scans, no unresolved IP protocol chains, and usable headers for every classified TCP packet on both sides. Text and JSON exports include these observations. JSON uses `protocol_changes` and `tcp_flag_comparison`.

Set **Conversation type** to **TCP and UDP ports** to compare changed endpoint pairs across all tracked ports, including changes in traffic direction. Each row identifies its protocol and both endpoints. Deltas require complete scans, resolved IP protocol chains, and usable port headers for all observed TCP and UDP packets on both sides. If the tracking limit leaves a pair's counts unknown, that side and its delta show unavailable coverage. Counts for pairs tracked on both sides remain comparable when the limit is reached. JSON includes these rows under `transport_changes`.

**Filter conversations** searches across all pages in the selected view. Enter an IP address, address prefix, or CIDR, such as `192.0.2.0/24` or `2001:db8::/32`. The transport view also accepts TCP or UDP, an exact port, or an address and port such as `[2001:db8::1]:443`. Separate terms with spaces to require all of them, such as `tcp 443 192.0.2.0/24`. The count shows how many conversations matched. **Clear conversation filter** restores the full list. Exports always include the full comparison.

Choose **Export comparison…** to save a new Text or JSON report. The report includes both capture filenames, totals, scan coverage, and every changed IP and transport pair across all pages. Use `compare-packet-captures BEFORE AFTER [--format json|text] [--output-file PATH]` to produce the same report offline. JSON is the CLI default and represents unavailable counts and deltas as `null`. Each file is subject to the same scan limits as `inspect-packet-capture`.

In the comparison, select a changed IP or transport pair, choose **Before capture** or **After capture**, and choose **Open conversation in Wireshark**. The source defaults to **After capture**. Wireshark opens the selected original file with both directions of the pair, including when the summary reports zero packets or unavailable coverage for that side. A transport row also filters by the protocol and both ports. Use **Choose Wireshark executable…** to select an installation from the comparison view.

Choose **Open both** beside **Open conversation in Wireshark** to launch the selected pair in both originals at once. For timeline-only review, **Open both intervals in Wireshark** uses the highlighted elapsed range on each file's own clock. An elapsed filter needs a timestamp origin in both captures. The launcher checks both files and filters before starting either process. [Wireshark command-line options](https://www.wireshark.org/docs/man-pages/wireshark.html)

Turn on **Limit to elapsed interval** to apply the selected interval from **Elapsed packet timeline** to the conversation. The same elapsed bounds are translated to the chosen file's clock. The checkbox remains active when the timeline is collapsed. A capture without timestamped records cannot open with the interval applied. Clear the checkbox to open the whole conversation. The interval affects Wireshark only, and the comparison and its exports still cover both files in full.

Choose **Compare selected interval** in **Elapsed packet timeline** to recompute the report for the highlighted range. Counts, protocol and conversation changes, and exports use only timestamped packets reached by the scan at or after the start and before the end. Rates divide by the full range's width. A side needs a complete scan, timestamps on every source packet, and a recorded span that covers the range for rates and signed changes. A scoped conversation opens in Wireshark at the report's range. **Compare whole captures** restores the full report. The equivalent CLI option is `compare-packet-captures BEFORE AFTER --elapsed-ns START:END`, using signed integer nanosecond offsets from each file's first timestamped record. JSON includes both offsets, both absolute ranges, and timestamp coverage in `window`.

Choose **Save capture excerpt…** in a saved capture's timeline, or **Save Before excerpt…** or **Save After excerpt…** in an elapsed comparison. The new capture preserves selected packet bytes, order, and original timestamps in PCAP or PCAPNG. PCAPNG retains the interface definitions needed by those packets and omits capture-wide statistics, comments, decryption-secret blocks, and unrelated metadata. The writer scans the source within the usual record limits and publishes a new file only when the scan succeeds and packets match. For a scripted export, use `clip-packet-capture FILE --elapsed-ns START:END --output-file PATH`. The signed nanosecond bounds are relative to the first timestamped record, include the start, and exclude the end. [PCAPNG format](https://www.ietf.org/archive/id/draft-ietf-opsawg-pcapng-06.html)

Select a conversation and choose **Save conversation excerpt…** or **Save port pair excerpt…** to save both directions of that pair. A comparison uses the selected Before or After source. The export honors an active time limit or the current elapsed comparison window. An IP pair uses the outer IP addresses. A TCP or UDP pair also requires the recorded transport header to contain both ports. Add `--ip-pair A,B`, `--tcp-pair A:PORT,B:PORT`, or `--udp-pair A:PORT,B:PORT` to `clip-packet-capture`. Use brackets around IPv6 addresses with ports. Omit `--elapsed-ns` to select the pair across the whole source, including matching records without usable timestamps.

In a comparison, choose **Save both…** beside the conversation excerpt action or **Save both interval excerpts…** in the timeline. Choose a parent folder. w11term creates a new `packet-excerpts-…` folder with separate Before and After files in their original formats, using each capture's own timestamp bounds. A side with zero matches becomes a readable empty capture. The folder is published after both source scans and both writes succeed. [PCAPNG format](https://www.ietf.org/archive/id/draft-ietf-opsawg-pcapng-06.html)

To save a pair offline, use `w11term-cli clip-packet-captures BEFORE AFTER --output-dir DIR` with `--elapsed-ns START:END`, an IP, TCP or UDP pair filter, or both. An elapsed filter requires a clock on each side. Use `w11term-cli clip-packet-excerpts FOLDER|ZIP --output-dir DIR` with the same filters to narrow a shared pair. It verifies the source manifest when present and keeps the recorded clocks. The JSON reply gives `result.folder` and both `result.excerpts` in Before/After order, including their paths and packet counts.

The pair appears as one **Before + After** entry in Diagnostics history. Choose it to compare the two excerpts again in the original order. The entry's menu can pin the pair, copy both paths, or open one capture on its own. New exports include `w11term-packet-excerpts.json` alongside the two captures. Keep it with the files to preserve each original capture's elapsed zero, even when there are no packets near that point in an excerpt. w11term verifies the byte counts and SHA-256 digests before using those clocks. Pairs without a manifest use each excerpt's own first timestamped packet.

Expand **Exported clip criteria** in a reopened comparison to see the filters used to create it. Narrowing a pair records another step and keeps the earlier criteria. Text reports show the same steps, and JSON stores them in `clip_history` in the order applied. Interval values are decimal nanosecond strings and each side identifies its `elapsed` or `unix` clock. Earlier manifests can still supply clocks without clip criteria.

To open a shared pair, choose **More diagnostic file actions → Open paired packet excerpts…** in Diagnostics overview, drop the folder onto the saved diagnostics area, or run `w11term --open-packet-excerpts "path\to\folder"`. Keep one `before.pcap` or `before.pcapng` and one `after.pcap` or `after.pcapng` in the folder. You can rename or move the folder. Opening it adds the pair at its new location to Diagnostics history.

For an offline report, use `w11term-cli compare-packet-excerpts FOLDER|ZIP [--elapsed-ns START:END] [--format json|text] [--output-file PATH]`. The command verifies both captures when the manifest is present and uses the original clocks for the timeline and any requested elapsed window. Output defaults to JSON on standard output. Comparing or clipping an excerpt ZIP uses temporary storage for the source files.

Use `w11term-cli pack-packet-excerpts FOLDER --output-file pair.zip` to share the captures and their manifest as one ZIP. Use `w11term-cli unpack-packet-excerpts pair.zip --output-dir DIR` to validate the ZIP and publish a new pair folder. Open or compare the folder shown in the JSON reply with the usual commands. Both operations verify the capture digests when the manifest is present. Each archived capture has a 1 GiB limit.

In Diagnostics overview, choose **Save pair as ZIP…** from the pair's file menu. To import a ZIP, choose **Open saved diagnostic…** or drop the ZIP onto the saved diagnostics area, then choose a parent folder. w11term validates the ZIP, opens the extracted pair for comparison, and adds it to history.

```powershell
$summary = & $ctl inspect-packet-capture '.\loopback.pcap' | ConvertFrom-Json
$summary.packets
& $ctl inspect-packet-capture '.\loopback.pcap' --output-file '.\capture-summary.json'
& $ctl compare-packet-excerpts '.\pair.zip' --format text
& $ctl clip-packet-excerpts '.\pair.zip' --elapsed-ns '0:5000000000' --output-dir '.'
```

Opening **Packet capture** with an empty interface starts a read-only device lookup on the selected SSH connection. The suggested device appears first. w11term prefers a default route, then the active device with the highest combined receive and transmit byte count. These are cumulative counters. You can override the choice, refresh with **List capture interfaces**, or type a name if discovery is unavailable. Only **Capture and save…** starts recording after review and destination selection. The fixed action area keeps progress, Stop and errors visible. On completion the view returns to the packet count, size and saved path.

From the CLI, `w11term-cli [--pid PID] list-packet-interfaces --pane ID` returns device names, details, an optional `recommendation` on the first entry, and the connection generation. [tcpdump device listing](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in)

Use a connected Linux SSH pane and review the interface, literal tcpdump filter, limits, and scratch location. Pass the same capture options and the returned connection generation and review ID to record. The host needs tcpdump, Bash, GNU coreutils, flock, getent, the SSH SFTP subsystem, and permission to capture on the selected interface. The per-account lock uses a private directory in the home returned by `getent passwd`. The home must be a directory owned by the account, with no group or world write permission. Symlinked homes are unsupported. The first capture needs permission to create the lock directory. [tcpdump manual](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in)

```powershell
$packetOptions = @('--pane', $pane, '--interface', 'lo', '--filter', 'udp port 4096', '--seconds', '10', '--max-mib', '8', '--tmpfs')
$plan = (& $ctl --pid 12345 preview-packet-capture @packetOptions | ConvertFrom-Json).result.plan
$plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-packets @packetOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\loopback.pcap' --wireshark 'C:\Program Files\Wireshark\Wireshark.exe'
```

Run `stop-packet-capture --pane ID --connection-generation N --job-id HEX` from a separate prompt to finish the matching capture early. Use the pane, connection generation and job ID from the capture command. Choose a fresh job ID for each run. The stop reply confirms the request, and the original command returns the saved capture and its stop reason. Omit `--job-id` when a script only needs to wait for the automatic packet or time limit.

Defaults are 15 seconds, a 192-byte snap length, a 16 MiB budget, and `/tmp` scratch storage. Use `--tmpfs` to verify a RAM-backed mount, which defaults to `/dev/shm`, or choose a path with `--scratch-directory`. The worker requires 1 MiB of free-space headroom and applies a shared Linux-account capture lease. The effective packet limit is the smaller of `--packet-limit` and the number of maximum-size packet records that fit in the budget. A time limit interrupts tcpdump so it can finish writing and report drops.

Set **Rolling capture files** in the Windows panel or pass `--rotate-files 2..16` to both preview and capture to keep a rolling buffer. The total byte budget is divided into equal per-file limits, with room for a full packet record in every file. On the host, a Python 3.8+ worker reads tcpdump’s classic pcap stream and reuses the oldest slot when the next record would exceed the current file’s limit. The capture can continue until the duration or explicit packet limit is reached. The review shows the slot count and per-file budget.

Windows verifies the hashes, headers, and packet records of the retained files, then saves them in capture order as one `.pcap`. **Stop and save** works with the rolling buffer. The result reports the total packets captured, packets saved and files overwritten. [tcpdump capture output](https://github.com/the-tcpdump-group/tcpdump/blob/master/tcpdump.1.in) · [libpcap savefile format](https://github.com/the-tcpdump-group/libpcap/blob/master/pcap-savefile.manfile.in)

SFTP transfers the completed file over the existing SSH connection. w11term checks its size, SHA-256, and packet records before publishing a new local file and reports the packet count, stop reason, and available drop statistics. The private scratch files expire after the transfer lease or are cleaned up after verified receipt. `--wireshark` is optional and launches Wireshark on Windows after saving. If it cannot launch, the reply includes the saved path and the launch error. [Wireshark command-line options](https://www.wireshark.org/docs/wsug_html_chunked/ChCustCommandLine.html)

#### Check packet comparison limits

Use `check-packet-captures BEFORE AFTER` or `check-packet-excerpts FOLDER|ZIP` in CI. Set one or more inclusive limits with `--max-packet-increase N`, `--max-packet-decrease N`, `--max-original-byte-increase N`, or `--max-original-byte-decrease N`. Original byte totals use the packet lengths recorded before snap-length truncation. Add `--elapsed-ns START:END` to check the same elapsed interval on both sides.

```powershell
w11term-cli check-packet-captures baseline.pcap current.pcap --max-packet-increase 10 --max-original-byte-increase 65536
w11term-cli check-packet-excerpts pair.zip --elapsed-ns '0:5000000000' --max-packet-decrease 0 --output-file packet-check.json
w11term-cli check-packet-captures baseline.pcap current.pcap --tcp-pair '192.0.2.1:50000,192.0.2.2:443' --max-original-byte-increase 4096
w11term-cli check-packet-captures baseline.pcap current.pcap --tcp-service '192.0.2.2:443' --max-packet-increase 10
```

Use one of `--ip-pair A,B`, `--tcp-pair A:PORT,B:PORT`, or `--udp-pair A:PORT,B:PORT` to apply the limits to both directions of one conversation. Put IPv6 addresses in brackets when giving ports, for example `[2001:db8::1]:50000,[2001:db8::2]:443`. The check scans for that pair directly, even if the capture has more conversations than the summary tracks. A covered interval with no matching packets counts as zero. If relevant headers are unreadable or incomplete, the result is inconclusive and `conversation.before` and `conversation.after` list the unresolved packet counts. The scoped observations come from `conversation.totals_delta`. The top-level `totals_delta` describes the overall capture or elapsed interval.

Use `--tcp-service PORT|IP:PORT` or `--udp-service PORT|IP:PORT` to match either endpoint of a service while allowing the peer address and port to change between runs. A bare port matches across IP addresses. Use a socket such as `192.0.2.2:443` or `[2001:db8::2]:443` to restrict it to one address. Each matching packet counts once, even if both endpoints match. The JSON report records the selector, counts, unresolved packets, and deltas under `service`. Unreadable headers that could hide a match make the check inconclusive. Use one service or pair selector per check.

The JSON report includes both capture summaries, signed deltas when available, and the outcome of each limit. Exit code `0` means all limits passed, `2` means a limit was exceeded, and `1` means the check was inconclusive or an error occurred. Partial scans and elapsed intervals without full timestamp coverage yield an inconclusive report with unavailable observations. `--output-file` publishes the report to a new file and returns its path in a JSON receipt.

For original captures, pass `--before-report PATH` or `--after-report PATH` to verify a saved report's byte count and SHA-256 against the matching capture. The check includes the recorded filters, stop reasons, kernel drops, and overwritten file counts when available. Kernel drops, overwritten files, or different recorded filters make the check inconclusive. A manual stop or byte-budget stop also makes a whole-file check inconclusive. A fully covered elapsed interval can still be checked after those stops. The JSON retains measured deltas and names the issues under `capture_issues`. Digest-only reports verify the file and leave the recorded capture details unavailable.

### Capture Linux syscalls

In **More → Diagnostics → Syscall trace viewer → Capture over SSH…**, choose a connected Linux SSH pane and a trace target. Review stays at the top as you scroll. The reviewed target and limits appear first, with **Trace and save…** beside Review. While tracing, the progress bar and **Stop syscall capture** stay in view.

- **Attach to PID** traces a running process for 1–60 seconds. Enter its Linux process ID or use **Find Linux process** beside the PID field to search the selected SSH pane by name or number. A selection also checks the process start time at review. Select a preset and limits, then choose **Review syscall capture**. Review reads the process identity without attaching. **Trace and save…** rechecks the executable and start time before attaching. Stop, timeout, the byte limit and disconnect detach the tracer. Tracing can slow the application and record sensitive data. Linux must permit tracing the target.
- **Launch program** starts a new command with your executable, a JSON array of arguments and an optional working directory. Stop or a capture limit ends the launched workload.

Both modes show the reviewed endpoint, executable and strace arguments before you choose a new Windows file. The viewer opens the verified trace automatically. **Repeat capture** keeps the preset and limits and asks for a fresh PID. Portable settings files apply to launched commands only.

From a live SSH Health process or service Main PID, choose **Trace this process** to set up a trace in the Health sidebar. The draft keeps the original connection and PID fixed. Review checks the process start time against the Health reading. Select the process again after reconnecting or if the PID was reused. Adjust duration and filters, review, then choose **Trace and save…** and choose a destination. Cancel keeps the reviewed draft in Health. Confirming the destination opens a viewer tab with the running trace and Stop control. Back from results returns to the original process in Health.

On the CLI, use `--attach-pid 4242 --seconds 10` in place of `--program`, `--arg` and `--directory` for both preview and capture. The global `--pid` still selects the Windows w11term instance. A natural detach reports `detached` without a command exit status.

Use **Save settings…** to export the capture inputs to JSON. **Load settings…** restores those inputs from either a Windows export or a CLI settings file. Review the loaded setup on the selected SSH pane before starting a new trace.

Use a connected Linux SSH pane with SFTP and strace. The per-account lock needs `flock`, `getent` and a home directory owned by the account without group or world write access. Symlinked homes are unsupported. The first capture needs permission to create the lock directory. Launch mode additionally requires `--kill-on-exit`. Review the working directory, executable identity, exact arguments, and capture bounds first. `--arg` can be repeated and each value is passed literally. The command runs as the remote SSH account with stdin, stdout, and stderr disconnected from the terminal.

```powershell
$traceOptions = @('--pane','1','--program','/usr/bin/ls','--arg','-l','--arg','/tmp','--directory','/tmp','--filter','files','--seconds','15','--max-mib','4')
$plan = (& $ctl --pid 12345 preview-syscall-capture @traceOptions | ConvertFrom-Json).result.plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-syscalls @traceOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\example.strace'
```

From a separate prompt, `stop-syscall-capture --pane 1 --connection-generation GENERATION --job-id JOB` requests an early stop on the matching job. Choose a fresh job ID for each run. Stop, the deadline, and the byte limit terminate the launched command and traced descendants. The result gives the stop reason and reports the command's exit status when it completes on its own. A file that reaches the byte limit can end partway through a record.

For comparable runs, save the Linux program, literal arguments, working directory, preset, and limits with `save-syscall-capture-settings`. Pass `--settings-file` to both preview and capture in place of those flags. Each run still selects its own pane, uses its fresh review and job ID, and saves to a new output file.

```powershell
& $ctl save-syscall-capture-settings --program /usr/bin/ls --arg -l --arg /tmp --directory /tmp --filter files --seconds 15 --max-mib 4 --output-file '.\working settings.json'
$traceOptions = @('--pane','1','--settings-file','.\working settings.json')
$plan = (& $ctl --pid 12345 preview-syscall-capture @traceOptions | ConvertFrom-Json).result.plan
& $ctl --pid 12345 capture-syscalls @traceOptions --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id ([guid]::NewGuid().ToString('N')) --output-file '.\working.strace'
```

The original PID-tagged trace includes per-call timing and decoded descriptor details. One byte budget covers the full stream across descendants. w11term checks the SFTP download's size and SHA-256 before acknowledging remote cleanup and saving a new local file. [strace manual](https://github.com/strace/strace/blob/master/doc/strace.1.in)

Add `--report-file '.\working report.json'` to `capture-syscalls` to save a JSON report alongside the trace. It records the reviewed SSH endpoint, the resolved executable and working directory, the literal strace arguments, the stop reason, and the trace's byte count and SHA-256. The reply gives `result.report_path` on success. If the report cannot be written after capture, the trace is still available and `result.report_error` explains the report failure.

```powershell
& $ctl verify-syscall-capture-report '.\working.strace' '.\working report.json' --save-settings '.\syscall settings.json'
```

Verification works offline and accepts a renamed trace with matching bytes. The verified JSON includes the saved capture details at `result.report`.

Use `--save-settings PATH` to write the original capture options to a new settings file and get its absolute path in `result.settings_path`. Load that file in the viewer or pass it to `preview-syscall-capture --settings-file PATH` for a fresh review.

In the Windows syscall viewer, expand **Capture report** after a capture to save its report. Open a single trace file and choose **Verify capture report…** to check the file on disk and view the recorded command, limits, SSH endpoint, and outcome. The viewer accepts the same reports as the CLI.

The viewer shows whether the command ran to completion or the capture stopped early. When comparing saved runs, expand **Capture reports** to verify a report for either side. The report must match the file on disk and the loaded trace. Coverage follows each run when you swap sides, compare summaries, or export the comparison. A just-completed capture carries its outcome automatically.

Choose **Repeat capture…** on a completed capture or verified report to prefill a new capture tab with the original inputs. The original trace stays open. Select a live SSH pane and review the command and limits again. w11term resolves the executable and working directory on the selected host before you choose a new output file and start the capture.

After the repeated capture finishes, **Compare with original trace** opens both runs in a comparison tab. The original appears under **Working** and the repeat under **Failing**. The comparison uses the records already loaded in the viewer, and both trace tabs stay open.

Open **More → Diagnostics → Syscall trace viewer** to inspect a saved trace offline. Open one combined log or select the files from the same `strace -ff` run together. Names ending in `.PID` identify the process for those split logs. w11term merges files with epoch timestamps. It also merges short runs with ordered time-of-day timestamps that fit in a window under 12 hours. A merge across midnight requires at least one file to show the rollover in its record order. When timestamps are ambiguous or incomplete, the viewer keeps the files in their input order. Capture with `-ttt` to retain dates in longer runs. The viewer shows the date, time, and Windows offset in effect at each epoch-timestamped record alongside its original text. [strace timestamp formats](https://github.com/strace/strace/blob/master/doc/strace-log-merge.1.in)

For a combined `strace -r` log, the viewer adds up the record deltas to show elapsed time from the first timed record. Resumed calls keep their entry time and contribute their resume delta to subsequent records. A missing delta on a trace event makes subsequent elapsed times unavailable. The viewer uses the absolute clock when both absolute and relative timestamps are present. Split files with relative timestamps alone keep their file order. [strace relative timestamps](https://github.com/strace/strace/blob/master/doc/strace.1.in)

The viewer groups adjacent calls with the same process, syscall, resource, and outcome. Each group shows its count and available call duration. Select a group to review its original records, including the two lines for an unfinished and resumed call. Search by PID, name, resource, or errno, choose a filter, and select **Apply filters**. A missing absolute path is marked when the same process later succeeds on that path with the same syscall. The original error stays visible. w11term reads up to 64 MiB or one million records per selection. Very long lines are clipped in the preview and remain available in the source file. [strace manual](https://github.com/strace/strace/blob/master/doc/strace.1.in)

Choose **Syscall timing summary** to rank syscalls by total recorded duration, slowest single call, 95th percentile, call count, or error count. The summary starts with all processes. Enter a PID and choose **Apply summary PID** to inspect one process. Select a row for the slowest call's original records. The counts show how many calls had a duration and how many were incomplete. An unfinished call matched to a resume counts once. Recorded durations come from `strace -T` and can overlap across threads or processes.

Select a syscall to see **p50**, **p95** and **p99** beside the slowest call. These values show how long the fastest 50%, 95% and 99% of timed calls took, respectively. For example, if 99 of 100 reads take 1 ms and one takes a second, p99 is 1 ms and the maximum is 1,000 ms. With fewer than 20 timed calls, p95 is always the maximum.

Each percentile is the observed duration at the nearest rank, counting up from the shortest call and rounding the rank up. This includes timed errors. Unfinished and untimed calls stay in the call counts and are excluded from percentiles. Check the number of timed calls before comparing traces. Both summary commands include `p50_duration_ns`, `p95_duration_ns` and `p99_duration_ns` per syscall as decimal strings in nanoseconds, or `null` if no call was timed.

Choose **Calls at or above p95** to inspect individual calls in trace order. This uses the PID you last applied to the summary and includes every call tied at the cutoff. Each row shows the recorded duration and result. Selecting a resumed call reveals both original records. **Back to timing summary** keeps the selected syscall, sort and page. **Back to syscall groups** returns to your earlier group selection.

Choose **Review timing summary…** to open an editable model draft for one trace. The preview marks the selected syscall and includes the current page of up to 48 rows in rank order, plus totals for the applied scope. Change the sort or apply a PID before opening the draft to narrow the question. Process IDs, trace filenames, paths, commands and original records stay local. Check the syscall names and edit or redact the preview before sending. **Back to syscall viewer** returns to your selection.

When a reply cites a row such as `[syscall:2]`, expand **Cited evidence** to select that syscall in the local timing summary. The viewer restores the reviewed sort and page. Only unique, unchanged rows in the approved draft can produce links. Applying a different PID or replacing the trace retires those links. Saved copies keep the text without access to the original records.

For any syscall kept in the approved summary, open **Calls at or above p95** and choose **Attach slow calls to follow-up**. Review the current page of individual durations, relative start times when available, and outcomes. The selected call is marked. The attachment keeps the original citation number even after sorting. Process IDs, paths, arguments and raw results stay local. You can edit the attachment and question before approving a separate request.

Use `inspect-syscall-trace` for the same summary offline. Repeat `--trace` for the files of a split run. In the JSON, durations are decimal strings in nanoseconds or `null` when unavailable. The slowest call includes one-based file positions in argument order and original line numbers. Add `--output-file` to save the report to a new file.

```powershell
& $ctl inspect-syscall-trace --trace '.\trace.42' --trace '.\trace.43' --pid 42 --sort slowest
```

Run `compare-syscall-summaries` to compare aggregate counts and recorded durations by syscall. Each row shows the two summaries and signed deltas from working to failing. It ranks by the absolute change in total recorded duration by default. Choose `--sort slowest|calls|errors` to rank by the change in maximum duration, call count, or error count. Use `--filter NAME` for a case-insensitive substring. Repeat `--working` or `--failing` for split traces and use `--working-pid` and `--failing-pid` to scope runs with different PIDs.

In the Windows syscall comparison, choose **Compare summaries** for the same view. Enter either PID or a syscall name, then choose **Apply summary filters**. Select a syscall to see counts, timing coverage, and deltas. **Open working slowest call** and **Open failing slowest call** open the original records in a separate tab. Close the evidence tab to return to the selected summary row. **Export summary comparison…** saves the same JSON as the CLI. **Back to call comparison** restores the detailed comparison.

Choose **95th percentile** in the single trace or **Change in 95th percentile** in the comparison. Both CLI commands accept `--sort p95`. The single trace orders measured p95 from high to low. The comparison ranks by the size of the change and keeps its sign. A positive `p95_duration_delta_ns` means the failing run was slower at p95. If either side has no calls or any calls without timings, the delta is `null` and the row sorts after measured changes.

Duration deltas use decimal nanosecond strings and are null when any recorded call in the row lacks timing. A syscall absent from one side has zero recorded total duration for that comparison and no maximum. Each side retains the timed-call count and original file and line positions for its slowest recorded call. Total duration can overlap across threads. The command runs offline and accepts `--output-file` to save a new JSON report.

Syscalls with recorded error codes include `errno_changes`, ranked by the absolute count change for each errno. Each side gives the count and the file and line positions for the first record with that code. The `later_successes` count shows how many missing-path errors had a later matching success for the same syscall, absolute path, and process. The Windows **Errno breakdown** lets you select an error code and open its first original record on either side where it occurred. The aggregate `--max-error-increase` limit still checks the total error count per syscall.

```powershell
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'read' --sort total
```

Add `--max-total-increase-ms`, `--max-slowest-increase-ms`, `--max-p95-increase-ms`, `--max-call-increase`, or `--max-error-increase` to check per-syscall increases in CI. Each limit is inclusive and applies to every selected syscall. Duration limits accept nonnegative milliseconds with up to six decimal places. Call and error limits accept nonnegative whole counts.

For example, `--max-p95-increase-ms read=3` allows a rise of up to 3 ms in the 95th percentile of reads. A faster maximum can still accompany a slower p95. An unavailable p95 delta makes this check inconclusive.

Use `--max-errno-increase ERRNO=N` to check one error code per syscall. Repeat the option for different uppercase error codes. A selected syscall with no occurrences of that code on one side has a count of zero for that side. The report identifies each limit with `metric: "errno"` and its `errno` field. Combine these limits with the aggregate error limit and the same syscall and PID filters.

Set individual limits in the same run with `SYSCALL=N` or `SYSCALL=MS` for count or timing options, and `SYSCALL:ERRNO=N` for errno limits. The name matches the recorded syscall exactly within the active PID and text filters. You can combine a broad limit with limits for specific syscalls. Each scoped JSON entry includes `syscall` and `matched_syscalls`. A limit is inconclusive when its syscall is absent on both sides or excluded by the filters.

The command writes its report for every outcome. A verified partial capture or different recorded capture presets make the check inconclusive with exit code 1. Otherwise, an observed increase over any limit exits with code 2. If no limit is exceeded, missing matched syscalls, unavailable timing for a checked metric, or incomplete records in the selected process scope also make the check inconclusive. Otherwise the check exits with code 0. `budget_check` includes the outcome for each limit and the syscall with the largest increase. Duration limits and increases are decimal nanosecond strings in JSON.

Both `compare-syscall-summaries` and `compare-syscall-traces` accept `--working-report PATH` and `--failing-report PATH` for [saved syscall capture reports](#capture-linux-syscalls). Each supplied report must match the byte count and SHA-256 of the single trace file on that side. The JSON includes the verified `capture_outcome` for each supplied report. A user stop, time limit, or byte budget on either side makes a checked comparison inconclusive with exit code 1, even when all available records parse cleanly. The report still includes the observed changes and increases. A traced command that exits with a nonzero status is a completed capture and can still be compared.

`capture_outcome.preset` records the syscall filter used during capture. When both recorded presets are available and differ, the JSON includes `capture_preset_mismatch` with the working and failing values. Both Windows comparison views show the mismatch. Checked comparisons exit with code 1 because the presets can omit different calls. Observed rows and their evidence remain available.

```powershell
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'read' --max-total-increase-ms 1.25 --max-error-increase 0
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --filter 'openat' --max-errno-increase EACCES=0 --max-errno-increase EIO=1
& $ctl compare-syscall-summaries --working '.\working.strace' --failing '.\failing.strace' --max-error-increase openat=0 --max-errno-increase connect:ETIMEDOUT=0 --max-total-increase-ms read=3.5
& $ctl compare-syscall-summaries --working '.\working.strace' --working-report '.\working.json' --failing '.\failing.strace' --failing-report '.\failing.json' --max-errno-increase EACCES=0
```

Choose **File descriptors** to follow open files, sockets and pipes. Search by path, `PID 123`, or `FD 4`. Reuse of the same descriptor number produces separate lifetimes. **Show related lifetimes** follows duplicates and inherited copies of the same open file description. Select a lifetime for the original calls that established, used, or closed it, including observed sharing of a descriptor table and close-on-exec. A lifetime first seen after open or still active when the available records end is labelled with the evidence available. Use the all-calls capture preset and retain timestamps when tracing several processes to capture more of these transitions. [Linux clone(2)](https://man7.org/linux/man-pages/man2/clone.2.html) · [Linux close(2)](https://man7.org/linux/man-pages/man2/close.2.html)

Open the working capture and choose **Compare with failing trace…**. The comparison pairs processes by the executable and observed ancestry, then aligns syscall sequences by name and resource. It uses recorded descriptor lifetimes and process relationships to interpret numbers that differ between runs. Select a change to see both original records, the result or count delta, and available timing relative to each run's start. Turn on **Include timing-only changes** to include calls that differ by at least 1 ms and by at least a quarter of the slower duration. Some alignments are marked uncertain when evidence is incomplete or several sequences could match. Use the evidence arrows to see each record inside a repeated group.

With timing-only changes enabled, edit **Minimum timing change (ms)** and **Minimum share of slower call (%)**, then choose **Apply timing thresholds**. A matched call must meet both minima. Leave either field blank to use its default. Changing these values keeps the applied filter and any timing reference that still resolves. Added calls, missing calls, changed counts, and changed results are independent of these cutoffs.

The comparison keeps up to 20,000 change rows. It gives added, missing, result, count, and uncertain rows priority over timing-only rows so that many small timing changes leave room for later differences in behavior. The viewer reports when it omitted timing evidence and timing-only changes are visible.

Choose **Open working evidence** or **Open failing evidence** to open that run in a separate trace tab at the group and raw-record page containing the selected call. The viewer marks the call in its original records. Close the source tab to return to the comparison with its filter, timing reference, and selected evidence in place.

Choose **Swap runs** to make the other trace the working baseline. The viewer realigns the loaded records, recalculates the deltas, and reapplies the active filter. It selects the first visible divergence and keeps your timing reference when the same calls still align. **Choose another failing trace…** and **Back to working trace** use the new baseline.

Choose **Use selected pair as time zero** to measure from the selected calls. Earlier calls show negative offsets and later calls show positive offsets in their respective runs. A pair needs a reliable match, equal group counts, and usable times on both sides. For example, two epoch-timestamped calls in a run can be compared when its first record has no timestamp. The reference stays fixed while you change the selection, filter, or page. Choose **Use run starts** to reset it.

Choose **Find timing reference…** to search all reliably aligned call pairs with usable clocks, including unchanged calls and changes hidden by the current filters. Search by syscall, resource, or a one-based source position such as `1:25`. The source number follows the order in which you opened that run’s files. Select a pair and choose **Use timing reference** to reapply the current window around that pair. If the results show only the first 240 matches, narrow the search by name, resource, or source line.

Enter terms such as `openat ENOENT /tmp/settings` and choose **Apply change filter** to narrow the comparison by syscall, resource, executable, change type, or errno. Searches ignore case. All terms must match the change or its paired evidence. If an errno matches a call inside a repeated group, the viewer opens that pair of original records. Clear the field and apply again to remove the text filter.

Use **Change type** to show one exact category, such as **Added call**, **Missing call**, or **Changed result**. It applies alongside the text filter and stays selected when you swap runs. Choose **Changed timing** to enable timing-only changes and show just that category. **All change types** clears the category restriction.

Use **Alignment confidence** to show reliable or uncertain matches across any change type. It combines with the other filters and stays selected when you swap runs. **All alignments** shows either confidence level.

Expand **Filter by process** above the change list to enter the working PID, the failing PID, or both. Apply the filter to show changes for that process pair, including calls added or removed on either side. The list shows the recorded PIDs alongside the syscall and resource. Missing PIDs and combinations that do not form a process pair are reported when you apply the filter. Swapping the runs swaps the two PID filters.

Expand **Time window**, enter either or both inclusive bounds in milliseconds, and select **Apply time window**. Clear both fields and apply to show every time again. The window uses each run's start or the current timing reference and updates when you change that reference or swap runs. It combines with the applied text, change type, and alignment filters. You can still inspect other pairs in a repeated group. If the selected pair falls outside the applied filters, the export uses the pair that matched.

Choose **Export comparison…**, then choose Text or JSON under **Save as type**. Both formats include all changes that pass the applied filter and timing setting across every results page, with counts, available duration deltas, and source file and line references. If you set a timing reference, both formats include it and the available offsets. Text includes the original lines within the viewer's preview limits. JSON uses the CLI schema below.

To restore settings from a viewer or CLI JSON export, choose the folder button next to **Export comparison…** and open the report. This reapplies the saved text, process and alignment filters, change type, timing thresholds, window, and reference to the two traces already open. Source positions use the current working and failing file order. If a saved PID or reference cannot be matched, the viewer keeps the previous settings.

Use `compare-syscall-traces` to compare saved runs from a script without a GUI or SSH connection. Repeat `--working` or `--failing` to supply each side's `strace -ff` files. The command uses the viewer's normalization and matching, including errno filters and the default of hiding timing-only rows. Add `--include-timing` to include those rows. Use `--anchor WORKING_FILE:LINE,FAILING_FILE:LINE` to choose a reliably aligned pair, including an unchanged call. File positions and line numbers start at 1. File positions follow the order of the arguments for each side. An unfinished and resumed call uses its entry time.

Use `--change-kind result|added|missing|count|unaligned|timing` to select one exact category. `--change-kind timing` also enables the timing thresholds. When a category is selected, viewer and CLI JSON reports include `change_kind`. A CLI `--fail-on-change` check uses the same category and text filters.

Use `--alignment reliable|uncertain` to select rows by alignment confidence. Viewer and CLI JSON exports record the selection in `alignment_filter`. In a reliable-only `--fail-on-change` check, uncertain rows that pass the other filters are counted in `excluded_uncertain_changes` when present. If the check finds only those uncertain matches, it exits inconclusive even though the displayed results are empty.

Use `--working-pid PID` and `--failing-pid PID` to apply the same process filter in the CLI. JSON records the active filters in `working_pid_filter` and `failing_pid_filter`, and the recorded process pair for each row in `working_pid` and `failing_pid` when available. Replaying a comparison report restores its applied PID filters.

Use `--time-from-ms` and `--time-through-ms` to select changes by when the calls started. Both bounds are inclusive and either can be omitted. Values are signed milliseconds with up to six decimal places, relative to the start of each run or to the selected `--anchor`. A pair qualifies if its working or failing start is inside the window. In a repeated group, one changed pair must satisfy both the time window and any errno search. The report gives that pair's source lines, while group counts and representative values still describe the whole group.

JSON records the bounds in `time_window.from_ns` and `time_window.through_ns`. When a change has no qualifying pair with a known time but a missing timestamp could put it inside the window, the report counts it in `unplaced_time_changes`. These changes make `--fail-on-change` inconclusive if the check otherwise finds no reliable match.

Use `--min-timing-ms` and `--min-timing-percent` with `--include-timing`. Milliseconds can have up to six decimal places. The percentage is a whole number from 0 to 100. A zero disables that minimum, and identical durations stay out of timing-only results. Custom minima appear in the JSON `timing_thresholds` object as nanoseconds and percent.

Use `--options-from-report PATH` to repeat the applied settings from a JSON syscall comparison exported by the viewer or CLI. It restores the text filter, change type, alignment confidence, timing thresholds, time window, and timing reference. Supply the working and failing files explicitly and in the original order for split traces. Any saved timing reference must still resolve to a reliably aligned pair at those source positions. You can add verified capture reports, `--fail-on-change`, and `--output-file` to the new run. The command computes fresh results from the supplied traces.

Comparison reports use a 256 MiB limit for both export and import. Import reads the settings from a regular file and skips the saved change rows. Narrow the filter or split the source traces to produce a smaller report if an older export exceeds the limit.

```powershell
$report = & $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --filter 'openat ENOENT' | ConvertFrom-Json
$report.changes
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --anchor '1:12,1:15'
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --anchor '1:12,1:15' --time-from-ms -2 --time-through-ms 8.75
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --include-timing --min-timing-ms 0.2 --min-timing-percent 15
& $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --options-from-report '.\reviewed-comparison.json' --fail-on-change
& $ctl compare-syscall-traces --working '.\working.21' --working '.\working.22' --failing '.\failing.77' --failing '.\failing.78' --include-timing --output-file '.\syscall-comparison.json'
```

The schema-version-1 JSON includes the source file names, merge order, comparison limit status, and all matching changes. Each change contains counts, timing when available, alignment confidence, and the file and line references for the representative evidence pair or the pair matched by the filter. The `representative_working_result` and `representative_failing_result` fields describe the group. Read `working_evidence` and `failing_evidence` for the exact call that matched an errno filter and its `elapsed_ns` from the start of that run. A timing reference adds a top-level `timing_anchor` with the source of each call and a signed `offset_from_anchor_ns` to evidence with usable times. With `--output-file`, the command writes a new report file and returns its path at `result.path`. Errors return a nonzero exit code and a JSON reply on stderr.

Add `--fail-on-change` to check the rows selected by the applied filter and timing setting in CI. The command writes the full comparison report even when the check fails. A verified partial capture or a recorded preset mismatch makes `change_check.status` `inconclusive` (exit 1). Otherwise, the status is `changed` (exit 2) when at least one matching change has a reliable alignment. Without a reliable matching change, matching uncertain rows, incomplete or unrecognized records, or a comparison limit make it `inconclusive`. The remaining outcome is `unchanged` (exit 0). The check includes counts for reliable and uncertain changes and incomplete records on each side.

JSON includes `timing_limited: true` when the row limit omitted timing-only changes. That omission affects `limited` and the CI check when `--include-timing` is active. Descriptor and behavioral limits affect both modes.

```powershell
$json = & $ctl compare-syscall-traces --working '.\working.strace' --failing '.\failing.strace' --filter 'openat EACCES' --fail-on-change
$comparisonExit = $LASTEXITCODE
($json | ConvertFrom-Json).change_check
```

### Collect an SSH Health snapshot

When the host supplies comparable timing counters, each block device's `interval.timing` object includes `read_wait_micros` and `write_wait_micros` for completed requests, and `average_queue_thousandths` for the mean requests in flight over the interval. Unavailable readings are `null`, including wait times when no request of that direction completed. Older snapshots and intervals without any timing omit the object.

Run `w11term-cli ssh-health-snapshot --pane ID [--connection-generation N] [--processes] [--process-io] [--output-file PATH]` against a connected Linux SSH pane. The command takes two bounded readings on sibling SSH channels and waits one second between them. The interactive pane remains available and the command leaves focus and the sidebar alone. Add `--processes` to include process CPU and resident memory, or use `--process-io` to include those readings and process storage I/O.

The reply includes `pane` and `connection_generation`. It includes the versioned `snapshot` object by default. With `--output-file`, it writes the snapshot to a new JSON file and returns `snapshot_path`. The file opens in the SSH Health viewer and uses Windows-local offsets for both sample timestamps. A requested generation must match the pane's current authenticated connection. Closing or replacing that connection interrupts collection.

The optional `mount_coverage` and `capacity_coverage` fields describe the disk sections independently. Mount inventory can be `complete`, `partial`, or `unavailable`. Capacity also supports `timed_out`. Incomplete scans can still include usable `mounts` and `space` readings. Older snapshots may omit both fields.

`memory.activity` contains the available swap-in and swap-out rates in millipages per second and the major page fault rate in millifaults per second. Divide the integer values by 1,000 for the rates shown in the app. For example, 190 means 0.190 pages/s or faults/s, according to the field. The counters are independent, so a reset or missing value can leave one rate unavailable while another remains measured. Each rate requires comparable samples on the same known Linux boot. [Linux virtual memory counters](https://man7.org/linux/man-pages/man5/proc_vmstat.5.html)

The `memory` object includes `oom_kills_since_boot` and `oom_kills_since_previous_sample`. The interval count needs two readings with a known matching boot ID and a nondecreasing counter. Missing or incomparable values are `null`. The Memory panel’s journal link uses the Windows time from the start of the earlier probe to the end of the later probe. The Windows and Linux clocks should agree when matching those times to the journal.

The direct request uses `verb: "ssh-health-snapshot"` with `pane`, optional `connection_generation`, optional booleans `processes` and `process_io` (both default false), and optional absolute `output_file`. When collected, `snapshot.processes.storage_io` includes `readable_processes`, `interval_seconds`, and `baseline_partial`. Each process entry then has a `storage_io` object with `read_bytes_per_second` and `write_bytes_per_second`, or `null` if its rate is unavailable. The interval and baseline coverage are `null` when the samples cannot be compared.

With either process flag, each process entry also includes `major_millifaults_per_second`. Divide by 1,000 for major page faults per second. A rate requires two comparable samples for the same PID and process start time. An unavailable rate is `null`.

### Save retained SSH Health history

Open **SSH Health** on a connected pane and wait for a sample. Run `w11term-cli ssh-health-history --pane ID [--connection-generation N] [--output-file PATH]` to read the two-minute history already retained by that window. The command uses no additional SSH probes and leaves focus and the sidebar alone. A requested generation must match the pane’s current authenticated connection.

To inspect the same readings in the GUI, click **Last sampled** in the SSH Health overview. **Recent SSH Health history** opens **Inspect interval** on the last sampled column. This uses the current pane and authenticated connection, starts no additional probe and writes no file. The view pauses the live overview until you choose **Return to SSH Health**. The terminal and any independent timed recording remain available. You can save the frozen JSON from the inspector or use **Compare with saved SSH Health history…**. The comparison labels this input **Frozen live history**. Returning to the inspector preserves the interval and baseline.

Each retained or timed bucket keeps its highest available swap-in, swap-out, and major fault rate under `peaks.memory.activity`. Compare histories to see each rate's peak, its sample time, and the number of intervals that measured it.

The reply includes `pane`, `connection_generation`, `sampled_at`, and `stale`. It includes the offline viewer’s versioned `history` object by default. With `--output-file`, it saves a new JSON file and returns `history_path`. A stale report contains the last good readings and their original Windows-local offsets. The command fails clearly when the pane has no retained sample or the destination already exists.

Each bucket keeps the largest measured read wait, write wait, and average queue depth for each block device in the optional `peaks.block_io.devices[].timing` object. The fields use the same units as snapshot timing. Missing readings remain gaps. Older history files open with the disk rates and busy time they captured.

In **Inspect interval**, CPU and RAM share a 0–100% scale. When rate samples are available, the network and disk plots line up below them. RX and TX share one scale, and reads and writes share another. Each pair scales to its highest reading in the window. A dot marks a missing measurement. A short bar on the bottom edge means zero. Each value is an interval peak, so two peaks in one column may have occurred at different times.

**Show pressure stalls** adds a plot on the same time axis when the history includes Linux pressure data. The resource picker lists only the recorded resources. The bars show the interval peaks of the 10-second averages in hundredths of a percent. **Some** measures time with at least one task stalled and **Full** measures time with all non-idle tasks stalled. Both rows use the same scale up to the displayed peak for the chosen resource across the recording. A row without any readings stays hidden. **Jump to peak** opens the corresponding pressure resource and preserves the baseline.

When the plot is open, **Full range** includes the chosen pressure series in the table, Markdown and reviewed analysis. The PSI rows use only measured values and keep an extra decimal place when a median falls between two hundredths of a percent. **Changes only** keeps spikes between equal endpoints. Closing the plot leaves the endpoint details and any staged excerpt intact.

Hover over any plot to see all the values for a column and the local time of its last sample. Click a column or use the interval picker to select it. The white underline marks the selection on each plot. **Use interval as baseline** adds a gold mark above that column.

Drag with the left mouse button to select a full range. The first and last sampled columns in the direction of the drag become the baseline and selection. Missing columns between them stay visible. A shorter selection leaves any existing baseline in place. On the CPU heatmap the starting row chooses the core. The report updates on release and keeps your **Changes only** setting.

Check **Full range** beside **Changes only** to include all columns between the pin and the selection, including both ends. The gold line spans the same range even when the selected interval is older. **Seen** counts measured values for that series out of all columns in the range. The table computes the median from recorded interval peaks, averages the two middle values for an even count, and gives the latest time for a tied maximum. Gaps stay out of the calculation. This describes the recorded peaks only. It cannot show how long a load lasted inside an interval.

The table follows the plotted CPU, RAM, selected logical CPU, pressure metrics, network interface and disk. **Changes only** keeps a row when its values differ or when the source is missing from some sampled intervals. A gap across the whole host affects coverage alone. The endpoint comparison below still shows differences between the two chosen columns. The Markdown export captures both views. Clearing the baseline resets both options.

Choose a **Peak** cell in the table to inspect that metric’s highest reading within the selected range. This opens a single interval, so logs and analysis apply to the peak alone. Explore other columns or change the plotted sources, then select **Back to range** beneath the charts to restore the previous endpoints, charts and filters. Pinning a new baseline, dragging a new range or restoring a view from the analysis heading replaces that return point.

**Show CPU cores** opens the group containing the busiest logical CPU in the selected interval. The heatmap shows up to eight recorded IDs at a time. Use the arrows to change groups and the CPU picker to select a row. Amber starts at 75% and orange at 90%. A dark blue cell represents a measured zero. A dot means that CPU has no reading. Hover for the exact core and host percentages or select a cell to keep that row and interval. **Jump to peak** on a logical CPU opens its group automatically. These controls use the saved readings and leave the baseline and device choices intact.

The viewer starts with the interface and disk that recorded the highest rate in either direction. If there are several, use the selector above each plot to switch sources. Interface indexes and disk sequences distinguish devices that reused a name. Switching keeps your selected interval and baseline. The measurements below the plots still cover every recorded source.

**Jump to peak** selects the interval and the device that produced the peak. For example, choosing a disk read wait switches the disk plot to that drive and keeps the current network interface. The menu includes the interface index or disk number and sequence when names repeat. A CPU, memory or pressure jump keeps both device choices. The baseline stays pinned.

**Processes at interval peaks** is available in recent live history. Health retains up to ten CPU and ten resident-memory rows for each interval from the existing process samples. Expand **CPU** or **Memory** in live Health to collect them. CPU requires two comparable samples. Each table shows its own sample time in the Windows time zone, including milliseconds. With several readings in one interval, the table follows the highest plotted host percentage. Ties use the newest matching process sample. A higher reading without a ranking leaves that table unavailable. CPU usage can exceed 100% across cores. RSS can count shared memory in several processes.

Pin a baseline to compare process rankings at the two endpoints. Match by PID and process start time within the history. A renamed process shows both names. Rows with two values appear first, ordered by absolute change. **Not listed** means the process was absent from a sampled ranking. **No sample** means the ranking was unavailable. Neither counts as zero. **Changes only** hides unchanged rows and keeps one-sided entries. CPU deltas use percentage points and RSS deltas use bytes.

Use **Search recent process rankings** to find a process across all recorded CPU and memory rankings, including earlier intervals. Enter an exact PID or words from a name in any order. Each process appears once, with the most recent name and local time that matched. A reused PID has a separate result. Choose a result to clear the search, open its matching interval and follow its charts. Clearing the field without choosing a result returns to your previous view. The search runs locally and only covers processes that appeared in the rankings.

Select a row in either table or its comparison to follow that process through the open history. The two charts show its CPU and RSS at the host peaks. Hover over a reading for the process name and local sample time. Dots indicate gaps or missing ranks. **Previous ranked interval** and **Next ranked interval** skip columns where neither ranking includes the process. Each peak button jumps to the latest occurrence of the highest recorded value for that metric. The pin and filters stay in place. **Close process history** hides the charts.

The charts use the original samples and never query a live PID. Process names, PIDs and start times from these rankings stay out of history JSON, Markdown and model previews. Timed recordings and reopened history files do not include the tables.

In **Inspect interval**, **Logs around sample…** opens a five-minute window around the selected measurement on the matching SSH pane. System and service journals use the history's `boot_id` when it was recorded, and their saved log snapshots include that boot ID. Older histories use the time window across available boots. Docker logs use the same time window.

With **Full range** enabled and two distinct sampled columns marked, **Logs between samples…** uses each column’s last recorded timestamp. It includes the whole second of each endpoint, even if you dragged backward. The displayed **Before** time is the first excluded second. Missing columns inside the selection stay in the query. These are observation times. A metric may have peaked earlier within its bucket. If the timestamps run backward in the recording or the query would exceed five minutes, the menu keeps the **Logs around sample…** label and behavior. Returning keeps the original selection, baseline and filters.

**Service journal** lists exact service instances found in up to 2,048 available journal entries in the window. The picker shows when it reached that limit. **Current services** switches to the live inventory and keeps the original time and boot filters when you open a unit's journal.

The direct request uses `verb: "ssh-health-history"` with `pane`, optional `connection_generation`, and optional absolute `output_file`.

Both retained and timed histories can include a bucket’s optional `oom_increase` object. Its `kills` count sums the increases observed in that bucket. The `from` and `observed_at` timestamps delimit the sampled window and keep their Windows offsets. A window can span missed probes. An absent object means the bucket has no recorded increase. Use **Inspect interval** to see the evidence offline or open its kernel journal from a matching SSH pane.

#### Capture the kernel journal for a saved OOM increase

Run `w11term-cli ssh-health-oom-log --pane ID --history history.json --output-file kernel.txt` with an authenticated SSH pane for the recorded host, account, and port. The command selects the most recent recorded increase, queries the exact saved probe window on its Linux boot, and saves a normal SSH log snapshot. Open it in Diagnostics or share it alongside the Health history. The SSH shell and window focus stay available while the tool channel works.

Use `--seconds-before-latest N` to select a specific saved bucket. The interval age is one of 0, 5, …, 115 seconds. Use `--connection-generation N` to require a specific authenticated connection, or add `--original-timestamps` to keep the server's timestamps. The JSON reply includes the snapshot path, chosen bucket age, and original `oom_increase` evidence. A missing increase or endpoint mismatch fails before opening the journal channel.

The direct request uses `verb: "ssh-health-oom-log"` with `pane`, absolute `history_file` and `output_file` paths, and optional `seconds_before_latest_interval`, `connection_generation`, and `original_timestamps`.

#### Share a recorded OOM incident

In the kernel journal opened from a recorded OOM increase, choose **Save OOM evidence bundle…**. The journal must show the incident's exact boot and time window with all severities. The export uses the displayed journal and the history already loaded in Health. A live incident can be saved while its evidence is still retained in the Health history.

```powershell
w11term-cli pack-ssh-oom-evidence health.json kernel.txt --output-file incident.w11oom
w11term-cli unpack-ssh-oom-evidence incident.w11oom --output-dir 'restored incident'
w11term-cli summarize-ssh-oom-evidence incident.w11oom
w11term-cli compare-ssh-oom-evidence before.w11oom after.w11oom
```

These commands work offline. Pack the snapshot from `ssh-health-oom-log` with the same Health history. When capturing an older bucket, pass the same `--seconds-before-latest N` while packing. The journal must match the endpoint, Linux boot, and exact probe window, with all severities and with no dropped or shortened lines in the snapshot header.

The bundle keeps the two original files and a SHA-256 checksum for each. In Diagnostics, choose **Open saved diagnostic…** and select the `.w11oom` file. Diagnostics verifies the bundle and opens its recorded OOM interval. Use **Open bundled kernel journal** to search the saved journal offline, then **Return to SSH OOM evidence** to return to the interval. Use `w11term --open-health-oom-evidence PATH` to open the same view at startup.

Unpacking restores `health.json` and `kernel.txt` to a new directory. The JSON receipt includes their paths and the selected OOM evidence. The pack and unpack commands require new destinations.

Expand **Kernel journal victims** in Diagnostics to see recognized kill records, including the task, PID, scope, UID and resident memory when reported. Adjacent kernel context for the same task and PID can identify the memory cgroup over its limit and the victim's own cgroup. Use the journal icon beside a victim to jump to its original line. Timestamps use the viewing machine's Windows time zone.

The summary command verifies the bundle before reading it and returns the sampled increase under `evidence` and the recognized records under `journal`. The journal count covers recognizable messages in the captured journal, while the sampled increase comes from the Linux counter. A journal with zero recognized records can still accompany an observed increase. The summary includes the first 64 records in journal order and reports additional recognized records and oversized lines skipped during scanning.

Use **Compare saved diagnostics…** to choose two OOM bundles. The view shows each endpoint, boot, sample window, counter increase and journal count. Groups match the exact task name, scope, and available cgroup paths across the two captures. A PID is specific to its own recorded kill. Each group shows the number of retained records and peak reported RSS on each side, and opens the first matching journal line. Swap Before and After to reverse the view.

The comparison CLI verifies both inputs and returns their separate summaries plus `groups`. It counts all recognized records for up to 256 distinct groups per side and reports ungrouped records separately. The `groups_complete` field is false when any records were left ungrouped or an oversized line was skipped. Groups with missing cgroup paths are distinct from groups with known paths. Use `w11term --open-health-oom-evidence before.w11oom --compare-with after.w11oom` to open the comparison directly.

When the kernel journal includes a named memory-controller dump for the same event and limiting cgroup, the victim also shows recorded memory, swap, combined memory and swap, or kernel-memory usage and limits as available. The kernel's `failcnt` is shown with each reading. Choose its journal icon to open the exact source line. The offline summary includes those readings under `cgroup_limits`, in bytes. Comparisons show the first matched dump per group on each side. [Linux memory-controller dump](https://github.com/torvalds/linux/blob/v6.12/mm/memcontrol.c#L1427)

### Record SSH Health for a fixed duration

The SSH Health sidebar offers **Record SSH Health history** beside the sample time. Choose a duration and keep working in the terminal while the original SSH pane records in the background. Return to the sidebar to save the completed history or cancel a recording in progress.

**Inspect SSH Health recording** opens the completed recording in the history viewer. You can compare its intervals, export an interval comparison, or save the recording as a history file from there.

Use **Compare with saved SSH Health history…** to compare a completed recording against a saved baseline before writing a history file. The comparison can save both inputs in a single archive.

Run `w11term-cli ssh-health-record --pane ID --seconds SECONDS [--connection-generation N] [--output-file PATH]` to collect a fresh history from an authenticated Linux SSH pane. Choose a multiple of five seconds from 5 through 115. The first sample starts immediately and a sample starts every five seconds through the requested duration. The command uses sibling SSH channels and works with the sidebar closed. You can keep typing in the pane, or use another tab. Each SSH transport supports one recording at a time.

The reply contains the same history and Windows-offset timestamps as the retained report, plus `successful_samples` and `missed_samples`. With `--output-file`, the CLI saves a new history file and returns `history_path`. Reopen it from Diagnostics or with `w11term --open-health-history PATH`. An unsuccessful first probe or a disconnected or replaced SSH connection ends the request with an error. Later probe failures leave gaps between successful samples, and a missed final sample marks the last retained reading stale. Closing the CLI during collection cancels the recording.

Add `--oom-evidence-file incident.w11oom` to include OOM evidence in the same run. After saving or preparing the Health history, w11term uses the original SSH connection to capture the latest recorded increase’s kernel journal and write the bundle. If you also save the history to disk, the bundle contains those same bytes. The two destinations must be separate new files.

The reply’s `oom_evidence.status` is `saved`, `no-recorded-increase`, or `failed`. A saved result includes the bundle path and selected increase. A recording with no observed increase keeps its history and creates no bundle. If the journal or bundle write fails after recording, the response retains the history or its path, includes an error under `oom_evidence`, and the CLI exits 1.

The direct request uses `verb: "ssh-health-record"` with `pane`, `seconds`, optional `connection_generation`, and optional absolute `output_file` and `oom_evidence_file`.

### Compare saved SSH Health histories

Run `w11term-cli compare-ssh-health-history (BEFORE AFTER | ARCHIVE) [--format json|markdown] [--changes-only] [--output-file PATH]` to compare SSH Health histories from the sidebar or a timed recording. The command runs offline. It compares the maximum observed value for each metric over each file's full history. Use `--changes-only` to hide rows with equal peaks and equal measured interval counts. JSON is the default format. Markdown includes the source filenames, coverage, and Windows-local peak time in each resource group. Use `--output-file` to write a new report and return its path.

The versioned `w11term-ssh-health-history-comparison` JSON gives each input's endpoint, sample times, stale flag and measured intervals. `missing_intervals_within_span` counts gaps between the first and last recorded intervals. Each metric reports its peak, the most recent interval that reached it, and how many intervals measured it. Dates and offsets use the Windows time zone. Whole percentages use `percent`, pressure uses `basis_points` with 100 basis points per percentage point, and transfer rates use `bytes_per_second`. `delta` is After minus Before as a signed decimal string in the same scale, or `null` when either reading is missing.

Host-wide peaks can be compared across endpoints and boots. Per-core, interface, and device readings pair when the SSH endpoint and resource identity match. If the captures identify different Linux boots, the resource rows stay separate even when those identifiers match. Rows scoped to one endpoint or boot carry a `source` of `before` or `after` and a null delta. Interfaces use their raw name and index, and block devices use their raw name, number, and device sequence.

Expand **Compare OOM kills** to see the kernel OOM count over each history’s own retained sample window. Each count uses its own boot ID and cumulative counter readings. Missing or stale evidence leaves that side’s count unavailable, and a recorded increase can still be shown with its original probe window. With a matching active SSH pane, open that increase’s kernel journal on the capture’s recorded boot. Returning from the journal restores the comparison and its displayed order.

The JSON includes an `oom` summary under both `before` and `after`, with `observed_kills`, a reason when the count is unavailable, the sample span in milliseconds when a window exists, and `last_increase` when recorded. Markdown includes the count or reason and the last increase’s times. These summaries describe the captures and are included with **Changes only**.

The Windows comparison view offers **Journal around Before peak** and **Journal around After peak** for the selected measurement when the peak is available and the active SSH pane matches its recorded host, account, and port. Choose **System journal** or **Kernel journal** to open a five-minute window around the recorded peak on that SSH connection. Captures with a Linux boot ID limit the query to that boot. **Back to history comparison**, changing panes, or losing the connection restores the comparison, including the displayed order and disk timing budget inputs.

**Compare peak journals** matches each peak's recorded host, account, and port to a separate or shared connected pane in the current window. It uses the active pane for a matching endpoint, otherwise that endpoint needs exactly one matching background pane. Capture leaves the selected pane in place. The tool channels read each range in displayed order using each capture's boot ID when present. The resulting log comparison supports message filtering, original entry inspection, and saving a portable `.w11log` bundle. **Back to history comparison** cancels an in-progress collection or restores the original measurement from a completed result.

Set **Peak journal source** to **Kernel journal** for kernel records. For a systemd unit, choose **Service journal** and enter an exact service instance, such as `worker@demo.service`, to query that unit on both sides. The history comparison keeps this choice when you return from the logs.

The severity selector defaults to **All severities**. A narrower cutoff applies to both remote queries and is recorded in the resulting log comparison, including its saved archive. The history comparison keeps the selected cutoff when you return.

**Find services in peak windows** scans the newest 2,048 journal entries for each peak's range and boot. Each suggestion identifies the side or sides where it was seen. The picker indicates when a scan reaches its limit or a source is unavailable. An exact service name can still be entered manually.

`same_boot` is true or false when both boot IDs were captured, and null when either is unavailable. The report includes `before_boot_id` and `after_boot_id` when known. With an older capture that lacks a boot ID, comparisons still use the recorded resource identifiers and the viewer and Markdown report identify the missing boot evidence.

The JSON uses `disk_read_wait` and `disk_write_wait` in `microseconds`, and `disk_average_queue` in `thousandths_of_request`. The GUI and Markdown show waits in milliseconds and queue depth in requests.

Use `w11term-cli compare-ssh-health-history BEFORE AFTER --archive --output-file PATH` to save both validated recordings together. The versioned `w11term-ssh-health-history-comparison-archive` format carries each original filename and history under `before` and `after`. The Windows viewer saves the histories it loaded in the displayed order. Give `compare-ssh-health-history ARCHIVE` a single archive to generate the peak comparison again, or open it in Diagnostics.

### Check saved SSH Health history budgets

Run `w11term-cli check-ssh-health-history BEFORE AFTER` with one or more of `--max-cpu-peak-increase-pp N`, `--max-ram-peak-increase-pp N`, and `--max-io-full-peak-increase-pp N`. These limits apply to the increase in peak aggregate CPU utilization, RAM used as a percentage of capacity, and the ten-second full I/O stall average. Each limit accepts 0 through 100 percentage points with up to two decimal places. A lower After peak counts as zero increase.

`w11term-cli check-ssh-health-history ARCHIVE` accepts the same limits and checks the histories embedded in the archive.

Each checked metric needs at least two measured intervals in both histories. Use `--min-samples N` to choose a minimum from 1 to 24. A stale history, a missing peak, or insufficient measurements makes that check inconclusive. The first CPU sample of a timed recording establishes a baseline, so record for at least ten seconds to get two CPU measurements under normal conditions.

The command exits **0** when all checks pass, **2** when a qualified increase exceeds a limit, and **1** when the result is inconclusive or an error occurs. A qualified failure still returns **2** if another metric is inconclusive. The versioned JSON report includes the basis-point limits and increases, peak intervals and local timestamps, sample counts, and reasons for inconclusive measurements. Use `--output-file PATH` to save the report to a new file, including a report that records a failed or inconclusive budget.

#### Check saved memory activity budgets

In an SSH Health history comparison, choose **Memory** and expand **Memory activity budgets**. Enter limits for peak swap in, swap out, or major page fault rates. The panel shows both peaks and their measured interval counts. Swapping Before and After recalculates the result with the same limits. **Save memory activity budget report…** exports the check as JSON.

Use `--max-swap-in-increase-pages-per-second N`, `--max-swap-out-increase-pages-per-second N`, or `--max-major-fault-increase-per-second N` with two histories or a comparison archive. These are inclusive limits on the rise in the observed peak. Limits accept nonnegative decimals with up to three fractional digits. A lower After peak counts as zero increase. A measured zero counts toward `--min-samples`, and a missing rate does not. Compare similar workloads and capture windows, especially when using histories from different machines.

The optional `memory_activity_checks` array reports each limit, observed increase, and peak in `millipages_per_second` for swap and `millifaults_per_second` for major faults. The same exit status rules apply when combining them with other limits.

#### Check saved disk timing budgets

In an SSH Health history comparison, choose **Disk I/O**, select a device measurement, and expand **Disk timing budgets**. Enter one or more limits to see the measured peaks, sample counts, and result. Swapping Before and After recalculates the result using the same limits. Selecting another device starts a fresh draft. Choose **Save disk timing budget report…** to export the displayed check as JSON.

Use `--disk MAJOR:MINOR` with one or more of `--max-disk-read-wait-increase-ms N`, `--max-disk-write-wait-increase-ms N`, and `--max-disk-queue-increase N`. Take the device number from Disk I/O in the saved comparison. Wait limits are milliseconds and the queue limit counts average requests in flight. All three accept nonnegative decimals with up to three fractional digits. The limits can run alone or alongside the CPU, RAM, and stall checks. The same flags work with an archive.

A disk check needs the same SSH endpoint, the same Linux `boot_id`, and one identity for the requested device number in each history. The raw name and nonzero Linux device sequence must agree. A missing device, changed identity, unavailable sequence, or multiple identities for the number makes the disk checks inconclusive. Histories from different boots or without a boot ID are also inconclusive for disk timing. Stale histories and incomplete timing coverage follow the same rules as host checks. A measured zero counts toward `--min-samples`.

The optional `disk` object contains `device_number`, the Before and After boot IDs and identity lists, and `checks`. Each disk check identifies its metric and unit and reports the maximum and observed increases and peak evidence. Wait units are `microseconds` and queue units are `thousandths_of_request`. The top-level `checks` array and its `basis_points` unit remain the host metrics. The exit status reflects all requested checks.

### Check OOM kills in a saved SSH Health history

In Diagnostics, open an SSH Health history, or choose **Inspect SSH Health recording** after a timed capture. Expand **OOM kill budget** to see the first and last retained sample times and the count. **Maximum OOM kills** starts at zero for each newly opened history. The check updates as you edit it, and explains when the evidence is inconclusive. Choose **Save OOM budget report…** for the same versioned JSON used by the CLI.

Run `w11term-cli check-ssh-health-oom HISTORY --max-kills N` against a saved Health history or the JSON from `ssh-health-record`. The limit is inclusive. Use zero to require a capture with no OOM kills. The CLI reads the file locally and returns a versioned JSON report on stdout. Use `--output-file PATH` to save it to a new file.

The count is the difference between the first and last retained samples' cumulative Linux OOM counters. The report includes both times with their Windows local offsets. A gap between samples is covered when both endpoints are readable on the same known boot and the available counters are nondecreasing. The count covers the reported time span, beginning at the first retained sample.

Exit 0 indicates the limit passed, exit 2 indicates it was exceeded, and exit 1 indicates an inconclusive check or an error. An inconclusive report includes a reason and a null `observed_kills`. It covers stale histories, older histories without the required counters, histories without a boot ID, fewer than two samples, and inconsistent sample times or counters.

### Record process storage I/O for a fixed duration

In **SSH Health → Processes → Process I/O**, choose **Record process storage I/O** and select a duration. You can leave the inspector or close Health while it runs. Return to Health for the original endpoint, PID, progress, and cancellation. When the capture completes, **Inspect process storage recording** shows its charts and intervals before you save it. **Save process storage recording…** exports the same history format used by Diagnostics and the offline check.

From the recording inspector, choose **Compare with saved process storage history…** and select a baseline JSON file. The saved history is Before and the current recording is After. The charts share a scale and align buckets by age within each capture. **Back** returns to the same recording. **Save process storage recording…** is also available from the comparison.

Run `w11term-cli ssh-process-storage-record --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS --seconds 30 --output-file PATH`. Get the connection generation from `ssh-health-snapshot --pane ID --processes` and the PID and `start_ticks` from its process list. The command keeps sampling the original process and SSH connection while you use the terminal or switch tabs.

Choose a multiple of five seconds from 5 through 115. The first probe creates a baseline. Each later probe checks the original PID and start time again and measures the rates over the actual elapsed Linux time. A missed interval or decreasing counter leaves a gap. If the process disappears or its PID is reused after a measured rate, the recording keeps its earlier rates and adds `termination` to the report and reply. Other probe failures, connection changes, and recordings with no measured rates return an error. Closing the requesting CLI before sampling completes cancels collection. Each transport supports one timed Health, descriptor, or process storage recording at a time.

The command returns the pane and connection generation with `report_path` when saving to a new file or `report` when no output path is supplied. The JSON uses the same process storage history format as **Save storage history…** and records the requested duration in `recording_seconds`. Open it in Diagnostics or pass it to the budget checker. Use at least ten seconds for the default two-bucket check under normal sampling conditions.

The direct request uses `verb: "ssh-process-storage-record"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, `seconds`, and an optional absolute `output_file`.

### Read the journal around a process storage peak

In a process storage history, completed recording, or comparison, choose **Journal around storage peak…** and select a read or write peak with its system, kernel or service journal. A comparison labels the eligible peaks Before or After. A peak needs a measured rate and an active SSH pane whose host, account, and port match the capture. The journal uses that pane's existing SSH connection on a separate channel.

**Service journal** finds units in the newest 2,048 entries in the selected interval, including services that have since disappeared. Choose **Current services** to browse installed and loaded units while keeping the same time range.

The viewer starts with a five-minute range centered on the peak sample's recorded time. Equal peaks use the newest sample. The displayed range uses the Windows machine's local time and offset. **Back to storage history** restores the original view and its budget inputs. Switching panes or disconnecting also returns you to the capture.

### Check saved process storage history budgets

In a process storage comparison, expand **Peak budgets** and enter a read limit, a write limit, or both. The viewer updates the results as you edit and shows the exact increase in bytes per second and the measured bucket counts on each side. The minimum defaults to two buckets per direction in each capture. Limits belong to the open comparison. Set them again when reopening an archive.

Choose **Save budget report…** to write the current result, thresholds, and source details in the same versioned JSON format as the CLI. The report is available for passed, exceeded, and inconclusive checks.

Run `w11term-cli check-ssh-process-storage-history BEFORE AFTER` with one or both of `--max-read-peak-increase-bps N` and `--max-write-peak-increase-bps N`. Each limit is a whole number of bytes per second. A lower After peak counts as zero increase, and a peak exactly at the limit passes. Both captures can come from different process instances or hosts. Keep the workload and capture windows comparable.

Pass one saved comparison archive in place of the two paths to check the embedded Before and After histories offline.

Each checked direction needs two measured buckets in each history by default. Use `--min-samples N` to choose a minimum from 1 to 24. A measured zero counts and a missing rate leaves a gap. The check compares the highest observed rates over each full capture. The JSON includes both process identities, per-direction coverage, and each peak’s bucket age, actual sample interval, and timestamp in the viewing machine’s Windows time zone.

The command returns **0** if all limits pass, **2** if any adequately measured increase exceeds its limit, and **1** if no limit is exceeded and a result is inconclusive, or if an error occurs. Use `--output-file PATH` to write the versioned `w11term-ssh-process-storage-history-check` JSON to a new file. Stdout reports the file path and the budget result still determines the exit code.

### Check saved SSH descriptor peaks

Run `w11term-cli ssh-descriptor-record --pane ID --connection-generation N --process-pid PID --process-start-ticks TICKS --seconds 30 --output-file before.json` to record a fresh descriptor history with the sidebar closed. Get the connection generation from a successful `ssh-health-snapshot --pane ID --processes` reply and the PID and `start_ticks` from its process list.

Use a multiple of five seconds from 5 through 115. Sampling starts immediately on a sibling SSH channel. The final reading also captures the handle details. If the process disappears or its PID is reused after a count was collected, the report retains the recorded counts and uses the last observation as its snapshot. The detail rows are unavailable in that snapshot. The descriptor history and CLI reply include `termination`. A changed connection or Linux boot aborts the recording. Each transport supports one timed Health, descriptor, or process storage recording at a time. With `--output-file`, the destination must be new and the reply contains `report_path`. Without it, the reply contains the report under `report`. A successful recording opens as an SSH process handle report.

The direct request uses `verb: "ssh-descriptor-record"` with `pane`, `connection_generation`, `process_pid`, `process_start_ticks`, `seconds`, and an optional absolute `output_file`.

Run `w11term-cli check-ssh-descriptor-history BEFORE AFTER --max-peak-increase N` or give it one saved handle comparison in place of the two files. Use reports from the same SSH endpoint, account, PID, process start time, and Linux boot. The command compares the highest counts recorded in the descriptor watch windows. A lower After peak counts as zero increase.

Both histories need two complete samples by default. Set `--min-samples N` to require 1 through 24 complete samples per side. Empty buckets are reported as gaps. A partial Before sample makes the result inconclusive. A partial After sample can establish an exceedance if its lower bound, or another observed count, already puts the increase above the limit. An After history with partial samples cannot pass.

Exit **0** passes, **2** exceeds the limit, and **1** is inconclusive or an error. The JSON includes sample coverage, peak counts and times, and the minimum observed increase when the available samples establish one. Use `--output-file PATH` to save it to a new file for any of the three outcomes. The command works offline.

### Collect Linux performance triage

In the Windows app, open **More → Diagnostics → Linux performance triage** or find it in the command palette. Select a connected SSH pane to review the endpoint and checks, then choose **Run triage**. Choose a resource under **Findings by resource**, then select a finding to see its source sample and output line when available. **Save report** writes a new JSON file. **Open report** reopens that format from the app, including reports collected by the CLI.

From an open report, focus a connected SSH pane for the same verified endpoint and choose **Repeat and compare**. Review the baseline, verified endpoint, and current collection commands, then choose **Run and compare**. The open report is **Before** and the new capture is **After**. Running on a different connection requires a fresh review. **Cancel repeat** returns to the baseline, and **Stop and keep report** compares the partial capture with its coverage shown. Choose **Save bundle…** to keep both runs in one file.

Findings summarize observed CPU activity and runnable tasks, available memory and swapping, disk activity and queueing, network traffic and TCP errors, and kernel-log evidence. Peaks use the collected interval rows and exclude the first vmstat row and sar averages. Missing or denied samples appear under their resource. The same findings are saved in the JSON report and can be derived when opening an earlier capture. [Linux performance checklist](https://www.brendangregg.com/Articles/Netflix_Linux_Perf_Analysis_60s.pdf) · [iostat metrics](https://github.com/sysstat/sysstat/blob/master/man/iostat.in) · [sar metrics](https://github.com/sysstat/sysstat/blob/master/man/sar.in)

In a single report, **CPU** shows the peak busy time, I/O wait, and steal time observed across logical CPUs. Select a peak to see its original `mpstat` row. Each peak can occur on a different CPU or in a different interval. Busy time excludes idle, I/O wait, and steal time. The analysis preview prioritizes these rows when space is limited.

When you reopen a report, **Busy processes during triage** lists up to five PIDs by peak recorded CPU usage. Select a row to inspect the exact `pidstat` line with nearby readings. If no busy intervals were available, the table uses the `top` snapshot and labels the column **top CPU**. Opening a saved process stays local. Profiling and syscall tracing are available from the original live report.

If **Disk** shows only device headers, select the finding to inspect the first table. The standard `iostat -z` option can omit inactive devices. A table without readings supplies no utilization measurement. The report distinguishes that case from an unrecognized format or a capture that reached its limit before recording a usable reading.

Choose **Compare reports** to use the displayed report as **Before** and open a saved JSON report as **After**. The offline view shows changes in check status, sampling commands, and reported observations. Choose a change to see the two values and their source output lines or excerpts. Numeric deltas require matching sampling commands and complete output on both sides. Disk and interface deltas also require the same recorded endpoint and device name. Returning to the original report restores its sample selection.

Linux triage shows collection and probe times in the viewing machine’s Windows time zone. **Windows local timestamps** also converts dated `dmesg` messages and clock times in `uptime`, `top`, `mpstat`, `pidstat`, and `sar` output when the date is known. Clear the checkbox to see the original probe output. Text comparison exports show local collection times and recognized observation times alongside the original, numbered evidence. Saved reports and JSON exports retain the recorded Unix times and source text. [dmesg timestamp formats](https://kernel.googlesource.com/pub/scm/utils/util-linux/util-linux/+/refs/tags/v2.41.1/sys-utils/dmesg.1.adoc)

Choose **Swap reports** to reverse Before and After and recalculate the differences. The selected change and its source evidence stay in view. With the order reversed, **Back to report** opens the new Before report.

Use **Filter comparisons** to find rows by name, probe, PID, UID, status, or displayed value. All words must match somewhere in the row, regardless of case or word order. **Changes only** keeps summary changes, one-sided observations, and paired observations with a reported delta. The selection stays in place while it still matches. Swapping reports keeps the filters. Text and JSON exports use the matching rows and include their source probe output. Use `--query TEXT` and `--changes-only` for the same filters in `compare-linux-triage`.

When more than 50 rows match, use the arrows above the list to page through them. Changing pages selects the first row on the new page. Following a citation opens the page containing its source. Search and export cover all matching rows. The analysis preview starts with the selected row and can include matches from other pages within the preview limit.

Choose **Disk devices** in the comparison view selector to see peak busy time, average queue depth, and average latency for each device with recorded `iostat` measurements. Select a measurement to see its paired source rows. The view includes unchanged readings and devices observed on one side only. Numeric deltas require a matching device name, endpoint, sampling recipe, and complete probes. Exports use the active view. Use `compare-linux-triage BEFORE AFTER --scope disks` to produce the same text or JSON offline. JSON adds `scope: "disks"` and each row names its device, metric, and whether the readings could be compared.

Choose **Network interfaces** to compare peak receive, transmit, and combined traffic for each interface in `sar -n DEV`. Combined traffic uses receive and transmit from the same interval. The comparison uses interval rows and skips the summary averages. Unchanged and one-sided interface measurements remain available with their original rows. Numeric deltas require the same recorded endpoint, interface name, sampling recipe, and complete probes. Use `compare-linux-triage BEFORE AFTER --scope interfaces` for the same report offline. Each JSON row has an `interface` object with the name, metric, and comparability.

Choose **Logical CPUs** to compare peak busy time, I/O wait, and steal time for each logical CPU in `mpstat -P ALL`. Busy time is 100% minus idle, I/O wait, and steal time in the same interval. Each peak links to the row where it occurred. The comparison skips aggregate and average rows. Numeric deltas require the same recorded endpoint, logical CPU number, sampling recipe, and complete probes. Use `compare-linux-triage BEFORE AFTER --scope cpus` for the same report offline. Each JSON row has a `cpu` object with the numeric ID, metric, and comparability. [mpstat manual](https://github.com/sysstat/sysstat/blob/master/man/mpstat.1)

Choose **Processes** to compare the highest interval CPU usage for each recorded command name and numeric UID in `pidstat`. Each peak belongs to a single process instance and can exceed 100% when it uses multiple CPUs. The list starts with the highest observed peaks, and each side shows the contributing PID and source row. Numeric deltas require both observations, the same recorded endpoint and sampling recipe, and complete `pidstat` probes. One-sided observations remain available. Use `compare-linux-triage BEFORE AFTER --scope processes` for text or JSON. JSON includes `process.command`, `process.uid`, `process.comparable`, and the observed `pid` on each side. [pidstat manual](https://github.com/sysstat/sysstat/blob/master/man/pidstat.1)

Expand **Process CPU by interval** for the selected process to see the busiest instance in each interval that recorded it. Each side shows how many reported intervals contain that process, flags incomplete probes, and keeps the contributing PID and exact source line. Skipped interval numbers indicate that the process was unobserved in those `pidstat` intervals. Use **Windows local timestamps** to switch the displayed clock. Text exports include the interval readings and source line numbers. JSON adds `intervals` to each process side with coverage, recorded clocks, and original evidence.

The two CPU charts share a scale and align by reported interval number. Each bar shows the CPU reading for its interval, with a bottom marker for a measured zero. Hover over an empty column to see whether the process was unobserved or the capture had already ended. Dense captures group adjacent intervals and show the peak of each group, with the exact readings underneath.

Use the interval picker beneath the charts to highlight the same reported interval on both sides and show its exact readings or explain missing data. In a dense chart, the highlight marks the group that contains that interval. The selected interval stays in place when you swap reports. Choose **All intervals** to see every reading again.

Choose **Export comparison…**, then choose Text or JSON under **Save as type**. Both formats include all changes, both source names and coverage summaries, and the stored stdout and stderr text for each changed check. Output keeps its source line numbers so you can trace an observation back to either report. The file records whether the SSH endpoints match and uses only the report filenames from disk. JSON uses the same schema as the CLI.

Choose **Save bundle…** to share or reopen a comparison as one `.w11triage` file. It embeds both reports in the displayed order and restores the comparison scope, search, and **Changes only** setting. Open it from **Open saved diagnostic…**, Recent files, or `w11term --open-triage-comparison PATH`. To create one from two files, run `w11term-cli compare-linux-triage BEFORE AFTER --format bundle --output-file comparison.w11triage`. Both `compare-linux-triage` and `check-linux-triage` also accept a single bundle path. The comparison command uses the saved view unless you override it with `--scope`, `--query`, `--all-rows`, or `--changes-only`. Budget checks use the embedded reports regardless of the saved filter.

Run `compare-linux-triage` with the before and after report paths to compare offline from a script. The default schema-version-1 JSON includes coverage, check and observation changes, signed numeric deltas with units when the inputs support them, and both source outputs for each changed check. Use `--format text` for the same report the viewer exports.

```powershell
$comparison = & $ctl compare-linux-triage '.\before.json' '.\after.json' | ConvertFrom-Json
$comparison.changes
& $ctl compare-linux-triage '.\before.json' '.\after.json' --format text --output-file '.\comparison.txt'
```

With `--output-file`, the command saves a new file and returns its path at `result.path`. Errors return a nonzero exit code and a JSON reply on stderr. The command requires no GUI or SSH connection.

Run `check-linux-triage BEFORE AFTER` to set inclusive limits for a baseline and a new saved report from the same SSH endpoint. Use one or more of the following flags.

- `--max-cpu-busy-increase-pp` measures peak user plus system CPU busy time, in percentage points.
- `--max-process-cpu-increase-pp UID:COMMAND=N` limits the increase in peak CPU for a recorded command and numeric UID, in percentage points.
- `--max-logical-cpu-busy-increase-pp CPU=N`, `--max-logical-cpu-io-wait-increase-pp CPU=N`, and `--max-logical-cpu-steal-increase-pp CPU=N` limit changes in the corresponding peak for one numeric logical CPU ID, in percentage points.
- `--max-available-memory-drop-mib` measures a drop in available memory, in MiB.
- `--max-device-busy-increase-pp` measures peak device busy time, in percentage points.
- `--max-io-latency-increase-ms` measures peak average device I/O latency, in milliseconds.
- `--max-interface-receive-increase-kib-per-second INTERFACE=N`, `--max-interface-transmit-increase-kib-per-second INTERFACE=N`, and `--max-interface-traffic-increase-kib-per-second INTERFACE=N` limit increases in peak receive, transmit, and combined traffic for a named interface, in KiB/s.
- `--max-tcp-retransmits-increase-per-second` measures the peak TCP retransmission rate, in events per second.

```powershell
& $ctl check-linux-triage '.\before.json' '.\after.json' --max-cpu-busy-increase-pp 10 --max-available-memory-drop-mib 256 --max-tcp-retransmits-increase-per-second 0.25 --output-file '.\triage-check.json'
```

Limits accept up to two decimal places. The check rounds readings to hundredths before calculating the signed delta. A change in the opposite direction counts as zero against the limit. Each JSON result records the before and after readings and their source lines, the signed delta, the value checked against the limit, and any reason it was inconclusive.

The selected probe must finish successfully on both sides with the same sampling recipe and complete output. A stopped or failed collection, a different endpoint, or an unavailable measurement makes the affected result inconclusive. Disk limits also require both peaks to come from the same device. An unrelated missing or denied probe can coexist with a passing limit. Exit code `2` means at least one qualified limit was exceeded. Otherwise exit code `1` means a limit was inconclusive or an error occurred, and `0` means every limit passed. Use `--output-file` to save the check report to a new file for any outcome.

For the two disk limits, use `DEVICE=N` to compare the peaks for one exact `iostat` device name. For example, `--max-device-busy-increase-pp sda=10 --max-io-latency-increase-ms nvme0n1=2.5` checks two separate disks. You can repeat a limit for different devices and include an overall peak limit in the same run. If `iostat` omits the selected device on either side, the result is inconclusive and reports `device_not_observed`. Each named result includes the requested device and its source rows.

For example, `--max-logical-cpu-busy-increase-pp 2=10 --max-logical-cpu-io-wait-increase-pp 2=2.5` checks CPU 2 using the same `mpstat` peaks as the **Logical CPUs** view. Repeat a flag to check another CPU. If a complete probe omits a selected CPU on either side, the result is inconclusive with `cpu_not_observed`. Each result includes the numeric `cpu` and the available source rows.

For example, `--max-interface-traffic-increase-kib-per-second eth0=128` checks the peak combined rate on `eth0`. Each combined rate adds receive and transmit from the same `sar -n DEV` interval. Repeat a flag to check another interface. If a complete probe has no row for the selected interface on either side, the result is inconclusive with `interface_not_observed`. Each result includes the interface name and available source rows.

For example, `--max-process-cpu-increase-pp '1000:render worker=25'` checks the busiest observed process named `render worker` under UID 1000 in each capture. Use the exact command name from the **Processes** view. The two peaks may come from different PIDs, and the limit can exceed 100 percentage points for a multicore workload. If a complete `pidstat` probe has no matching process on either side, the result is inconclusive with `process_not_observed`. Each available reading includes its PID and original sample row.

Use `save-linux-triage-budget-settings` to save the same limit flags as JSON for review and reuse. Pass the file with `--settings-file` in place of the inline limit flags. Supply the Before and After report paths on each run. Saving settings without `--output-file` prints the JSON.

```powershell
& $ctl save-linux-triage-budget-settings --max-cpu-busy-increase-pp 10 --max-available-memory-drop-mib 256 --output-file '.\triage-budgets.json'
& $ctl check-linux-triage '.\before.json' '.\after.json' --settings-file '.\triage-budgets.json' --output-file '.\triage-check.json'
```

The settings file uses `schema_version: 1` and an `options.limits` array. Each entry has a `metric` and a decimal `maximum` string in the units of its limit flag. A `process_cpu` entry requires a `process` object with `uid` and `command`. The `logical_cpu_busy`, `logical_cpu_io_wait`, and `logical_cpu_steal` entries require a numeric `cpu` ID. The `interface_receive`, `interface_transmit`, and `interface_traffic` entries require an `interface` string. The `device_busy` and `io_latency` entries can include a `device` string. The remaining metrics are `cpu_busy`, `available_memory`, and `tcp_retransmits`. Set each metric once per target. Loading the file preserves the order, limits, JSON results, and exit codes of the equivalent flags.

Review the verified SSH endpoint, fixed sample commands and limits, then pass the reviewed connection generation when collecting. Choose a new Windows file for the report.

```powershell
$plan = (& $ctl --pid 12345 preview-linux-triage --pane $pane --stream-kib 64 | ConvertFrom-Json).result.plan
$plan
& $ctl --pid 12345 linux-triage --pane $pane --connection-generation $plan.connection_generation --stream-kib ($plan.max_bytes_per_stream / 1024) --output-file '.\linux-triage.json'
$report = Get-Content -Raw '.\linux-triage.json' | ConvertFrom-Json
$report.collection.samples | Select-Object id, status, exit_status
```

Use the same `--stream-kib` value on both commands. A preview makes no change to the pane. Each invocation defaults to 16 KiB. The supported values are `16`, `64` and `256`. The named pipe accepts the optional integer `stream_kib` on `linux-triage` and returns the plan's `max_bytes_per_stream` in bytes. Larger captures require a GUI version that supports this option.

In the app, each new single-host review, including **Repeat and compare**, starts at **256 KiB** so a large process list has room to finish. Choose **16 KiB** or **64 KiB** before running to reduce the allowance for this capture. Each check has separate limits for standard output and standard error. Across all ten checks the maximum is 5 MiB at the default, 320 KiB at 16 KiB, or 1,280 KiB at 64 KiB. Fleet runs use 16 KiB per stream.

When the initial draft needs shorter excerpts, a local hint gives the smallest **Input limit for this analysis** that can fit all captured nonblank rows, including line numbers and escaped text. If even 1024 KiB would be too small, the hint says so. A separate notice lists streams that reached the SSH capture limit. These hints stay outside the editable text and the provider request.

The analysis input limit controls how much captured text fits in the draft. Raising it can include more of the recorded output. If a check reached its capture limit, only a fresh reading can supply missing data.

Long samples have previous and next arrows above each stream. Each page displays up to 150 lines or 16 KiB of captured text. Switching samples starts at the first page. Saving a report, comparing captures and preparing an analysis all use the underlying sample, independent of the page on screen.

The collector uses a sibling SSH channel with a 60-second client deadline and a 50-second remote collection deadline. It runs the ten checklist probes in parallel with Bash and GNU coreutils in a private temporary directory. The report keeps the verified endpoint, commands, timing, output, and individual outcomes such as missing utilities or denied kernel logs. It marks streams that reached their byte limit and keeps the original bytes in base64 when they contain invalid UTF-8. Saved JSON can be larger than the captured bytes. Use a matching or newer build to reopen large reports and comparisons. [Linux Performance Analysis in 60,000 Milliseconds](https://www.brendangregg.com/Articles/Netflix_Linux_Perf_Analysis_60s.pdf)

#### Search a Linux performance report

In a live or reopened report, choose **Find in triage report** beside **Triage samples**. Type part of a process name, PID or message. The arrows move through matching lines across all checks and wrap at each end. Each match shows its check, stream and original line number. The sample and page change automatically. The highlighted excerpt uses original output, even when the surrounding sample shows local timestamps.

With the search field focused, use **Enter** for the next matching line and **Shift+Enter** for the previous one. The terminal’s next and previous match shortcuts also work here, including remapped shortcuts. The defaults are **F3** and **Shift+F3**. Press **Esc** to close search and keep the current page.

While searching, narrow **All checks** to one check such as **pidstat** and **All output** to **stdout** or **stderr**. Both filters apply together and remain in place as you edit the query or inspect a result. Closing search resets them.

Choose **Inspect triage match** beside a result to see the numbered line and up to two neighbors on each side. The preview keeps even a late match on a long row in view. Step through that stream with the arrows. **Back to triage search** returns to your query, match number and original page.

Selecting another sample or paging manually also ends the search. Search stays local and does not filter the report saved to disk or the evidence prepared by **Review report with OpenRouter…**.

After a reply about this report, use the paperclip beside the match count to attach just the highlighted excerpt to your follow-up. The paperclip beside **Triage samples** still attaches a broader sample. The shorter attachment includes the check, status, stream, original line number and displayed text. Changing the search leaves your draft intact. Edit or redact it before reviewing and sending. The conversation can still include evidence shared in previous requests.

To start a new analysis with only the rows in the inspection view, choose **Review visible triage lines**. The editable draft includes the numbered excerpt and its check, stream and status. Changing the input limit cannot expand the excerpt into a full report. Add your question and review the text before sending. After a reply, use the paperclip to add another excerpt.

For more context, choose **Inspect triage match**. In that view the paperclip attaches just the numbered rows on screen, including up to two lines on each side of the active row from that stream. Long rows keep the same visible excerpts. Moving to another row or going back leaves the staged text unchanged. The original local output may include values redacted from an earlier request. Check the new attachment before sending.

Use `search-linux-triage` to search the captured output of all ten checks on Windows, with the GUI closed and no SSH connection. The search treats the query as literal text, ignores case and uses the original timestamps. Supply one nonblank line of up to 256 UTF-8 bytes. Each matching line appears once, in check order with standard output before standard error.

```powershell
$found = & $ctl search-linux-triage .\linux-triage.json --query 'permission denied' | ConvertFrom-Json
$found.rows | Format-Table id, stream, line, excerpt, at_byte_limit
```

The JSON object contains `version`, `total`, `offset`, `limit` and `rows`. Use `--offset` to skip matching lines and `--limit` to request 1–500 rows at a time. The defaults are 0 and 50. An empty page succeeds. Line numbers start at 1 in each stream. Long lines show an excerpt around the first match. An ellipsis marks omitted text. Check `at_byte_limit` before assuming the whole stream was captured. Excerpts can contain private data.

To narrow a search to one check or stream, use `--check ID` or `--stream stdout|stderr`. Both filters apply before counting and paging. Use `--query=TEXT` when the text begins with two dashes.

```powershell
& $ctl search-linux-triage .\linux-triage.json --check pidstat --stream stdout --query=--config
```

Open a specific match in its own Windows viewer using the same file. This reads the local report without starting a shell or reconnecting to the host.

```powershell
$row = $found.rows | Select-Object -First 1
if ($row) {
    .\w11term.exe --open-triage-report .\linux-triage.json --check $row.id --stream $row.stream --line $row.line
}
```

Use `--check` alone to select an entire check. Adding `--line` highlights a one-based source line with its neighboring rows. The default stream is `stdout`. Use **Back to triage report** to return to the page containing that line. An absent line produces an error. These positions refer to the file as it exists when opened, so use the same unmodified report that you searched.

In the source viewer, use **Previous source line** and **Next source line** to step through the same stream, including from a model citation. **Back to triage report** opens the page containing the selected row. The five-line preview shortens rows longer than 2,048 characters. The report retains all captured text.

To show the match in a running window, pass the same fields to `open-diagnostic`. Use a window ID from `list-windows`.

```powershell
if ($row) {
    & $ctl --pid 12345 open-diagnostic --window 1 --kind triage-report --file .\linux-triage.json --check $row.id --stream $row.stream --line $row.line
}
```

The reply confirms the check, and includes the stream and line when a specific row was requested. An out-of-range line fails before replacing the report. The named pipe accepts `check`, `stream` and `line` on a single `triage-report` artifact.

### Collect Linux triage across SSH panes

In an SSH group, check two to four connected hosts shown by the current roster filter and choose **Roster actions → Collect Linux triage…**. Review the endpoints and host keys in roster order, select an existing parent, and enter a name for the new batch folder. **Run triage** rechecks the reviewed hosts before opening separate SSH channels. You can switch back to a shell while the collection runs. Choose **Open saved batch** when it finishes to see reports and failures in Diagnostics.

Use `preview-linux-triage` on each of two to four authenticated SSH panes to review the endpoint and get its connection generation. Pass each selection as `--target PANE:GENERATION` and choose a new local directory under an existing parent.

```powershell
$first = (& $ctl --pid 12345 preview-linux-triage --pane 3 | ConvertFrom-Json).result.plan
$second = (& $ctl --pid 12345 preview-linux-triage --pane 11 | ConvertFrom-Json).result.plan
& $ctl --pid 12345 linux-triage-many --target "3:$($first.connection_generation)" `
    --target "11:$($second.connection_generation)" --output-directory '.\fleet-triage'
```

Every selection must still match its reviewed generation and represent a distinct SSH endpoint. w11term checks the selections and destination before starting the collectors. Each collector runs the existing read-only probes on a separate SSH channel. The interactive shells and window focus stay available during collection.

The new directory contains `summary.json` and a standard Linux triage report for each successful target, named by selection order as `host-01.json`, `host-02.json`, and so on. A failed target has an error in the summary and leaves a gap in the report numbering. A collected report can include individual probe failures, such as permission denied reading the kernel log.

Keep the summary and its reports together in a local Windows folder. Opening a sibling report from the batch requires a regular file with no symbolic links or junctions in its path. The saved batch summary remains available when a report is missing.

In **Diagnostics → Open saved diagnostic**, choose `summary.json` to see every target in selection order. Choose **Open report** beside a collected host, then **Back** to return to the batch. Keep the report files beside the summary when moving the batch. A missing or mismatched report shows an error while the remaining rows stay available. The batch and reports can be opened after all SSH sessions close.

To compare two runs, open the Before batch and choose **Compare with batch…**, then select the After summary. Hosts match by SSH user, host, and port. The comparison preserves Before order and appends hosts found only in the After batch. Each side shows whether the host was collected, failed, or absent. **Compare reports** opens the existing Linux triage comparison for a host with a report on each side. A missing report or changed host key leaves the fleet comparison available. **Back to batch comparison** returns to the same Before and After batches.

```powershell
& $ctl --pid 12345 open-diagnostic --window 1 --kind triage-batch --file '.\fleet-triage\summary.json'
```

Use `open-diagnostic --kind triage-report --file PATH` to open an individual report directly.

The JSON pipe request uses `verb: "linux-triage-many"`, a `targets` array of `{pane, connection_generation}` objects, and an absolute `output_directory`. The result includes the absolute `path` and `summary_path`, an `outcome`, and the same ordered `targets` array written to the summary. Each result row includes the original pane and generation, the verified `endpoint`, and either `status: "collected"` with a relative `report` or `status: "failed"` with an `error`.

Exit code `0` means `complete`, `2` means `partial`, and `1` means `failed` or a request error. A finished batch returns its summary even when every remote collection fails. A preflight or local publishing error leaves no new output directory.

#### Compare saved batches from a script

`compare-linux-triage-batches` reads saved batches without a running w11term instance. It lists the hosts in Before order, followed by hosts found only in After. By default it prints a version 1 JSON matrix with the Before and After summaries, their outcomes, and `rows` with a `collected`, `failed`, or `absent` status for each side. `has_report_pair` means both summaries declare a collected report. Use `--format text` for a readable list.

```powershell
& $ctl compare-linux-triage-batches '.\before\summary.json' '.\after\summary.json'
& $ctl compare-linux-triage-batches '.\before\summary.json' '.\after\summary.json' `
    --endpoint 'ops@build.example:22' --format bundle --output-file '.\build.w11triage'
```

`--endpoint` verifies the selected host’s two report files and host keys. It enables the same scope, filtering, and JSON or text output as `compare-linux-triage`. Use `--format bundle` with an endpoint to save a reopenable per-host `.w11triage` file. `--output-file` saves to a new file and returns its path in the JSON reply.

Valid summaries produce a matrix and exit `0` even when collection failed. An ambiguous endpoint, a missing or mismatched report for a selected host, or a request error exits `1`.

#### Check fleet regression budgets

`check-linux-triage-batches` applies the same limits and settings files as `check-linux-triage` to every endpoint in either saved batch. Supply inline limit flags or a file from `save-linux-triage-budget-settings`. [Linux triage limits and settings](#collect-linux-performance-triage)

In a saved batch comparison in Diagnostics, use **Batch budget actions → Check budgets…** and choose the settings JSON. The comparison shows the fleet verdict and the result for each endpoint. **Compare reports** still opens the original evidence for a host. Use **Batch budget actions → Save verdict…** to save the completed check as the same JSON report the CLI writes.

```powershell
& $ctl check-linux-triage-batches '.\before\summary.json' '.\after\summary.json' `
    --max-cpu-busy-increase-pp 10 --output-file '.\fleet-budget-check.json'
```

The version 1 JSON report contains the aggregate `outcome`, counts by verdict, and host rows in Before order followed by After-only hosts. Each row retains both collection statuses. A verified pair includes the individual limit readings and evidence. An absent host, failed collection, unavailable report, or changed host key makes that row inconclusive.

Exit `2` means at least one verified pair exceeded a limit. Otherwise, exit `1` means at least one row was inconclusive or the request failed. Exit `0` means every host passed. Valid checks produce a report for all three verdicts. Use `--output-file` to save it to a new file and receive its path in the JSON reply.

### Review terminal text with OpenRouter

OpenRouter is the initial default for a new analysis tab. You can also [use OpenAI directly](#use-openai-directly) or [choose an Open WebUI model](#ask-an-open-webui-model) without an OpenRouter key. Check the destination before sending any reviewed material.

Switching providers changes only the current tab. To remember your choice, select **Model settings → Make default for new analyses**. New tabs use the saved provider and its preferred model, if set. The setting in `analysis-provider.json` records the provider and a connection revision, with no URL or API key. If you replace or forget that connection, you must choose a provider again before reviewing or sending a request. Choose **Use OpenRouter** and make it the default to switch back permanently.

Open **Settings → OpenRouter assistance** to save an API key protected by Windows and enter a model ID. **Refresh model catalog** fetches the public model list and offers up to 512 distinct text models. Filter the downloaded list locally by name or ID using the command palette’s fuzzy search syntax. For example, `^provider/ !small` excludes small variants. Filtering leaves the chosen model and current review unchanged until you select a different model. The picker keeps the configured model when it appears in the catalog, and you can enter any valid model ID in **Model ID**. **Save OpenRouter settings** remembers the model and routing preference. Zero Data Retention routing is required by default, and each request asks OpenRouter to exclude providers that collect data. [OpenRouter routing and data collection](https://openrouter.ai/docs/guides/routing/provider-selection) · [Zero Data Retention](https://openrouter.ai/docs/guides/features/zdr)

Open **More → OpenRouter → Draft a Bash command with OpenRouter** to describe a task, or select terminal text and choose **Explain selected text with OpenRouter**. To capture a pane without selecting text first, focus it and choose **Explain visible pane with OpenRouter** from **More → OpenRouter** or the command palette. This snapshots the text rows then on screen, including a scrolled view, with no offscreen history or images. Selection and pane previews omit text concealed by the terminal (SGR 8), preserving gaps between visible characters. Check the preview for any sensitive text that was printed visibly.

In a Linux performance report, **Review report with OpenRouter…** prepares an editable draft of up to 256 KiB by default with collection outcomes, local findings and numbered output from every check that returned data. Short checks leave more space for longer samples. The selected check gets extra room, and a large standard output cannot crowd out a short error. The preview marks capture limits and omitted rows. Review and redact identifiers in kernel messages, network readings and process names before sending. The client leaves out connection metadata, but command output itself can identify a machine.

The preview shows when each command ran, in milliseconds from the start of collection. Missing or inconsistent times stay unknown. Two commands can overlap even if their peak readings occurred at different times. The analysis instructions ask for short, independent checks using available tools, with read-only alternatives when a utility was missing. Check each recommendation before running it.

Choose **Input limit for this analysis** to shorten or expand an untouched report preview. The app rebuilds it from the same local capture, keeps your question and requests a fresh review. A higher limit can recover rows omitted from the preview. It cannot recover data the remote check never captured. Once you edit or redact the report, changing the limit keeps your text. Submitted inputs and attached samples also stay unchanged.

**Explain last command output with OpenRouter** uses the focused pane’s most recent completed shell integration block (OSC 133), even after it has scrolled away. A silent command with a reported exit status shows **No visible output was captured.** The same rule applies to follow-up attachments. A missing or expired capture stays unavailable. w11term never substitutes an older command or the current screen. To review an older capture, scroll to it and choose **Explain command in view with OpenRouter** in the palette, or use **Command history → Explain output with OpenRouter…**. The palette follows the first visible output in scrollback and the latest visible completion at the live edge. If the target changes before the action runs, select it again. All three paths start with output and exit status. **Include command line** inserts the recorded command into the editable draft. Review its arguments for credentials before sending.

**Input limit for this analysis** fits an untouched command preview or attached result to the selected size, including any quoted command line. Long captures keep the start or the area around your search hit, mark omissions and show the final rows. Raise the limit to recover more of that same capture while it is still available. A newer command cannot replace it. Filtered match pages, edited or redacted text and submitted requests stay fixed. If the draft no longer fits, shorten it or raise the limit before reviewing again.

**Remove command line** takes the quoted command out of the draft, keeping your edited output and question. If you include it again, you get the version you removed, including any edits and redactions. This works for attached results too. Both actions clear approval. Close the redaction editor to use them. If manual edits make the boundary unclear, the shortcut disappears and you can edit the preview directly. Always check for arguments repeated in the output itself.

Before the first answer, use **Visible pane** and **Last command output** above the preview to change sources. If you scrolled back to a different completed command before opening the analysis, **Command in view** offers that capture too. This preview stays tied to the original command even if more output arrives. Refresh leaves it unchanged if the capture is gone. Switching back restores its frozen preview and edits, including any redactions and your choice to include the command. The question stays with all previews. Close the redaction editor before switching. Review the selected text again before sending. Only that preview and the shared question enter the request. Other previews are discarded when the answer arrives.

On a connected SSH or WSL shell with no command history, **Set up command history…** opens setup for that pane. Use **Back to analysis** to return to the same draft. The shortcut also appears when a follow-up has no command to attach. It leaves edited previews and questions on the client. A previously captured command preview stays available if the shell resets. Once the first command finishes, **Last command output** becomes available on the initial review.

Use the circular arrow **Refresh analysis preview** to capture the original pane again or get its latest completed command. Your question and the other preview stay intact. If you edited the preview, redacted it, changed command inclusion or used **Edit evidence and start over**, choose **Keep current preview** to cancel or **Replace edits and redactions** to start fresh. The new capture can contain sensitive text again. Command arguments start out omitted. Check the preview and review the request again before sending. An unavailable capture leaves your text alone.

If the original pane has closed, reconnected or is prompting for authentication, you can still switch between existing drafts. A new capture requires the same available connection. Opening a specific history entry or filtered match page keeps that choice fixed.

Use **Question or context** to explain what you were doing and what to investigate. For example, after running `dmesg`, ask “Which of these warnings could explain intermittent storage stalls?” The review identifies the source and purpose, separates your question from terminal evidence, and explains the `[redacted]` and `ip-1` placeholders to the model. Check custom replacements and your own questions for sensitive text.

To ask about another check in the **same Linux performance report**, select a sample such as `vmstat` in the report beside the reply. Click the paperclip **Attach triage sample to follow-up**. The editable draft includes the check ID, status, exit code and numbered output and error excerpts. A selected finding brings the surrounding output into view. The draft marks capture limits, shortened lines and skipped rows. It omits the connection details, but the output can still contain sensitive data. Edit or redact the excerpt, then review and send the follow-up.

If a check such as `top` hit the report’s stream limit, you can collect a fresh reading before sending your first question or during a follow-up. Open **Show source report** if the drawer is closed. Select the check in **Triage samples** and choose **Recheck in scratchpad**. Review the command, SSH account and **Input limit for this analysis** before choosing **Run on SSH**.

The new reading uses the scratchpad limit (256 KiB per stream by default) and leaves the original report intact. It reflects the system at the time of the recheck. Choose **Include scratchpad results** to stage it for review. This shortcut requires the original live SSH connection and is unavailable on reports opened from disk.

To compare with the original reading, choose **Keep report sample in scratchpad** beside the recheck action. It copies both captured streams from the current live report, including any text omitted or masked in the analysis. The copy starts unchecked. **View and edit** lets you remove sensitive text before you select it. It cannot run as a command. You can keep each sample once until you remove it.

Check the original and the fresh reading, then choose **Compare**. For a matching built-in recheck, the report sample appears first even if you added it later. **Swap sides** reverses the comparison. The comparison uses your current edits and flags incomplete captures. Adding a sample or comparing the results makes no SSH or provider request.

If you already ran several rechecks, check the finished results in the scratchpad. **Keep original** or **Keep N originals** retrieves the matching samples from the linked report without running any commands. Repeated checks share one original. Existing copies keep your edits. If there is too little room, make space for the entire group. New copies start unchecked because they can contain text you masked in the conversation.

Under **Select scratchpad results**, choose **Select report pairs**. This selects up to three original samples and the latest finished recheck for each, prioritizing the most recent rechecks. The option appears only when a pair exists. Choose **Compare** to inspect the changes before attaching them.

Pairs require an intact built-in recheck command. A custom command with similar text, a missing-tool replacement or an edited command header won’t be matched automatically. Edits to the output are preserved. **Select latest pairs** continues to compare repeated checks without including report samples.

Changing the sample selector leaves an attached excerpt alone. **Remove triage sample** lets you choose another. Attaching a check keeps your question and clears any previous approval. The paperclip needs the original report open beside its analysis and an empty attachment slot. Reopening a file or loading a saved conversation does not reconnect the two.

When a reply cites a numbered row such as `[vmstat:stdout:3]`, expand **Cited evidence** beneath the latest answer. Select a reference to inspect the original local row with up to two lines on either side. This can reveal values you removed before sending. It opens the local report without attaching anything or contacting the model.

In the numbered view, the paperclip attaches only the displayed rows from that stream. For example, inspecting a stderr citation leaves stdout out of the new attachment. Check the local values before sharing them. To include both streams, choose **Back to triage report** and use the paperclip beside **Triage samples**. Opening a saved report at a line from the CLI also offers **Review visible triage lines** to start a new draft from those rows.

The list shows up to eight distinct references in reply order. A citation needs a matching sample, stream and line number in both the reviewed evidence and the original report. Standard output and standard error count separately. Removing a numbered row, editing its heading, changing the report, or receiving a reply without structured citations can leave a reference unavailable. A matching row does not establish that the model interpreted it correctly.

Close the report drawer for more reading space. **Show source report** beside the analysis title brings the same in-memory report back alongside your draft. Selecting a citation also reopens a hidden drawer directly at the row. Neither action reads a file, connects to the host or sends a request. **Source report unavailable** means the original report is no longer accessible to that conversation. A saved analysis contains the reviewed evidence, without a live link to a report.

In a triage comparison, **Review comparison with OpenRouter…** drafts an editable preview of the changes, coverage limitations, and paired evidence for the selected row. The default preview leaves out report paths, host addresses, usernames, and host fingerprints from the report headers. It keeps the comparison open beside the review so you can check the output against both sources.

The selected change comes first. **Cited evidence** opens up to eight distinct `[triage:N]` references from the latest answer in their original comparison view. A link requires a unique, unchanged row in the approved preview. It restores the side-by-side readings, clearing a filter only if it hides the row. Local details can include text you removed before sending. Swapping the reports disables links until you swap back. Reopening the files starts a separate comparison.

In **Processes**, the selected command and UID also get a `pidstat` timeline. Each reading is the busiest matching PID in that interval. The review counts observed intervals on each side and distinguishes zero CPU, a missing process and an interval beyond the end of the run. Interval numbers follow collection order within each report. Choose an interval under **Process CPU by interval** before starting the review to limit the timeline to that pair. A cited interval opens the chart at that position. Missing resources in filtered views no longer pull in unrelated output.

To compare another measurement in a follow-up, select a new row in the same pair of reports, even in another view or filter. Choose **Attach selected triage change**, or **Attach selected process interval** for one interval. A change includes the measured values, check status and sampling comparison. An interval includes readings and coverage. The attachment leaves out resource names, user and process IDs, commands and raw output. Earlier reviewed messages remain part of the conversation. Add the context you want, then review and send. A `[triage-extra:N]` citation returns to the local row. A reading already included in this conversation cannot be attached a second time.

In a syscall comparison, select a change and its evidence pair, then choose **Review comparison with OpenRouter…**. The draft shows the selected outcomes, relative timing and numbered source lines, plus a bounded list of changes within the applied filter. The preview includes normalized remote resource and executable names. Raw syscall lines and local filenames stay in the viewer. Use **Back to syscall viewer** to return to the same comparison.

For a draft without resource names, executable names or numeric PIDs, use the shield button **Review comparison with aliases…**. A resource such as `R1` keeps its label if it appears again in the summary or a follow-up pair. Executable labels start with `E`. Working and failing PIDs have separate labels such as `W1` and `F1`. Matching numbers across runs do not imply that two processes are related. Each new review starts its own numbering. Check the preview before sending. It still includes syscall names, error codes, counts and timing, and aliases do not change your question or previous conversations.

After a reply, expand **Local alias key** to see which names and PIDs the labels refer to on this PC. This view uses the original comparison and its current filter. It lists only labels retained in completed reviews, even if a reply mentions more. A new answer closes the key. The lookup adds nothing to the request or saved chat. Return to the comparison to inspect long values in full.

Under a reply, expand **Cited evidence**. A tag like `[change:12:3]` returns to the third evidence pair of change 12. A summary reference like `[change:7]` opens change 7 at the sample chosen when you prepared the review. Numbers refer to the whole comparison, including when you applied a filter. Keep the row tag at the start of its line when redacting a resource. Removed, duplicate or invented tags cannot open rows. Up to eight distinct reviewed references appear if their rows are visible under the current filters. The links belong to this open comparison and disappear after a rebuild, swap or close. Local source records can include text you removed from the preview.

To compare another pair in the same conversation, choose **Back to syscall viewer**, select the evidence pair and click the paperclip beside **Review comparison with OpenRouter…**. The attachment includes one change, counts, outcomes, source-line numbers and available timing. It omits executable names, PIDs, resource paths and raw calls. Check the draft and your question before **Review follow-up**. **Remove syscall evidence pair** keeps your question. Later changes to the viewer leave the draft alone. Only completed exchanges supply links, including when you return to an earlier branch. The paperclip needs the original comparison and an active conversation with no pending attachment.

In a CPU profile comparison, select a stack and choose **Review comparison with OpenRouter…**. The comparison stays beside the draft. The preview includes the two sample totals, the selected stack, and up to ten other stacks ranked by change in sample share within the applied filter. It uses symbol names and sample counts while leaving the local source names in the comparison. The review interprets shifts in sample share as relative measurements.

When capture reports are available, the review shows the sampling settings on each side, unresolved-frame counts and any recorded stop or command outcome. It flags settings that differ. The duration is the requested collection window. A missing report leaves that side unknown. The summary omits connection details, PIDs, program arguments, artifact paths and custom event names. Stack and symbol names in the ranked rows can still identify your application, so check them before sending.

The same action works in **Compare by symbol** and **Compare caller paths**. The preview includes self and inclusive shares for the selected row and up to ten other rows in the active ranking. A caller-path review also includes the symbol's aggregate shares across callers, which can reveal when individual paths changed while the total held steady. Edit the draft before approving it for sending.

Expand **Cited evidence** to select a reviewed change in the local CPU comparison. The latest answer can refer to a changed stack with `[stack:N]`, a symbol with `[symbol:N]`, or a caller path with `[caller:N]`. Follow up to eight distinct links to the matching page and row. Inspect either profile there. The comparison can show the original names even if you edited them before sending. Keep the tagged metric line intact to preserve its link.

Links belong to the original ranking. A stack must still match the applied filter. Changing symbol or caller results, swapping profiles, or replacing the comparison prevents a link from targeting a different row with the same number.

To investigate a specific caller after reviewing an aggregate symbol, choose **Compare caller paths**, select the path, then **Attach selected CPU caller path** in the analysis. The same option is available for a selected stack or symbol that was outside the earlier review in its ranking. The attachment freezes one row from the same pair of profiles. Switching rows leaves it unchanged. Use **Remove CPU change** to replace it. Review the excerpt and question together before sending.

Editing CPU evidence, including a redaction, withholds names from later CPU attachments in that conversation. Counts and sample shares remain available. Keep the tagged metric line intact if you want to inspect a cited `[cpu-extra:N]` in its original ranking. The links available under **Cited evidence** follow the active comparison view. Changes to the profile pair end the link.

For one saved recording, select a range in **Packet timeline** and choose **Review interval with OpenRouter…**. The editable draft describes the time relative to the chart start, packet count, captured bytes, interval width and how many intervals contained packets. It flags partial scans, ranges extending past the recorded timestamps, and files with untimed or truncated packets. It leaves out the filename, absolute times, addresses, ports and packet contents. A zero means no timestamped packets were observed in that range.

Add a question and review the request before sending. To compare another part of the same recording, select it and choose **Attach selected packet interval** in the conversation. A cited `[packet-range:F-L]` under **Cited evidence** restores the reviewed selection even if the chart is collapsed. The link requires the original recording to remain loaded. Opening another file, even an identical copy, disconnects the old links.

In a packet capture comparison, choose **Review comparison with OpenRouter…** to draft a summary of the whole captures or the elapsed interval currently being compared. The draft includes packet counts, rates, coverage, and the largest recorded protocol changes. Selecting a conversation adds directional counts and, for TCP or UDP, the two port numbers. IP addresses, filenames, and packet contents stay in the local files and viewer. The original comparison remains beside the editable draft.

The draft also highlights up to five intervals on the **Elapsed packet timeline**. It shows the busiest combined interval and the largest increases and decreases in packet counts and captured bytes within the compared scope. Only intervals that overlap both timestamp spans compete for increases and decreases. Partial scans or missing timestamps limit the highlights to the observed peak. These are counts for all timestamped traffic, independent of the conversation filter.

In the latest answer, expand **Cited evidence** to select an interval tagged `[packet-bin:N]` in the original chart. This leaves the applied comparison scope, conversation selection and question in place. Links require a unique unchanged evidence row and the original comparison open in the same order. Swapping captures or replacing the comparison retires the links.

To ask about a different time span, drag across either chart or set **Start interval** and **Range ends at**. Choose **Attach selected packet interval** in the analysis. The draft contains relative time, aggregate counts and timestamp coverage from both recordings. It can cover a different span from the applied comparison. It excludes addresses, ports, absolute timestamps, filenames and packet contents. Moving the chart leaves this draft alone. Review the new request before sending.

**Remove packet interval** keeps your question. After sending, a cited `[packet-range:F-L]` opens both ends of the reviewed range. The same range is offered only once in the current conversation. A range overlapping readings edited or removed from submitted chart evidence is withheld. A saved copy keeps the text without links into later recordings.

In an SSH Health log, highlight an entry with search or **Go to line**. Pause live follow first. Choose **Explain log entry with OpenRouter…** beside **Copy log entry**. The draft freezes the selected entry and up to three neighbors on each side from the displayed page. It preserves the original line numbers and timestamp mode. Long rows can be shortened. The app omits the connection header, file path and search query. The lines themselves may contain sensitive values. Edit or redact the draft and review the request before sending.

For a log draft or follow-up, choose **Trim context** beside the preview. Keep just the selected line or the exact smaller range shown. The menu works on the current draft, so edits and redactions on retained lines stay in place. Trimming clears redaction undo and requires a fresh review. To include removed lines again, start a fresh excerpt and check it for secrets. If you edit the numbering or layout, you can still trim the text by hand.

In **Files → Open full log…**, pause follow and highlight a row. **Explain…** closes the SFTP dialog and opens the same numbered excerpt in analysis. The sidebar uses the local index from that capture. File changes, rotation and later connection activity cannot change the captured rows. The remote path and endpoint remain available to **Copy log entry** locally and are omitted from the model request. Review the lines themselves for identifying details. Switching tabs hides the source until you return to the same analysis. The selected line, search and draft stay in place. Close the source or the analysis tab, change conversations, or open another Health view to release the local capture.

After the first reply, highlight another line in the same log. Choose **Attach log line … to follow-up** in the analysis tab, check the new excerpt for secrets and review the combined request. Your draft question stays in place. Navigating after attachment leaves the excerpt unchanged. The link ends when you close or reload the capture or start following a new stream. For a live SSH source, the analysis sidebar allows local navigation while the original SSH session is connected. Returning to the original terminal restores the live controls. Saved conversations contain the reviewed text only.

When an attachment overlaps earlier log evidence, w11term compares numbered rows with the excerpts still in the conversation. A different or missing row within a previously reviewed range becomes `[withheld here]` in the new preview. This keeps an edited or redacted line from silently reappearing when you choose a nearby event. A change of timestamp format or line shortening can also trigger this safeguard. The model gets an explanation. Check each new excerpt for secrets, especially on new lines or if you removed the numbering, changed conversations or dropped an earlier exchange.

A review started from a live SSH journal or an SFTP log can link back to its original direct SSH shell. Use the pane name in the heading to return, or choose **Review command** on a supported one-line suggestion. Check the destination and text and choose **Insert without Enter** at a fresh shell-integration prompt. Run it yourself if appropriate. Return to analysis and choose **Attach reviewed result** to inspect the completed OSC 133 block before sharing. The target is tied to the original connection and is never inferred from a log path or saved snapshot. Command output, the current terminal and any identifying details in either are separate from the initial log excerpt.

Expand **Cited evidence** to inspect up to eight distinct `[log:N]` references from the latest reply. Only numbered rows from the reviewed log excerpts still available in the same capture are linked. Clicking a reference highlights the original line locally, including any text you redacted before sending. The click leaves your draft intact and sends nothing. While the match list is open, return to the log page to inspect references.

In an SSH log comparison, choose **Review comparison with OpenRouter…** to draft evidence from up to eight messages on the current results page. The expanded message appears first. The draft follows the applied filter and Before/After order and includes counts, the first and last matching line numbers for repeated messages, and capture coverage. It marks the selected occurrence of an expanded message. Single matches get one reference. Missing matches have none. In the timing view it also includes the first-entry timing changes. Snapshot names, SSH endpoint headers, and the text of filter or grouping rules stay in the comparison. Review the message excerpts for sensitive values before sending. The filtered comparison stays open beside the draft.

Expand **Cited evidence** under a reply to open a reviewed `[before:N]` or `[after:N]` line in its original saved log. Before and After follow the order you sent, even if you swap them afterward. **Return to SSH log comparison** restores the page and filter. You can step between occurrences when the message is still on that page. The local log shows original text, including anything you redacted. Removing a tag from the preview removes its link. Opening another comparison, regrouping or closing the source ends the links.

To ask about a different message, find it in the same comparison, expand the row and choose **Attach expanded log change** in the analysis tab. This works across pages and filters. The attachment follows the original review’s Before and After order even if you have since swapped the sidebar. Changing the filter or selection leaves the draft intact. Check the message for secrets, edit it and review the follow-up before sending. **Remove log change** keeps your question.

The attachment option appears only for an additional row when no other attachment is pending. Rows from the initial draft and completed exchanges on this branch stay excluded even when you removed the message or line tags before sending. Only approved tags are eligible for links.

In **SSH Health → Processes**, inspect a process and choose **Inspect process memory**. The review icon beside the sample time opens a separate analysis of the displayed counters. A saved process memory report has the same icon in its header. **Review process memory with OpenRouter…** uses the existing reading without polling the host. Check the preview, add a question and approve the request separately.

The draft includes available resident and proportional memory, cgroup v2 measurements, the smallest observed limit margins, ancestor coverage, pressure averages and cumulative counts. A failed refresh marks the previous reading as stale. A single sample cannot tell you when an OOM kill happened or establish a leak. Host, account, PID, start tick, process name, arguments, paths, timestamps and raw probe text stay local. The analysis starts without a linked SSH pane.

In a process memory comparison, choose **Review memory comparison with OpenRouter…** beside **Changes only**. The draft follows the current filter and the displayed Before and After sides, including collapsed sections. It includes the signed difference in sample times and flags stale readings and different recorded identities. The same cgroup path on two different endpoints gets different G numbers. Missing values appear as unknown. Long comparisons keep complete rows and report how many were omitted. The draft stays separate from the SSH connection.

In a completed or saved **Process memory recording**, choose a measured sample, then **Review memory recording with OpenRouter…** beside its timestamp. The preview includes RSS, PSS, private swap and shared cgroup usage at each scheduled offset. G numbers distinguish cgroup paths within the recording. A question mark means a counter was unavailable. Missing samples and an early end are shown separately. Only the selected sample includes detailed limits, pressure and event counts. Selecting a gap hides the review action.

Measured rows have `[sample:N]` tags numbered by scheduled position, including gaps in the count. Expand **Cited evidence** beneath a reply to select a matching reading in the open recording. Links require an unchanged, unique row in the approved request. Missing readings, invented tags, edited rows and duplicates have no links. Reopening the file starts a separate view. Selecting a citation preserves your draft and sends nothing.

To ask about another reading, select it in Health or follow a citation. Choose **Attach memory sample** under the answer. The editable preview adds that sample’s tag, offset and counters. Switching readings leaves the preview intact. Use **Remove memory sample** to change your choice. Only readings whose timeline rows were approved unchanged and whose details are absent from this branch can be added. Choose **Review follow-up** and check the edited attachment before sending.

In a saved SSH Health history or recording, expand **Inspect interval** and select a column with readings. Choose **Review interval with OpenRouter…** beside the baseline button. Pin a baseline to review a comparison instead. **Before** is always the pinned reference, even when you select an older interval. **Changes only** follows the viewer. Switching columns or chart sources leaves the current draft unchanged. Choose review again to start a draft with the new selections.

By default, a comparison includes just the pinned baseline and selected interval. Check **Full range** to include the intervening columns in **Review full range with OpenRouter…** or **Attach full range**. The preview adds a chronological series for the plotted CPU, RAM, optional core and selected devices. Each row uses relative seconds, percentages and exact byte rates. A dash means that metric is missing. A gap means no sample was recorded. **Changes only** retains intermediate changes even if both endpoints look identical. Check the preview for sensitive values before sending. You can jump to a cited intermediate column under **Cited evidence**.

The excerpt includes interval offsets, peak readings, observed OOM kill increases and a warning for stale history. It shows up to eight logical CPUs, four disks and four interfaces. **On chart** marks the CPU selected in the expanded heatmap, the plotted disk and the plotted interface. Each keeps a place within its category if it has readings that pass the filter. The remaining places go to the highest CPU usage, disk busy percentage and interface receive or transmit rates across both sides.

Disk and interface aliases apply only to this excerpt. The endpoint, file and device names, timestamps and journal entries stay out of the draft. The analysis starts without a live shell.

In **Recent SSH Health history**, **Include process rankings in analysis** starts off. When rankings are available, check it to add CPU and resident memory readings to the next preview or follow-up attachment. The option applies to the selected interval, pinned baseline and filter settings. **Full range** still includes process readings only at the two markers. **Changes only** filters the process rows too. Changing the checkbox leaves an existing draft alone.

Open **Processes at interval peaks** to match *P1*, *P2* and other labels to the local rows. The same process keeps its label across CPU, memory and follow-ups within this open history. A recycled PID gets a new label. Reviews leave out process names, PIDs, start times and sample timestamps. Look for **Partial sample** or **No sample** before drawing conclusions.

When a reply cites `[process:P1]`, expand **Cited evidence** and choose **process P1** to see the original names, PID, CPU and RSS readings and local sample times. Choose it again to close. The link uses the latest completed review of that process with intact readings and interval headings. Moving the chart or clearing a pin leaves the original comparison available. Only the same open history can resolve the label. Opening the card makes no request to the server or model.

After a reply, select another recorded column and choose **Attach selected interval** in the analysis tab. With a baseline pinned, **Attach interval comparison** shows the baseline and selected offsets in that order. The attachment freezes the readings and filter you chose. Moving the selection afterward leaves the draft alone. Type a question or choose **Compare intervals** for an editable suggestion, review the new request and send it. **Remove Health interval** keeps your question. Each excerpt assigns its own device aliases, so two disks labeled *Disk 1* in different excerpts can be different devices.

Expand **Cited evidence** under a reply to jump to a referenced interval. A tag such as `[interval:20]` identifies the column 20 seconds before the latest interval. The Windows local timestamp appears in the button. Only offsets present in both the original capture and the reviewed text with a sample in the same open history offer links. Repeated citations appear once, up to eight per reply. Selecting one expands **Inspect interval** and restores the core, pressure plot, network interface and disk from the most recent completed exchange that shared that time. Your baseline, filters and draft stay in place. The chart selections stay local to this open history, including when you resume from **Recent analyses** or use **Back to interval** after inspecting logs. Closing the history or reopening the same file ends the link. Saved transcripts and model requests omit the local navigation data.

From the linked analysis you can use **Logs around sample…**, **Logs between samples…** or the OOM kernel journal action directly after a reply. The background connection must be the only verified match for the recorded host, account and port in this window. Selecting a log source rechecks the connection and time window before reading over a separate SSH channel. This leaves the question in place. No log text goes to the model until you attach and approve an excerpt. If the menu is missing, switch to a matching SSH pane and use its log menu.

The clock beside **Go to time** jumps to the timestamp nearest a sample or baseline in an interval log, including in the analysis snapshot. The menu displays Windows local time with its offset. The search compares instants across offset changes and ignores rows without recognized timestamps. Equal distances favor the earlier timestamp, then the first occurrence. A jump runs locally and leaves the draft untouched. **Go to time** still finds the first timestamp at or after a typed time.

Switching back to the interval analysis with its paused log open keeps a read-only snapshot beside the conversation. When exactly one matching conversation has completed a reply and is ready for another attachment, the journal’s paperclip **Attach log line … to Health analysis** opens it directly. If several conversations match, choose the destination tab yourself. **Attach log line … to follow-up** stages the selected row with up to three neighbors on each side from that page. Each capture gets its own number. Overlapping excerpts from the same capture withhold rows changed or removed within an earlier reviewed range. Review the preview again after trimming or redacting. The source label omits the SSH endpoint and log query. Check the rows themselves for sensitive data.

For interval follow-ups, `[log:K:N]` refers to original line N of **Health log K**. The latest reply offers up to eight distinct links in reply order. A link requires both the original capture and the row number in a completed review. Trimmed rows, invented row numbers and placeholders marked `[withheld here]` cannot create links. Selecting a link displays the original local line, which can include text you redacted. It leaves your draft alone and makes no network request. Standalone log reviews continue to use `[log:N]`.

**Use time offsets** in the redaction panel replaces recognized, zone-qualified timestamps at the start of numbered rows with signed seconds from the selected observation. The preview identifies the reference by its `[interval:N]` offset and explains the sign. Only the editable excerpt changes. Entries without recognized timestamps and dates inside messages remain as shown. The action requires the original indexed log and matching history, an intact excerpt layout and no unfinished replacement. It invalidates an earlier review and supports one undo. Trimming the result clears that undo.

To return to the complete view from your last successful Health request, use the history icon in the analysis heading. Hover to see **Restore interval**, **Restore comparison** or **Restore range**. The link appears when the selection, charts or filters change or you collapse **Inspect interval**. Staging another excerpt leaves it pointed at the last submitted view. Restoring replaces your current selection, baseline, filters and chart choices. It can reveal original local values you edited out of the model request. It leaves your follow-up and attachments alone and sends nothing. Both interval endpoints must still be represented in the reviewed text for a comparison or range. Closing or reopening the history breaks the link.

The attachment action is available while **Inspect interval** is expanded in the original report and the selection has measurements. **Recent analyses** can restore this link while that report stays open. Reopening a file starts a separate visit. Saved conversations keep the reviewed text only.

In a saved SSH Health watch comparison, choose **Review watch comparison with OpenRouter…** to draft a review of the filtered hosts. The draft uses numbered hosts in the displayed order and includes up to eight, with coverage, outcome changes, and first breach rounds. It adds peak readings when **Show peak increases** is on. The repeat and regression gates still describe the full comparison. SSH identities, snapshot and policy names, and absolute sample timestamps stay in the comparison.

**All shown hosts** summarizes the entire filtered selection. If the eight-host or byte limit leaves out details, **Shown hosts without individual detail** counts the omitted subset separately. Those hosts are already in the shown totals. A host may have both a breach and a gap. The draft names the evidence filter and sort order and indicates when a text search is active. The search terms stay local.

Under **Cited evidence**, a `[host:N]` link opens the local Before and After charts. A link such as `[host:1:after:2]` opens the After watch at round 2 with that host in focus. A breach and peak in the same round share a link. Host numbers keep their reviewed meaning even after sorting or filtering. Choose **Back to watch comparison** to return to the current filter. Only unique, unchanged reference lines and their reviewed host headings can supply links. The comparison and its policy must still be available. Local views include the identities left out of the request.

To follow up on one chart position, open **Compare host history…** for a host in the same pair of watches, or use a host citation. Choose CPU, RAM used or 1 min load and select a round or elapsed time. **Attach selected watch readings** stages the signed changes from each baseline and the overall host verdicts. Missing rounds, absent hosts and unavailable readings are distinct. Edit the draft and review it before sending.

A host keeps its original number. A host outside the initial excerpt gets the next number when you send its first attachment. Hostnames, SSH addresses, absolute times and probe errors stay local. Editing the evidence for one side of a host withholds readings from that side in later attachments. Editing the host heading withholds both sides. Choose **Back to watch comparison** to use a `[watch-point:N]` link and reopen the reviewed chart at its original position.

Edit the preview to remove any details you want to keep local. **Redact text…** counts exact, case-sensitive matches in the current preview. To redact a question separately, choose **Question only** in **Redact in**. When a follow-up has no attachment, redaction targets just the question. Earlier messages and the approved capture stay unchanged. **Replace all** substitutes `[redacted]` or your own text locally. **Undo redaction** restores the last change until you change the target, edit either field, close the tool or start review. Canceling a pending replacement leaves earlier changes in place. Opening the tool clears any previous approval.

Choose **All draft text** in **Redact in** to replace the same value in every editable part of the request at once. On a first question, that includes the terminal capture, any attached excerpt and your question. On a follow-up, it includes only the new attachment and question. Review the affected fields shown before you apply the edit. If a replacement would exceed 1 MiB in any field, all fields stay unchanged. **Undo redaction** restores the entire edit. Hidden command lines, alternate previews, earlier exchanges and the original source stay as they were.

When the selected fields contain recognizable IPv4 or IPv6 literals, **Mask IP addresses** replaces them locally with aliases like `ip-1`. Repeated addresses share an alias within that edit, including across fields when you choose **All draft text**. Each edit uses a fresh mapping and skips aliases already present in the selected fields. Separate edits can assign the same alias to different addresses. Ports, prefix lengths, scope names and hostnames stay visible. Check the result for unusual formats and other identifying details before sending.

**Review OpenRouter request** shows the destination, model, privacy policy, evidence byte count and read-only text. Expand **Instructions to the model** to see the system message. Invisible formatting and literal backslashes appear as escapes. **Send reviewed request** submits that review. Changing the input, question, model or routing requires a new review.

Before sending, w11term checks the user and assistant messages in this request for recognizable IPv4 and IPv6 addresses. A notice beside Send counts distinct addresses in the editable draft and in earlier messages separately. It includes only the replies you kept. A second opinion reuses already reviewed text, so all addresses appear under earlier messages.

**Mask draft IPs** returns to the editor and masks all editable fields together. You can undo the edit. Check the result and review again before sending. Earlier messages remain unchanged and can still include addresses. To exclude a prior exchange, use **Choose replies…** when available. To change the original capture, use **Edit evidence and start over**. The check is local and can miss unusual formats. Always review the text for other sensitive details.

When the history contains recognizable addresses, choose **Make masked copy** to continue with a detached version of the conversation. One local edit covers the original input, all included exchanges and the pending question and attachment. It reserves existing aliases and gives each newly masked address one name throughout the copy. Check the result and review again before sending. A copy that exceeds the field or request limits leaves the original open.

The original conversation and its unsent draft stay in **Recent analyses**. Its terminal and source links, saved copy, Open WebUI snapshot and omitted command line stay with it. The new conversation keeps your current model and has no live connections or approval to send. Save it separately to keep it after closing the tab.

While OpenRouter answers, the analysis tab shows the latest lines as plain text. **Stop waiting** discards the preview and leaves the draft available. An interrupted stream never adds a partial answer to the conversation. A request already sent can still finish at OpenRouter.

Replies render Markdown locally, including code, tables and lists. Links are inert and images are never fetched. Use the copy icon on a code block to copy just that block, without Markdown fences or a trailing line break. Internal line breaks stay intact, so review multi-line snippets before pasting into a shell. Copying writes to the clipboard only. **Copy response** copies the latest reply as Markdown. Token usage appears when available.

Use the book icon beside a complete, single-line shell code block to [look up its manual offline](#offline-command-reference). Bash, Zsh, Fish and related shell blocks use Linux pages. PowerShell and batch blocks use Windows pages. Each command uses its longest matching subcommand page. For a simple Bash or PowerShell pipeline, **Manuals on this line** lets you switch between matching pages. For example, try `Get-ChildItem | Sort-Object Length | Out-String`. Batch blocks use the first command only. You can check the current line again after editing it in **Review command**. Looking up a manual keeps the question, edits and follow-up choice intact. It works without a linked shell and sends no input to the terminal or model.

If you left an example unfinished, the book icon returns you to the editor. When you request a different manual, the editor shows the command name. **Discard & open** drops the edit and continues the lookup. Save the edit as a command first if you want to keep it. Closing the panel cancels the switch and keeps the edit.

To try an alternative in **Review command**, open the book icon and choose **Edit example** on a Linux or common page. **Use in review** moves your edited line into the review. It replaces the entire command, including any pipeline. Your follow-up choice stays in place. **Undo example** restores the previous line until you start typing. Both actions stay local. Only **Insert without Enter** sends the line, after checking the original SSH connection and shell prompt again.

For an analysis started from a direct SSH shell or [linked with command review](#compare-a-previous-analysis-with-a-live-ssh-pane), **Review command** opens an editable line and shows the destination pane, user, host and port. This action appears on single-line code blocks marked `sh`, `bash`, `zsh`, `fish` or `shell`. Read the entire suggestion, including pipes and chained commands. **Cancel** keeps the question. **Insert without Enter** sends up to 4,096 bytes to that pane using its paste mode and leaves you to press Enter in the shell. It does not use the clipboard or send the result to the model.

Insertion requires a fresh OSC 133 input prompt on the same connection. A new prompt, typing into that prompt or reconnecting invalidates the review. Leave the alternate screen and turn off broadcast typing before reviewing. The SSH session checks the prompt again when it handles the request. If a shell lacks prompt markers, you can still inspect and copy a snippet.

#### Run a check in the SSH scratchpad

You can collect evidence before asking a model anything. Open an analysis for a live SSH pane, selection, last command output, Linux triage report or log entry. Choose **New SSH scratchpad check** beside the question, review your command and run it on SSH. You can do this before entering an API key. Results stay local until you include them and approve a model request.

For the first question, **Include scratchpad results** adds an editable copy beside the original evidence. Use **Edit terminal text** or **Edit triage report** to trim the original and **Edit excerpt** to return to the copy. **Remove scratchpad results** leaves the question and original evidence intact. The final request includes both inputs when the copy is attached.

For a live journal or SFTP log, choose **Explain log entry** and then **Collect SSH Health** to check current memory or CPU pressure before your first request. You can also collect completed shell output or review a new SSH command. These actions use the original direct SSH connection. A log snapshot opened from disk stays detached even when an SSH pane is active.

Choose **Include scratchpad results**, then switch between **Edit log excerpt** and **Edit scratchpad results** to check both copies. The log entry stays fixed as you browse other rows. Mention the time of the incident in your question if it differs from the time of the new reading.

From a live SSH pane or its Linux performance report, open an analysis and ask for a diagnostic command. For example, ask how to check whether CPU pressure persists over two minutes. **Run in scratchpad** appears beside eligible code blocks marked `bash`, `sh`, `shell` or `zsh`. A report opened from disk cannot identify a live connection. For a saved analysis, [link the SSH pane](#compare-a-previous-analysis-with-a-live-ssh-pane) and enable command review first.

1. Choose **Run in scratchpad** beside one block. If there are several different suggestions or one inside an earlier reply, **Choose checks…** beside **Ask a follow-up** gathers them from the current conversation. Replies appear newest first and checks keep their order within a reply. Repeated commands appear once, under their most recent reply. Truncated replies are skipped. Select up to three and choose **Review commands** to edit them together. Nothing runs yet. To write your own command, use **New SSH scratchpad check**. Verify the account, host, port and pane. Read and edit each full block, including redirects and chained commands. Each check can contain up to 32 lines and 4,096 UTF-8 bytes.

   When you reopen **Choose checks…**, each previously run suggestion shows its latest matching scratchpad result number and exit status. Stopped and truncated results are marked. Only exact commands match, so running `uptime -p` leaves the original `uptime` suggestion unmarked. You can select a check again to get a fresh reading. Reopening the list starts with nothing selected.

   For a longer list or a conversation with follow-ups, use **Filter suggested checks** to search the full command text, reply number or local result status. Try `exit 7` to locate a failed check. The list shows up to 20 matches per page in the original order. Changing the search or page keeps your selections and tells you how many are out of view. Clear the filter to see them again. **Review commands** always shows every selected command before you run anything.
2. Choose **Run on SSH** to execute once with that account’s permissions. w11term checks the original connection again and opens a separate SSH channel. The command runs in a fresh shell with no terminal and closed standard input. Use explicit paths and noninteractive commands. Your interactive shell’s working directory and variables may differ.
3. Follow elapsed time, byte counts and the latest lines of standard output and error below the reply. Once output arrives, **Keep partial** ends collection and saves the captured output locally. The result is marked partial and starts unchecked. Select it to include it in a follow-up. **Stop collecting** discards the sample. Both actions wait for the SSH worker before enabling another check. The remote process may continue running after either action or a timeout.
4. When the check finishes, choose **View result** to jump to its output and exit status in the scratchpad. Until you choose it, you can keep reading the reply without losing your place. The selected input limit applies separately to each stream. If a stream exceeds the limit, the scratchpad keeps its beginning and up to 2 KiB of the most recent output, separated by `[Middle of stream omitted]`. Both ends and the marker fit within the same limit. This also applies to **Keep partial**. Collection ends after 180 seconds or on excessive output. The last received line may be incomplete. A missing exit status is marked explicitly.
5. Keep up to 12 results from one connection. Edit or uncheck sensitive entries. **Include scratchpad results** copies the selected text into one editable follow-up attachment. If the combined text is too large, reduce the selection, raise the limit or choose **Include excerpts** to keep the beginning and end of long results with gaps marked. Raising the limit cannot recover output already discarded during collection.

Scratchpad results stay in memory with the analysis. Editing or clearing the scratchpad leaves an already attached copy unchanged. Review the attachment and your question before sending. Only the submitted copy becomes part of the completed conversation and can appear in saved analyses or Open WebUI exports.

While a check runs, switch to another tab in the same window and open **Diagnostics overview → Activity → SSH scratchpad** to return to the analysis. The row identifies the original SSH pane and shows elapsed time or progress for a group. After collection, it shows the result count and exit status while the scratchpad notice is available. Commands, captured output and remote error messages stay out of the overview. Returning to the analysis leaves the results local.

With multiple results, use **Select scratchpad results** beside the count. **Select failed results** checks only commands with a recorded nonzero exit. **Select finished results** checks all completed readings, including those without an exit status. Both skip empty and partial results. Check a partial result individually if you want it. **Clear selection** unchecks every row while keeping the readings. Changing the selection leaves an existing draft attachment intact.

Use the trash icon **Clean up scratchpad** to remove selected results, remove unselected results or clear the entire scratchpad. Check how many readings will remain before confirming. To keep only the most recent completed measurements, choose **Select latest per check**, then **Remove unselected results**. Check for partial or imported readings you want to keep first. Cleanup preserves your question and any attached copy, including edits to that copy.

Each result shows its collection time in your Windows time zone and elapsed time. For SSH checks this includes channel setup and ends when that check finishes or you keep partial output. A fast check keeps its own time even if another check takes two minutes. Shell history shows the original command timing when available. These labels stay local and do not affect comparisons or attachments.

Choose **View and edit** to give a reading a local name such as **Before restart** or **After restart**. The name stays on that result as you edit it or remove earlier rows. Clear the name to restore the automatic heading. Names are limited to 64 characters and stay out of the evidence, activity history and saved conversation.

**Collect overlapping measurements.** For example, to compare CPU and process activity during the same slowdown, open **Run in scratchpad** on the first suggested check, then use the same icon on another shell block. You can also choose **Add check** and type a command. A selected block fills an empty row first. Remove any unwanted rows with the × beside each command.

Choose **Collect SSH Health** beside **Collect shell output** to take one fresh reading on the source SSH connection. The scratchpad shows logical CPU count, load averages, available RAM, swap and Linux pressure stall averages. A single reading cannot measure CPU utilization. Missing pressure data is marked unavailable. The reading excludes process details, host identifiers and mount paths.

Collect again within 30 seconds to see activity since the previous reading. **Local interval** can show total CPU utilization, the busiest logical CPU, swap rates, major page faults and the increase in OOM kills. The elapsed time comes from the remote host. The readings must be from the same connection and Linux boot. Missing or reset counters are omitted.

For a fresh interval, open **View and edit** on an SSH Health result and choose **Measure 5 s**. w11term takes two new readings five seconds apart and adds one result. Your earlier edits stay intact. **Stop collecting** cancels the measurement, including the wait between readings. Collection stops after the second reading.

Choose **Summaries only** to stage just the interval for review. Editing the reading removes that shortcut. Editing or deleting the most recent reading also clears its counters, so the next reading starts a new baseline.

Use **View result** to edit it locally. To check for changes, collect again, select both readings and choose **Compare**. Only the copy you include and review can reach the model. **Stop collecting** cancels the probe. A reconnect discards a pending reading.

Use **Collect shell output** beside **New SSH scratchpad check** to gather commands you already ran in the source SSH shell. The picker shows the last 64 completed commands recorded through OSC 133, newest first. Select the readings you want and choose **Add to scratchpad**. They appear in shell order with numbered output and exit status. You can edit them, search them and compare any two. Adding them runs nothing and sends nothing.

Search by command or exit status, including abbreviations. **Failed only** shows known nonzero exits. The header counts selected commands hidden by the current filters. **Add to scratchpad** includes those selections too, so you can choose a successful retry and then find its failed predecessor.

**Include command lines** is off each time the picker opens. Turn it on to include recorded arguments when available. The working directory metadata stays out of the copy. Check the output itself for sensitive values. A command already in the scratchpad cannot be imported twice. Removing its result makes the command available again while it remains in history. Imported text never becomes a runnable check.

Use the library icon beside a check to **Choose a saved command**. Search by name or command text, then select a line to copy into that check. If the saved command changed in another window, review the updated list and choose again. **Back** keeps the draft as it was. **Undo replacement** restores the previous line until you edit the replacement.

From an empty check with room for several results, tick up to three distinct saved commands. Search keeps your selections, even when it hides a row. Choose **Review** to fill the blank and add any remaining checks in selection order. If any selected name or command changed on disk, the whole selection resets and the draft stays intact.

To keep a single-line check for later, open its library icon and choose **Save this check…**. Read the full command, enter a unique name, and choose **Save to commands**. Saved commands are stored in plain text on this device and can be reused across hosts. Remove any secrets first. Only the name and command line are saved. Saving leaves your review open and runs nothing.

Check the destination and every command before choosing **Run 2 together** or **Run 3 together**. Until then nothing runs. A group requires distinct commands and enough space for every result. Each check runs independently on a separate SSH channel with its own shell, output and exit status. Use this for independent readings. Start times can differ slightly, and one command cannot rely on another having finished.

For a live Linux triage report, choose **Recheck in scratchpad** on a sample, then **Add check ▾** to pick another report check. For example, start with `top` and add **Recheck vmstat 1 5** and **Recheck pidstat 1 5** to observe the same slowdown. The menu uses the built-in commands and offers substitutes for missing utilities. Choose **Custom command** for a blank row. You can edit or remove any check before running the group.

**When a utility is missing.** During analysis of a live Linux triage report, select the missing check in **Triage samples**. If a substitute is available, choose **Review /proc/stat…**, **Review ps…** or the alternative shown beside the check. This opens an editable scratchpad draft even when the failed command produced no output. Commands you type or choose from a reply still start unchanged and offer a separate **Use** button.

If the same report has other missing utilities, **Add check ▾** offers their substitutes alongside **Custom command**. For example, you can pair the CPU reading for a missing `mpstat` with disk and network readings for missing `iostat` and `sar`. The menu lists a shared substitute just once. Review up to three checks and choose **Run 2 together** or **Run 3 together**. Each row has its own **Undo replacement** until you edit it.

The alternatives collect different measurements. For example, `/proc/stat` supplies two readings of cumulative counters in place of `mpstat`. The `ps` snapshot shows CPU averaged over process lifetimes in place of `pidstat` or `top`. **Undo replacement** restores the original command until you edit the replacement. Review the command and destination before choosing **Run on SSH**. Opening the draft, undoing or canceling sends nothing.

**Local interval** appears above the raw output for recognized pairs of counter readings. It cites the original stdout line numbers. The summary and the raw lines are both editable, so you can keep just the measurements you want to share. Removing text is permanent for that result. Editing a row does not recalculate the summary. Failed, incomplete, truncated or ambiguous captures keep their raw output without an interval.

Choose **Summaries only** to prepare an editable attachment containing the result numbers and local interval summaries. The commands and raw rows stay in your scratchpad. Review device and interface names before sending. Removing the attachment leaves the full results available. The button appears when every checked result has an interval and its original text is unchanged. Uncheck other results or use the regular include action to share your edits.

The `/proc/stat` summary shows overall CPU usage and the busiest logical CPU during the interval. Busy time excludes idle, I/O wait and steal. Guest time is already included in user or nice time. A counter decrease or a changed set of CPUs suppresses the summary. See the [Linux CPU counters](https://www.kernel.org/doc/html/latest/filesystems/proc.html#miscellaneous-kernel-statistics-in-proc-stat) and [guest time accounting](https://github.com/torvalds/linux/blob/master/kernel/sched/cputime.c).

The other paired checks show changes between the two readings. The elapsed time shown by the scratchpad includes SSH setup, so these summaries give counts over the interval.

| Alternative | What the local interval shows |
| --- | --- |
| [`/proc/diskstats`](https://docs.kernel.org/admin-guide/iostats.html) | The device or partition with the most sectors read and written, plus completed read and write counts. Devices are kept separate because multiple layers can record the same I/O. |
| [`/proc/vmstat`](https://github.com/torvalds/linux/blob/master/mm/vmstat.c) | Pages swapped in and out, major faults, and paging traffic in KiB. |
| [`/proc/net/dev`](https://github.com/torvalds/linux/blob/master/net/core/net-procfs.c) | The interface with the most combined receive and transmit bytes, excluding `lo`. Both directions show byte, drop and error counts. |
| [`/proc/net/snmp`](https://github.com/torvalds/linux/blob/master/net/ipv4/proc.c) | Incoming, outgoing and retransmitted TCP segments, plus TCP input errors. |

Alternatives use the original report on the same SSH connection. Pasted output, saved reports, permission errors and timeouts cannot trigger them. The editor leaves pipelines, redirects and compound commands alone.

All checks share a 180-second deadline. **Keep results so far** retains completed readings and stops collection for unfinished checks. Partial samples start unchecked. **Discard all** drops this group's results, including any that have finished. Either action can leave remote commands running. A channel failure leaves successful results intact. Results appear in review order, so you can edit, compare and include them individually.

To sample again, choose **View and edit** and the circular arrow on the result. The review opens with the exact command you ran, including any edits you made before approving it. Check the destination and adjust the command as needed. **Run on SSH** collects a new result on the same connection and keeps the earlier sample. **Cancel** discards just the new review. A partial sample can still be running remotely, so check before repeating it.

For another round of measurements, check two or three results and choose **Review 2 again** or **Review 3 again**. The commands reopen in scratchpad order, even if the checks originally ran separately. Editing output leaves the original command available. Editing or removing a selected command header disables reuse for the selection. Uncheck that row to use the others. The review requires the same SSH connection and room for every new result. Edit or remove duplicates, then choose **Run 2 together** or **Run 3 together** to collect fresh readings. Cancelling leaves the previous results and your draft question intact.

You can repeat a group while its first readings are attached to a draft. For example, mask a hostname in the attachment, repeat the checks after a change, then choose **Add selected scratchpad results**. The new readings stay local until you add them. The edited first readings stay as you left them. Check the new output for the hostname too, then review the follow-up again before sending.

You can edit the captured output and keep the repeat action. Removing or changing the command in the result permanently removes that action, even if you paste the text back. Use **New SSH scratchpad check** to start a fresh review instead.

To compare two runs, check just those two results and choose **Compare**. For example, run `df -h` before and after freeing disk space. The preview starts in scratchpad order, except that a kept triage sample comes before its matching built-in recheck. A minus sign marks the first result and a plus sign marks the second. Each line number refers to its edited result.

Use **Swap sides** to reverse the comparison. With multiple pairs, swapping reverses each pair and keeps your checkboxes and edits. The scratchpad stays in its original order. Editing a result or changing the source selection closes the comparison. Choose **Attach differences** to add the displayed comparison to your follow-up. Review the attachment and question before sending.

After repeating a group, select both readings of each check and choose **Compare 2 pairs** or **Compare 3 pairs**. Each original command must occur exactly twice in the selection. The order of the second group can differ. Editing output keeps the pair available. Changing or removing a command from a result disables automatic matching for that result, even if you later paste the command back. You can still compare any two results explicitly.

To isolate a counter or device, enter text in **Compare lines containing…** and choose **Apply comparison filter**. The comparison keeps whole lines containing that literal text on either side, ignoring case. Filtering runs before the limit on displayed changes, so a late difference can appear even if earlier messages filled the original preview. Row numbers still refer to each edited reading. Swapping sides preserves the filter and pair choices. **Clear comparison filter** restores the full comparison. Only the displayed comparison is attached. The filter field itself stays local.

Under **Select scratchpad results**, choose **Select latest per check** for a current snapshot. This checks the newest completed reading of each distinct command, including commands you ran only once. If the last attempt was partial, the previous completed reading stays eligible. Review the selected results before attaching them.

To see changes instead, choose **Select latest pairs**. This selects the two most recent completed readings of each repeated command. If more than three commands qualify, **Select latest 3 pairs** prioritizes the commands with the newest readings. Check the selection and choose **Compare**.

Both options treat **SSH Health** as a separate check. For example, if you collected Health and ran the same command before and after a restart, **Select latest pairs** selects four readings. Choose **Compare 2 pairs** to see each change separately. Even after editing, a Health reading can only match another Health reading and cannot be run as a command.

Command matching includes arguments and case. A finished check with a nonzero exit code qualifies. Partial results, empty readings, imported shell history and changed command headers are skipped. Changing the selection leaves existing attachments alone and runs nothing.

Use the result numbers above the comparison to include or skip individual pairs. The preview and its byte count follow that selection. **Attach differences** needs at least one changed pair and a preview that fits the input limit. After a successful follow-up, the readings for skipped pairs stay checked for your next question.

Comparison accepts up to 3 MiB and 200,000 line breaks per edited result. The preview marks partial captures, omitted lines and shortened lines. It shows up to 256 changed lines and 2,048 bytes of each line. When a single long line changes near the end, the preview skips part of the shared prefix to show the first difference. For example, you can see a changed value deep in a single line of JSON. Check the omission counts on both sides of the excerpt. When changed sections are too large to align individually, the preview warns that they can contain unchanged lines. Check the visible contents before sharing them.

To extend an edited scratchpad attachment, check the extra results you want. **Add 2 results**, for example, appends two new readings in scratchpad order. Check the result numbers beside the button. w11term skips results already used in the attachment, including matches, summaries and comparisons. This keeps earlier edits and redactions in place. If the new readings would exceed the input limit, shorten or uncheck one, or raise the limit. The draft stays intact until the whole selection fits.

For one result, open **View and edit** and choose **Add full result**. This appends that edited result alone, even if its checkbox is off. You can also add a different match from a result already represented in the attachment. Your question stays in place. Review the updated draft before sending.

After a reply, w11term unchecks the results you included. New checks stay selected. You can check an earlier result again to reuse it. Edits and redactions made in the attachment apply only to that copy, so check the original before reusing it. Removing the attachment or canceling a request keeps your selection for another try.

With two or more results, choose the magnifying glass in the **Scratchpad** heading to search all local readings, including unchecked ones. For just one reading, choose **View and edit** and the magnifying glass beside that result. Search matches literal text without regard to case. The arrows move between occurrences, skipping results without matches and wrapping at either end. The match number is within the current result.

While either scratchpad search is open, **F3** and **Shift+F3** move between matches. **Ctrl+Shift+F** returns focus to that search box. These shortcuts follow your Find bindings. In the search box, **Enter** moves forward, **Shift+Enter** moves back and **Esc** closes the search. The result editor and question keep their normal typing behavior.

Use **Scratchpad excerpt** to choose what to include. The choice stays in effect until you close the search.

- **With context** shows the current match with up to two nearby lines on each side and marks omitted text.
- **Line only** excludes neighboring lines. A very long line can be shortened around the current match.
- **Matching lines** gathers whole matching lines from this one result, even when searching across results. It keeps the original line numbers and order. A line with several matches appears once. If the first matching line cannot fit, switch to **Line only** for a shorter excerpt.
- **Matching lines in checked results** appears when searching across the scratchpad. For example, check two disk readings, search for the device name and compare the matching rows in a single preview. Each result keeps its own heading, line numbers and coverage warnings. Check or uncheck readings to update the preview. Return to a single-result mode to resume stepping through occurrences.

Both matching-line modes use the remaining **Input limit for this analysis**, including any scratchpad text already in the draft, headings and separators. The default is 256 KiB. Checked results share the available space. Shorter readings leave room for longer ones. The preview marks omitted lines. If a result cannot fit even one matching row, raise the input limit or uncheck a reading before attaching. After attaching a partial preview, you can increase the limit to add more uncovered lines.

When matches exceed the allowance, choose **Show last matching lines** to take the final matches from each reading. For example, use it to compare the latest errors across two long logs. Each excerpt keeps its original line numbers and order. The marker at the top identifies missing earlier lines. Clear the checkbox to return to the first matches. Lines already included in your draft stay excluded in either direction.

**Attach match** or **Attach lines** copies only the numbered preview into the draft. With an existing scratchpad attachment, use **Add match** or **Add lines** to keep earlier edits. If the combined preview exceeds the input limit, uncheck a reading or raise the limit. Changing the preview leaves earlier attachments and the original readings untouched. Check the lines for sensitive information and review the question before sending.

To compare several passages in one request, move to another match or search a different result. **Add match** appends the displayed preview to the current scratchpad attachment, keeping your edits and question. Partial and truncated captures carry a warning. If the combined attachment exceeds the selected input limit, shorten it or raise the limit. Adding a match clears any previous request approval.

While this attachment is open, search skips lines already included from the same result. Masking or deleting a line in the draft keeps it out of subsequent overlapping excerpts, even when switching search modes. This applies to the whole line, including shortened lines. The scratchpad tracks line numbers locally, so the same text elsewhere can still appear. Check each new preview before sending.

After **Include interval summaries only**, you can add the counter rows that explain a reading. Open the result, search for a counter, choose **Line only** and use **Add match**. Even with context enabled, the preview skips the summary you already included. Check the raw counters for details you may have masked in the summary.

If you edit the source result after attaching an excerpt, its original line numbers may no longer apply. Full results, comparisons and copies with the middle omitted also have no reliable line mapping. To start over with one of those results, remove the attachment first. This clears the draft copy and its line history while keeping your scratchpad readings.

#### Set the analysis limit and check costs

**Input limit for this analysis** offers 16, 64, 256, 512 or 1,024 KiB. The default is 256 KiB per original input, question or attachment. Total context is four times the selected limit, or 1 MiB by default. Changing the limit requires a new review. If a draft exceeds the limit, you can edit it or raise the limit without discarding your work. Source-specific capture and import limits still apply.

If a larger limit would fit the current draft, the warning offers the smallest one that covers both individual inputs and the full conversation. Choose **Use 512 KiB**, for example, to raise this analysis’s allowance. Check the refreshed preview before reviewing the request. A larger allowance can bring more source text into the preview. Nothing is sent automatically. If no choice can fit the draft, shorten the evidence or choose fewer replies.

Opening a saved analysis selects the smallest limit of 256 KiB or more that fits its completed inputs and conversation. For example, a saved 300 KiB question reopens at 512 KiB. The original text stays intact. If the history still exceeds the maximum, choose fewer replies before continuing. Each new request needs your review.

**Reply limit** starts at 4,096 tokens per response. For a long report or a model that spends much of the allowance on reasoning, choose 8,192 or 16,384 tokens. This setting applies to the current analysis, including follow-ups and second opinions. Recent analyses restore the setting in this window. New analyses start at 4,096.

Changing the reply limit keeps your draft and clears the previous approval. Check the limit shown beside the model before sending. A higher maximum can increase cost. Some models allow fewer tokens or count the input and reply together. If a request used its allowance without returning any text, adjust the draft or limit and review it again. Each retry needs a separate Send and may incur another charge.

Load the OpenRouter catalog to see the cost of using the full reply limit at the selected model’s output rate. This also works for a second opinion. The review separates output from input and request fees, and warns if output alone could consume the remaining monthly budget. Refreshing the catalog updates the comparison. Only returned charges count toward OpenRouter spending. [Details and limits](docs/analysis-pricing.md#before-sending).

The limits count UTF-8 bytes after line ending conversion. The final review shows the total message text, split into conversation context and model instructions. Only the context counts toward the conversation limit. The breakdown counts the original input, questions and attachments (including their source labels), and the previous replies included in this request. JSON formatting and escaping are excluded. Models count tokens differently and may reject a request that fits here. Follow-ups resend selected history and can increase the charge. **Choose replies…** lets you reduce the history before sending.

After a follow-up, **Current conversation** shows how many tokens went into requests and how many came back in replies. Input includes context sent again on later turns. Cached tokens count toward input and reasoning tokens count toward output. The split appears only when every reply in the current conversation reports consistent input and output counts. A total-only reply keeps the overall count without guessing the split.

**Usage on this device** applies that same check separately to each period, provider and day. If an older reply lacks the breakdown, choose a more recent period or check the individual provider rows. The offline `analysis-usage` command includes `split_replies` in each set of totals. Treat `prompt_tokens` and `completion_tokens` as a complete breakdown only when `split_replies` equals the nonzero `replies` count.

Open **Model settings → Usage on this device** for totals across providers and a breakdown by provider for this Windows user. OpenRouter reports charges. Direct OpenAI requests show estimates when model and usage information match the [local pricing rules](docs/analysis-pricing.md). Missing prices are listed as unpriced. Other compatible servers and Open WebUI can report tokens without a price. **Reset usage…** clears local totals after confirmation and leaves saved replies intact. Interrupted requests can still incur charges. Check your provider’s billing records for actual spend.

With at least two priced replies, each provider shows the average cost per priced reply. Compare it with the previous period to see whether more replies or higher cost per reply drove a change in spending. An explicit free response counts toward the average. Unknown prices are excluded. The comparison marks partial coverage and leaves the change blank with a dash if either period lacks complete prices for that provider.

Choose **Set monthly reminder** to see the remaining USD budget when reviewing a request, follow-up or second opinion. Enter an amount such as `25.00` and choose **Save reminder**. The comparison uses the local calendar month across all providers, even when you explore a different period. It adds reported charges and estimated costs and calls out unpriced replies. You can still send when you reach the target. The reminder is off by default. Choose **Edit monthly reminder → Turn off reminder** to disable it.

Choose a **Usage period** to check **Today**, **Last 7 days**, **Last 30 days**, **This month** or **Last month**. The last 7 and 30 days include today. This month runs through today, and Last month covers the entire previous calendar month. Each reply keeps the local date on the Windows machine when it finished. **Refresh usage** keeps the selected period. Switch to **Since reset** to see every recorded reply, including entries from older builds without dates. This is the only view with a reset button, which clears all periods and keeps your reminder.

Choose **Usage period → Custom dates** to enter a start and end date in `YYYY-MM-DD` format. The fields start with the last seven local dates. The panel updates as you edit and keeps both dates when refreshed. Invalid or expired dates show a message and hide the range totals. The monthly reminder still covers this month.

For a period covering multiple dates with at least one recorded reply, expand **Daily usage**. Each column is one local day, oldest first. OpenRouter charges and OpenAI estimates share a dollar scale. Tokens and replies each use their own scale. A thin line means a reported zero, and a blank means there was no reading for that metric. Point to a day or choose its **Usage date** for exact amounts and counts, including any unpriced replies. The date picker starts on the latest day with activity.

Expand **Compare with previous 7 days** under **Last 7 days** to see two weeks side by side. Other dated periods use the same number of days immediately before the selected range. The table shows the local dates and subtracts the previous value from the selected value. OpenRouter charges and OpenAI estimates stay separate. A dash means a value is unavailable. Partial totals show what was recorded, with no change calculated for incomplete figures. Resetting usage can remove earlier readings.

**Input tokens** and **Output tokens** show whether larger requests or longer answers drove a change. Each period needs consistent counts for all its replies to show a breakdown. If only one period qualifies, you can see its counts with dashes in the other period and change columns.

Use `w11term-cli analysis-usage` to read the same totals with the GUI open or closed. This offline command reads the current Windows user's usage ledger and, for `--budget` without an amount, the local reminder setting. It never contacts a provider, loads conversation content or resets counters.

```powershell
$usage = (& $ctl analysis-usage | ConvertFrom-Json).result
$usage.totals
$usage.providers | Format-Table provider, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies
$usage.providers | Format-Table provider, priced_replies, average_charged_usd, estimated_replies, average_estimated_usd

$month = (& $ctl analysis-usage --period this-month | ConvertFrom-Json).result
$month | Select-Object period, from, through, undated_replies
$month.providers | Format-Table provider, replies, charged_usd, estimated_usd

$check = (& $ctl analysis-usage --budget 25.00 | ConvertFrom-Json).result
$check.budget | Format-List target_usd, counted_usd, remaining_usd, days_remaining, remaining_per_day_usd, over_usd, reached, unpriced_replies

$week = (& $ctl analysis-usage --period last-7-days --daily | ConvertFrom-Json).result
$week.daily | Format-Table date, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies

# Compare two adjacent weeks from a single local snapshot.
$usage = (& $ctl analysis-usage --period last-7-days --compare | ConvertFrom-Json).result
$usage.previous.totals, $usage.totals | Format-Table replies, charged_usd, estimated_usd, unpriced_replies

$direct = (& $ctl analysis-usage --provider openai --period last-7-days --daily --compare | ConvertFrom-Json).result
$direct.daily | Format-Table date, replies, prompt_tokens, completion_tokens, estimated_usd
```

Add `--compare` to a dated `--period` to receive a `previous` object with inclusive local dates `from` and `through`, `totals` and `providers`. The two ranges cover the same number of calendar days. For example, on March 10, `this-month` compares March 1–10 with the ten days ending on the last day of February. Add `--daily` to include daily rows in both ranges. The comparison requires both ranges to fit within the last 90 local dates, so `last-month` can be unavailable near the end of a long month. Neither `since-reset` nor `--budget` supports `--compare`.

The optional `--period` accepts `since-reset`, `today`, `last-7-days`, `last-30-days`, `this-month` or `last-month`. When specified, the response also includes `period`, inclusive local dates `from` and `through` (`YYYY-MM-DD`, both null for `since-reset`), and the number of legacy `undated_replies` in scope. The default command keeps its original JSON fields.

Use `--provider openrouter`, `--provider openai`, `--provider compatible` or `--provider webui` to match the provider filter in Model settings. The result identifies the selected `provider`. All totals, days, previous periods and undated counts cover just that provider. Each `providers` array contains one entry even on quiet days. With no date selection the filter applies to **Since reset**. Monthly reminders cover all providers, so use `--period this-month` for a single provider instead of combining the filter with `--budget`.

With `--compare`, `spend_changes` lists each provider with at least one reply and complete prices in both periods. The array is empty when none qualify. Each entry identifies the `provider`, its `basis` (`charged` or `estimated`), `previous_replies` and `selected_replies`. To separate the two effects, w11term multiplies the previous total by the selected count, divides by the previous count, then rounds once to the nearest nanodollar, with ties rounded up. The difference from the previous total is `reply_count_effect_usd`. The difference from that intermediate amount to the selected total is `average_cost_effect_usd`. These signed decimal strings add up to `change_usd`, including when the two effects cancel each other out.

Use `--budget 25.00` in place of `--period` for a one-time comparison against $25 this local calendar month. It accepts USD 0.01 through 999999.99 and leaves preferences unchanged. Omit the amount to read the saved reminder. The report includes `budget` (null when disabled). `counted_usd` adds reported charges and OpenAI estimates. `reached` includes equality. Both `remaining_usd` and `over_usd` have a floor of zero. Check `unpriced_replies` for missing amounts. This comparison excludes undated replies, and any reset clears earlier spend from it.

`days_remaining` counts the local dates from `through` up to and including the last day of that month. `remaining_per_day_usd` splits the remaining amount evenly over those dates and rounds down to nine decimal places. It is zero at or above the target and null for a positive share below $0.000000001. The daily figure is advisory.

Add `--daily` to any dated period or budget check to include a `daily` array. Each row has a `date` in `YYYY-MM-DD` format, the same fields as `totals` for the providers in scope, and its own `providers` array in the same order as the period report. Rows include empty days in calendar order. Daily rows require a dated range or budget because `since-reset` can include replies outside the retained daily history.

For specific local calendar dates, use `--from` and `--through` together in place of `--period`. Both endpoints count. The result uses `period: custom` and includes the same provider totals, optional daily rows and optional comparison as a named period. The dates and any comparison must fit in the last 90 local dates, including today. Dates use the Windows time zone at completion, so a provider statement using another time zone can group charges differently.

```powershell
# Check the two most recent complete local days against the two days before them.
$today = (Get-Date).Date
$start = $today.AddDays(-2).ToString("yyyy-MM-dd")
$end = $today.AddDays(-1).ToString("yyyy-MM-dd")
$usage = (& $ctl analysis-usage --from $start --through $end --daily --compare | ConvertFrom-Json).result
$usage.daily | Format-Table date, replies, charged_usd, estimated_usd, unpriced_replies
```

To check which provider accounted for a spike, choose the linked date beside **Daily peak**. Each chart opens its own highest recorded day, choosing the most recent date in a tie. The marker follows the selected date across all charts. You can also choose any **Usage date**. The table shows replies, tokens and costs by active provider. Point to a provider row for its average across two or more priced replies. Missing token counts and unpriced replies are marked separately. The CLI includes all four rows even on quiet days.

```powershell
$week = (& $ctl analysis-usage --period last-7-days --daily | ConvertFrom-Json).result
$week.daily[-1].providers | Format-Table provider, replies, total_tokens, charged_usd, estimated_usd, unpriced_replies
```

Version 1 includes `totals` and a `providers` row for each of `OpenRouter`, `OpenAI`, `Compatible` and `WebUI`. The decimal strings `charged_usd` and `estimated_usd` are separate. A missing price is `null`, while a reported free reply counts as priced at zero. For integer arithmetic use `cost_usd_nanos` and `estimated_usd_nanos` in billionths of a US dollar. Check `unpriced_replies` and `unmetered_replies` for missing prices and token counts. A missing ledger returns zero counters. An unreadable ledger returns a JSON error on stderr and exit code 1.

Each summary also includes `average_charged_usd` for OpenRouter and `average_estimated_usd` for OpenAI. Divide the respective total by `priced_replies` or `estimated_replies` to reproduce the mean. Amounts round once to nine decimal places, with ties rounded up. A mean is `null` when there are no applicable replies or when a positive mean would round to zero.

To compare costs at the same volume, use `charged_per_million_tokens_usd` for OpenRouter or `estimated_per_million_tokens_usd` for OpenAI. Each divides the period's cost by total tokens and scales to one million. These figures include free replies and reflect the mix of input, output, caching and fees. A summary with mixed price sources, missing prices or token counts, zero total tokens or a positive rate too small to represent returns `null`. Use `--provider` or the individual provider rows for a breakdown.

`average_tokens`, `average_input_tokens` and `average_output_tokens` are decimal strings in tokens per reply. Each uses the aggregate count divided by all replies in that summary, rounded to two places with ties up. The value is `null` for an empty summary, incomplete counts or a positive mean that would round to zero. Input and output require a consistent breakdown for every reply. Older records may still support `average_tokens`. The comparison in Model settings subtracts the displayed averages when both periods have data.

```powershell
$usage = (w11term-cli analysis-usage --period last-7-days --provider openrouter --compare | ConvertFrom-Json).result
$usage.previous, $usage | ForEach-Object {
    [pscustomobject]@{
        From = $_.from
        Through = $_.through
        Replies = $_.totals.replies
        InputPerReply = $_.totals.average_input_tokens
        OutputPerReply = $_.totals.average_output_tokens
    }
} | Format-Table
```

#### Ask a follow-up

Use **Ask a follow-up** and **Review follow-up** to continue. The live context count includes the original input, up to 12 prior replies with their questions and attachments, and your current draft, including attachment labels. The editor explains what to shorten when you reach a limit. **Edit evidence and start over** creates a new draft from the same evidence.

With an attachment and an empty **Ask a follow-up** field, the editor suggests a question based on the type of evidence. **Review command result** asks what the output confirms or rules out and what read-only check might help next. **Review comparison** asks where two analyses disagree and what evidence could settle the question. Pane updates, selections, log entries, triage samples and saved evidence have their own questions.

Choose the review button to put the suggested text into the editor and inspect the request. Or type your own question. Edits require a new review. The suggestion comes from w11term, counts toward the context limit and makes no network request. Only **Send reviewed request** submits the conversation.

After two or more answers, **Choose replies…** lets you continue with just the exchanges you need. Uncheck a reply to leave out its question and any attached output. Check the projected size, then choose **Keep selected replies**. The checked exchanges stay in order with the original input, your unsent question and any staged capture. A later answer may still quote a detail from an omitted exchange. Review the complete request before sending. The full conversation stays in **Recent analyses** until evicted or closed. Opening the picker clears any prior approval. Cancelling leaves the draft and conversation intact.

If the full history exceeds either limit, the picker suggests the longest consecutive run of recent replies that fits with the original input and the current draft. If the newest reply alone cannot fit, or a draft field needs shortening, the picker leaves every reply checked. You can change any selection, cancel, or keep the checked exchanges and review a new request. The model instructions explain that you may have left out earlier exchanges.

When the provider reports that it reached the reply length limit, **Review continuation** prepares a follow-up asking for the rest of the answer and a complete copy of any interrupted code block or table. Edit the question and review it again if needed. It requires **Send reviewed request**. Typing your own question restores the regular follow-up controls. Attaching evidence offers a question about that evidence instead. A reply marked incomplete has no **Review command** action, including when you revisit it later.

Choose **Get a second opinion** beside the latest response to ask another model the same question. Enter a one-time model ID or choose one from the searchable catalog, then choose **Review second opinion**. A previously loaded catalog is available immediately. Use **Refresh model catalog** to fetch it. Filtering is local to the comparison and choosing a different model clears approval. The request includes the original input and the earlier exchanges still on this path, including the last question and its reviewed attachment. It excludes the answer you are checking, your unsent follow-up and staged evidence. The current privacy settings still apply. This is a separate, potentially billable request. Only **Send reviewed request** submits it.

On **Compare answers**, **Both requests** adds the two replies and their inputs, including any context sent twice. Earlier requests are excluded. Two OpenRouter charges or two direct OpenAI estimates also show how much more or less the second request cost. Charges and estimates stay separate. Missing prices appear as unpriced.

Choosing an answer keeps its usage on the active path. Both requests still count toward **Usage on this device**. Reopening a reply leaves the totals unchanged.

If the review finds IP addresses, choose **Make masked copy** to keep the selected model and mask the conversation. The first answer uses the same aliases for comparison and stays local during the request. Your original conversation and unsent draft remain together in **Recent analyses**. Choose **Review second opinion** again to check the new text before sending.

Compare both Markdown answers side by side. **Keep original answer** and **Use second answer** choose which one to continue with. The other answer goes into **Recent analyses** with its conversation. The draft, pane link and usual follow-up model stay in place. Neither side can insert a command while you compare.

To prepare a draft automatically, check **Prepare a follow-up with this result** when reviewing a command. This is off for every new insertion and appears only when there is room for an attachment. You still press Enter in SSH. Once the shell reports a matching result, return to the analysis to inspect the output and exit status. If you are already there, the draft updates in place. w11term leaves focus where it is. The recorded command line stays separate until you choose **Include command line**.

Preparation is for one insertion in the current conversation. It keeps your question and requires a separate review and send. A missing match never substitutes the latest output. Starting another analysis, reviewing another command or follow-up, changing the SSH link, or attaching other evidence cancels preparation. **Remove attached output** leaves the result out until you choose it again.

After **Insert without Enter**, the analysis waits for the shell to report a command start, then for its completion. You can go back to the analysis while it runs. The result becomes available there when the shell reports the same line and w11term has captured it. **Attach reviewed result** shows the exit status when available. Hover for the command number and timing. You can remove the staged result and choose again. After the provider answers a follow-up with the reviewed result, the regular attachment control returns.

If the line changed, was cancelled or has no usable capture, check command history. The download icon always means **Attach latest command output** and can pick a different command. The × beside a waiting or unavailable result stops tracking it in this conversation. This leaves the remote command, command history and your draft alone.

From the terminal itself, choose **Attach reviewed command result to OpenRouter follow-up** in the original SSH pane’s command palette or OpenRouter menu. It finds the result at the reviewed prompt, even if you ran the same command again. The shell must report the same line and a completed, unambiguous block. A cancellation, changed command, lost capture or reconnect can make the action unavailable. In that case, choose the output yourself from command history. A shell report is a navigation hint. Verify the result before sharing.

Each conversation tracks its most recent insertion in the open tab. The link stays out of saved copies. Attaching keeps the current question and leaves the command line out until you choose **Include command line**. Nothing gets sent to the model until you review and approve.

After running a check, choose **More → OpenRouter → Attach last command output to OpenRouter follow-up** or find it in the command palette. This returns you to the existing conversation and keeps your unsent question. The shortcut requires the same pane and connection, a completed reply and room for an attachment. If the command or conversation changes while you choose it, try again. You can also switch to the analysis tab and choose **Attach latest command output**.

For an earlier result, return to the source pane and scroll to its output. **Attach command in view to OpenRouter follow-up** appears in the palette when the first visible completed command differs from the latest and the conversation can accept a result. It includes the captured block and exit status, even when some lines are offscreen. The command line remains optional. Attaching the block clears any prior approval and keeps your question. Review the new request before sending.

For an earlier result, use **Choose output from command history** beside **Attach latest command output**. Search or select a capture and choose the paperclip, **Attach output to OpenRouter follow-up…**. Reopening history keeps your search and selection. For long output the excerpt includes the search match when available and the end of the capture. **Explain output with OpenRouter…** starts a new analysis.

To narrow a noisy command to matching rows, search for `out:timeout` or another literal phrase, open the arrow beside **Copy matching output line** and choose **Show matching output lines**. In this view, **Explain this page of matches with OpenRouter…** and **Attach this page of matches to OpenRouter follow-up…** use the displayed page of up to 32 numbered excerpts. Check the draft for sensitive matches. It includes the exit status, page range and original line numbers. Long entries may be shortened and whitespace is condensed. Other pages, unmatched lines and the search settings stay local. The command line is optional. Use **Back to output** to review the usual command excerpt.

When explaining a command or a page of matches, w11term asks the model to cite original rows as `[output:N]`. A completed command attached to any follow-up gets a separate result number. For example, `[result:2:7]` points to original line 7 of the second attached result, even when you shared only a page of matches. **Cited evidence** lists up to eight distinct command references from the latest answer. A link requires the original line number in both the generated excerpt and the text you approved. Click it to see the highlighted original with up to two surrounding lines on either side. This local view can reveal redacted text and unmatched rows. Long lines can be shortened. **Hide original output** closes it. Inspection sends nothing, leaves the draft alone and keeps command history at its current position. Links expire when the capture leaves history, the terminal reconnects or the pane closes. Saved analyses contain no live links.

Keep the **Result** label and the line numbers in your edited preview for local links. Removing an attachment before sending does not consume its number. Choosing a subset of replies keeps the labels of retained results and drops links for omitted results. **Recent analyses** can restore the original conversation and its links while the source is still available.

When comparing command outputs, look for `[reference:N]` and `[selected:N]` under **Cited evidence**. Each link belongs to one side, even if both runs changed line N or the captures came from different panes. Only the changed rows included in your review can become links. Each side expires independently when its original command is no longer available. Opening the local context does not transmit the surrounding lines.

When the analysis is linked to a terminal, use the pane number and profile beside **OpenRouter assistance** to return to that pane. The draft stays in its tab. The heading is local and does not add the profile or pane number to a request. If the pane closes, reconnects or is busy, the link becomes unavailable. Saved copies have no live link.

For live displays and shells without command history, use the camera icon, **Attach visible text from the original pane**. It freezes the rows shown in the original pane when you click, including a scrolled view. It excludes concealed cells. Visible commands, arguments and prompts can still contain secrets. Edit or redact the snapshot, add a question and review the full request. The snapshot stays separate from the original evidence and is labeled as visible rows in future turns and saved copies. A closed or reconnected pane cannot supply a new capture to the old conversation.

For a smaller excerpt, select text in that same terminal, then choose **More → OpenRouter → Attach selected text to OpenRouter follow-up** or find it in the command palette. This returns to the conversation with your question intact and only the selected text staged. Concealed cells become spaces. If the selected rows have changed, select the text again. Adding or removing an attachment clears any previous approval.

Each attachment opens as a separate editable draft with its exit status. Verify the result, especially if you ran several commands. The command line stays local unless you choose **Include command line**. Edit or redact the new capture separately. IP aliases are local to each capture. **Remove attached output** drops that draft and cancels its approval. The model has no shell access. A normal follow-up reads no new terminal text.

**Recent analyses** keeps up to eight conversations and edited drafts in this tab. When you open another analysis, start over or import a chat, look for **Draft** to return to an unsent question, edited input or staged attachment. An untouched first capture drops out when you switch. The list omits the text of unsent questions and captures. An optional command stays separate until you include it. Unfinished redactions still block review when you return. Switching clears redaction undo and requires a fresh review before sending.

The list shows the local time you switched away, the model reported on the last reply when available and the reply count. **Reopens with** names the provider for the next question. It can differ from the model that supplied the previous answer. With the search field empty, the preview icon opens at the last answer. Use the arrows to read earlier questions and formatted replies without reopening the conversation. Each reply shows its position and model when available. **Incomplete** flags a reply that reached the model limit. Previewing stays local.

To find a previous diagnosis, type a phrase such as `WQ_UNBOUND` in **Search recent analyses**. Matching ignores case and treats punctuation literally. Each result shows one line from the newest matching exchange. The preview icon opens at that reply, or at the first reply for a match in the original input. Returning to the list keeps the filter. Clear the field to see unsent drafts or clear the whole list.

Search runs on this PC over the original input, questions, attachments and replies in completed exchanges. It skips unsent text and makes no requests to a provider or to Open WebUI.

Each row in **Recent analyses** and **Saved analyses** shows the charges and estimates recorded for its completed replies. **Unpriced** means the cost is unknown. A reported zero appears as **Charged $0.00**. Branches can share earlier replies, so adding the rows can count a charge twice. Use **Usage on this device** for spending across conversations.

To ask about a disagreement, preview the other answer in **Recent analyses**. Choose the paperclip beside **Open conversation** to attach the displayed reply to your first question about a visible pane, selection or completed command, or to a follow-up. Finish or remove any pending attachment first. The editable excerpt contains up to the first 1 MiB of the displayed reply. The other conversation’s questions, attachments, model label and unsent edits stay behind. A reply can repeat private details, so check the quote before you send it. The provider sees it as untrusted commentary from a different analysis. Removing the source from the list leaves the staged text in place. Use **Remove recent reply** to discard the quote.

When you find a phrase in a long reply, open the matching preview and choose **Quote matching lines**. This keeps the match and up to two nearby lines on either side. The excerpt labels the original line numbers and marks omitted text. The option appears only when it shortens a reply. Matches in questions, original inputs and attachments help you find the exchange and stay out of this quote.

**Open conversation** restores the entire thread and its draft regardless of which reply you previewed. Use **Back to recent analyses** and **Back to analysis** to keep working on your active draft.

Reopening a recent item also restores the provider and primary model selected when you left it. It keeps **Require Zero Data Retention routing** on if either the restored OpenRouter conversation or the current settings require it. An Open WebUI conversation stays tied to its original saved connection. If you changed or removed that connection, explicitly choose a destination in **Model settings** and review again. No request runs when you resume. Quoting a reply leaves your current destination alone.

Use the trash icon to remove one item or **Clear recent analyses** to remove the whole list. Both ask for confirmation and leave the active conversation and saved copies alone. Closing the tab discards the current conversation and the list. Save any completed exchanges you want to keep before you close it.

To explore a different explanation, expand **Earlier replies** and choose **Branch from here** under an answer. The branch keeps the original input and every exchange through that answer, including attachments on those exchanges. It keeps your unsent question and requires a fresh review. Finish or remove any pending attachment first. The complete conversation moves to **Recent analyses**. Use **Save analysis…** on either path to keep a copy after closing the tab.

**Save analysis…** creates a named copy that survives closing the tab and restarting w11term. The copy contains the reviewed input, questions, approved attachments and replies, including any command lines you chose to send. It excludes unsent drafts, redaction undo data, connection identifiers, API credentials and send approvals. Treat visible text as sensitive even after masking. Saving is optional and never automatic.

Open **More → OpenRouter → Saved OpenRouter analyses**, or choose **Saved analyses** in the tab. Filter by title, question or model using command palette syntax. Opening a copy leaves your edited draft in **Recent analyses**. You can read it offline. Continuing uses your current model and privacy settings and requires a fresh review. Saved copies have no live terminal attached.

To keep new replies in the same copy, choose **Save analysis…** again. Check the title and number of new replies, then choose **Update saved copy**. The updated conversation moves to the top of the local list. Unsent edits stay in the tab. This works even at the 32-copy limit, subject to the 8 MiB library limit. Nothing is posted to Open WebUI.

**Save as…** keeps the original and lets you name another copy or review a new Open WebUI chat. If the original messages changed, another window updated the copy or someone deleted it, w11term leaves the stored data alone. Save under a new name or reopen the latest version.

Turn on **Search transcript text** to look for a literal phrase in the saved input, questions, attachments and replies. Matching ignores case. Each result shows a short excerpt from the latest matching exchange, or from the original input. Searches run locally while the library is open. Turn it off to return to the usual title, question and model search.

Choose the **Preview** icon beside a saved analysis to read one exchange at a time. Transcript searches open at the match. Otherwise the preview starts at the latest reply. Use the arrows to move through the conversation. The first exchange includes the original input. **Back to results** keeps your filter and **Back to analysis** returns to your unsent draft. **Open conversation** loads the entire saved conversation, regardless of which reply you previewed.

Select the pencil beside the title to **Rename saved analysis**. Enter a unique single-line name up to 96 characters. **Rename** keeps the current reply in view, preserves the original save time and refreshes your search. **Cancel** restores the same preview. The new title applies only to this PC. A conversation open in this tab can still add follow-ups to the renamed copy. If another window changed it first, reopen the library for the latest version.

### Reuse a question

Choose the history icon beside **Question or context** or **Ask a follow-up**. **Reuse a question** lists pinned questions first and searches submitted questions in the current conversation, **Recent analyses** in this tab and **Saved analyses** on this PC. It skips unpinned drafts, original inputs, attachments and replies. It never fetches Open WebUI history.

Filter by question, pin name or saved title using command palette syntax. For example, `^why !disk` finds questions starting with why and excludes disk. For questions over 256 KiB, use literal terms from anywhere in the text. The list shows each question once. Choose a result to review its full text and source. **Back to questions** keeps the filter and page.

**Use question** fills an empty question field. **Append to question** adds a blank line and the chosen question after existing text. A submitted question stays available up to 1 MiB, even if you have since lowered the limit. If the combined text is too long, the preview shows the smallest limit that will fit. You can change **Input limit for this analysis** there. Above 1 MiB, shorten your draft first. Neither action switches providers, attaches old evidence or sends anything. Check paths and names for the current system before you review and send.

### Pin a reusable question

Open **Reuse a question** and choose the star beside the search field. Start from a blank question or your current draft. To reuse wording from a conversation, preview a result first and choose its star. Give the question a short name, edit out host details and credentials, then choose **Save pinned question**. Your current draft stays unchanged. Nothing is sent.

Keep up to 32 pins with distinct single-line names (up to 96 characters) and distinct questions (up to 256 KiB each), within 1 MiB of serialized data. Only the name, question and a local ID go into `%LOCALAPPDATA%\w11term\analysis-questions.dpapi`, protected with Windows DPAPI for the current user. Pins survive restarts independently of saved analyses. Preview a pin and choose its filled star to edit it or confirm **Remove pin…**. Removing a pin leaves matching questions in past conversations searchable.

### Find a passage in the open analysis

Use the magnifying glass beside the reply heading or press **Ctrl+Shift+F**. **Find in analysis** searches the original input, submitted questions, attachments and replies on this PC. Type a literal phrase such as `[UFW BLOCK]`. Case does not matter. The reader opens at the newest occurrence. The arrows wrap through every occurrence, including repeated text in one answer.

Use **F3** for the next match and **Shift+F3** for the previous match. These shortcuts and **Ctrl+Shift+F** follow your **Find next**, **Find previous** and **Find in scrollback** bindings. Press Find again to focus the existing search. While typing in the search box, **Enter** advances, **Shift+Enter** goes back and **Esc** closes the reader.

Check the source and line number above the highlighted match. Scroll the complete matching text below it. Line numbers refer to the text in the conversation, including Markdown formatting. The reader has no command actions. Close it to return to your unsent question and staged attachment. Review again before sending.

The search excludes unsent edits and settings. It does not read the live pane, fetch other conversations or send a request.

Choose **New analysis from match** to ask about just that passage. A separate draft quotes the matching line with up to two neighboring lines on each side. It identifies the source and line number and marks omitted text. Long lines are shortened around the match. The original conversation, unsent question and staged attachment stay in **Recent analyses**. The new draft starts without a terminal link or command permission.

Check the excerpt for sensitive details, redact it as needed and add a question. **Review OpenRouter request** lets you check exactly what will go to the model. Only **Send reviewed request** submits it. The model receives the excerpt as quoted material and your question separately.

### Compare a previous analysis with a live SSH pane

Open a protected copy, or start an analysis from Open WebUI messages and get a reply. In a conversation without a terminal source, choose **Link SSH pane…**. Filter connected SSH shells in this window by profile, user@host or pane number. Check the account, host and port, then choose **Link for follow-ups**. Cancelling keeps your question. Opening the picker clears a pending request approval.

The default **Output only** link sends nothing to the model or the shell. Use the linked pane name to return to the terminal. Attach the latest command, choose one from history, or capture visible or selected text. Check the preview, redact it and approve the follow-up. Command arguments stay out until you include them.

To try a suggested check, select **Allow reviewed command insertion** when confirming a writable SSH pane. The heading changes to **Command review**. You can now choose **Review command** on a supported shell line in an earlier or new reply. An older suggestion may be for a different machine. Verify the destination and edit the line before choosing **Insert without Enter**. You decide whether to press Enter at the prompt. **Attach reviewed result** brings that run back for review before sharing it.

Choosing another pane, unlinking, switching analyses or branching clears the permission. To enable it again, unlink and confirm the pane again with the box checked.

Finish or remove a pending attachment before choosing **Unlink SSH pane**. Unlinking releases the live controls and local citation links. Text already included in the conversation remains there. Links stay in the tab’s **Recent analyses** and apply to the chosen SSH connection only. After a reconnect, unlink and choose again. Saving a copy or creating a chat never saves the link.

### Quote earlier analysis in a follow-up

To compare with earlier work, open **Saved analyses** from a terminal draft or a conversation with a completed reply. Finish or remove any pending attachment first. Preview the saved analysis. Use the paperclip beside the reply counter, original input on the first exchange, or attached evidence to quote only that item. Your current question, completed exchanges and live pane link stay in place. The preview uses the first 1 MiB if the item is longer. Check the editable text for secrets and quoted details, or use **Remove saved excerpt**. For the first question, use **Edit terminal text** and **Edit excerpt** to check each source. Review the request before sending. The model sees the kind of saved material you chose. The saved title, unselected fields and file metadata stay local.

For a long saved input, attachment or answer, enable **Search transcript text** and open the result with **Preview**. Choose **Quote matching lines** beside the matching passage. This attaches the match and up to two surrounding lines on each side. Each side is limited to 1,536 bytes. The editable excerpt identifies its original lines and marks earlier or later omissions. The option appears only when it would shorten the item. A match in a question is for navigation only. Review and redact the excerpt before sending.

w11term encrypts the names and transcripts together using Windows user protection (DPAPI). The file defaults to `%LOCALAPPDATA%\w11term\openrouter-analyses.dpapi`. Keep up to 32 copies within 8 MiB of serialized data. The trash button asks before deleting a saved copy. Deletion leaves open conversations and recent analyses in memory.

### Use OpenAI directly

When the destination is the official OpenAI API, entering a known model ID shows its standard text rates from the [local pricing table](docs/analysis-pricing.md#check-a-model-before-sending). After **Refresh OpenAI models**, sort the list by **Lowest input rate** or **Lowest output rate**. Unknown rates sort last. Model selection and sending remain separate actions.

Choose **Model settings → Use OpenAI**. Leave the API base at `https://api.openai.com/v1` for OpenAI or enter a trusted compatible server's API base, including its version path. A full URL ending in `/chat/completions` also works. HTTPS is required except for `http://127.0.0.1`. Enter the API key for that endpoint and choose **Save and use OpenAI**. You can enter a model ID here or choose **Refresh OpenAI models** after saving. Choose a text model that supports [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create). The [models endpoint](https://developers.openai.com/api/reference/resources/models/methods/list) can also list models that serve other purposes.

**Use OpenRouter** switches back for this analysis. **Use OpenAI** reloads your last direct connection. Each switch preserves the draft and clears its approval. Check the exact URL, model and messages before sending. Follow-ups can include replies from a different provider. Use **Choose replies…** to limit the history. The direct request uses `store: false` and a 4,096-token completion limit. The destination's retention rules apply. OpenRouter routing preferences stay with OpenRouter.

**Edit OpenAI connection** lets you change the endpoint or replace the key. An unchanged URL can keep its saved key. Changing the URL clears the key field and requires a new entry. Windows protects this connection in its own `openai.dpapi` file. **Forget OpenAI connection** removes only that connection. If you changed the connection in another window, choose **Reload OpenAI connection** in Model settings, then review your draft again.

### Read Open Terminal output

Under **Model settings → Open Terminal output**, enter the base URL of the [Open Terminal service](https://docs.openwebui.com/features/open-terminal/). Include any path prefix. Use HTTPS or local HTTP on `127.0.0.1`. The optional key belongs to this service alone and stays in memory while the panel is open. Enter the session ID if the commands are scoped to a session. Leave it empty for the default session. Changing the URL clears the key and session ID.

Check the label beside **List commands** before you connect. It shows whether the request will include an API key, a session ID, both or neither. The label reflects the fields you entered. The service checks them when you request the list.

Only runs in that session with an empty user ID are visible here. Open Terminal [filters runs by both user and session](https://github.com/open-webui/open-terminal/blob/main/open_terminal/main.py#L1618-L1631). w11term connects directly without an Open WebUI user ID, so a command run on behalf of a named WebUI user can be absent even when the session ID matches.

Choose **List commands**. The filter searches the complete command line, status and exit code locally. Try `journalctl running` or `build exit 1`. It accepts the command palette’s fuzzy matches and exclusions. Use the arrows to page through 12 results at a time. Filtering and paging make no requests. Choose a command to read its output. **Back** returns to the filtered list. **Refresh** updates the list and keeps the filter.

These are [read-only requests](https://github.com/open-webui/open-terminal/blob/main/open_terminal/main.py) to `GET /execute` and `GET /execute/{id}/status?wait=0&tail=100`. Closing the panel discards the connection. The model cannot start commands, send input or open an SSH connection through this panel.

For a running command, choose **Follow until finished** to refresh its output every three seconds while the tab is active. This is off by default. w11term skips checks while a read is pending and stops when the command finishes, an error occurs or a change conflicts with your edits. Choose **Stop following** to edit or attach the latest snapshot at any time. **Back** and **Close** also stop polling. The command keeps running on the server. Following never attaches output or sends it to a model.

While viewing a run, **Refresh command output** reads another snapshot of that same command. If only its exit status changes, your edits stay in place. If the output changed after you edited it, choose **Keep edits** to retain the earlier snapshot and its status, or **Use latest output** to discard those edits. The latter can reveal text you removed. Check the refreshed output before attaching it. A failed refresh leaves the existing preview intact.

The preview keeps the most recent output, identifies partial results and shows the status and exit code when available. Edit out sensitive text. The command is optional and initially excluded. **Use as evidence** attaches the edited text to an eligible first question or follow-up. Otherwise it starts a new draft and keeps your previous edits in **Recent analyses**. Review the evidence and model destination before sending. Connection details, log paths and process IDs are never added as metadata. They can still appear in the command or output itself.

**Input limit for this analysis** counts the output, source label and optional command together. When your draft exceeds the limit, edit it, raise the limit or choose **Fit to limit**. **End only** keeps the latest output by default. Choose **Start only** to keep setup messages, or **Start and end** to show the setup and final result together with a gap marked in the middle. You can switch between these previews before choosing **Use as evidence**.

Each preview uses your edited text. It cannot recover earlier output that the service omitted. The command is never shortened to make room. **Show full output** restores the complete edited draft. Changing the limit returns to the full draft and resets the excerpt choice to **End only**.

For an error in the middle of a long run, choose **Find in Open Terminal output** or press **Ctrl+Shift+F** from the editable preview. Stop following first. Search uses the edited output only, ignores case and treats the phrase literally. In the search box, **Enter** and **Shift+Enter** step through occurrences in either direction. **Esc** or **Back** returns to the full edited text.

**With context** shows up to two neighboring lines on either side. **Line only** narrows the excerpt to the matching line. Very long lines show a window around the hit. **Matching lines** gathers whole matching lines once each, in order, and marks if more were omitted at the current input limit. Choose **Show last matching lines** to fit the end of a long list of matches. Numbers refer to the edited output.

**Use as evidence** stages the displayed excerpt, including the command only if you opted in before searching. Check the resulting draft before sending. No search or navigation action makes a network request.

To collect several passages from this run, choose **Keep excerpt**, search for another phrase, then choose **Keep excerpt** again. The combined preview follows the order you kept them in. It includes the optional command once and skips previously kept lines even when surrounding context overlaps. The preview and separators share the same input allowance.

**Undo last excerpt** makes its lines available again. **Use kept excerpts** stages only the combined preview. The current search match stays out until you keep it. **Back** or **Esc** clears the collection and returns to the edited snapshot.

To compare different runs in this session, choose **Keep and browse** to save the edited output and return to the command list. If you kept excerpts in Find, only those excerpts go into the collection. Choose whether to include the command separately for each run. Refreshing the list preserves your choices. To replace a run, remove its copy first.

Choose **Review kept outputs** to inspect or remove individual runs. Use the up and down arrows to put a baseline before a later reading. Each output moves with its header and any command you included, without contacting the server. Choose **Use kept outputs** to stage the collection in the order shown.

With exactly two runs, choose **Compare outputs** to preview changed lines in the kept text. Minus lines come from the first run and plus lines from the second. Line numbers include headers and any commands you chose to keep. Large differences mark omissions and can include unchanged lines in sections that could not be aligned. **Back** restores both copies so you can change their order. **Use changes** stages only the displayed comparison for editing and review.

To focus on one metric or message, enter a phrase in **Filter Open Terminal comparison** and choose **Apply output filter**. Matching is literal and ignores case. The comparison uses matching lines from both edited copies and keeps the original line numbers. Changing the filter disables **Use changes** until you apply it again or choose **Clear output filter**. The filter itself stays local.

The input limit covers all headers, selected commands and the blank line between runs. Closing the importer discards the collection. Staging leaves the draft ready to review before you send it.

The command list accepts up to 256 commands in 1 MiB. Each read or refresh accepts up to 100 chunks and 256 KiB of decoded output by default. For a larger run, choose **512 KiB** or **1024 KiB** under **Input limit for this analysis** on the command list or preview. Changing the limit makes no request. Read or refresh the output again when ready. Smaller limits still allow a 256 KiB local preview so you can use **Fit to limit**. The entire status response including JSON can be up to four times the decoded output allowance. An incompatible or oversized response stops the import.

### Ask an Open WebUI model

Choose **Model settings → Use Open WebUI** to select your saved server for this tab. On first use, give the connection a name and enter its base URL and a separate Open WebUI key. **Save and use Open WebUI** protects the connection for this Windows user and returns to the draft. **Back to analysis** cancels setup. If you already have **Open WebUI history…** open, choose **Use for analysis** beside the connection instead. None of these actions sends a request to the server.

Enter an **Open WebUI model ID** such as `llama3.2:latest`. The server must allow that key to call [POST /api/chat/completions](https://docs.openwebui.com/reference/api/completions/). A deployment under `/lab` uses `/lab/api/chat/completions`.

**Refresh Open WebUI models** asks the selected server for [GET /api/models](https://docs.openwebui.com/reference/api/models/). It sends the saved Open WebUI credential and no conversation content. The picker shows up to 512 distinct IDs and skips hidden entries. If the key lacks model listing permission, enter the ID manually.

Typing in **Filter models by name or ID** searches the downloaded list locally. For example, `^llama !vision` limits the results to names or IDs beginning with llama and excludes vision. Filtering preserves your review. Selecting a different model clears it. **Get a second opinion** starts with the same list and its own filter, leaving the main model unchanged. Switching back to OpenRouter restores its own catalog.

Choose **Review Open WebUI request**. Check the full URL, model, instructions and evidence. **Send to Open WebUI** sends that review to the displayed server. This also applies to follow-ups and second opinions. Following up can resend prior exchanges, even ones made through a different service. Use **Choose replies…** to limit the conversation. The server controls downstream providers, filters and retention. OpenRouter privacy settings apply only to requests sent to OpenRouter.

w11term requests text, displays streamed or ordinary replies, and omits tool requests, terminal access, saved chat IDs and OpenRouter routing fields. Saving a copy to the server is a separate action. Model requests use only the protected Open WebUI credential. A redirect or changed credential stops the request without retrying on another service. If the connection changed, reopen **Open WebUI history…**, select the connection again and make a new review.

The star beside **Open WebUI model ID** saves that model for the next time you select this connection. The filled star clears the preference and leaves the current model in place. Try a different model and use **Use preferred Open WebUI model** to restore your saved choice, or star the new ID to replace it. A second opinion leaves the preference alone. Saving and clearing happen locally in the Windows-protected connection file. Editing or forgetting the connection clears the preference.

**Model settings → Use OpenRouter** restores the original OpenRouter settings and clears any outstanding review. New analysis tabs still start with OpenRouter. Recent conversations keep their individual model selections in this tab until removed or closed. Reading a chat leaves the selected provider unchanged.

### Read Open WebUI chats

For a fenced code block in an assistant reply, **Copy code** copies the block as plain text. **Quote this block** opens a preview of that block alone. Start a draft or attach the excerpt to an eligible question. **Cancel** returns to the search and checked messages you were looking at. Quoting code never inserts it in a shell or sends it to a model.

In **Model settings** or **Saved analyses**, choose **Open WebUI history…**. Give the connection a name, enter the base server URL, then enter an Open WebUI API key that can read chats. Include any installation path before `/api/v1`. Use HTTPS, or an explicit loopback URL such as `http://127.0.0.1:3000` on this PC. A server redirect requires changing the URL and entering a fresh key.

**Save Open WebUI connection** protects one connection in `%LOCALAPPDATA%\w11term\open-webui.dpapi` for the current Windows user. It makes no network request. **Browse chats** fetches titles. **Search chats** sends your search text to that server only when you click it. Choose a title to fetch the chat. The reader opens the active branch and displays user and assistant text. It skips tools, files and embedded media.

The selected chat shows its address beside **Back to chat titles**. Use **Open active chat in browser** to continue there with your browser login. The link always goes to the server’s active branch, even when you are reading an alternate reply locally. Opening a chat in the browser never passes an API key in the URL.

Choose **Refresh chat** to read that chat again with the saved connection. If the active conversation grew, the reader shows the latest page, keeps checked messages and excerpts, and leaves new messages unchecked. An unchanged conversation keeps your search and page. If a reply is still generating or the refresh fails, the downloaded copy stays available. When an older message changed or you were reading another branch, choose **Keep reading** to keep your copy or **Load active branch** to clear the selection and search and show the new version. Refreshing never submits a question or writes to the chat.

If the chat has alternate replies or edited prompts, open **Branch 1 of …** beside its title. The server’s active path comes first. Other paths include a preview of the final message and a local timestamp when available. Use **Next branches** to browse more than eight paths. **Back to this branch** keeps your search and selections. Choosing another branch checks up to two recent messages that fit. Only messages on that path are available for quotation. Switching works from the downloaded chat and sends nothing to either service.

**Find across branches** looks for a literal phrase in the downloaded prompts and replies, ignoring case. Each matching path shows its newest match with the speaker and some surrounding text. A shared prompt can match several paths. Open a result to jump to that occurrence in **Find in this chat**. Opening the path you were already reading keeps the checked messages. Searching never checks a message just because it matched. Clear the phrase to return to the page containing your current branch. The 1 KiB phrase limit applies here too.

A path can contain at most 512 messages and 512 KiB of readable text. Malformed or oversized alternatives are skipped. An invalid active branch stops the chat from opening.

Use **Find in this chat** to search the downloaded conversation on this PC. It matches a literal phrase up to 1 KiB, ignores case and starts at the newest occurrence. The arrows step through individual matches across pages and wrap at either end. **Show in chat** opens the page containing the result. Clearing the search restores the page you were browsing. The search phrase stays on this PC and the counter tells you how many checked messages are outside the current view.

For a long message, **Quote excerpt** selects the current match with up to two lines on each side, limited to 1,536 bytes of context in either direction. The excerpt keeps the original line numbers and marks omitted text. The button appears when it would shorten the message. It replaces the selection for that message only and opens the selection review. Other checked messages stay included. **Use whole chat message** restores the complete text. The combined quote uses **Input limit for this analysis**, which defaults to 256 KiB. Raise or lower it in the chat reader without losing checked messages or excerpts. The same limit applies when quoting a code block. The 512 KiB import cap per chat branch still applies. You can still edit and redact it before sending.

Select the count (for example, **3 of 15 selected**) to review every checked message in chronological order, including messages on other pages. The review shows plain text so you can see Markdown link destinations. Remove any message with its ×, or use **Clear selection** to start over. **Back to messages** returns to the same search match or page. These changes only affect your local quote.

Check which messages to quote. **Draft with selected messages** starts an editable draft for the current provider with the selected text in chronological order. Your edits stay in **Recent analyses**. Up to two recent messages are checked on opening a chat, starting with the newest and stopping at the selected input limit. A new draft keeps that limit. Selections persist across pages. Review the plain text carefully, including any Markdown destinations. Redact it as needed and add your question. The heading above the excerpt names the selected destination, including the connection name for Open WebUI. Switching providers in **Model settings** updates the heading and keeps the quote. Check the full destination address at review. Sending the new analysis requires **Send reviewed request** or **Send to Open WebUI**. It has no link to a terminal pane. Browsing or continuing here makes no changes to the server chat.

To check an earlier diagnosis against new terminal output, start with the visible pane, a selection or completed command output. Open **Open WebUI history…**, check the messages you need and choose **Attach to first question**. This keeps your original capture, command line choice and question. **Edit terminal text** and **Edit excerpt** switch between the two previews. The quote and terminal capture must each fit the selected analysis limit. Finish or cancel any pending redaction before switching. **Remove chat excerpt** keeps the terminal draft. Review both sources and the destination before sending.

After the first reply, open **Saved analyses → Open WebUI history…**, check the relevant messages and choose **Attach to follow-up**. You can attach one excerpt per question. It keeps your unsent question, conversation and any live terminal link. Edit or redact the excerpt, or choose **Remove chat excerpt**. The request labels the excerpt as untrusted text from a separate conversation, with the checked messages in order. It omits the chat title, connection settings and identifiers. Review the excerpt and your question together before sending. The chat on the server stays unchanged.

**Forget connection…** removes the local Open WebUI connection after confirmation. It leaves your OpenRouter key, saved local analyses and server chats intact.

### Save a new chat on Open WebUI

Under a completed reply choose **Save analysis…** and give the copy a name. If the update screen appears, choose **Save as…** first. **Save protected copy** still writes only to this PC. To create a chat on the configured server instead, choose **Review Open WebUI copy…**. Your Open WebUI key must have permission to create chats.

The review shows the server URL, name, completed questions, evidence, attachments, answers and reported model IDs. Submitted command lines and arguments can appear in this text. Check it carefully. Unsent drafts, alternate paths, undo buffers, provider keys and pane identifiers stay out of the transcript. The copy includes new message IDs and timestamps for the time of export. Message text is limited to 512 KiB.

If the review finds IP addresses, **Mask chat IPs** replaces recognized addresses in the title and completed messages with consistent aliases. It omits model IDs containing addresses. The destination stays visible. Check the updated preview for other sensitive details, including hostnames. This edit applies only to the export. **Back** restores the original name and leaves the conversation and draft unchanged.

**Back** discards the review. **Create new Open WebUI chat** submits that copy once to the displayed connection. It does not update a previous chat, ask a model to respond or save another copy on this PC. The server controls access and retention. If delivery is uncertain, check that server’s history before trying again.

After the server confirms creation, the **Open WebUI snapshot** shows the chat address. **Open in browser** opens that copy in your default browser. The link uses the reviewed server address (including its installation path) and the confirmed chat ID. It contains no API key. Sign in to the same account in your browser if prompted. **Dismiss chat link** hides the confirmation. Either choice keeps your local follow-up intact. A newer successful export replaces this shortcut.

The link stays with this conversation through local follow-ups and changes of model. Look for **Open WebUI copy** under **Recent analyses** to return to it. If you branch, shorten the conversation or accept a second opinion, the original conversation keeps the link. Restoring a conversation makes no request.

The chat is a snapshot. Later replies in the browser and in w11term stay independent. To bring a reply back while the snapshot link is available, use the refresh icon (**Check for replies**). You can also [open the chat from history](#read-open-webui-chats). If you enable [Open Terminal](https://docs.openwebui.com/features/open-terminal/) in the browser, it runs in the environment configured there. Opening the link gives it no access to this SSH session.

### Check for replies after an Open WebUI export

Choose **Check for replies** beside **Open in browser**. Each click reads that one chat using the same saved connection. You need permission to read the chat. No polling runs in the background. If the chat is unchanged or a reply is still generating, choose **Check again** when ready.

The reader shows user and assistant text added to the active branch since export. Check the messages you want and choose **Attach to follow-up** to keep your unsent question, or **Draft with selected messages** to start another analysis. Review and redact the text before sending. **Back to analysis** discards the selection. Checking or quoting messages leaves your place unchanged.

While you’re selecting messages, use the circular arrow **Refresh replies** to check the same chat again. Finish searching or reviewing a selection first. The reader adds completed messages at the end and leaves them unchecked. Your checked messages and edited excerpts stay intact, even if you marked them as read for the next time you open the reader.

If an earlier message changed, the current selection remains on screen. To load the updated conversation, return to the analysis and choose **Check for replies** again. That discards the reader’s selection.

Choose **Mark 2 messages as read** to skip those two messages on the next check. The count covers all messages in this batch, including other pages and unchecked rows. The mark stays in this tab with the snapshot link. It changes neither your quote nor the chat on the server.

Use **Clear read mark** to undo it, or **Show all since export** to reveal earlier messages and clear the mark. Revealed messages stay unchecked. Neither action makes a network request. If previously read messages were edited or replaced, the reader shows all replies since export again.

Only the open tab holds the chat ID and message fingerprints. The link stays out of saved analyses, model requests and other chat exports. Dismiss the link, remove the conversation from Recent analyses, or close the tab to forget it. Editing or forgetting this connection also clears its links in the tab. If the exported text or active branch changed, use **Open WebUI history…** to review the chat manually.

### Capture a Linux CPU profile

In the Windows app, select a connected Linux SSH pane and open **More → Diagnostics → CPU flame graph → Capture from SSH**. Enter a PID or use the search icon next to it. **Find Linux process** takes one SSH Health sample. Search by name or PID, or page through six results at a time in descending resident memory order. Filtering and paging reuse the same sample. Selecting a process fills in its PID and binds review to its start time and SSH connection. Set the duration, frequency, and unwind mode. You can also choose a process under **Busy processes during triage** in the CPU findings. The list ranks processes by their peak reported `pidstat` interval CPU usage. When no positive interval rows are available, it ranks the observed `top` snapshot rows and labels their source. Select a row to fill in its PID for review on the same SSH connection. Use the toolbar Back arrow to return to the same report and selected sample without running any probes again. [pidstat manual](https://github.com/sysstat/sysstat/blob/master/man/pidstat.in) · [Procps top manual](https://man7.org/linux/man-pages/man1/top.1.html)

The trace icon beside each live row opens a timed **Syscall trace** draft in the same drawer. It reads one SSH Health sample from the original connection and checks the PID, exact process name and start time against the beginning of the report. If the process started during collection or its identity is uncertain, use **SSH Health → Processes** to select a current process. Saved reports have no live targets.

Set **Time limit (seconds)** and choose **Review syscall capture**. Review checks the pinned process start time again. Confirm the executable and capture limits, then choose **Trace and save…** and a new file to start. The trace viewer opens after you choose a destination. The toolbar Back arrow returns from review to the draft and then to the report. After capture it can return from the viewer to the original connected report.

From **SSH Health**, select a row under **Top CPU processes** or **Top memory processes**, open a PID in **Processes**, or choose **Inspect main process** in a systemd service. Once the details load, choose **Profile this process** beside the process name or main PID. The draft locks the PID to the inspected process. Review refuses a changed start time, even if Linux has assigned the same PID to a new process.

Choose **Review CPU profile** to check the live process and verified SSH endpoint. The review appears above the form, with the recording controls fixed at the top. Choose **Record CPU profile** and a new local folded stacks file. Progress and **Stop and save profile** stay visible while recording. Changes to the settings require a fresh review. Recording stays tied to the pane, connection, and process start time from review. The resulting file opens in the flame graph with the unresolved frame count and **Perf output**, when available.

On a completed capture, choose **Save capture report…** to write a new JSON file beside the folded profile or at another destination. The report records the reviewed SSH endpoint, PID and start ticks or resolved command and literal arguments, sampling settings, stop or command outcome, and sample totals. It includes the original filenames, byte counts, and SHA-256 digests of the folded profile and any saved raw recording. Review the endpoint and command metadata before sharing the report.

Choose **Verify capture report…** on a loaded flame graph to select the JSON and check it against the folded file. **Capture report** then shows the recorded target, sampling settings, outcome, and checksums alongside the graph. If the report includes a raw recording, choose **Verify raw perf recording…** to select it separately. Both checks work offline with renamed files. Reopen the folded file if it changed after the graph was loaded.

`verify-cpu-profile-report` checks a selected folded file against that report offline. Pass `--perf-data` to check both files in one command. Filenames may change. The JSON reply contains the report and the paths checked, and a mismatch returns a nonzero exit code. The digests verify file contents against the supplied report.

```powershell
& $ctl verify-cpu-profile-report '.\cpu.folded' '.\cpu.folded.json'
& $ctl verify-cpu-profile-report '.\cpu.folded' '.\cpu.folded.json' --perf-data '.\cpu.perf.data'
```

Choose **Repeat CPU profile…** on a completed capture to reuse its sampling settings, raw recording choice, and any command inputs. A recorded PID is filled in on its original SSH connection and checked against the original process start time at review. With another pane selected, enter a PID for that pane. Each repeat requires a fresh review and a new destination.

Choose **Repeat from report…** under a verified **Capture report** to reuse those settings after reopening a folded file. A command draft restores the original executable input, working directory, and literal arguments. For a process draft, enter a current PID on a connected Linux SSH pane. Review the target on that connection before recording. The reopened graph becomes **Before** when you compare it with the new run.

After recording a repeat, choose **Compare with original profile** to open the original stacks as **Before** and the repeated run as **After**. The comparison uses the loaded stacks. **Back to flame graph** returns to the repeated result.

Choose **Stop and save profile** during a recording to finish early and save the collected samples. For an attached PID, the target keeps running. For a profiled command, the remote wrapper stops the workload it started. The viewer and Diagnostics Activity show the stop reason. A requested raw `.perf.data` file uses the same verification and save path as a timed capture.

Select **Keep raw perf recording** during review to save a `.perf.data` file beside the `.folded` file, for either capture target. The PID capture CLI accepts `--perf-data PATH` for a separate destination. w11term streams the raw file over the same SSH channel, checks its byte count and SHA-256, and saves it without replacing an existing file. The raw recording is capped at 32 MiB and can add up to 60 seconds for transfer. A verified raw file is saved even when folded stacks are unavailable.

Open the raw file on Linux with `perf report --stdio -i my-profile.perf.data`. Symbol resolution is best on the recorded host or with its matching binaries and debug symbols. Raw recordings can include process metadata and captured stack data. [perf report](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-report.txt) · [Linux perf data collection](https://docs.kernel.org/admin-guide/perf-security.html)

To profile a fresh run, choose **Launch command** as the target. Enter a Linux executable, an optional absolute working directory, and arguments as a JSON array of strings such as `["--threads", "4", "input file"]`. Relative executable paths resolve from that directory. Bare names use the diagnostic PATH. The directory defaults to the SSH account's home. Review shows the resolved paths and literal arguments before launch.

The executable runs non-interactively in an SSH exec channel. Samples include its child processes, and the time limit stops processes in the workload's process group. The viewer reports the command's exit status or that it reached its time limit. It can open sampled stacks from a timed-out run. Command input and output are disconnected from the terminal, and perf diagnostics appear in **Perf output**. [perf record](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-record.txt) · [GNU timeout](https://www.gnu.org/software/coreutils/manual/html_node/timeout-invocation.html)

For CLI capture, choose a running PID on the remote Linux host. Preview the verified SSH endpoint, process name and start time, sampling options, and file and time limits. Use the same options and the returned connection generation and process start ticks when starting the capture.

```powershell
$sampling = @('--pane', $pane, '--target-pid', 4102, '--seconds', 10, '--frequency', 99, '--call-graph', 'fp')
$plan = (& $ctl --pid 12345 preview-cpu-profile @sampling | ConvertFrom-Json).result.plan
$plan
& $ctl --pid 12345 capture-cpu-profile @sampling --connection-generation $plan.connection_generation --process-start-ticks $plan.process_start_ticks --output-file '.\cpu.folded'
```

Add `--report-file PATH` to save the same capture report from the CLI. The reply returns `result.report_path` on success or `result.report_error` if the profile was saved and the report could not be written.

To make a PID capture stoppable, pass `--job-id HEX` to `capture-cpu-profile`. Use a fresh 32-character lowercase hex ID such as `[guid]::NewGuid().ToString('N')`. From a second invocation, use `stop-cpu-profile --pane ID --connection-generation N --job-id HEX` with the same control process, pane, connection generation, and job ID. The target process keeps running. The capture saves the samples and any requested artifacts collected so far when available, and its reply sets `result.summary.stopped_by_user`.

To script a command capture, use `preview-cpu-command` with its executable, literal arguments, directory, and sampling settings. The preview resolves the executable and directory and returns a review ID and connection generation. Use the same options for `capture-cpu-command`. It checks that review again before starting the workload, including the identity of the executable at the resolved path.

```powershell
$command = @('--pane', $pane, '--program', '/usr/bin/python3', '--arg', '-c', '--arg', 'sum(i*i for i in range(10000000))', '--seconds', 5)
$plan = (& $ctl --pid 12345 preview-cpu-command @command | ConvertFrom-Json).result.plan
$plan
$job = [guid]::NewGuid().ToString('N')
& $ctl --pid 12345 capture-cpu-command @command --connection-generation $plan.connection_generation --review-id $plan.review_id --job-id $job --output-file '.\command.folded' --perf-data '.\command.perf.data' --report-file '.\command.folded.json'
```

To finish early from a second CLI invocation, run `stop-cpu-command --pane ID --connection-generation N --job-id HEX` with the same pane, generation, and job ID. The capture invocation returns the folded profile and any requested artifacts when collected samples are available. Its `result.summary.workload` records the command exit status, time limit, or requested stop.

Use `save-cpu-capture-settings` to save portable inputs offline. Process settings record sampling duration, frequency, and unwind mode. Command settings also record the executable input, working directory, and literal arguments. Supply `--settings-file PATH` to the matching preview and capture commands in place of those input flags. Pass the current PID for a process capture, review the target on the current SSH connection, and choose new output paths for each capture.

In the Windows capture form, **Save settings…** writes the same JSON and **Load settings…** restores the draft for its capture mode. A loaded process draft asks for a current PID, and every loaded draft requires a new review. To recover the inputs from an earlier run, verify its capture report and choose **Save settings…** under **Capture report**.

```powershell
& $ctl save-cpu-capture-settings --mode process --seconds 5 --frequency 99 --call-graph fp --output-file '.\sampling.json'
& $ctl --pid 12345 preview-cpu-profile --pane $pane --target-pid 4102 --settings-file '.\sampling.json'
& $ctl save-cpu-capture-settings --mode command --program './worker' --directory '/opt/demo' --arg '--bench' --output-file '.\workload.json'
& $ctl --pid 12345 preview-cpu-command --pane $pane --settings-file '.\workload.json'
```

Use `verify-cpu-profile-report PROFILE REPORT --save-settings PATH` to recover the portable inputs from a verified report. The command writes a new settings file after checking the folded profile and any raw recording you supplied with `--perf-data`.

The defaults are 10 seconds, 99 Hz, and frame pointers. Choose 1–30 seconds, 1–199 Hz, or `dwarf` for DWARF unwinding with an 8 KiB stack snapshot. The remote Linux host needs `perf`, Bash, GNU coreutils, and permission to sample the process. w11term samples user-space CPU activity on the selected process and checks that its start time matches before and after recording. It runs under the signed-in SSH account. [perf record](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-record.txt) · [Linux perf permissions](https://docs.kernel.org/admin-guide/perf-security.html)

The capture uses a sibling SSH exec channel, with up to 32 MiB for the temporary recording and 4 MiB for the `perf script` output. The worker has a deadline and its private files are removed at completion. w11term folds the captured stacks into a new Windows file and reports the sample count, unresolved frames, and any diagnostics printed by perf, including lost-sample warnings when reported. [perf script](https://github.com/torvalds/linux/blob/master/tools/perf/Documentation/perf-script.txt)

Captures use the flame graph viewer's limits of 16 MiB and 250,000 distinct call-tree frames. If folding exceeds either limit, w11term reports the error and preserves any requested, verified raw perf recording. The folded file and its capture report are only published for a completed fold.

#### View and share the flame graph

With a terminal open, **CPU flame graph** docks below it and keeps the terminal at its current width. Drag the divider up or down to adjust the height for this window. Expand **Perf output** below a capture to read profiler messages. It stays open as you search or zoom within that profile.

Open **CPU flame graph** from **More** or the command palette, then choose **Open folded stacks**. The viewer reads local UTF-8 folded stacks from w11term and tools that use the same format. It works offline and accepts files up to 16 MiB.

Width represents samples. Callers are below their callees. Hover for the sample count and share of the full capture, or click a frame to zoom. Use **Up** to return to its caller and **Reset zoom** for the full capture. **Shallower** and **Deeper** move through stacks taller than the panel. Search highlights symbols and counts each matching sample once, even when multiple frames in that stack match. Use **Previous** and **Next** to zoom to matches by sample count. **Export SVG** saves the current branch at every depth to a new file. [CPU flame graphs](https://www.brendangregg.com/FlameGraphs/cpuflamegraphs.html)

Choose **Review flame graph with OpenRouter…** beside the file name to review one CPU profile. Click a frame first to focus on that call path, or use **Reset zoom** to start at the root. Moving the pointer or changing the graph after opening the draft leaves the draft unchanged. The background worker includes up to eight callers, six direct callees by inclusive samples and six descendants by self samples, with up to two additional parents per hotspot. Frame numbers distinguish recursive paths. Each row appears once, with percentages relative to the entire profile. This is a sample distribution, so it cannot establish elapsed time or a regression by itself.

Expand **Cited evidence** under the latest answer to zoom to a referenced call path. Up to eight distinct `[frame:N]` references appear in reply order. The number must belong to a row in the initial excerpt or a follow-up on this conversation branch, and still be present after your edits. This opens the local graph, including any symbol names you redacted. It preserves your question and sends nothing. The link works only with the same loaded profile. Reopening the file or restoring a saved transcript does not recreate the link.

To compare branches, zoom to another frame or choose **Reset zoom**, then **Attach CPU frame N to follow-up**. The attachment uses the same profile and full-profile percentages. It stays fixed as you navigate. Keep your question, or choose **Compare call paths** for an editable suggestion. Check the new preview and approve the request again. **Remove CPU call path** discards just the draft attachment.

After each completed exchange, w11term remembers which frame rows you changed or removed. Later attachments in this conversation show **[withheld here]** for those rows and for other frames with the same symbol name. This also applies if you trim a reply. Different symbol names can contain similar sensitive text, so check every attachment. Starting a separate review starts with the original local data.

Check the preview for sensitive symbol names and edit or redact them before sending. The excerpt omits the file name, SSH endpoint, launch command, raw recording and capture diagnostics. For a differential graph use **Review comparison with OpenRouter…** from the comparison view.

Choose **Hotspots** in the flame graph to rank symbols by self or inclusive samples. The view shows up to 100 symbols. Apply a literal symbol filter to narrow the results. **Show on flame graph** zooms to the selected symbol's call path with the most samples under the active ranking. **Back to flame graph** keeps the graph's prior zoom and search.

Choose **View call paths** to see every occurrence of the selected symbol, ranked by the same metric. Each row shows its distinct chain of callers and the self and inclusive counts for that occurrence. Recursive occurrences appear on separate rows. Use **Show call path on flame graph** to zoom to a specific row, or **Back to hotspots** to keep the hotspot filter and selection.

`inspect-cpu-profile` ranks symbols in a saved folded profile offline. Self samples end at the symbol. Inclusive samples also cover its callees and count each sample once per symbol, including recursive calls. Percentages use the total for the full capture. The default order is self samples. Use `--sort inclusive` to rank by inclusive samples. Equal counts are ordered by original symbol name.

The version-1 JSON includes the capture's total samples and distinct stacks. Use `--filter` for a case-insensitive literal symbol search. The report's `matching_samples` counts each sample once across all matching symbols, and `matching_symbols` reports the number of symbols before the row limit. Use `--limit` to show 1 to 500 rows, with 20 by default. Use `--output-file` to save the JSON to a new file and return its absolute path in the CLI reply.

```powershell
& $ctl inspect-cpu-profile '.\cpu.folded' --sort inclusive --filter 'parse' --limit 10
```

Use `--symbol NAME` to inspect one exact, case-sensitive symbol. The JSON includes its aggregate `symbol_samples`, `total_call_paths`, and a page of `paths` ranked the same way as the Windows call-path list. Each path has an array of original frame names and its own self and inclusive counts and shares. The aggregate counts recursive samples once per symbol. Use `--offset N` to skip the first N paths and `--limit` to select a page size. Join a path's `stack` with semicolons to use it with `export-cpu-flame-graph --stack`.

```powershell
& $ctl inspect-cpu-profile '.\cpu.folded' --symbol 'lookup' --sort inclusive --offset 20 --limit 20
```

`export-cpu-flame-graph` exports a single folded profile without launching w11term or opening an SSH connection. It sends SVG to stdout by default. With `--output-file`, it saves to a new file and returns its absolute path in `result.path`. Use `--stack` with the exact, case-sensitive path from the outermost caller to zoom in. Quote the path so the shell preserves its semicolons. Frame tooltips still show sample share of the entire capture.

```powershell
& $ctl export-cpu-flame-graph '.\cpu.folded' --output-file '.\cpu.svg'
& $ctl export-cpu-flame-graph '.\cpu.folded' --stack 'worker;main;parse' --output-file '.\parse.svg'
```

Choose **Compare profiles** to use the open recording as **Before** and pick a second folded file as **After**. The offline comparison ranks exact call stacks by their change in share of total samples. Each sample contributes to its full recorded stack once. The detail shows both counts, their shares, and the change in percentage points. Use recordings of comparable workloads and sampling configurations to interpret the result. Filter by any symbol in the call chain, or choose **Back to flame graph** to resume the original zoom and search. [Normalizing CPU profiles](https://www.brendangregg.com/blog/2014-11-09/differential-flame-graphs.html)

Choose **Swap profiles** to reverse Before and After in the stack, symbol, or caller-path view. The selected row, ranking, and filters stay in place. Capture reports follow their profiles. With the order reversed, **Back to flame graph** opens the new Before profile.

Expand **Capture settings** in the comparison to see each run's recorded endpoint, target, sampling inputs, and outcome. The comparison carries over capture details already available in memory. For saved profiles, **Verify Before report…** and **Verify After report…** check the selected JSON against the folded file and the loaded graph. With both reports available, the comparison flags any differences in event, duration, frequency, or unwind mode.

Choose **Compare by symbol** to aggregate changes across callers. Rank by self or inclusive sample share, then use a literal symbol filter to narrow the changes. Select a row to see both metrics. **Inspect before flame graph** and **Inspect after flame graph** open the strongest call path for the selected ranking in that recording. **Compare by call stack** restores the previous stack filter and selection. **Export comparison…** saves the current view, including the active symbol ranking and applied filter when comparing by symbol.

Choose **Compare caller paths** to compare the paths ending at the selected symbol. You can also enter an exact, case-sensitive symbol name to find changes when its aggregate share stayed the same. The list ranks each changed path by self or inclusive sample share. Select a path to see both metrics and inspect that exact branch in either recording where it exists. **Back to comparison** restores the path selection and page. **Back to symbols** restores the symbol filter and selection. **Export comparison…** saves all changed paths, including rows on other pages.

Select a change and choose **Inspect before flame graph** or **Inspect after flame graph** to open that recording at the selected call path. A graph shows inclusive samples for the frame and its callees. The comparison counts samples that ended at the exact stack. Browse or export the inspected graph, then choose **Back to comparison** to return to the same filtered list and selection.

Choose **Differential flame graph** to view both complete profiles. **After widths** shows the current recording, and **Before widths** reveals paths removed in the current recording. Width represents inclusive samples in the selected recording. Red, blue, and gray show an increase, decrease, or no change in exact-stack sample share from Before to After. Hover or zoom to read the signed change in percentage points. Each width view keeps its own zoom and search, and **Export SVG** preserves the active widths and differential colors.

Choose **Export comparison…** to save a new JSON file. Schema version 1 records both source file names and sample totals, the applied filter, and every matching change in the same order as the viewer across all pages. Each row includes its full stack as an array of original symbols, both sample counts and shares, and the signed change in percentage points.

When capture details are available, the JSON includes `before.capture_report` and/or `after.capture_report`. With both present, `sampling_differences` lists any differences in event, duration, frequency, and unwind mode. An empty list means those settings match. These embedded reports contain recorded SSH endpoints and may contain literal command arguments. Review them before sharing an export.

Scripts can use `compare-cpu-profiles` with the same Before/After order, file size limit, and case-insensitive literal filter. The command requires no running w11term instance or SSH connection. It writes the same JSON report to stdout by default. With `--output-file`, it saves the report to a new file and prints a CLI reply whose `result.path` is the absolute destination. Errors return a nonzero exit code and a JSON error reply on stderr.

```powershell
$report = & $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --filter 'worker' | ConvertFrom-Json
$report.changes
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --output-file '.\comparison.json'
```

Use `compare-cpu-symbols` to compare a symbol's total samples across callers. It pairs original symbol names and reports changes in self or inclusive sample share using each profile's own total. Recursive occurrences count once per symbol for inclusive samples. Version-1 JSON includes the Before and After counts and percentages and their signed difference in percentage points for both metrics. By default it ranks the largest absolute change in self share first. Use `--sort inclusive` to rank by inclusive share and `--filter` for a case-insensitive literal symbol search. It also accepts `--before-report`, `--after-report`, and `--output-file`.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --sort inclusive --filter 'worker'
```

Use `--symbol NAME` to compare the caller paths ending at one exact, case-sensitive symbol. The JSON includes the aggregate `symbol_samples` and the number of distinct paths across both captures in `total_call_paths`. The `changes` array contains paths where self or inclusive share changed, ranked by the absolute change in the selected metric. Added and removed paths have zero samples on the missing side. Recursive occurrences get separate rows, while each sample counts once toward the aggregate inclusive share.

Use `--offset N` and `--limit N` to page through `changed_call_paths` rows. The default page holds 20 rows, with a maximum of 500. A symbol present in either profile can be compared even if its aggregate share stayed the same. A symbol missing from both is an error. `--filter` and `--max-symbol-increase-pp` apply to the aggregate symbol report.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --symbol 'lookup' --sort inclusive --limit 10
```

Add `--max-symbol-increase-pp POINTS` to check the largest symbol increase in the metric selected by `--sort`. The default is self sample share. The inclusive limit accepts 0 to 100 percentage points with up to two decimal places. A nonempty filter must match a symbol in either profile. An unchanged symbol meets the limit.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --sort inclusive --filter 'worker' --max-symbol-increase-pp 2.50
```

The check returns exit code 0 when it meets the limit, 2 when it exceeds the limit, and 1 for an input or output error. Exit code 2 still writes the report to stdout or the requested file. The JSON includes `symbol_increase_check.passed` and `symbol_increase_check.largest_increase`, which is null when no selected symbol gained share in the chosen metric.

For an exact symbol, add `--max-call-path-increase-pp POINTS` to check the largest individual caller-path increase, including new paths. It uses the metric selected by `--sort` and checks every path, including those outside the requested page. The limit is inclusive and accepts 0 to 100 percentage points with up to two decimal places. It uses the same exit codes as the aggregate check and adds `call_path_increase_check` with the result and the full row for the largest increase, or null in `largest_increase` when no path gained share.

```powershell
& $ctl compare-cpu-symbols '.\before.folded' '.\after.folded' --symbol 'lookup' --sort inclusive --max-call-path-increase-pp 2.50
```

Use `--max-stack-increase-pp POINTS` to check a JSON comparison in CI. The check finds the largest increase in exact-stack sample share among the selected stacks, including new stacks. The limit is inclusive and accepts values from 0 to 100 with up to two decimal places. A nonempty `--filter` must match a stack in at least one profile, even if its sample share stayed the same.

```powershell
$json = & $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --filter 'worker' --max-stack-increase-pp 2.50
$comparisonExit = $LASTEXITCODE
($json | ConvertFrom-Json).stack_increase_check
```

Exit code 0 means the comparison met the limit, 2 means it exceeded the limit, and 1 means the command failed. When a comparison exceeds the limit, it still writes the report to stdout or to the requested file. The report includes `stack_increase_check.passed` and `stack_increase_check.largest_increase`, which is null when no selected stack gained share.

Use `--before-report PATH` or `--after-report PATH` to verify and embed either report in a CLI JSON comparison. The command rejects a report whose digest differs from its folded file.

```powershell
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --before-report '.\before.folded.json' --after-report '.\after.folded.json'
```

Use `--format svg` to draw a full differential flame graph offline. The graph defaults to After widths. Pass `--widths before` to see removed call paths. Both modes use the same colors and sample-share deltas as the Windows viewer. SVG goes to stdout unless you provide `--output-file`. The `--filter` option applies to JSON reports.

```powershell
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --format svg --output-file '.\after.svg'
& $ctl compare-cpu-profiles '.\before.folded' '.\after.folded' --format svg --widths before --output-file '.\before.svg'
```

### Run SFTP operations

```powershell
& $ctl --pid 12345 sftp --pane $pane info
& $ctl --pid 12345 sftp --pane $pane ls /var/log
& $ctl --pid 12345 sftp --pane $pane get /tmp/output.bin .\output.bin
& $ctl --pid 12345 sftp --pane $pane get /tmp/output.bin .\output.bin --sha256 $expectedDigest
& $ctl --pid 12345 sftp --pane $pane get-dir /tmp/diagnostics .\incident-042
& $ctl --pid 12345 sftp --pane $pane put .\input.bin /tmp/input.bin
& $ctl --pid 12345 sftp --pane $pane put-dir .\cockpit /tmp/cockpit-v2
& $ctl --pid 12345 sftp --pane $pane mkdir /tmp/work --permissions 0750
& $ctl --pid 12345 sftp --pane $pane rename /tmp/input.bin /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane stat /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane remove_file /tmp/work/input.bin
& $ctl --pid 12345 sftp --pane $pane remove_dir /tmp/work

$directory = & $ctl --pid 12345 sftp --pane $pane opendir /var/log | ConvertFrom-Json
$handle = $directory.result.sftp.handle
do {
    $page = & $ctl --pid 12345 sftp --pane $pane readdir --handle $handle | ConvertFrom-Json
    if (-not $page.ok) { throw $page.error }
    $page.result.sftp.entries
} until ($page.result.sftp.eof)
& $ctl --pid 12345 sftp --pane $pane close --handle $handle
```

`get` and `put` stream binary files in bounded chunks inside the GUI; file contents do not pass through JSON or the clipboard. Local paths resolve in the CLI caller's working directory, including when the GUI started elsewhere. The destination parent must exist. Both commands refuse to replace existing destinations unless `--overwrite` is given. A download publishes a temporary file atomically only after the transfer and remote close succeed. An upload writes directly to the remote destination; failures, timeouts, or disconnects can leave partial remote files, including a truncated previous file with `--overwrite`. Success acknowledges SFTP writes and close; use `fsync` on an open handle when server-side durability is required.

A folder download builds a temporary tree in the destination’s parent directory.
After all reads and closes succeed, it publishes the tree under the requested
name. The command refuses an existing destination, including an empty directory.
It copies regular files and directories and counts skipped symbolic links and
special entries. A Windows filename collision ends the operation. Traversal
allows 32 levels below the root, 65,536 returned directory entries and 8 MiB of
entry-name bytes across the transfer. The server can change files during a
download. The result reflects the files read during the transfer.

A folder upload creates the requested remote directory and requires its parent
to exist. The destination can have a different name from the source folder.
`remote` preserves the requested path. Once the server resolves the parent,
`resolved_remote` gives the absolute destination used by the transfer.
An existing destination, including an empty directory, stops the transfer.
Empty directories and empty files are copied. Windows reparse points such as
junctions inside the tree are counted as skipped. A reparse point supplied as
the source root is rejected. Interruption after remote creation can leave a
partial tree. The reply identifies the destination so you can inspect it before
retrying. A file counts as complete once the server acknowledges all writes
and the final close. An upload allows 32 directory levels below the root,
65,536 entries, and 8 MiB of entry names. w11term reads each file in chunks
and checks its length against the size reported when it opened the file.

The command surface covers SFTP v3:

| Commands | Arguments / result |
| --- | --- |
| `info` | Negotiated version, advertised extensions, open-handle count, read/write chunk limits |
| `get REMOTE LOCAL --sha256 HEX` | Verify a single-file download against 64 hexadecimal digits before publishing the local file. A mismatch preserves any existing destination. Success adds `sha256` to `result.sftp`. Direct pipe clients set `expected_sha256` on the `get` operation. |
| `get REMOTE LOCAL --sha256 HEX --resume` | Keep an interrupted download in a `.w11term-download-*.part` file beside `LOCAL`. Repeat with the same local path and digest on any live connection to continue. Success includes `resumed_from`, the byte offset used for the first remote read. The whole file is verified before publication. A digest mismatch discards the partial file. Direct pipe clients set `resume: true` alongside `expected_sha256`. |
| `sha256 PATH [--max-bytes N]` | Hash a regular remote file over SFTP without creating a local copy. Returns lowercase hexadecimal `sha256` and the number of `bytes` hashed in `result.sftp`. A limit violation, interruption, or observed modification aborts the operation without returning a digest. Direct pipe clients send `{"op":"sha256","path":"PATH","max_bytes":N}` and may omit `max_bytes`. |
| `put LOCAL REMOTE --atomic [--overwrite]` | Stage a single file next to its destination before publishing it. Replacing a regular file requires both `--overwrite` and `posix-rename@openssh.com`. Success returns `atomic: true`. Direct pipe clients set `atomic: true` on the `put` operation. |
| `get-dir REMOTE NEW_LOCAL_DIRECTORY` | Recursively download a directory into the exact local path. Its parent must exist. The final rename retries Windows sharing errors within the transfer deadline. If publication still fails and the completed tree can be verified, the error includes its staging path. Success returns `files`, `directories` (including the root), `skipped`, and `bytes_transferred`. |
| `get … --preserve-mtime`, `get-dir … --preserve-mtime` | Keep the SFTP server’s reported modification time on the staged file or tree before publishing it. File downloads use handle metadata, and folder downloads include files and directories with a reported time. Entries without a time keep their local write time. Direct pipe clients set `preserve_mtime: true`. |
| `put-dir LOCAL NEW_REMOTE_DIRECTORY` | Recursively upload to the exact remote path. Success returns `files`, `directories` (including the root), `skipped`, and `bytes_transferred`. |
| `put … --preserve-times`, `put-dir … --preserve-times` | Send the source regular file’s access and modification times after its data. Atomic uploads apply the timestamps before publishing. A timestamp error fails the transfer. A direct file or folder upload may already have written remote data. Direct pipe clients set `preserve_times: true`. |
| `ls [PATH]` | Collect directory entries (default `.`); maximum 8 MiB JSON, then use paged reads |
| `find ROOT [QUERY] [--regex] [--match-case] [--kind TYPE]` | Search filenames recursively with a pattern up to 256 bytes. The default is a case-insensitive literal. `--regex` uses Rust regex syntax, and `--match-case` enables case-sensitive matching. `--kind` keeps entries of type `file`, `directory`, or `symlink`. You can omit the query with `--kind`. Returns the canonical `root`, `matches` with `parent`, `name` and a known `kind`, scan counts, and `truncated` and `cancelled` flags. A search examines up to 128 folders, 16,384 entries, 200 matches and 24 nested levels, with a 4096-byte path limit. Direct pipe clients send `{"op":"find","path":"ROOT","query":"QUERY"}` with optional fields `regex`, `match_case`, and `kind`. Use an empty query for a type-only request. |
| `opendir PATH`, `readdir --handle ID`, `close --handle ID` | Persistent opaque handle, one server page at a time, explicit `eof` |
| `open PATH [--flags FLAGS]` | Comma-separated `read,write,append,create,truncate,exclusive`; default `read`; returns handle |
| `read --handle ID [--offset N] [--length N]` | Default offset 0, length 32768; returns `data_base64`, `bytes_read`, `eof`. Short reads are possible; EOF requires the server's EOF response |
| `write --handle ID [--offset N] --base64 DATA` | Binary bytes at an explicit offset (default 0), returns `bytes_written` |
| `stat PATH`, `lstat PATH`, `fstat --handle ID` | `attrs` containing size, ownership, Unix permissions/type, and timestamps as reported by the server |
| `setstat PATH`, `fsetstat --handle ID` | Attributes: `--size N`, `--uid N --gid N`, `--permissions OCTAL`, `--atime UNIX_SECONDS --mtime UNIX_SECONDS` |
| `mkdir PATH [ATTRIBUTES]` | Same attributes as setstat; no automatic parent creation |
| `rename FROM TO` | Standard v3 rename semantics; no implicit delete/overwrite fallback |
| `remove-file PATH`, `remove-dir PATH` | File/symlink removal or empty-directory removal; no recursive deletion |
| `realpath PATH`, `readlink PATH` | Server-provided names in `entries` |
| `symlink TARGET LINK [--spec-order]` | OpenSSH wire order by default; use `--spec-order` for strict original-draft servers |
| `hardlink FROM TO`, `fsync --handle ID`, `statvfs PATH`, `limits`, `expand-path PATH` | Corresponding OpenSSH extensions, only when the required version is advertised |

Underscore command aliases such as `remove_file` and `remove_dir` are accepted by the CLI. `--` ends option parsing for paths beginning with `--`. Reads and writes are limited to the negotiated chunk size (at most 32768 bytes); `info` reports the actual limit. `get`/`put` have no whole-file size cap. Metadata pairs (`uid`/`gid`, `atime`/`mtime`) must be supplied together. Symlink ordering follows [OpenSSH's documented interoperability convention](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL).

Resumable downloads require a destination volume that supports Windows file ownership and access controls. Resumed files retain the checkpoint's protected Windows permissions for your account and SYSTEM when published. An older checkpoint with other permissions, or a checkpoint larger than the remote file's reported size, is kept for inspection. To start over, choose a different local filename or repeat the verified download without `--resume`.

Handles belong to one pane, survive separate CLI invocations, and must be closed explicitly. At most 128 explicit handles may be held per pane (the server can impose a lower limit). After five minutes without SFTP requests, the subsystem closes and all handles expire. Pane closure, channel failure, and operation timeout also invalidate handles. A later command can open a fresh subsystem on the same authenticated SSH connection; failed mutations are never retried automatically. SFTP operations serialize per pane through a bounded queue while terminal input/output continues independently.

SFTP operations default to a **600-second total deadline**, including queue time; `--timeout SECONDS` accepts 1–3600. Individual server packets also have a ten-second response deadline. The CLI allows five extra seconds for the JSON reply. A timeout means the operation may have completed or partially modified its destination; inspect before retrying. Closing the CLI alone does not guarantee cancellation; closing the pane cancels its SFTP worker.

Direct pipe requests use a nested operation. All local transfer paths must be absolute. Operation names/fields match the table above, except `get`/`put` use `remote`, `local`, `overwrite`; `read` uses `len`; `write` uses `data_base64`; attributes use an `attrs` object with decimal numeric values; and `symlink` uses `target`, `path`, optional `spec_order`. `open.flags` is an array of strings.

```json
{"verb":"sftp","pane":1,"timeout_seconds":600,"operation":{"op":"get","remote":"/tmp/output.bin","local":"C:\\tests\\output.bin","overwrite":false}}
{"verb":"sftp","pane":1,"operation":{"op":"get-dir","remote":"/tmp/diagnostics","local":"C:\\tests\\incident-042"}}
{"verb":"sftp","pane":1,"operation":{"op":"put-dir","local":"C:\\Projects\\cockpit","remote":"/tmp/cockpit-v2"}}
{"verb":"sftp","pane":1,"operation":{"op":"mkdir","path":"/tmp/work","attrs":{"permissions":488}}}
{"verb":"sftp","pane":1,"operation":{"op":"open","path":"/tmp/output.bin","flags":["read"]}}
{"verb":"sftp","pane":1,"operation":{"op":"read","handle":7,"offset":0,"len":32768}}
{"version":1,"ok":true,"result":{"pane":1,"sftp":{"handle":7,"directory":false}}}
```

SFTP replies use the same `ok` / `error` envelope and exit status as other commands, with results under `result.sftp`. Non-SSH panes and unavailable/closed connections fail clearly.

## Verification

`cargo test --all-targets` includes an actual named-pipe/SSH roundtrip with raw control sequences, NUL, and invalid UTF-8, plus PNG checks for HUD text, kitty graphics, and sixel content.

`tests/sftp.rs` adds actual SSH/SFTP packets, a temporary server filesystem, binary transfers, Unicode filenames, overwrite protection, metadata, paged directory handles, raw file I/O, timeout recovery, and terminal input during a delayed download. It also invokes the console CLI against the running test pipe and checks subsystem rejection does not break the shell. No test credentials or external server are required.

The opt-in `tests\sftp-live-smoke.ps1 [-Configuration debug] [-Profile root]` checks a real OpenSSH server through a GUI instance it launches, including SHA-256 transfer equality, symlink/hardlink behavior, metadata, and advertised extensions. It creates one uniquely named `/tmp/w11term-sftp-...` directory, cleans up its known files, and closes only its own GUI. Artifacts remain under `.local\sftp-smoke`.

With the release GUI, CLI, and `echo_server` example built, run `tests\control-smoke.ps1` in PowerShell 7 (`-Configuration debug` for debug builds). It launches its own loopback SSH peer and GUI, checks launch geometry, inactive raw input/PNG capture, regex waits, background tab creation, active/background resizing, recording/events, JSON failures, and exact saved-grid restoration after reopening a profile. Window settings are isolated. It closes only the processes it started. Artifacts remain under `.local\control-smoke`.
