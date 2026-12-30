# Configure player profiles, keyboard and sound

[All guides](../README.md) · [CLI reference](../../CONTROL.md) · [w11term](../../README.md)

- [Player profiles](#player-profiles)
- [Device keys and audio](#device-keys-and-audio)
- [Player configuration example](#player-configuration-example)

## Player profiles

Dropped transports reconnect in the same tab, with 1/2/4/8/10-second backoff. In an SSH profile, use **SSH retry window (seconds)** to set the total time for automatic retries, including login and shell setup. The default is 300 seconds. The retry window resets after the new shell stays connected for 30 seconds. An open pane keeps the policy it started with. Clear **Reconnect after a network interruption** to disable automatic retry. In JSON, set `"reconnect_window_seconds": 45` inside `player`.

Permanent authentication/trust errors and normal remote process/channel closure stop retrying. Input while disconnected is discarded; raw control writes and SFTP operations fail explicitly instead of being replayed. The latest grid is applied to the new PTY, terminal protocol state resets, and primary scrollback remains. The client returns to the server's prompt; it never sends `BOARD` or replays game commands automatically. Every SSH shell requests `COLORTERM=truecolor`.

In an SSH profile, set **SSH keepalive interval (seconds)** and **Unanswered keepalives allowed** to control when an unresponsive link is dropped. The defaults are 5 seconds and two unanswered probes. An interval of zero turns off the probes. Open a new connection to use an edited policy. In JSON, use `"keepalive": {"interval_seconds": 15, "max_unanswered": 3}`. OpenSSH import reads `ServerAliveInterval` and positive `ServerAliveCountMax` for the destination and each jump host. When just one directive is present, the other uses its OpenSSH default. [OpenSSH server-alive settings](https://man.openbsd.org/ssh_config#ServerAliveInterval)

Set **SSH connection timeout (seconds)** to limit how long a new connection waits for an endpoint. The same budget covers opening the TCP connection or jump channel and completing the SSH key exchange. The timer pauses for first-time host key approval and ends before user authentication. Leave the field blank to use w11term's default limits of 15 seconds to open the connection and 300 seconds for the handshake. In JSON, set `"connect_timeout_seconds": 20` on the destination or an entry under `proxy_jump`. OpenSSH import applies each endpoint's `ConnectTimeout`. A value of zero or `none` uses w11term's default limits. [OpenSSH connection timeout](https://man.openbsd.org/ssh_config#ConnectTimeout)

After key exchange, each jump host and the destination get a separate 60-second budget for SSH authentication exchanges and Windows SSH agent calls. Time spent at a password, passphrase, or verification dialog is outside that budget. A stalled exchange ends the attempt and names the stage that timed out.

Applications that negotiate the [kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) can distinguish keypad Enter and Num Lock-off navigation from the main Enter and navigation cluster. With disambiguation enabled, printable keypad digits and operators still type the text produced by the active Windows layout. Report-all mode identifies the physical keypad function, including a localized decimal key, and reports associated text when requested.

Applications that request alternate keys can also recognize shortcuts by their physical position on a standard US PC keyboard. For example, Ctrl+с on a Russian layout can report both Cyrillic `с` and the physical `c` key. The application chooses which identity to bind. Ordinary text follows the active Windows layout. [Kitty alternate key reporting](https://sw.kovidgoyal.net/kitty/keyboard-protocol/#key-codes)

Programs using xterm's `modifyOtherKeys` can select levels 0–3 with `CSI > 4 ; level m`. Level 2 distinguishes Ctrl+I from Tab, and level 3 also reports unmodified keys. With the default format, Ctrl+I at level 2 sends `CSI 27 ; 5 ; 105 ~`. Select `CSI > 4 ; 1 f` to receive `CSI 105 ; 5 u` instead. Query the active level and format with `CSI ? 4 m` and `CSI ? 4 g`, or view them in the Terminal inspector. Function, cursor and physical keypad keys retain their existing encodings. Kitty negotiation takes priority while active. [Xterm keyboard controls](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) · [Xterm modified-key examples](https://www.invisible-island.net/xterm/modified-keys-us-pc105.html)

Game mode suppresses held-key repeats while preserving the initial press and final release. Normal terminal mode sends negotiated kitty repeat event type 2 and release type 3. The More menu toggles game mode and mute for the active saved profile. **F11** or the More menu toggles borderless fullscreen. Normal window size and position are remembered per profile in `%LOCALAPPDATA%\w11term\windows.json`, clamped to the current monitor on restore. Explicit launch `--cols`/`--rows` takes precedence. The status bar displays columns × rows throughout resizing.

Opening or switching tabs keeps the current window size and position by default, including when you return from a tool such as the syscall trace viewer. A new window still restores its launch profile’s saved placement. To restore each host’s saved size and position as you switch tabs, enable **Settings → Interaction → Restore window size and position on tab switch**. Explicit grid requests still resize the window.

Alternate-screen wheel-to-arrow compatibility is disabled by default in game mode.
`player.alternate_scroll` defaults to `null` (follow game mode); set it to `true` or
`false` to override that policy. The connect form and More menu expose this setting.
Application-requested wheel reports still pass through, Shift keeps the local
override, and alternate-screen history remains the remote application's job.
The bundled `play-6789` and `play-6792` profiles explicitly disable wheel-generated
arrow keys.

## Device keys and audio

The wizard generates Ed25519 device keys in process, stores them under `%LOCALAPPDATA%\w11term\keys`, encrypts private bytes with current-Windows-user DPAPI, and restricts the private file ACL to that user and SYSTEM. The machine name becomes the public comment. Only the public line can be copied by the wizard. These protected files are w11term-specific; OpenSSH cannot read them directly. For a generic host, append the copied public line to `~/.ssh/authorized_keys`.

For a Rustmush profile, select the Rustmush checkbox, generate a device key, and sign in with a password. Once at the game command prompt, choose **More → Game → Enroll this device**. It sends `@sshkey/add`, reads a fresh `@sshkey/list`, and changes future profile authentication to the key only after verifying the exact SHA256 fingerprint. The confirmation shows that fingerprint. **Forget this device** revokes that fingerprint, verifies the server listing, and returns the profile to password authentication. The encrypted local key remains available for reenrollment. `account+character` usernames pass through unchanged. Account creation stays in the server's welcome flow. Do not concurrently drive the same pane while enrollment is running.

BEL and names-only OSC 440 sounds support per-profile mute, `system`/`off`/named bells, and verified asset packs fetched over the existing SFTP connection. The complete server contract—including OSC bytes, manifest limits, and Hello fields—is in [Game client protocol v1](../game-client-protocol.md). Sprite/font/help assets are cached without installing or executing them. Set `W11TERM_DATA_DIR` to redirect keys, assets, and window placements for portable configuration or isolated tests; appearance settings retain their own override.

Repeated bells in the same pane play one sound and share an unread Attention Inbox entry such as **Bell ×19**. A two-second pause or a new connection starts another burst. Visual outlines use the separate cooldown below. The control pipe still reports every bell individually.

Turn on **Settings → Interaction → Show a visual bell** to briefly outline the pane that rings in the foreground window. The outline works with audio muted, leaves focus where it is, and appears at most once per second per pane. Bells from hidden panes still appear in the Attention Inbox. The setting is off by default and is stored as `"visualBell": true` under `interaction`.

Remote named sounds and automatic asset fetching follow the profile's game/rustmush
mode unless `player.remote_sounds` / `player.sync_assets` explicitly override it.
The connect wizard and tab menu expose both controls. Ordinary SSH profiles default
them off; the bundled play profiles explicitly enable them. BEL remains independent.

## Player configuration example

Example optional profile settings (all fields may be omitted):

```json
"player": {
  "reconnect": true,
  "game_mode": false,
  "alternate_scroll": null,
  "rustmush": false,
  "mute": false,
  "bell": "system",
  "sync_assets": null,
  "remote_sounds": null,
  "device_key": null
}
```
