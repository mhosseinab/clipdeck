# Settings QA

Status of every Settings control, from the QA pass on the GPUI app.
"Verified" means exercised on Linux (Xvfb, release build) or by a unit
test that drives the real code path. Everything under **Untested** still
needs a pass on a real desktop before it can be called working.

## Verified

| Setting | How |
| --- | --- |
| Capture clipboard on/off | Live: capture recorded when on, not when off |
| History limit | Live: limit 2, four captures keep the newest two; unit: cap 1,000,000 |
| Sync folder | Live: capture appended to `clipdeck-sync.jsonl` |
| Hooks, On copy | Live: a `cat > file` hook runs on capture (§2.6); unit: on overlay copy |
| Hooks, On stack paste | Unit: `stack_pop` emits the paste hook |
| Launch at login (Linux) | Live: `~/.config/autostart/clipdeck.desktop` written at start |
| Ignored apps (Linux X11) | Live: xterm focused, `excludedApps = ["xterm"]` skips the clip; source app recorded as `XTerm` |
| Ignore confidential clips | Unit: transient-rules fixture cases |
| Paste stack order | Unit: FIFO/LIFO pop order |
| Always copy as plain text, plain text apps | Unit: `paste_is_plain` (explicit, setting, target-app match) |
| Theme, Save / Revert / Back | Unit: draft lifecycle |
| Shortcut recording | Unit: accelerator mapping, grab released while recording |
| Show site icons (link previews) | Unit: origin parsing, 512 KiB cap, ICO/PNG only, bounded cache, local HTTP fetch |
| All sections render | Frame dumps of all eight sections |

## Untested (come back to these)

| Setting / control | Platform | Why untested |
| --- | --- | --- |
| Copy sound, paste-stack sound | macOS (`afplay`), Windows (PowerShell `SoundPlayer`) | No macOS/Windows machine; Linux players not installed in CI container |
| Show in screen sharing | macOS (`NSWindow.sharingType`), Windows (`SetWindowDisplayAffinity`) | Needs a real screen recorder on each OS |
| Ignore transient clips | macOS (pasteboard markers), Windows (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`) | Needs a password manager or marker-setting app |
| Ignored apps / confidential apps | macOS (bundle id), Windows (exe name) | No macOS/Windows machine |
| Ignored apps | Linux GNOME desktop | Live test used Xvfb with a hand-set `_NET_ACTIVE_WINDOW`, not Mutter |
| Plain text apps | All | Target app is taken when the overlay opens; not checked with a real terminal/editor |
| Show site icons | All | Real network fetch through proxies and TLS not exercised; icon rendering in the card not frame-checked |
| Launch at login | macOS, Windows | No macOS/Windows machine |
| Encrypt history on/off | All | Needs the system keyring (Secret Service / Keychain / Credential Manager) |
| Export… / Import… buttons | All | Open the system file dialog; the `clipdeck export/import` CLI path works |
| Global shortcut firing | All | Needs a real key press (no synthetic input) |
| Copy command / Keyboard Settings buttons | Linux | Open the desktop's own settings |
| Source code button | All | Opens the browser |
| Light theme rendering | All | Not frame-checked |
