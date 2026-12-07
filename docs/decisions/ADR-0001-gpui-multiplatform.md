# ADR-0001: GPUI multiplatform rewrite

Status: accepted (2026-12-06)

## Context

The legacy Linux app (`apps/linux/crates/app`) draws with tiny-skia/fontdue
into winit/softbuffer windows plus a custom Wayland SHM presenter. That
renderer cannot follow us to macOS or Windows. The sibling project
`mhosseinab/pustman` already ships a GPUI app on all three platforms.

## Decision

1. The UI moves to GPUI, pinned to one Zed revision (shared with pustman)
   through a root Cargo workspace. `clipdeck-core` stays GPUI-free and
   OS-free.
2. OS integration lives in a `clipdeck-platform` crate behind traits with
   fakes for tests: clipboard, hotkey, secrets, autostart, IPC, source app,
   screen-share exclusion, opener, file dialogs.
3. Tray: the `tray-icon` crate on every OS; on Linux its `ksni` backend (no
   GTK). macOS/Windows create it on the main thread after the loop starts.
4. crates.io: only `clipdeck-core` keeps publishing. The GPUI app depends on
   GPUI by git revision, which crates.io rejects, so the app crate becomes
   `publish = false`.
5. Paste stays copy-only on every platform (no synthetic input), matching the
   Linux rule; auto-paste may become an opt-in setting later.
6. On GNOME with `DISPLAY` set the overlay keeps using XWayland for
   always-on-top; `CLIPDECK_FORCE_X11=0` opts into native Wayland.
7. New UI behavior (context menu, type filter, keymap, settings draft,
   `system` theme, tray contents) is specified in `spec/behavior.md` §13 with
   fixtures `keymap.json`, `context-menu.json`, `type-filter.json`.
8. Plain letters in the strip keep typing into search, so pin is `primary+P`
   (the Figma hint showing a bare `P` is superseded).
9. Defaults: theme stays `dark`; HTML items show under the Text chip; saving
   an image from an encrypted profile asks for confirmation first.

## Consequences

- `apps/linux` stays buildable until the GPUI build passes the Linux parity
  check; then it is deleted.
- AGENTS.md QA steps tied to tiny-skia frame dumps and winit visibility
  are rewritten for GPUI.
- crates.io users of `clipdeck-app` stop receiving updates; `cargo install`
  instructions move to `cargo install --git`.
