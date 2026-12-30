# Workspaces and portable files

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [Inspect, save and open workspaces](#inspect-save-and-open-workspaces)
- [Portable workspace files](#portable-workspace-files)

## Inspect, save and open workspaces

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
