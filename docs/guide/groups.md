# Create and run SSH host groups

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Create a saved group](#create-a-saved-group)
- [Review launches and recipient sets](#review-launches-and-recipient-sets)
- [Import and export host lists](#import-and-export-host-lists)
- [Choose recipients and detect prompts](#choose-recipients-and-detect-prompts)
- [Dispatch settings and canaries](#dispatch-settings-and-canaries)
- [Monitor hosts and connections](#monitor-hosts-and-connections)

## Create a saved group

For a one-time investigation, use [Find in all panes](search.md#search-across-panes) and choose **Group matching SSH panes → Open temporary SSH group**. The new **SSH group · Search results** tab checks just the matching SSH shells in this window. It reuses those sessions without starting any logins or saving a group definition.

In **SSH host group**, choose **New group**, name it, and check the saved SSH profiles to include. After creating your first group, find **New group** in **Saved group actions**. **Open group** uses the current group tab. **Saved group actions → Open in new tab** and the palette command **Open SSH group** create a named group tab. Each launch starts a fresh SSH tab for every member. Unavailable profiles are reported before any member tabs open. Uncheck a pane to pause delivery to it. **Saved group actions → Edit group** changes the saved name or members, and **Delete group** removes the saved group. Group definitions live with their profiles in `profiles.json`. Renaming a profile updates its group memberships, and deleting a profile removes it from those groups.

Choose **Duplicate group…** to save the selected group under a new name. The copy keeps its profile order, recipient sets, and roster defaults. It appears in the saved groups list and can be opened separately.

Choose **Saved group actions → Export group definition…** to save a portable JSON file with the saved group name, ordered profile names, recipient sets, and roster defaults. To use the file elsewhere, open **Saved group actions → Import group definition…** and review the matching local SSH profiles and their addresses. If a profile is missing, create it locally and choose **Refresh local profiles**. Saving adds the group to the catalog for later launch.

Use **Choose local profile…** on an imported member to map it to a differently named local profile. Search by name or SSH address. Each imported member needs a distinct local profile, and the saved recipient sets follow the mapping in their original order.

Choose **Saved group actions → Open group in new window** to keep the roster and its fresh SSH panes together in a separate window. The new window uses the group’s saved roster defaults.

To open just a subset or a recipient set in its own window, use **Saved group actions → Review group launch…** and choose new panes for the included hosts. **Open reviewed group in new window** rechecks the review before connecting. A partial roster keeps the saved group’s full membership available for future launches.

Set **Parallel SSH logins** in the launch review to limit how many fresh connections authenticate at once. The default is **Unlimited**. A queued pane shows **Waiting to connect** and can be stopped from the roster. A slot becomes available after login and opening an SSH session channel, so active shells do not count against the limit.

The server has 15 seconds to open a session channel and another 15 seconds to acknowledge terminal setup. If either stage times out, the roster reports the SSH error or retry. These limits start after authentication.

Choose **Save as default** beside the login limit to use it in future reviews and when opening the saved group directly in a tab or window.

In a saved group's roster, **Reconnect selected** uses the same saved limit. Overlapping batches in the same roster share the queue. Each queued retry keeps its original pane and can be stopped from the roster.

**Parallel SSH logins** is also available when reviewing an imported host list or adding saved profiles to a roster. A named roster starts these reviews at its saved limit. Changing the value in the review applies to this launch.

When creating or editing a group, filter by profile name or SSH address. **Check matches** and **Uncheck matches** apply to every matching profile across pages. **Move up** and **Move down** change a checked profile’s position in the full group. Fresh tabs open in the saved order.

Group tabs keep their own drafts, filters, host selections, and results. A named tab shows the panes opened for that group and panes added with **Saved group actions → Import host list…**. The scope button shows **Group panes** or **All window panes**. Open it and choose **Show all window SSH panes** to include other connections. Choosing **Show group panes only** clears checks on those other panes. **New SSH group tab** opens an independent window-wide roster with an empty selection. **SSH host group** returns to the most recently used group tab.

## Review launches and recipient sets

In a named tab, choose **Manage live panes…** from the roster scope menu to add or remove existing SSH panes. Search by profile, pane name, or SSH address, then choose **Apply membership**. Newly added panes appear unchecked for command delivery. Removing a member clears its send selection and leaves its SSH session open. These changes apply to the current tab. The same menu offers **Update saved group…** when the full saved group was opened. Review proposed additions and removals based on roster membership. The preview shows skipped panes without an available saved profile or outside the window. Reopen the group if its saved membership changed elsewhere.

Choose **Saved group actions → Add saved profiles…** to search saved SSH profiles by name or address. Check profiles and review the choice of new or matching live panes. The added panes join the live roster unchecked, and the current draft, filters, and checked hosts stay in place.

Choose **Saved group actions → Review group launch…** for a saved group to pick which hosts to open. Check individual profiles or choose a **Launch recipient set** such as *Canaries*. Each included profile offers live panes that match its settings. A single match is suggested. With several matches, choose the exact pane or open a new one. **Open reviewed group** checks the included profiles, approved connections, and selected recipient set again before opening the tab. Use **Refresh review** if any of them changes. A partial launch uses just its chosen hosts in the new roster. Use **Saved group actions → Edit group** to change the underlying saved membership.

Filter the review by profile name or SSH address to find members in a large group. **Include matches** adds matching hosts, **Skip matches** excludes them, and **Include only matches** limits the launch to their available profiles across all pages. The launch totals include every checked host, even when the filter hides it.

**Use new panes for matches** and **Reuse unique matches** apply to included profiles across every matching page. A blank filter covers all included profiles. **Reuse unique matches** picks a live pane when exactly one is available and keeps the current connection choice for other profiles.

Choose **Save as recipient set…** in the launch review to name and save the included profiles before connecting. The saved set becomes the selected set in the review and is available for future launches from the command palette.

Use **Update recipient set…** to apply the current inclusion choices to an existing set. Pick the set and review its additions and removals before confirming the update.

Use **Manage sets…** to rename or delete a saved set before connecting. Deleting a set keeps the current host and connection choices in launch review.

From a terminal, search the command palette for **Review SSH group** and the group name, or **Review SSH recipient set** with the group and set names. Press Enter to open the review with the matching hosts checked. **Open reviewed group** turns that tab into the live roster. **Cancel** returns you to the tab you came from.

In a named tab, check the shown recipients you want to keep and open **Roster actions → Recipient sets…**. Save a name such as *Canaries* or *Full fleet*. From that tab, you can also search the command palette for **Apply recipient set** and the name, then press Enter. Applying a set replaces the checks, clears the filter, and returns to the named roster. Each saved profile must match exactly one pane in that roster. If a profile is missing or ambiguous, adjust the live roster before applying the set. Applying a set leaves the command ready for a separate **Send** action.

From **Roster actions**, choose **Save selection as group…** to start a new group from the shown, checked panes. The editor preselects each available saved profile once, in roster order, and reports how many selected panes lack an available profile. Review the members and name the group before saving.

## Import and export host lists

Use **Saved group actions → Import host list…** to paste a fleet into the SSH group or choose **Open host list file…** to load it from disk. The editor accepts UTF-8 and BOM-marked UTF-16 files. Enter one saved profile name, host, or SSH address per line. Use `#` for comments and put a space before a comment following an `ssh://` address. Numeric groups such as `ops@rack<1,3>-web<03-01,07>.example:2222` expand left to right, preserving zero padding and the order written. A list can expand to 64 entries. [Polysh host syntax](https://github.com/innogames/polysh/blob/master/tests/test_host_syntax.py)

Host-only entries can reuse a unique saved profile or use the default SSH user from the form. New addresses use the authentication selected in the form and the usual host-key prompt. Select **Preview hosts** to see the expanded addresses, saved profile matches, duplicates, and ambiguous entries. Checked targets default to new panes. A matching open connection can be selected by pane, or **Reuse unique matches** can select the single eligible match for each checked entry. Confirm the reviewed choices to use that mix of existing and new SSH panes. Use **Save selection as group…** afterward for targets backed by saved profiles.

Choose **Save checked hosts as group…** in the import preview to keep the checked entries for future use. Enter a group name and review the suggested names for profiles created from one-time addresses. The group and new profiles save together, using the authentication settings from the import. Saving returns to the group view without opening any SSH connections.

Choose **Roster actions → Export host list…** to preview the addresses of the checked panes shown in the roster. Copy the list or save it as UTF-8 text with one `user@host:port` per line. Repeated endpoints appear once. Paste the addresses into **Saved group actions → Import host list…** or pass a hostname or IPv4 list to `polysh --hosts-file=ssh-hosts.txt`. w11term can reimport the bracketed IPv6 entries. Configure authentication and jump hosts in the receiving client. [Polysh hosts-file option](https://github.com/innogames/polysh#options)

Choose **Saved group actions → Export saved group hosts…** to share a saved group before connecting. In a launch review, **Export included hosts…** previews every included profile in saved order, including hosts hidden by the filter. Both actions offer the same address-only clipboard and file export.

## Choose recipients and detect prompts

Choose **More → SSH & profiles → SSH host group** or search for it in the command palette to submit one shell command to selected SSH panes across this window’s tabs. Each target shows its profile or pane name, SSH address, and prompt state. A fresh OSC 133 or OSC 633 prompt with start and input markers reports **Ready**. The bundled Bash and Zsh integrations emit these markers. Typing into a pane uses its prompt until the shell reports a fresh one. Select one or more targets, enter the line, and choose **Send to _n_ hosts**. Each result reports whether the command reached that SSH channel. Use **Focus pane** to read its output or respond to an authentication prompt.

When w11term sees a command start, the pane waits for an explicit end for that command and a fresh prompt before group sends resume. A prompt redraw or terminal reset can occur while a command is still running. Readiness reflects the shell's reported state. If a shell integration omits command ends, use the pane interactively and reconnect after updating the integration.

For an appliance SSH shell, set **SSH group prompt regex** in its profile and open a new pane from that profile. For example, `rack-[12]>>` matches the visible prompt on either rack. The regex matches the full line up to the cursor with trailing spaces removed. A fresh match reports **Ready · prompt match**, and the next match after a submission reports **Prompt returned · exit status unavailable**. Inspect the pane for command output. OSC 133 and OSC 633 take precedence when present. Choose a pattern specific to the prompt because matching output can also mark the pane ready.

Choose **Prompt setup…** on a connected host’s roster row to copy the Bash, Zsh, or Fish integration and open the pane to paste and run it. For an appliance, **Apply to pane** changes its prompt regex immediately and keeps the setting for reconnects in that pane. A blank regex disables matching. The pane waits for a freshly printed matching prompt after a change. Use the profile field to set the default for new panes.

Use **Host filter** to find SSH panes by profile, pane name, or address. **Select shown** and **Deselect shown** change the visible rows. The filter preserves hidden selections and scopes **Send** and **Interrupt selected** to the shown hosts. Prior submission results remain visible.

Turn on **Use wildcards** for a list such as `web-[01][0-9], db-??, !*-canary`. Patterns match whole hostnames, SSH addresses with or without ports, pane names, or profile names. Separate patterns with commas. Use `*` for any number of characters, `?` for one character, brackets for sets or ranges, and `!` before a pattern to exclude matching hosts. Use `*, !*-canary` to include every host except canaries. A backslash escapes a special character. Matching ignores case. An incomplete pattern keeps the target list empty until you fix it.

The command bar above the host filter shows how many selected, visible hosts are ready. The Send button shows the recipient count, and its adjacent **Send options** menu offers recording and alerts. From **Roster actions**, choose **Select only ready shown** to check visible hosts with a fresh shell marker or a configured prompt match and uncheck the other visible hosts. The selection stays in place as prompts change. Review the recipients before choosing **Send**.

## Dispatch settings and canaries

Expand **Dispatch settings** to configure readiness, parallelism, pacing, expiry, and canary behavior. The collapsed header shows the active non-default settings. The adjacent **Preview send order** button shows how the current draft would run.

Turn on **Require all recipients ready** to wait for every visible, checked host to have a fresh prompt before **Send** or **Send and record** becomes available. Choose when to send once they are ready. The app checks every prompt again before dispatch, and each pane reports its own delivery outcome.

Set **Parallel SSH commands** to run a submission in batches. The default is **Unlimited**. With a limit, the results show queued hosts and the next host gets a slot when an earlier command settles. A queued command still needs the original verified prompt. **Cancel queued commands** withholds the remaining sends while active commands continue.

With a parallel limit, send interval, or expiry, turn on **Stop queue on failure** to withhold the remaining commands as soon as a host settles without a confirmed zero exit status. Active commands continue. **Save roster defaults** remembers this choice for a named group.

Use **Preview send order** to see how the checked, visible hosts will be dispatched. Queues with a parallel limit, pacing, or expiry follow the current roster sort, with a chosen canary promoted to the first send. Immediate unlimited sends use tab order. The preview shows unavailable hosts and the concurrency that applies after canary approval. For these queues, select **Earlier** or **Later** to move a ready host in the next run. **Use roster order** clears the draft order. Sending uses that order for the submitted queue and starts the next draft in roster order.

Set **Time between sends** to leave a minimum gap between dispatches within each run. The first host can start immediately. Later hosts still need a free parallel slot and any required canary approval. **No delay** is the default.

Set **Expire unsent commands** to cap how long the current run can wait to dispatch. The timer starts on submission and keeps running during pauses and canary approval. When it expires, queued hosts are withheld and active commands can finish. **Never** is the default.

Use **Pause queue** to hold unsent commands while you inspect results. Active commands continue, and stop-on-failure still applies. **Resume queue** rechecks the original prompts before sending again. Use **Skip host** on a queued result to remove just that recipient. The remaining queue keeps its limits and canary approval requirement. Skips are counted separately from failures.

Choose a **Canary host** from the checked recipients to run on that shell first. It needs a fresh OSC 133 prompt and at least one other ready recipient. After a confirmed exit 0, inspect the result and select **Approve remaining hosts** to continue at the chosen concurrency. If the canary fails or its exit status is unavailable, the remaining commands are withheld. Check **Notify when canary finishes** before sending to get an Attention Inbox entry that opens the exact run when the canary succeeds or needs attention.

## Monitor hosts and connections

Use the host-state dropdown to show ready shells, disconnected panes, or another current state. The state filter combines with the name or wildcard filter and keeps checks on hidden hosts. Sending and other actions on checked hosts use the visible selection.

The live state count summarizes every host matching the name or wildcard filter. When a state filter hides hosts, the summary shows how many are visible out of the matching total.

The roster shows **Connecting** while the first shell opens and **Reconnecting** during a retry. Automatic retries show their attempt number. These states are available in the host-state filter and the copied roster.

Filter by **Connection failed** to find panes whose SSH attempt ended with an error. Each failed row shows a short diagnostic and offers **Reconnect** when the pane can restart.

Choose **Stop selected SSH attempts** to stop connecting, signing in, or retrying for the checked hosts shown by the roster. The command palette also offers **Stop pending SSH connections**. A stopped pane keeps its scrollback and can be reconnected explicitly.

Choose **Notify when logins finish** to watch the currently checked, shown SSH attempts. When all of those attempts settle, the Attention inbox gets one entry with the connected, failed, stopped, and closed counts. Select it to return to the roster. **Cancel login notification** disarms the watch.

Choose **View login results** beside a login alert for each watched host's address, original outcome, and any failure message. A later reconnect leaves the original report intact. Open a pane from the report while that pane is still available.

Use **Copy login report** or **Save login report…** to share the captured results as plain text. Saved reports use UTF-8.

Use **Review failed logins** to see which failures from the report can still be retried. Confirm to reconnect the listed panes through the roster's login queue. If a pane has already reconnected or the eligible hosts change, review the remaining hosts again.

Choose **Close ended SSH panes…** to review and close checked, visible panes whose connection has ended. Closing discards their scrollback. Panes in pinned tabs, panes with unsaved SFTP drafts and panes that reconnect before confirmation stay open. The command palette offers **Review close for ended SSH panes**.

Choose **Open next SSH prompt** to open the first pending host-key or sign-in prompt in the displayed roster. The button shows how many visible hosts are waiting and follows the roster filters and sort order. Select the group tab to return to the roster.

Choose **Show last command output** under **Roster display** to see the exit status and a short excerpt from each visible host’s latest completed shell capture. **Open history** opens that capture in the host’s command history. The preview uses the current SSH connection and hides during authentication and alternate-screen applications.

Choose **Show current terminal line** under **Roster display** to see the bottommost text line in each shown host’s live screen, including shells without integration. The preview masks concealed cells and hides during authentication and alternate-screen applications. When a preview is on, its menu entry changes to **Hide**.

Choose **Roster actions → Copy shown roster** to copy a plain-text status report. It includes every host shown by the current filters, its check state, SSH address, pane ID, and connection or prompt status.

Use **Sort SSH roster** to display hosts in tab order, alphabetically by label, checked first, or with hosts needing attention first. The copied roster follows the display order. Command dispatch and `POLYSH_RANK` use tab order.

In a named SSH group tab, choose **Save roster defaults** from the roster scope menu to remember its sort order, output previews, readiness requirement, parallel command limit, send interval, and queue expiry. These defaults apply when you open the group again and travel with exported group definitions.

When an SSH shell has exited or its connection attempts have ended, use **Reconnect** on its roster row or **Reconnect selected** for checked hosts shown by the filter. Each attempt starts a fresh SSH login in the same pane with its scrollback and selection intact. Previous submissions stay available, and the replacement shell needs a fresh prompt before it can receive another group command.

Choose **Disconnect selected…** to review the connected, checked shells shown by the roster filters. Confirm to end those shells and keep their panes, scrollback, and selection. A changed connection or selection requires a fresh review. Use **Reconnect** when you want to start a new shell.

From an SSH group tab, open the command palette to copy the shown SSH roster, open the next sign-in or host-key prompt, reconnect selected hosts, or review a disconnect. These commands follow the current roster filters and apply the same recipient and connection checks as the roster buttons.

Choose **Find SSH host in group…** from the command palette to search the shown hosts by pane name, title, profile, or SSH address. Try `bld :2222$ !staging` to find a host with a name matching the abbreviation for Build and an SSH address on port 2222, while excluding Staging. Press **F1** or choose **?** for search syntax. The picker follows the group’s live filters and shows a preview. Press **Enter** to focus a host or **Esc** to return to the roster.

See also [Control SSH host groups and runs](../control/groups.md).
