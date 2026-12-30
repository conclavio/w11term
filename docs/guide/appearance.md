# Customize colors, fonts and windows

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Tab colors, color schemes and text size](#tab-colors-color-schemes-and-text-size)
- [Fonts, accessibility and cursor settings](#fonts-accessibility-and-cursor-settings)
- [Window modes and global shortcuts](#window-modes-and-global-shortcuts)

## Tab colors, color schemes and text size

Set **Tab color** in the SSH or local profile editor to give new panes from that profile a colored dot in the tab strip. Choose from six colors or **None**. In a split tab, the focused pane supplies the color. The tab's accessible name also includes the color, and pinned tabs keep their pushpin.

Choose **More → Tabs → Tab color** or use the command palette to set a fixed color for the current tab, hide its marker, or return to **Use profile tab color**. An override follows the tab across pane focus changes and window moves. Saved workspaces, duplicate layouts, and reopened layouts retain it.

To give an SSH or local PowerShell profile its own colors, open **Settings → Profiles**, edit the profile, choose **Terminal color scheme**, and save. Choose **Follow Windows** to switch between **One Half Light** and **One Half Dark** with the Windows app appearance, including while a pane is open. You can also choose either scheme directly or keep **w11term (default)**. The schemes set the pane's foreground, background, cursor and first 16 ANSI colors. Two panes can use different schemes while sharing one SSH connection. Applications can query these colors and temporarily override them with OSC. Resetting an indexed color or a default color restores that part of the pane's current scheme. [Windows Terminal scheme definitions](https://github.com/microsoft/terminal/blob/main/src/cascadia/TerminalSettingsModel/defaults.json)

To change an open pane, choose **Panes → Color scheme** or search for **Set pane color scheme** in the command palette. The current choice is marked. Existing output and scrollback take on the new defaults, and the running process keeps its connection. Colors explicitly set by an application stay in effect until the application resets them. A reconnect in the same pane keeps your choice. Newly opened panes start with their profile's saved scheme.

In an SSH or local profile editor, set **Terminal text size** from 6 to 72 to choose the starting size for new panes. Leave the field blank to use the window's text size. **Reset pane text size** returns an open pane to its profile or window default. Display scaling and **Follow Windows text size** apply to both.

Terminal applications can request the pane's light or dark preference with `CSI ? 996 n`. w11term answers `CSI ? 997 ; 2 n` for One Half Light and `CSI ? 997 ; 1 n` for the dark schemes. An application that enables `CSI ? 2031 h` also receives a report when the effective palette changes, including when a pane follows Windows from light to dark. It can stop notifications with `CSI ? 2031 l`. The preference follows the user's selection even if an editor sets its own RGB background or requests reverse screen. [Contour theme reporting](https://contour-terminal.org/vt-extensions/color-palette-update-notifications/)

## Fonts, accessibility and cursor settings

The **More → Settings** command opens profile management, the terminal font selector and programming-ligatures toggle. The selector includes only installed Cascadia Code, Cascadia Mono, Consolas, JetBrains Mono, Monaspace-family, and Fira Code fonts. Changes apply across the window's terminal tabs and are saved automatically to `%LOCALAPPDATA%\w11term\settings.json`. `W11TERM_SETTINGS_PATH` can override that file for portable configuration or isolated tests. Settings and New Profile tabs use native controls and do not send their typing into an SSH session. The plus menu also includes the terminal lab.

Programming ligatures default to enabled for adjacent ASCII cells with matching attributes. Monaspace also enables its programming-ligature feature sets. DirectWrite shapes connected scripts even with programming ligatures disabled. Font changes recalculate cell geometry and resize existing sessions. PNG capture uses the same font and shaping settings as the live pane. [Monaspace features](https://github.com/githubnext/monaspace#code-ligatures)

The terminal follows **Windows Settings → Accessibility → Text size** by default. Changing the slider and choosing **Apply** updates the cell grid in open panes. Terminal zoom sets the base font size, and **Reset font size** restores that base before Windows scaling is applied. Turn off **Follow Windows text size** in w11term Settings for a grid sized by terminal zoom and display DPI.

In w11term Settings, choose **Default cursor style** for a steady or blinking block, bar, or underline. The choice applies in the current window and is saved for new windows. Applications can still set their own cursor style. When they reset it, the pane uses your preference again. Blinking follows the Windows caret interval.

Set **Cursor guide** to **On** for a horizontal rule at the focused pane’s live cursor row. Choose **Follow applications** to let an editor show or hide the rule with iTerm2’s `OSC 1337;HighlightCursorLine` sequence. The guide is off by default. It stays visible while the caret blinks and disappears while browsing scrollback or when the application hides the caret. [iTerm2 cursor guide](https://iterm2.com/documentation-escape-codes.html#cursor-guide)

## Window modes and global shortcuts

The More menu displays **On**/**Off** for fullscreen, mute, game mode, alternate-screen wheel keys, remote named sounds, and asset synchronization, using the active terminal’s effective settings. Terminal-only actions are disabled when a settings/form tab is selected.

Use **More → Window → Always on top** or the command palette to keep the current window above ordinary windows. The action shows its current state, works from any tab, and lasts until you turn it off or close that window. Assign a shortcut under **Settings → Keyboard**. [Windows window positioning](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos)

Choose **Enter drop-down mode** in the command palette to use the upper half of the current monitor’s [work area](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-monitorinfo). The taskbar stays clear. Switch tabs, minimize and summon the window, or press **F11** twice to visit fullscreen and return. **Exit drop-down mode** restores the original size, position and maximized state. Assign **Toggle drop-down mode** under **Settings → Keyboard** to switch layouts without opening the palette. The global summon shortcut below controls visibility independently.

Choose **Set drop-down height…** in the palette to dock a normal window or resize an existing drop-down. Pick a preset or type a whole percentage such as `37%` and press **Enter**. The picker accepts 25 through 90 and marks the current height. **Escape** leaves the layout unchanged. The chosen height lasts for this window.

Choose **Enable drop-down auto-hide** in the palette to minimize this drop-down when you switch to another app. Restore it with the taskbar or its summon key. Auto-hide stays off by default and pauses in fullscreen. Use **Disable drop-down auto-hide** to turn it off, or bind **Toggle drop-down auto-hide** in Keyboard settings. `--drop-down-auto-hide` starts a drop-down with auto-hide enabled. Pair it with `--drop-down=60` to choose a height.

Search the command palette for **Set global shortcut to summon this window…**, or open **Settings → Keyboard → Summon this window**. Assign a system-wide shortcut such as **Ctrl+Alt+F8** to bring that window forward from another app. Press it again while that window has focus to minimize it. Windows start unassigned unless launched with `--summon-key`. **Clear shortcut** or close the window to release it. Pick two modifiers or a function key with Ctrl or Alt. [Windows reserves F12](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey). If another app or window already uses the new shortcut, the previous one stays active.

Choose **More → Window → Enter focus mode** or look up the action in the command palette to hide the current window's tab strip and toolbar. The compact title bar keeps **Exit focus mode** and the Windows caption controls. Tab and pane shortcuts still work, and **F11** can toggle fullscreen independently. Focus mode resets when the window closes. Assign a shortcut under **Settings → Keyboard → Toggle focus mode**.
