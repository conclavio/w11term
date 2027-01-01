# Notifications and the Attention inbox

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Find and manage alerts](#find-and-manage-alerts)
- [Progress indicators](#progress-indicators)
- [Watch output, commands and disconnections](#watch-output-commands-and-disconnections)

## Find and manage alerts

When [a Health spike watch](health.md#pause-on-a-spike) pauses the overview, the SSH alert identifies the measured value and limit, the busiest core for a per-core watch, or the number of new OOM kills. Choose the alert to return to its pane. The reader keeps the paused sample while the connection remains in the overview’s recent history.

If you choose **Pause on next process match** in [SSH Health](processes.md#find-linux-processes), the inbox gets one SSH alert when a new reading matches. Select it to acknowledge the alert and return to the source pane. The captured rows stay available while Health retains that result. Resuming sampling leaves the alert in the inbox and releases the paused rows.

When a [descriptor watch](processes.md#descriptors-and-sockets) pauses at 90% of the soft limit, the inbox shows the PID, open descriptor count and soft limit. Select the alert to return to the source pane. Arm the watch again to receive another alert.

Use **Pause on next matching Docker event** while [following Docker or Compose activity](docker.md#container-details-and-activity). SSH Health pauses at the first new match and sends one SSH alert. The alert omits the event and filter text.

Use **Pause on next match** in a [live SSH Health log](logs.md#timestamps-and-live-logs) or a [followed SFTP file](edit.md). A completed match sends one SSH alert with the reader and line number. The file path, search terms and matching text stay out of the alert.

The **Inbox** button beside the tab menu shows how many bells and terminal notifications are unread across this window. The inbox keeps the newest 128 alerts, including alerts from background tabs and splits. Times use your Windows time zone. Hover over an alert to see its full date, milliseconds and UTC offset, including when the clocks change. Select a message to mark it read and focus its source pane. To stay in the inbox, right-click an active message and choose **Mark as read** or **Mark as unread**. Changing the read state updates the badges without responding to the remote application. With **Unread only** enabled, a message disappears when marked read. Turn off the filter to find it again. **Mark all read** acknowledges the remaining messages, and **Clear inbox** empties the list. Both leave the per-pane control event journals available to scripts.

Tabs also show an unread count. A split tab combines alerts from its panes, and the count follows a pane when you move it. Expand the tab in the sidebar to see which panes have unread alerts. Hover over the tab or pane for the exact count when its marker shows **9+**. Focusing a pane leaves its alerts unread. Select an alert in the Inbox to acknowledge it.

Choose **Find alert** from the command palette or bind `find_alert` (unassigned by default) to search alerts from open panes and SSH groups in this window. Results use the inbox filters above and show the newest first. Press F1 for examples, Enter to focus the source, or Esc to return to your pane. Focusing preserves the read status and sends no Kitty notification response.

Press **F9** in **Find alert** to preview the highlighted command and the last six lines of its retained output, limited to the final 4 KiB. Move between results to compare them. The preview uses the command that triggered the alert, even after a newer command finishes. Previewing keeps your current pane active and leaves read status unchanged. Press **F9** again to hide it.

In **Find alert**, press **Ctrl+Enter** on a command alert or use **Open full command output** in the preview to review its retained history. The alert keeps its read status. Toolbar **Back** returns to the original pane and restores your search. If the alert still matches, its selection and preview return too.

Choosing **View command** in the inbox acknowledges the alert. Toolbar **Back** returns to the same filtered inbox while it remains open. **Return to pane** goes straight to the terminal that ran the command.

In **Find alert**, press F6 to mark the selected alert read or unread. The results update in place, so you can work through `is:unread` without leaving your current pane. Ctrl+Shift+C or the copy icon copies only the message as plain text. Ctrl+C still copies selected search text. In the inbox, right-click an alert and choose **Copy message**. Copying leaves read status unchanged.

Choose **Focus next unread source** or **Focus previous unread source** in the command palette to cycle through panes and SSH groups with unread alerts in this window. They follow tab and split order, wrap around and skip closed sources. Each pane appears once, even with several alerts. Focusing leaves alerts unread and sends no notification action to the server. Use **Mark current source read** to acknowledge alerts for just the focused pane or SSH group. Other splits keep their unread alerts and the inbox retains the messages. All three shortcuts start unassigned in **Settings → Keyboard**.

To review one split, right-click its row in the tab sidebar and choose **Show pane alerts**. You can also run **Show pane alerts** from the command palette in the focused pane, including a single-pane tab. Assign a shortcut under **Settings → Keyboard** (`show_pane_alerts`, unassigned by default). **Mark pane read** only acknowledges alerts for that pane. With a filter active, **Mark matches read** only acknowledges the displayed matches.

Right-click a terminal or SSH group tab and choose **Show tab alerts** to see its recent alerts. **Mark tab read** acknowledges alerts from that tab. **Show all alerts** returns to the window-wide Inbox.

Use **Filter alerts** in either view to search sources, messages, pane numbers and SSH group runs with the command palette’s search operators. For example, `bldfn !staging` finds “Build finished” and excludes Staging. Use `pane:17` for the exact pane ID or `run:17` for an SSH group run. Choose `is:read` or `is:unread` to filter by status. Combine local calendar dates and alert types, for example `type:ssh on:2026-12-13 !staging` or `type:bell | type:notification after:2026-12-01`. `before:` and `after:` exclude the named day. Types are `bell`, `notification`, `command`, `ssh`, `sftp`, `output`, `program`, `recording` and `group`. A leading apostrophe searches for literal text such as `'type:bell`. **Unread only** hides acknowledged messages. New matches appear first. **Mark matches read** acknowledges the displayed results and leaves hidden alerts unread. Clear the filters to restore the full view and its actions.

In the inbox or **Find alert**, use `is:unread exit:failed` for command alerts with a nonzero exit code. Use `exit:0` for success, `exit:17` for an exact code, or `exit:unknown` when the shell reported completion without a status. These filters use the recorded command result. They skip other alert types, even if a message says “exit code 17”. Only commands that generated an alert appear here. [Search command history](history.md) to find other completed commands.

SSH applications can send Kitty OSC 99 notifications to the Attention inbox, including multipart titles and bodies and action buttons. Run this in a remote shell to send a title followed by a body.

```sh
printf '\033]99;i=build:d=0;Build finished\033\\\033]99;i=build:p=body;Artifacts are ready\033\\'
```

The application can update a notification by ID, close it, or supply an expiry time. Clicking a notification can focus its pane and report the selected action to the originating connection when requested. The pane's event journal records the published message. Capability queries describe the actions, occasions, and payload types supported by the inbox. [Kitty notification protocol](https://sw.kovidgoyal.net/kitty/desktop-notifications/)

## Progress indicators

Builds, deployments, and other programs that emit **OSC 9;4** can report progress in the tab header and on the window’s Windows taskbar button. The header shows a percentage, **Paused**, **Error**, or **In progress**. When several panes report at once, an error takes priority, followed by paused, normal, and indeterminate progress. Within the same state the least complete operation wins. Clearing a pane’s progress reveals the next one. Expand the tab in the left sidebar to see each pane’s own progress and program status, including which pane needs approval. [Windows Terminal progress sequences](https://learn.microsoft.com/en-us/windows/terminal/tutorials/progress-bar-sequences)

Programs that emit **OSC 7501** can also show **Done**, **Needs approval**, **Needs an answer**, or **Needs sign-in** on their tab. Hover over the tab to read the reported title and message and identify the pane that sent them. Each live pane keeps up to 64 reports. A new shell prompt or process exit clears active work while leaving completed and failed results visible. A terminal reset or a fresh connection clears all reports. [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status)

## Watch output, commands and disconnections

Choose **Panes → Notifications → Output notifications** to watch a connected SSH or local shell once, even without prompt integration. **Notify on next terminal output** is useful for a quiet log tail. To catch a stalled build, choose **Notify after 10 seconds without output**, 1 minute or 5 minutes. The timer starts when you arm it and restarts on any incoming terminal bytes, including control sequences and echoed typing. Output from other panes and file transfers has no effect.

For programs that report **OSC 7501** status, choose **Notify when a program needs input** or **Notify when a program finishes** in the same menu. The first watches for a new approval request, question, sign-in or other input request. The second watches for a new **Done** or **Error** report. Repeated updates to the same state, ordinary prompts and a progress bar disappearing do not trigger these alerts.

The alert appears in the **Attention inbox** and leaves your active pane selected. Choosing another output watch replaces the current one. **Cancel output notification** or a disconnect clears it. Output watches are independent of command completion watches. Durable viewers and replays are excluded.

To watch a busy log for a specific message, open **Find** (Ctrl+Shift+F), enter text or a regex and click the bell **Notify on next matching line**. Close Find or change your search without changing the watch. The first completed line with newly printed matching text alerts you once. Color changes and soft wraps are fine. Lines over 64 KiB and empty matches are skipped. To cancel, click the bell again or choose **Cancel matching line notification** from the command palette or **Panes → Notifications → Output notifications**. This watch is independent of the output timer and ends on disconnect.

For an ongoing log, open the arrow beside the Find bell and choose a minimum interval of **10 seconds**, **1 minute** or **5 minutes**. The first match alerts immediately. Further matches during the interval are skipped. Only a fresh match after the interval can alert again. The interval appears beside the active bell. Click the bell to stop, or use **Cancel matching line notification**. A disconnect clears the watch.

To see all pending one-shot and repeating line watches, run **Manage matching line alerts** from the command palette or assign `manage_line_alerts` under **Settings → Keyboard**. This opens Find Pane with `is:line-watch`. You can narrow it by profile, address, window or tab. Use the bell beside a pane to stop just its watch. With several results, the bell at the top lets you confirm stopping the displayed number of watches across all filtered pages. Other notifications and existing inbox entries stay in place.

Choose **Matching terminal line** in the inbox to return to the matching row, even if the log has scrolled past it. If the row is already visible, was rewritten or discarded, or belongs to a previous connection, the pane keeps its current view. The inbox stores no search or log text for this alert.

Choose **Panes → Notifications → Notify when command finishes** before starting a build or while it is running, then switch panes or use another application. Its exit status appears once in the **Attention inbox**. Selecting the entry takes you back to the originating pane. Choose **View command** beside the alert to open that command’s captured output and exit status while it is still in the pane’s history. If another window has focus, the owning window’s taskbar button flashes. Choose **Cancel command notification** to disarm it.

Turn on **Panes → Notifications → Notify on SSH disconnect** to watch the current SSH pane. You can also right-click a tab to watch its last focused SSH pane or right-click an individual pane in the expanded tab sidebar. Both menus show whether the watch is on and keep your current pane active. The Attention inbox reports one disconnect after an established connection ends, then one recovery when that pane connects again. Repeated retries stay quiet. The watch follows the pane through restarts and ends when you turn it off or close the pane. The notices use fixed labels and leave focus alone. In `events`, the corresponding `ssh-connection` entries carry `alert` equal to `disconnected` or `restored`.

To start new panes with this watch on, open **Connection settings** in the SSH profile editor and check **Notify when SSH disconnects or reconnects** (`player.notify_on_disconnect`). It defaults to off and works even if automatic reconnect is disabled. Editing the profile leaves current watches alone. Toggling the watch in a pane leaves the saved default alone.

Turn on **Panes → Notifications → Notify for failed commands** to get alerts for nonzero exits even from short commands. The shell must report an unambiguous start and a nonzero exit code. Successful commands and missing exit codes stay quiet under this rule. In **Find alert**, use `is:unread exit:failed` to review failures across panes.

Turn on **Notify for long commands** to receive an alert when a command finishes after running for at least 10 seconds by default. A command that matches both rules or also has a one-shot watch creates one inbox entry.

In an SSH or local profile, expand **Terminal and appearance → Command notifications**. Choose **Off** (the default), **Failed commands**, **Long commands**, or **Failed or long commands**. The choice applies when opening a new pane. Existing panes keep their own settings, including after reconnecting. Toggling either rule in the pane leaves the profile unchanged. The optional `command_notifications` field in `profiles.json` accepts `off`, `failed`, `long`, or `failed_or_long`.

Choose either long-command option to reveal **Minimum duration (seconds)**. Enter a whole number from 1 to 86,400. For example, set a build profile to 120 to hear about commands taking two minutes or longer. The cutoff stays with the profile even if you switch to **Off** and later enable long-command notifications in a pane. In `profiles.json`, the optional `long_command_seconds` field defaults to `10`.

Command alerts work in direct SSH and local ConPTY sessions with shell integration that emits **OSC 133 C** when execution starts. **OSC 133 D** reports completion and an optional exit code. A fresh prompt can also report completion with an unknown exit code. Local PowerShell profiles can supply these markers with the checkbox above. Disconnecting or resetting the terminal clears the one-shot watch and the current timing. Durable viewers and VT replays can repeat old output and do not offer these actions. [OSC 133 shell integration markers](https://learn.microsoft.com/en-us/windows/terminal/tutorials/shell-integration)
