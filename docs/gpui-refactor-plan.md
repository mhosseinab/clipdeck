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
- Settings: all eight sections are designed (General, Shortcuts, Privacy,
  Storage & Security, Paste & Stack, Hooks, Sync, About). Controls that a
  platform can't support are hidden there, as §12 requires.
- New in the designs. Each needs a spec decision before it is built:
  the `P` pin shortcut, `Ctrl+F` focus search, the Menu key context menu,
  the `System` theme option, and recent clips in the tray menu.
- Still to design: a drag-to-board drop highlight, toasts, and macOS/Windows
  window chrome. The app and tray icons stay user-provided; the Figma slots
  are placeholders.

## 3a. Tray icon and tray menu

Design: Figma section *Tray* (icon states, per-OS asset sizes, menus).

Menu, the same on every OS: Open ClipDeck · Recent (last 3, truncated) ·
Paste stack › (Pop next / items / Clear stack) · Pause capture ✓ ·
Settings… · Quit ClipDeck. When storage is locked or encrypted and the key
is missing, Recent is omitted and the icon shows the error state.

Icon states: Idle, Paused, Locked/error, Stack active. There is one base
artwork per platform, and the state badge is composited in code onto the
RGBA buffer before it is handed over. That is pixel data, not drawn artwork.

Implementation: one crate, `tray-icon` (Tauri). Its menus come from `muda`,
plus its `ksni` backend on Linux. Per the crate's docs [Verified via
Context7]:

| OS | Backend | Threading | Notes |
| --- | --- | --- | --- |
| Linux | `ksni` feature (StatusNotifierItem + DBusMenu) | runs its own D-Bus worker thread, no GTK loop | Build without the default `libappindicator` feature, so there's no GTK dependency. GNOME shows SNI only with the AppIndicator extension (Ubuntu ships it); without a watcher, report "tray unavailable" in Settings and keep the CLI and hotkey working. |
| macOS | `NSStatusItem` | must be created on the **main thread after the event loop is running** | GPUI owns the main run loop, so create the tray in the app's `run` callback on the foreground executor. Use a template icon (`with_icon_templated`). Set `NSApplicationActivationPolicyAccessory` / `LSUIElement` so the app has no Dock icon. |
| Windows | `Shell_NotifyIconW` | an event loop must run on the creating thread | Create it on GPUI's main (message-loop) thread. Left-click toggles the overlay, right-click shows the menu. Swap light/dark ICO on theme change. Re-add after an Explorer restart if the crate doesn't [unverified]. |

Wiring: tray and menu events go into the same single `AppModel` mutation
path, never a second one. Menu state (Pause check, stack count, recent rows)
is rebuilt from a display-only snapshot, like today's `RwLock<TrayView>`.
The current `ksni = "0.2"` direct dependency is dropped.

Icon artwork prompts (run them in your image generator, then hand me the
files):
1. *Base glyph:* "Minimal monochrome tray icon for a clipboard-history app
   called ClipDeck: two slightly offset stacked cards with a small clip at the
   top, bold geometric shapes, readable at 16×16, solid black on transparent,
   no text, no gradients, square canvas, 1024 px."
2. *Linux/Windows colored variants:* the same prompt, but "white glyph on
   transparent" for dark panels and "#1A1D26 glyph on transparent" for light
   panels.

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

## 7. Feature traceability: every Figma feature has a home

Status: **E** = exists today, so port it with the same behavior. **N** = new
behavior, so update the contract, fixtures and `verify.rs` first. **P** = new
only on some platforms, so update the §12 capability matrix. Work-package
ids (WP) refer to §8. Status was checked by grepping today's code
(`apps/linux/crates`) [Verified for rows marked E unless noted].

### Overlay (Figma: Screens › Overlay, nodes 3:2 / 3:389 / 3:265)

| Feature | Status | Crate | WP |
| --- | --- | --- | --- |
| Window: rounded, shadowed, dark/light from tokens | E (look is new) | `clipboard_view`, `theme` | 2, 5 |
| Sidebar: History / Pinned / boards | E | `clipboard_view::sidebar` | 5 |
| Sidebar: per-row counts | N (count query, bounded) | `clipdeck_core::store`, view | 5 |
| Sidebar: Paste Stack entry → stack panel | N (UI; stack ops are E) | `clipboard_view::stack_panel` | 6 |
| Boards: create (+), rename, delete, drop target | E | `clipboard_view::sidebar`, `dialogs` | 5, 7 |
| Capture status + Pause in sidebar | E (`watchEnabled`; tray has it) | `clipboard_view` | 5 |
| Search field with focus ring, caret | E | `ui::TextInput` | 4, 5 |
| `Ctrl+F` focuses search | N | `clipdeck_actions` | 1, 5 |
| Type filter chips (All/Text/Links/Code/Images/Colors/Files) | N (filter by `type`; HTML folds into Text — decide) | core query + view | 1, 5 |
| Settings / close buttons | E | view | 5 |
| Card strip, horizontal, bounded paging, selection | E | `clipboard_view::strip` | 5 |
| Card: type badge + **source app** in header | E data / N display | `ui::ClipCard` | 4 |
| Card previews: text, code (mono), link (favicon slot + title + host), image thumb, color swatch + hex/rgb, file list | E (link title + favicon: P/N, §12 `generateLinkPreviews`) | `ui::ClipCard` | 4, 9 |
| Card footer: relative time · size; `Enter` keycap on selection | E/N | `ui::ClipCard` | 4 |
| Card actions: pin ☆ (E), stack ≡ (E), more ⋯ → context menu (N) | mixed | `ui::ClipCard` | 4, 6 |
| `P` pin shortcut | N | actions | 1, 5 |
| Hint bar with keycaps | E | `ui::Hint` | 4, 5 |
| Empty / no-results state + Clear search | N (UI only) | view | 5 |

### Context menu (Figma: 3:193, submenu 3:244)

| Feature | Status | WP |
| --- | --- | --- |
| Open on right-click, Menu key, Shift+F10; arrow/Enter/Esc navigation; Esc closes the menu before the overlay | N | 1, 6 |
| Copy & close / Copy / Copy as plain text / Edit / Pin / Add to stack / Delete | E actions, N entry point | 6 |
| Move to board › submenu + New board… | E (drag) / N (menu path) | 6, 7 |
| Remove from board (only inside a board) | E | 6, 7 |
| Open link in browser (link only) | N | 6, 9 |
| Save image as… (image only) | N (copies the original file, encrypted mode decrypts to the chosen path only after an explicit confirmation) | 1, 6, 9 |
| Copy hex / rgb (color only) | N | 6 |

### Dialogs and panels (Figma: section "Settings & Dialogs")

| Feature | Status | WP |
| --- | --- | --- |
| Delete clip confirm (+ "don't ask again this session") | E confirm / N checkbox | 1, 7 |
| Remove from board: Remove / Delete everywhere | E | 7 |
| Edit clip (mono editor, Ctrl+Enter save, Esc cancel) | E | 7 |
| First launch: Encrypted vs Plain, Quit / Start capturing | E | 7 |
| Paste stack panel: FIFO/LIFO toggle, ordered rows, unstack ✕, Clear | E ops / N panel | 6 |

### Settings (Figma: section "Settings — all sections" + General 4:535)

| Section | Controls | Status | WP |
| --- | --- | --- | --- |
| General | shortcut recorder, launch at login, watch, theme **System**/Dark/Light, sounds, keep-up-to | E; `System` theme N | 8 |
| Shortcuts | recorder states (idle/recording/Esc), GNOME Wayland note, overlay key list (read-only) | E recorder / N page | 8 |
| Privacy | watch, transient, confidential, excluded apps chips, screen-share hide, link icons | E settings, P per OS | 8, 9 |
| Storage & Security | mode card + Convert, data folder, keep-up-to, export, import, **Clear history**, restart banner | E (clear exists in core; UI N) | 7, 8 |
| Paste & Stack | always plain, plain-text apps chips, stack order, sounds | E | 8 |
| Hooks | event/command rows, add, remove, notes; Windows `cmd /C` | E; Windows shell N | 1, 8, 9 |
| Sync | folder picker, status, disabled-while-encrypted banner | E | 8 |
| About | version + platform/backend, open data folder, copy diagnostics, source, license | N page | 8 |
| Back ←, Revert / Save footer, "applies after restart" | E (Back) / N (explicit Save/Revert) | 1, 8 |

### Tray (Figma: section "Tray", 9:781 / 9:821)

| Feature | Status | WP |
| --- | --- | --- |
| Icon states Idle / Paused / Locked / Stack-active (badge composited in code) | E idle+paused / N others | 10 |
| Menu: Open, Recent ×3, Paste stack › (Pop next, items, Clear), Pause ✓, Settings…, Quit | E partially (today: ksni menu) / N recent + stack submenu | 1, 10 |
| Per-OS backends and click behavior | P | 10 |

## 8. Work packages and steps

Each WP finishes with `cargo test --workspace` green and
`bash scripts/check.sh spec` green. Bug fixes start red-green.

**WP1: Contract (no code).**
1. Write an ADR: GPUI, the crate layout, and the §0 decisions.
2. `behavior.md` §13: context menu, type filters, `P` / `Ctrl+F` / Menu /
   Shift+F10, Save image, Open link, Copy hex/rgb, empty state, delete
   "don't ask again", and explicit Settings Save/Revert.
3. §1.3 / `settings-defaults.json`: `theme` enum gains `system`. Decide the
   default: keep `dark` for compatibility.
4. §12: per-OS capability matrix (§2 of this doc) and tray rules
   (recent clips hidden while locked).
5. §8: hook shell per OS (`/bin/sh -c` vs `cmd /C`).
6. Fixtures: `keymap.json` (key → action), `context-menu.json` (type →
   visible rows), `type-filter.json` (type → chip). Add matching checks to
   `verify.rs`.

**WP2: Workspace and theme.**
1. Root workspace; `git mv` core to `crates/clipdeck_core`.
2. Pin `gpui`/`gpui_platform` to one Zed rev and add a toolchain file.
3. `theme`: generate JSON from Figma `cd/color` and `cd/dimension` (port
   pustman's figma-tokens-to-theme). Add a contrast test for both modes.
4. The `clipdeck` binary opens an empty GPUI window and can toggle it.

**WP3: Platform crate (Linux first).** Traits, plus a fake for every trait.
1. Clipboard watcher/writer (port `worker.rs`, single owner thread).
2. Hotkey, secret (`keyring`), autostart, IPC (Unix socket), source app.
3. Effects runner calling the traits, and hooks.

**WP4: `ui` components.** One per Figma component: Keycap, Hint,
SidebarItem, FilterChip, IconButton, Button, Toggle, SegmentedControl,
TextInput, ShortcutRecorder, ChipList, MenuItem, ContextMenu, Dialog,
ClipCard (6 types × default/selected/hover).
1. Build each component with its doc line pointing to its Figma node.
2. Add each to a story/gallery binary.
3. Write behavior tests with `TestAppContext`.

**WP5: Overlay.**
1. Make `AppModel` the single mutation path (port `state.rs`), with
   generation ids.
2. Background page reader (64 rows, bounded prefixes) and stale rejection.
3. Count queries and the type-filter query (index on `type`; no full
   bodies).
4. Sidebar, toolbar, strip (custom horizontal windowing), hint bar, empty
   state.
5. Thumbnail LRU (8 MiB / 256) feeding `img`.
6. Keymap from `clipdeck_actions`. Tests replay `keymap.json`.

**WP6: Context menu and paste stack.**
1. The menu is driven by `context-menu.json`. Use anchored GPUI
   positioning, submenu, keyboard navigation, and Esc ordering.
2. Wire actions to existing AppModel methods. Add new ones for Open link,
   Copy hex/rgb, and Save image (WP9 supplies the OS dialog and opener).
3. Stack panel: list, FIFO/LIFO, unstack, Clear.

**WP7: Dialogs.**
1. Delete (with a session-scoped "don't ask again"), Remove from board,
   Edit, first-launch choice, board create/rename/delete, Clear history.
2. Each dialog traps focus and gives Esc and Enter the expected roles.

**WP8: Settings.**
1. A draft-settings entity: Save commits through AppModel, Revert discards,
   and Back keeps the edits.
2. Pages for all 8 sections. Capability rows are filtered by `platform`
   capabilities.
3. Storage convert reuses the `security.rs` flow. Export/import use the
   file dialog.
4. About: version, backend (X11/Wayland/macOS/Windows), and Copy
   diagnostics with no clip content.

**WP9: Per-OS capabilities.**
1. macOS: changeCount poll, `org.nspasteboard` markers, frontmost app,
   `sharingType`, LaunchAgent, Keychain.
2. Windows: clipboard listener, exclusion formats, foreground exe, display
   affinity, Run key, Credential Manager, named pipe, `cmd /C` hooks.
3. Every OS: open URL, save-file dialog (GPUI `prompt_for_new_path` or
   native), favicon fetch behind `generateLinkPreviews` with the limits
   from §12.

**WP10: Tray.**
1. `tray-icon` with `ksni` on Linux; create the tray on the main thread
   after the loop starts (all OSes).
2. Display snapshot: watch state, stack items, 3 recent previews (omitted
   when locked).
3. Badge compositing on the RGBA buffer. Light/dark icon swap on
   Windows/Linux, template icon on macOS.
4. Click semantics per OS (§3a). Detect a missing SNI watcher and report it
   in Settings › About.
5. Blocked on user-provided icon artwork.

**WP11: Parity, packaging, cutover.** Phases 5–8 of §4: old and new
builds side by side on Linux, then macOS, Windows, packaging. No release
without your go-ahead.

### Dependencies

WP1 → WP2 → (WP3 ∥ WP4) → WP5 → (WP6 ∥ WP7 ∥ WP8) → WP9 → WP10 → WP11.
WP10's Linux part can start after WP3.

## 9. Implementation status (2026-12-06)

Crate naming as built: `clipdeck-core`, `clipdeck-daemon` (runtime without UI;
replaces the planned "platform" crate), `clipdeck-theme`, `clipdeck-ui`
(components), `clipdeck-app` (binary `clipdeck`: controller, overlay,
settings, tray, thumbnails).

Done and tested on Linux:
- One dispatcher (`clipdeck-app/src/controller.rs`, GPUI-free, unit tested).
- Key routing, context menu rows, chips and color conversion checked against `keymap.json`, `context-menu.json` and `type-filter.json`.
- Overlay: sidebar with counts, search, chips, paged strip, hint bar, context menu with board submenu, paste stack panel, all dialogs, empty state and privacy prompt.
- Settings window: all 8 sections, with a draft that supports Save, Revert and Back.
- Linux tray (ksni) following the §13.3 menu contract.
- Thumbnail LRU with the specified size and count limits.
- Autostart per OS; settings commit through `AppState::apply_settings`.
- Frame-dump QA under Xvfb with lavapipe: `CLIPDECK_DUMP_UI` plus `CLIPDECK_DUMP_STATE` (steps: `select:N`, `menu[:submenu]`, `delete`, `edit`, `stack`, `chip:ID`, `query:TEXT`, `view:ID`, `newboard`, `settings`) and `CLIPDECK_DUMP_SECTION`.

Open:
- **Windows (blocked, security decision).** `clipdeck-core` (crypto.rs, store.rs) and `clipdeck-daemon` (profile.rs, security.rs) depend on Unix owner-only modes and inode identity checks for key and database files. A Windows port needs an ACL-based equivalent (owner-only DACL plus file-ID identity checks). It must not be weakened silently; it needs a reviewed design.
- macOS: not compiled here. Still to do: tray-icon on the main thread, global hotkey registration on the main thread, and the keychain path.
- Windows IPC (named pipe) depends on the item above.
- Tray state artwork (idle, paused, locked, stack-active) waits for icons from the user. Every state currently uses the existing tray icon, with the tooltip and status changing.
- Always-on-top: the overlay uses `WindowKind::Floating`. That floats on macOS. On Linux X11 the `_NET_WM_STATE_ABOVE` hint the legacy app set is not applied yet.
- The text field has no IME composition (tracked limitation).
- Packaging (deb, app bundle, installer) and CI for the root workspace.
