# File Explorer, offline manuals and port forwarding

[CLI reference](../../CONTROL.md) · [Guides](../README.md) · [w11term](../../README.md)

- [File Explorer menu](#file-explorer-menu)
- [Offline command reference](#offline-command-reference)
- [Manage SSH local port forwards](#manage-ssh-local-port-forwards)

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
