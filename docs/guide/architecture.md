# Terminal implementation and compatibility

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Architecture](#architecture)
- [Current boundaries](#current-boundaries)
- [Control and SFTP limits](#control-and-sftp-limits)

## Architecture

- `terminal.rs`: pinned WezTerm VT engine adapter, keyboard encoding, immutable screen snapshots, and protocol tests. Kitty's full input encoder comes from `wezterm-input-types`; `Terminal::key_down` alone does not implement that protocol.
- `session.rs`: a dedicated terminal thread with its own Tokio runtime. Output has a bounded queue and bounded batches; immutable snapshots replace the previous frame rather than accumulating render work. Replies and keystrokes return to SSH.
- `ssh/transport.rs`: embedded `russh` transport, host verification, private authentication prompts, automatic reconnection, remote PTY, shell, and resize messages.
- `keys.rs` / `prompts.rs` / `enroll.rs`: DPAPI-protected Ed25519 device keys, private native challenges, and verified Rustmush key enrollment/revocation.
- `assets.rs` / `sound.rs`: bounded, hashed SFTP asset synchronization and names-only sound playback outside the parser/UI threads.
- `events.rs` / `recorder.rs`: cursor-based event journals and output-only VT captures with replay geometry.
- `window_state.rs`: per-profile native placement/grid persistence and reversible fullscreen.
- `sftp.rs`: reusable SFTP v3 subsystem on each pane's existing SSH connection; streaming get/put, directory and file handles, metadata, links, and advertised OpenSSH extensions through `w11term-cli sftp`. See [the control API](../../CONTROL.md) for commands and JSON schemas.
- `options.rs` / `profiles.rs`: CLI, saved profiles, relative key paths, and atomic profile creation.
- `tabs.rs`: stable tab identities, selection, closing, and reorder validation.
- `renderer.rs`: DirectWrite layout cache and Direct2D/Direct3D rendering. Whole images are cached on the GPU and their per-cell source regions are drawn from that cache. Repainting is demand-driven.
- `native_drawing.rs`: a small, documented COM ABI adapter between the Windows binding versions currently used by Canvas and the `windows` crate. It adds color-glyph rendering and source-rectangle image drawing.
- `appearance.rs`: installed-font filtering and per-user font/ligature preferences.
- `interaction.rs` / `clipboard.rs`: interaction preferences, stable-row selection, safe link detection, and a focus-independent plain-text Windows clipboard service with OSC 52 integration.
- `search.rs`: bounded literal matching across soft wraps, Unicode cell-coordinate mapping, match navigation, and OSC 133 prompt navigation. Search runs on the terminal worker and passes only immutable summaries and visible highlights to the UI.
- `app.rs`: native title bar, tab strip, profile flyout/form, appearance Settings, and a shared active-terminal renderer. Frame subscriptions are cancelled and rearmed when the active tab changes.
- `input.rs`: a UI-thread-local input bridge because Reactor 0.100 does not expose the necessary raw keyboard events. It routes terminal input to the active session, releases held keys on the old session before switching, and removes its terminal target for native form/Settings pages. Native popup windows are excluded from interception.

## Current boundaries

Synchronized output (`CSI ? 2026 h` / `CSI ? 2026 l`) commits text and image pixels
together. Parsing, replies and input continue during a hold; a missing end marker
expires after 150 ms. `get-text`, screenshots and `wait-for-text` observe committed
frames. Capture queries and no-op input do not publish another frame. Oversized or
invalid image resources are skipped without disabling a tab, and visible textures
are retained when the GPU budget is full.

Each terminal transport allows up to 1,024 pending automatic replies and 256 KiB
of reply data. If the reader falls behind, the terminal skips new replies that
would exceed either limit. Keyboard, mouse and paste input still use the
ordered transport queue.

The local control pipe uses a protected user/SYSTEM DACL and an explicit mandatory
integrity label matching its process. Lower-integrity clients are rejected; the CLI
also verifies the connected server's PID and user. Run the CLI at the same integrity
level as the GUI. The opt-in elevated regression is
`cargo test --lib native_high_server_refuses_medium_integrity_client -- --ignored`
from an administrator terminal; ordinary tests exercise medium/low isolation.

This is a runnable foundation, not complete terminal conformance or a kitty/Ghostty performance result.

- ANSI/DEC behavior, primary/alternate screens, scrollback/reflow, 256/true color, wide and combining text, basic mouse reporting, bracketed paste, and negotiated kitty key encoding are connected.
- SSH apps using SGR pixel mouse mode (`CSI ? 1016 h`) receive Kitty-compatible pointer-leave reports when the pointer leaves their pane. This lets a TUI clear its hover state when the pointer crosses into a split or moves onto window controls. Captured mouse gestures finish in their original pane. [Kitty mouse-leave protocol](https://sw.kovidgoyal.net/kitty/misc-protocol/#reporting-when-the-mouse-leaves-the-window)
- SSH apps can set, push, pop and query mouse pointer shapes with Kitty `OSC 22`, including the text, hand, crosshair, wait and resize cursors. The mouse uses the hovered pane's shape with independent primary and alternate screen stacks. Windows uses native cursors for the supported names, including several xterm aliases. Capability queries report `0` for `alias`, `copy`, `vertical-text`, `zoom-in` and `zoom-out`. [Kitty pointer protocol](https://sw.kovidgoyal.net/kitty/pointer-shapes/)
- SSH games and TUIs can subscribe to pane size changes with `CSI ? 2048 h`. Each enable immediately returns `CSI 48 ; rows ; columns ; height_px ; width_px t`. Further reports follow changes to the text area, including a pixel-size change with the same cell grid. The dimensions exclude the tab bar, padding and status line. `CSI ? 2048 l` stops reports for that pane. [In-band resize protocol](https://gist.github.com/rockorager/e695fb2924d36b2bcf1fff4a3704bd83)
- iTerm2’s `OSC 1337;ReportCellSize` reports cell dimensions in Windows device-independent pixels and includes the monitor scale, such as `1.25` at 125%. Applications can multiply by the reported scale to recover physical pixels, or query them directly with `CSI 16 t`. [iTerm2 cell-size report](https://iterm2.com/3.6/documentation-escape-codes.html#report-cell-size)
- When an SSH editor saves the shell’s title on entry and restores it on exit, the pane picker and `w11term-cli get-text` show the restored title. Scripts can follow window title changes with `w11term-cli events`. w11term supports xterm’s icon and window title stack, including its ten directly addressable slots and the stack-depth query. [xterm title operations](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [ncurses alternate-screen sequences](https://invisible-island.net/ncurses/terminfo.src.html#tic-xterm+alt+title)
- The terminal displays kitty, sixel and iTerm images. Kitty supports timed or client-selected animation frames, Unicode placeholders and relative placements. `kitten icat --clear` clears visible images, and `kitten icat --clear-all` also clears named images from scrollback on the active screen. The [graphics audit](../graphics-audit.md) documents reference fixtures, GPU cache eviction, transfer budgets and protocol coverage.
- Kitty's `OSC 66;w=…;text` assigns a run one to seven grid columns at normal scale. Set `s=2` through `s=7` to scale the width and height together. Set `n=1:d=2` to draw half-size ink within the allocated cells, with `v=1` for a subscript or `v=2:h=2` for centering. The cursor-position probe reports width and scale support. In primary scrollback, text reflows around scaled rectangles on resize. Rectangles too large for the new grid are discarded. [Kitty text sizing](https://sw.kovidgoyal.net/kitty/text-sizing-protocol/)
- Shell integrations can use Kitty's [`CSI 22 J` screen archive](https://sw.kovidgoyal.net/kitty/misc-protocol/#an-escape-code-to-move-the-contents-of-the-screen-into-the-scrollback) to keep the current screen's text and images in scrollback while leaving the cursor in place.
- Kitty's [`CSI Ps + T` reverse scroll](https://github.com/kovidgoyal/kitty/blob/master/kitty/screen.c#L2677-L2709) pulls recent history back into a full-width primary scroll region that starts at the top. Omit `Ps` to restore one row. If the request exceeds the available history, the remaining scroll uses blank rows.
- Kitty indexed-color images use the pane's current palette. Charts and other static images sent as `f=8` or `f=16` follow OSC color changes and Windows theme changes without a retransmission. `f=16` also carries per-pixel opacity. [Kitty indexed color](https://sw.kovidgoyal.net/kitty/graphics-protocol/#indexed-color-data)
- DirectWrite shapes text runs with matching attributes and supports italic, color emoji and five underline styles with independent decoration color. Bidirectional ordering uses the terminal's row direction with a left-to-right default. Selection, search highlights, URL hit testing and cursor placement share the displayed cell map. Copy and control-pipe text retain logical order. Each physical row resolves independently, including soft-wrapped rows. Scaled Kitty text keeps its columns across all rows it spans, with bidirectional ordering applied separately on either side. The replay fixture exercises mixed Hebrew and digits, Arabic joining, a Devanagari conjunct, italic and underline styles. [Replay fixture](https://github.com/conclavio/w11term/blob/main/tests/fixtures/complex-text.vt)
- Applications can save and restore private terminal settings with XTSAVE and XTRESTORE, including bracketed paste, cursor visibility, mouse reporting, and the active screen buffer. XTPUSHSGR and XTPOPSGR save and restore text styling in nested scopes. XTREPORTSGR reports the styling shared by a rectangle on the active screen. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Applications can temporarily change colors and then restore them with the xterm palette stack. `CSI # P` saves the current overrides and `CSI # Q` restores them. The stack supports ten numbered slots and the `CSI # R` position report. Inherited colors follow the current pane scheme, including a Windows light or dark theme change. Restoring the palette also refreshes existing indexed kitty images. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [XTerm palette stack implementation](https://github.com/ThomasDickey/xterm-snapshots/blob/master/misc.c#L7938-L8015)
- `OSC 17` and `OSC 19` set the selection background and foreground for a pane. Reset either color with `OSC 117` or `OSC 119`. Selection colors apply to the live mouse or keyboard selection, and copied text stays plain. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Kitty's `OSC 21` can set, reset, or query up to the full 256-color palette in one message, along with the pane's foreground, background, cursor, selection and visual bell colors. Empty cursor colors follow pane foreground and background, and empty selection or bell colors use the normal UI effects. Transparency slots report as unsupported in the opaque Windows surface. `OSC 30001` and `OSC 30101` share the xterm palette stack. [Kitty color control](https://sw.kovidgoyal.net/kitty/color-stack/)

- DEC single-width, double-width, and double-height line renditions work in live panes and PNG captures. Doubled rows use half the normal columns for text, cursor addressing, and selection.
- Applications can mark a label or field as protected with DECSCA and use DECSEL, DECSED, or DECSERA to erase surrounding text. Selective erase preserves protected graphemes and the existing cell and line renditions. The protection flag follows a cell through scrolling and reflow. [VT510 Programmer Information](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Applications can fill a screen rectangle with DECFRA or clear it with DECERA. Fill uses the active character set and rendition. Erase clears the cell rendition and protection. Both keep the cursor and line rendition. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- Applications can copy a text rectangle within the active screen with DECCRA. Overlapping copies preserve the original source text and cell styling. The destination keeps its line rendition, and the cursor and Kitty image placements stay in place. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- Applications can change or toggle visual attributes with DECCARA and DECRARA. DECSACE switches between a wrapped range and an exact rectangle. These operations preserve text, color, protection, and image placements. The active pen and cursor position are unchanged. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- DECIC and DECDC insert or delete columns from the cursor's column through the right scrolling margin. They affect every row in the scrolling region and keep independent Kitty placements in place. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- DEC back and forward index (`ESC 6` and `ESC 9`) move the cursor by one column. At the corresponding horizontal margin inside the scrolling region, they shift text by one column and keep the cursor on the margin. [VT420 Programmer Reference Manual](https://vt100.net/mirror/mds-199909/cd3/term/vt420rm2.pdf)
- ECMA-48 horizontal scrolling (`CSI Ps SP @` and `CSI Ps SP A`) shifts the scrolling region left or right from its left margin. It follows xterm's cursor-in-region rule, keeps the cursor still, and preserves independent Kitty placements. [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [XTerm implementation](https://github.com/ThomasDickey/xterm-snapshots/blob/master/util.c#L1075-L1185)
- Applications can overline text and spaces with SGR 53 and clear the overline with SGR 55. The stroke follows the foreground across the full width of each grapheme. Underlines can use their own color at the same time. [ECMA-48, §8.3.117](https://ecma-international.org/publications-and-standards/standards/ecma-48/)
- Applications can swap the pane's default foreground and background with DEC reverse-screen mode (`CSI ? 5 h`), restore them with `CSI ? 5 l`, and query the current mode with `CSI ? 5 $ p`. Explicit RGB and indexed colors keep their values. SGR 7 still swaps the colors of an individual cell. Pane previews and PNG captures use the same colors as the window. [Xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Applications can select a blinking or steady block, underline, or bar with DECSCUSR, or toggle blinking on the current shape with `CSI ? 12 h` and `CSI ? 12 l`. An editor can query the current style with DECRQSS and restore it on exit. A focused pane fills the application block cursor and draws the character in the cursor's text color. Other panes show the block as an outline, so you can see which split has keyboard focus. A blinking cursor in the focused terminal follows the Windows caret interval. Disabling caret blinking in Windows keeps it steady. Pane previews and control-pipe PNGs use the outlined block throughout its blink cycle. [Cursor-style sequences](https://ghostty.org/docs/vt/csi/decscusr) · [Windows caret timing](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getcaretblinktime)
- CTC (`CSI Ps W`) can set or clear a horizontal tab stop and clear the shared table. DECST8C (`CSI ? 5 W`) restores stops at columns 9, 17, 25 and onward. Forward and backward tabbing use the installed stops and clamp at the line limits. [ECMA-48](https://ecma-international.org/publications-and-standards/standards/ecma-48/) · [DEC VT510 programmer reference](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Applications can save horizontal tab stops with a DEC presentation-state query (`CSI 2 $ w`). w11term replies with the current one-based columns in a DECTABSR report. The application can later restore the saved list with `DCS 2 $ t … ST`. [DEC VT510 programmer reference](https://vt100.net/mirror/mds-199909/cd3/term/vt510rmb.pdf)
- Remote programs can query the current text attributes with the DECRQSS rendition request (`DCS $ q m ST`). The reply describes the style that newly printed text would receive at that point. For example, Vim sets a curly underline, queries the rendition, and resets it in a single write. w11term returns `0;4:3m` for that query. [Vim’s undercurl probe](https://github.com/vim/vim/blob/master/src/term.c#L5184-L5191) · [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- Windows input methods compose at the focused pane's caret. Committing sends the composed text once. The UI Automation Text and Text2 patterns expose the current viewport, selection and caret to assistive technology. See [IME behavior and manual checks](../ime.md).
- When output scrolls a screen reader's text range out of view, its UI Automation client can bring the retained range back to the top or bottom of the focused pane. This preserves the selection and keyboard focus.
- Screen readers can search a word that wraps onto the next row. Line navigation follows the displayed rows, and paragraph navigation follows hard line breaks. A wrapped selection reports a separate bounding rectangle for each visible row it covers.
- Keyboard tests exercise press, repeat, release, game-mode repeat suppression, keypad functions and alternate physical positions for printable keys.
- The [workspace and SSH roadmap](../terminal-workspaces-roadmap.md) covers native splits, a graphical SFTP drawer, durable remote sessions, terminal fidelity and accessibility, local PowerShell via ConPTY, and subsequent RustMUSH features.

## Control and SFTP limits

Control requests have separate ordinary-command and long-poll capacity. Overload
returns a JSON `busy` error; that request was not executed. `sftp get` accepts
`--max-bytes N` to cap a scripted download. Cancelling an SFTP caller does not
invalidate unrelated handles; transport errors and actual operation timeouts do.
