# Save and restore workspaces

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Launch a saved layout](#launch-a-saved-layout)
- [Organize tabs, panes and startup actions](#organize-tabs-panes-and-startup-actions)
- [Manage and export workspaces](#manage-and-export-workspaces)
- [Repair profiles and configure startup commands](#repair-profiles-and-configure-startup-commands)

## Launch a saved layout

Use **More → Workspaces…** to name and save your current terminal tabs. A workspace remembers tab order, split directions and proportions, the focused pane in each tab and which tab you were using. Under **Switch workspace**, search by workspace, tab, pane, profile, or SSH address. You can combine terms in any order, such as `bcon ops@buildbox` for a workspace containing a **Build console** tab and a pane on that host. Names support fuzzy matches and SSH addresses match literally. Select a workspace to bring its live window forward or reopen the saved layout. Saving a workspace associates the current window with that name.

Choose **Find workspace…** in the command palette from any tab. The picker and the Workspaces page accept the command palette's search operators. For example, `^build :2290$ !staging` finds saved layouts with a name beginning with Build and an SSH destination on port 2290, and excludes Staging. Choose **?** for syntax help or press **F1** in the picker. Use Up and Down to choose a result, Enter to switch, or Esc to return to your tab. Assign a direct shortcut under **Settings → Keyboard**.

Both search views support `is:pinned`, `is:startup`, `is:split`, `has:command` and `has:missing`. For example, `is:split !has:missing` finds layouts with a split and no missing SSH profiles. `has:command ops@` finds workspaces with at least one SSH startup command and a matching address. The search index excludes command text and working directories. A directory-only startup does not count as a command.

Choose **Manage… → Start with this workspace** to use a saved layout on ordinary launches. w11term focuses its existing window or restores the layout, even after a workspace rename. If the saved layout cannot open, w11term shows the reason and opens the fallback startup profile or terminal lab. Use **Stop opening at startup** in Manage or **Clear startup workspace** under **Settings → Profiles** to return to profile startup.

For an existing name, **Update saved workspace** shows which tab positions changed and which tab will open selected. Expand **Saved layout details** and **Replacement layout details** to compare split proportions, pane focus, SSH profiles, startup commands, and local launch settings. Choose **Replace saved workspace** to save the reviewed layout. If another window changes that workspace while the review is open, review the current layout before replacing it.

Use `w11term --switch-workspace "Admin console"` for the same behavior from a launcher. Workspaces match within the same Windows user, session, elevation level, workspace catalog and profile file. **Append in this window** adds a fresh copy of the layout to the current window. `w11term --workspace "Admin console"` always opens a new window. When multiple windows have the same workspace open, switching from one of those windows keeps its sessions selected. Switching from elsewhere lists the matching process IDs so you can choose the window yourself.

Use `w11term --workspace "Admin console" --tab-index 1` to launch only the second saved tab. Add `--skip-ssh-commands` to open SSH shells without running workspace commands. Either option works by itself. These launches leave the saved workspace and its switch target alone. `--switch-workspace` always uses the full workspace.

Choose **Manage… → Save Windows shortcut…** to save a Windows shortcut on your desktop or in another folder. Double-click it to focus the workspace if it is open or restore its saved layout. The shortcut follows workspace renames and uses the profile catalog you selected when saving it. Create a new shortcut if you move the app or profile catalog.

Choose **Open in new window** beside a saved workspace to restore its layout in a separate window within the same running instance. The source window stays open, and the new copy is registered for **Switch workspace** and **Find window…**.

To restore just one saved tab in this window, choose **Manage… → Open one tab…**. Select a tab and review its panes, SSH destinations and any startup commands. **Open selected tab** restores that split layout and its focused pane. Other tabs stay closed, so a missing SSH profile in a different tab does not block this one. If the saved layout or a selected profile changes during review, reopen the preview.

Choose **Skip SSH startup commands** to inspect a tab without launching its SSH jobs. These panes open interactive shells in their saved directories, or use their ordinary SSH profiles if no directory was set. Local programs, normal shell initialization and approved login sync still run. The saved layout is unchanged. The newly opened panes have no workspace startup command, so saving them in another workspace also leaves out those commands.

For automation, preview the second tab with `w11term-cli get-workspace --name Ops --tab-index 1`, then open it with `w11term-cli open-workspace --name Ops --new-window --tab-index 1 --skip-ssh-commands`. Indices start at zero. Omit `--tab-index` to skip SSH commands across the whole workspace. See [control commands](../../CONTROL.md).

To build a workspace without connecting first, open **Workspaces → New from profile…**. Choose the first profile, select **Start layout** and enter a new workspace name. Add more tabs or split panes before choosing **Create workspace**. Cancel leaves the catalog untouched. Existing workspaces keep their names and contents, even if another window takes your chosen name while you edit.

### Save the folders you are working in

On **Workspaces**, enter a new or existing name and choose the folder icon beside Save or Update. **Save workspace with current folders…** shows the reported paths before writing them to the workspace file. Check them before confirming, especially if you plan to export the workspace. Changing folders during review leaves the proposed paths alone. Cancel and review again to capture newer paths.

Ordinary SSH shells, PowerShell and named WSL distributions can provide folders through shell integration. Panes without a usable report, durable or game sessions, and SSH panes with a startup command keep their launch settings. If no pane qualifies, use the regular save button. Either way, profiles and running sessions stay unchanged.

Windows folders must exist when you confirm. SSH and WSL check their directories when they start. SSH shells launched with an explicit directory skip login-time dotfile and tool sync.

## Organize tabs, panes and startup actions

Choose **Manage… → Organize tabs…** to edit the saved layout without opening sessions. Pick a tab, edit its title or clear it for automatic naming, then use the arrow, pin and remove controls to arrange the layout. Pinned tabs open first. The arrows move tabs within their pin group. **Select on open** chooses the tab that will have focus when the workspace opens. The last tab must stay. **Save tab changes** checks for changes from other windows and leaves live sessions untouched. **Reset tab changes** discards the draft and keeps the editor open.

Use **+** in **Organize tabs** to add a tab without making a connection. Search by profile name or host with the same filters as the profile picker. Review the destination and choose **Add tab**. The workspace stores an SSH profile by name and looks it up on open. For a local profile it stores a copy of the executable, arguments and working directory. Adding a tab keeps the original startup tab selected unless you choose **Select on open**.

**New from profile…** and **+** also list saved SSH groups. Search by group name, member profile or SSH address and review the entire group before continuing. Filtering finds groups and keeps every member. The default **Tabs** gives each host an independent tab. To see the group in one tab, choose **Columns** for side-by-side panes, **Rows** for stacked panes, or **Grid** for three or more hosts. The first host gets focus. You can adjust the splits in **Edit panes…** before saving. The workspace remembers those profile names even if you change the group later. Opening the workspace uses the profiles as currently configured and starts independent sessions without broadcast or the group’s login limits.

To use part of a group, choose a saved recipient set such as **Fleet / Canaries**. You can search by set name or by one of its hosts and choose the same layout options as for a full group. Review the selected hosts in group order before adding them. An unavailable host outside the set does not block you. If the roster, set or a selected profile changes during review, reopen the picker to see the new targets.

Inside **Organize tabs**, choose **Edit panes…** to name a pane, change its position or choose **Focus on open**. Click a number in the layout preview or choose a pane from the list. The highlighted pane is the one being edited. When a layout is too dense for readable buttons, use the list and the position shown beside **Focus on open**. The arrows swap neighboring panes in layout order and preserve the divider proportions. Removing a pane expands its sibling to fill the space. A tab always retains at least one pane. **Cancel** discards edits to the current split. **Apply pane changes** returns to the tab editor, where **Save tab changes** writes all staged edits together.

In **Edit panes**, use the icons beside the heading to arrange the entire tab into **Columns**, **Rows** or a **Grid**. The grid appears for three or more panes and fills each row from left to right. These arrangements keep the current pane order.

To make one shell larger, select it in the preview or **Pane to edit** and choose the icon with a large left or top pane. The selected pane moves to the first position and gets 60% of the width or height. Other panes keep their relative order. Names and launch settings stay with each pane. The pane marked **Focused on open** still gets keyboard focus when the workspace starts. Adjust individual dividers before applying, or choose **Cancel** to return to the original split.

To add a neighboring pane, select the pane to divide in **Edit panes** and use **+**. Pick a profile and choose **Split right** or **Split below**. Both halves start at 50%. The editor selects the new pane so you can divide it again, while the saved focus stays on the original pane. Use **Apply pane changes**, then **Save tab changes**.

**Replace pane from profile** changes just the selected pane. Review the current source and the replacement, then choose **Replace pane**. The pane keeps its name, text size, position and focus. The old startup command, directory or session binding is removed from this pane. A running session stays connected. Use **Apply pane changes** and **Save tab changes** to keep the replacement.

For an ordinary SSH pane, choose **Startup…** next to the destination in **Edit panes**. Enter an absolute remote directory, a command, or both. A command with no directory uses the remote login directory. **Clear both** restores the profile defaults, including its starting directory. Review the destination and choose **Apply startup**, then **Apply pane changes** and save the layout. Editing never connects to the server. Commands run on restore and are stored in plain text in the workspace, so keep credentials out of them.

**Choose saved…** searches the saved command library by name or command text. It copies the selected line into the draft for review, keeping the directory you entered. You can edit the copy without changing the library. If someone edits the saved command while the chooser is open, review it again before using it. Live shell history and its reported folders are available only from the connected pane’s startup editor.

Startup settings stay bound to the SSH host, port, user and host-key alias. If the profile is missing or points to a different account, you can remove its old startup settings. Review the replacement destination before configuring a new command.

For a local pane, **Startup…** lets you browse for a Windows folder or type an absolute drive path, including a project folder you plan to create later. Clear the field to remove the saved working directory. This keeps the saved executable and arguments intact and leaves the original profile alone. If WSL uses `--cd`, that argument still selects its Linux directory.

Use the slider to set the width of the left side or the height of the top side as a percentage. Choose **50/50** to balance a split or **Rotate split** to switch between columns and rows. For nested splits, **Divider to edit** starts with the divider closest to the selected pane. Choose an outer divider to resize a whole group of panes.

## Manage and export workspaces

Choose **Manage…** beside a saved workspace to rename or remove it. A renamed workspace still switches to its existing window. Removing the saved layout asks for confirmation and leaves any open windows and sessions running. If you save a new workspace under the old name, it has its own identity.

Choose **Manage… → Pin workspace** to move a layout to the top of the unfiltered Workspaces list and the **Find workspace…** picker. Pins follow renames and are stored in the current profile catalog. Search results still rank by how well they match the query. Choose **Unpin workspace** to return the layout to alphabetical order.

In **Manage…**, choose **Duplicate…** to save the recipe under another name. The copy keeps the original tab layout and profile references, has its own identity for **Switch workspace**, and can be managed independently. Saving the copy does not open it.

Choose **Manage… → Export workspace…** to save one workspace as a JSON file. Use **Import workspace…** on the Workspaces page to review its pane sources, startup commands and local executables, then save it under a new name. Under **SSH profiles**, keep each saved name or choose a compatible profile from the current catalog. Each choice updates all panes that refer to that name. Use **Refresh SSH profiles** if you edit a profile during review. You can keep missing references for later and repair them from Workspaces. Local executable and recording paths may need adjustment on another installation. Open the imported layout separately when you want to start its panes.

Use a locally configured SSH profile for jump hosts, host-key pins or aliases, and durable sessions. An inline SSH pane uses ordinary host-key verification and keeps interactive or unauthenticated sign-in. If it named a key, agent, or saved credential, the review shows that the pane will prompt for a password. Inline dotfile and tool sync, local forwards, custom group prompts, and RustMUSH services require a local profile. Imported layouts support up to 64 tabs and 256 panes. Workspace replays read regular files and their sidecars from local drives.

Run `w11term --import-workspace "shared desk.json"` to open the same review directly. Add `--profiles PATH` to pick the profile catalog used by the review. The new window starts on Workspaces, and saving adds the reviewed layout to the catalog for a separate launch.

Use `w11term-cli import-workspace "shared desk.json"` to review the structured launch recipe offline. Repeat with the returned `--review` token and the same options to save it. [CLI workspace import](../control/workspaces.md#portable-workspace-files)

## Repair profiles and configure startup commands

If an SSH profile was renamed or removed, choose **Manage… → Repair SSH profiles…**. Choose a saved profile for each missing name you want to replace. A choice applies to every pane that refers to that name. Startup commands and durable sessions still require compatible SSH accounts. The repaired layout takes effect the next time you open it.

Existing catalogs load automatically. Saving or editing a workspace writes catalog version 2, which requires a build with workspace management support.

Each restored pane receives a new process-local control ID. SSH panes normally start a fresh shell. A saved durable pane can return to its original shell. Named profile references use the current profile settings. Ad-hoc SSH panes retain their connection options and key paths. Replay panes reference their original capture files. Workspaces are stored in `%LOCALAPPDATA%\w11term\workspaces.json`, or in `W11TERM_DATA_DIR` when set.

To give an ordinary SSH pane a startup command, choose **More → SSH & profiles → Workspace startup…**, enter a remote command or an absolute starting directory, and choose **Apply to pane**. Then save or update the named workspace. Reopening it sends the command as an SSH exec request on a fresh PTY. For example, set the directory to `/srv/game` and the command to `tail -f logs/server.log`. A directory alone starts an interactive shell there. Directory selection requires a POSIX-compatible remote shell. Clearing both fields restores the profile’s default shell.

When the connected SSH shell reports a folder for this host, **Use current folder** copies the path into **Remote starting directory** and keeps any command you typed. Review the resulting startup action before choosing **Apply to pane**. Nothing runs until you reopen the saved workspace.

Use **Choose…** beside **Remote command** to search saved commands and completed commands from this SSH login. You can search by command text, saved name or recorded directory. Only single lines up to 4,096 bytes without hidden formatting are eligible. Choose **Use recorded directory when available** to bring over the working directory from the start of that command. Otherwise the directory you entered stays in place. Review the full line in the editor before applying it. Shell history comes from the remote host, and saved workspaces store commands as plain text.

The recipe belongs to that pane in the saved workspace and is bound to its SSH host, port and user. Editing the recipe leaves the running session alone. After the client sends a startup command, a lost connection leaves the pane available for inspection. Reopen the workspace explicitly to run the command again. Directory-only shells retain their normal reconnect behavior.
