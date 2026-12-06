# ClipDeck → GPUI multiplatform refactor plan

Status: **proposal, no code yet.** Design source: Figma file
`ClipDeck — GPUI Redesign` (`mwfWC04airHF4BW8pBgGfR`), pages *Screens*,
*Components*, plus the `cd/color` (Dark/Light) and `cd/dimension` variable
collections. Reference architecture: `mhosseinab/pustman` (GPUI pinned to one
Zed revision, crate-per-feature workspace, `theme`/`ui` crates fed from Figma
tokens).

## 0. Decisions needed before Phase 1

1. **crates.io publishing.** `clipdeck-app` is published on crates.io today.
   Pustman depends on GPUI by **git rev**, and crates.io rejects git
   dependencies. Choose one: (a) stop publishing the app crate and keep only
   `clipdeck-core` on crates.io (recommended), or (b) depend on the crates.io
   `gpui` release and accept lagging Zed.
2. **Paste on macOS/Windows.** Linux is copy-only (no synthetic input). On
   macOS (Accessibility permission) and Windows (`SendInput`), auto-paste is
   possible. Recommended: copy-only everywhere for v3, so the contract stays
   the same on every platform. Auto-paste can be a later opt-in setting.
3. **Wayland overlay.** GPUI's Wayland backend has no always-on-top guarantee
   and no global position for an overlay. Recommended: keep today's rule
   (use XWayland on GNOME when `DISPLAY` is set; `CLIPDECK_FORCE_X11=0` opts
   into native Wayland) and use layer-shell only if GPUI's backend exposes it.
4. **Context menu scope.** This is new behavior. It needs an update to spec §13,
   new fixtures and a keyboard path (Menu key / Shift+F10).

## 1. Target workspace (mirrors pustman)

```
Cargo.toml                 workspace; gpui + gpui_platform pinned to one Zed rev
rust-toolchain.toml        same channel as pustman
spec/                      contract + fixtures + verify.rs (unchanged role)
crates/
  clipdeck_core/           today's core (moved, API unchanged): types, classify,
                           derive, store (SQLite/SQLCipher), crypto, hooks, sync,
                           accel, autostart *content* — no gpui, no OS calls
  platform/                OS-facing traits + per-OS impls, no gpui:
                             ClipboardWatcher, ClipboardWriter, HotkeyService,
                             TrayService, SecretStore, Autostart, SourceApp,
                             IpcServer/IpcClient, ScreenShareExclusion
  theme/                   tokens generated from Figma cd/color + cd/dimension
  ui/                      design-system components (Figma "Components" page):
                             Keycap, Hint, SidebarItem, FilterChip, IconButton,
                             Button, Toggle, ClipCard, ContextMenu/MenuItem,
                             Dialog, SegmentedControl, ShortcutRecorder
  clipboard_view/          overlay: sidebar, toolbar+filters, card strip,
                             hint bar, paste-stack panel, empty states
  settings_view/           settings window sections
  dialogs/                 delete/remove/edit/first-launch storage choice
  clipdeck_actions/        every action + default keymap (single place)
  clipdeck/                binary: init order, daemon, CLI, single-instance
```

Map from today's code:

| Today (`apps/linux/crates/app`) | Target |
| --- | --- |
| `events.rs` AppEvent + `Ui::apply` single dispatcher | one `Entity<AppModel>` owns `AppState`; background results come back through `cx.spawn` → `model.update`. Still exactly one mutation path. Generation/request ids still reject stale pages. |
| `state.rs` + Effects/`run_effects` | moves as-is into `clipboard_view::model`; Effects run by an `EffectRunner` that calls `platform` traits |
| `draw.rs`, `presentation.rs`, tiny-skia/fontdue/softbuffer/rustybuzz | deleted; GPUI element tree + platform text system (bidi/Arabic shaping comes from the OS text stack) |
| `ui.rs` hit regions, reverse-iteration hit test | GPUI `on_click`/`on_mouse_down`/drag-drop; the hit-order invariants go away |
| `worker.rs` (arboard owner thread) | `platform::clipboard` per OS; still a single owner thread |
| `hotkey.rs` (global-hotkey on X11) | `platform::hotkey`: `global-hotkey` on macOS/Windows/X11; on GNOME Wayland use the CLI binding (later: the xdg GlobalShortcuts portal) |
| `tray.rs` (ksni) | `platform::tray`: ksni on Linux, `tray-icon` on macOS/Windows |
| `security.rs` (Secret Service) | `platform::secret` via `keyring` (Secret Service / Keychain / Credential Manager), as pustman does |
| `page_loader.rs` | `clipboard_view::pages` background reader with the same 64-row / prefix bounds |
| ThumbnailCache 8 MiB / 256 | kept as our own LRU feeding `img(Arc<RenderImage>)`. GPUI's internal image cache is not used, so the contract limits still hold. |
| Unix socket IPC | Unix socket (Linux/macOS), named pipe (Windows) behind `platform::ipc` |

## 2. Per-OS capability matrix (needs to go into spec §12)

| Capability | Linux X11 | Linux Wayland | macOS | Windows |
| --- | --- | --- | --- | --- |
| Clipboard change detection | arboard poll / XFixes | data-control | `NSPasteboard.changeCount` poll | `AddClipboardFormatListener` |
| sourceApp | X11 `_NET_ACTIVE_WINDOW` | unknown (hide confidential filter) | `NSWorkspace.frontmostApplication` | `GetForegroundWindow` → exe |
| Transient/confidential markers | no | no | `org.nspasteboard.*` types | `ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory` |
| Global shortcut | yes | system binding to `clipdeck toggle` | yes | yes |
| Screen-share exclusion | no | no | `NSWindow.sharingType = none` | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` |
| Launch at login | `~/.config/autostart` (fixture) | same | LaunchAgent / `SMAppService` | `HKCU\…\Run` |
| Secrets | Secret Service | Secret Service | Keychain | Credential Manager |

Settings must hide controls that a platform can't support (this follows the
existing §12 rule).

## 3. UI system (from Figma)

- Tokens: `cd/color` (29 semantic colors × Dark/Light) and `cd/dimension`
  (space 4–24, radius 6/10/14/18) → `theme` JSON → `ThemeColors`, following
  pustman's `figma-tokens-to-theme` flow. The *Theme* setting gains `System`.
- Components: the Figma components map 1:1 onto `ui`. Each Rust component
  gets a `/// Figma: <name> (mwfWC04airHF4BW8pBgGfR:<node>)` doc line (the
  pustman convention).
- Screens to implement: Overlay (dark/light), Overlay with context menu and
  submenu, Settings (General plus the other sections, which aren't designed
  yet), Delete / Remove-from-board / Edit dialogs, First-launch storage
  choice, Paste-stack panel, Empty / no-results state.
- Context menu. Rows: Copy & close, Copy, Copy as plain text, Edit, Pin, Add
  to stack, Move to board ›, then type-specific rows (Open link, Save image,
  Copy hex/rgb), then Remove from board (only inside a board) and Delete. It
  opens on right-click, the Menu key or Shift+F10, and is fully
  keyboard-navigable. Escape closes the menu before it closes the overlay.
- Still to design: the remaining Settings sections, a drag-to-board drop
  highlight, toasts, and macOS/Windows window chrome. The app icon stays
  user-provided; the brand slot in Figma is a placeholder.

## 4. Phases (each one ends green: `cargo test --workspace`, `scripts/check.sh spec`)

1. **Contract first.** ADR for GPUI + the decisions in §0. Update
   `behavior.md` (supported platforms, §11 autostart per OS, §12 matrix, §13
   context menu), fixtures and `verify.rs` together.
2. **Workspace skeleton.** Move core to `crates/clipdeck_core` with history
   kept (`git mv`). Pin GPUI. Add `theme` + `ui` from the Figma tokens,
   with a story/gallery binary for visual comparison.
3. **Platform crate, Linux first.** Port worker/hotkey/tray/secret/ipc behind
   the traits and keep behavior identical. Use fake impls for tests.
4. **Views on Linux.** AppModel + clipboard view + settings + dialogs. Use
   `gpui` test-support (`TestAppContext`) to test keyboard behavior
   (←/→, Enter, Shift+Enter, Ctrl+C/E/S, Del, Esc order, context menu).
5. **Linux parity gate.** Run the old and new binaries side by side on the
   same isolated profile (the AGENTS.md QA recipe). Delete `apps/linux/crates/app`
   only after parity is signed off.
6. **macOS.** Clipboard/sourceApp/transient markers, `.app` bundle (port
   pustman `bundle-macos.sh`), Keychain, LaunchAgent.
7. **Windows.** Clipboard listener, named-pipe IPC, Credential Manager,
   Run key, installer (port pustman `installer/windows`).
8. **Packaging.** deb/snap paths updated. No tags or releases until you say so.

## 5. QA changes that need your sign-off

- `CLIPDECK_DUMP_UI` currently dumps tiny-skia frames. GPUI has no portable
  offscreen frame dump. Proposal: replace it with GPUI's test-mode window
  capture where the platform supports it. Otherwise use the pustman
  `design-harness` approach (run the binary, then screenshot through the
  compositor) plus behavior tests. That means AGENTS.md's pixel-probe
  procedure gets rewritten rather than ported.
- The XWayland and Wayland window-visibility rules in AGENTS.md (hide drops the
  presenter, winit `set_visible` no-op) become obsolete and must be
  re-derived against GPUI's backend.

## 6. Self-review: what was dropped, what survived

- Dropped: "reuse GPUI `uniform_list` for the card strip". It virtualizes
  along one axis and I have not verified horizontal support [Guess]. Plan for a
  custom windowed horizontal strip over the 64-row pages instead.
- Dropped: "let GPUI cache thumbnails". It would break the 8 MiB/256-entry
  contract limits.
- Survived: keeping `clipdeck_core` free of GPUI and OS calls. It is already
  true today and it is what makes three OS ports affordable.
- Survived, with risk: GPUI on Windows is younger than on macOS/Linux
  [Inferred]. Schedule Windows last and keep the overlay simple there.
- Open risk: crates.io publishing (§0.1) blocks the current release flow if
  it isn't decided first.
