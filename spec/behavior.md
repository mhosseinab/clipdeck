# ClipDeck Behavior Contract

This document is normative. `MUST`, `SHOULD`, and `MAY` follow RFC 2119.
The JSON files under `fixtures/` are machine-readable test vectors for this
contract; where prose and fixtures disagree, the fixtures win.

Supported implementation: the Rust workspace at the repository root (GPUI
desktop app). Targets: Linux (X11, XWayland, Wayland), macOS and Windows.
Platform differences are limited to the capability table in §12; everything
else is identical on every platform. `apps/linux` is the legacy Linux build,
kept until the GPUI build reaches parity.
Behavior described here is reimplemented from observed feature evidence of a
commercial clipboard manager; no code or assets of that product are used.

---

## 1. Domain model

### 1.1 ClipItem

| Field | Type | Notes |
| --- | --- | --- |
| `id` | string | Unique per store. UUIDv4 recommended. |
| `type` | enum | `text`, `link`, `code`, `color`, `image`, `file`, `html` |
| `content` | string | Full payload. For `image`: the stored image key. For `file`: newline-separated absolute paths. |
| `preview` | string | One-line derived summary (§4). |
| `title` | string | Derived short title (§4). |
| `sourceApp` | string \| null | Frontmost app name at capture time. |
| `createdAt` | integer | Unix epoch milliseconds. |
| `sizeBytes` | integer | UTF-8 byte length of `content` (0 for `file`). |
| `pinned` | boolean | Survives history trims. |
| `pinboardId` | string \| null | Membership in a pinboard also survives trims. |
| `stackOrder` | integer \| null | 1-based position in the paste stack; `null` = not queued. |
| `imageFile` | string? | Present only for `image`; equals `content`. |

### 1.2 Pinboard

`id` (string, unique), `name` (string), `icon` (string, default `"star"`),
`position` (integer, insertion order).

### 1.3 Settings

Exact defaults live in `fixtures/settings-defaults.json` (single source of
truth). Unknown settings keys read from disk MUST be preserved on write
(forward compatibility). Missing keys MUST fall back to the defaults.

---

## 2. Capture pipeline

### 2.1 Change detection

1. Poll the system clipboard every **400 ms** (±20% jitter allowed).
2. Compute `signature = formats ∪ "|" ∪ hash(text)` where `formats` is the
   sorted set of advertised format identifiers and `hash` is SHA-256 over the
   UTF-8 encoding of the plain-text reading.
3. If an image format is advertised, additionally hash the decoded image's
   encoded bytes (PNG) at most once every **2000 ms** per signature change;
   an image-hash change counts as a change.
4. The very first observation after start is recorded as the baseline and
   MUST NOT produce an item (nothing "new" was copied).
5. On change, run the capture rules below in order; exactly one item is
   produced per change.

### 2.2 Skip rules (evaluated in order)

1. **Watching disabled** (`settings.watchEnabled == false`): no capture.
2. **Transient**: if `settings.ignoreTransient` and the advertised formats
   contain any marker in `fixtures/transient-rules.json.markers`
   (e.g. `org.nspasteboard.TransientType`), skip the change entirely and
   update the baseline signature.
3. **Source app blocklist**: if `sourceApp` (§2.5) matches any entry of
   `settings.excludedApps` by case-insensitive substring, skip.
   Empty entries MUST be ignored.
4. **Confidential source**: if `settings.ignoreConfidential` and `sourceApp`
   matches the case-insensitive regex in
   `fixtures/transient-rules.json.confidentialAppPattern`, skip.

### 2.3 Content selection (first match wins)

1. **Files**: if file paths are advertised on the clipboard, produce one
   `file` item whose `content` is the newline-joined absolute paths.
2. **Image**: if an image payload exists and decodes non-empty, produce one
   `image` item; store the encoded PNG as an external image file identified by
   `<sha256-hex-of-png>.png`; `content` and `imageFile` use that key. Image bytes
   MUST NOT be stored as SQLite BLOBs. In an encrypted profile, the external
   file uses authenticated encryption and MUST NOT contain a plaintext PNG.
3. **Text**: read plain text `raw` and rich text `html` (if any). Let
   `body = raw` if non-empty, else `html` with tags stripped and whitespace
   collapsed. If `body.trim()` is empty, produce nothing.
   Type is `html` when rich text was present and §3 classification of `body`
   yields `text`; otherwise the §3 classification.

### 2.4 Deduplication

- Dedupe key: `type` + `"|"` + `content`, compared by exact string equality
  (no Unicode normalization; byte-identical UTF-8).
- Items with `stackOrder != null` are NEVER dedupe candidates.
- On duplicate: the existing item moves to the front of the list and its
  `createdAt` and `sourceApp` are refreshed. `pinned`, `pinboardId` keep
  their values. No new item is produced.

### 2.5 sourceApp

- Linux X11 (XWayland included): `WM_CLASS` class of `_NET_ACTIVE_WINDOW`
  (window titles are not used: they carry page and document names).
  Native Wayland windows: `null`.
- macOS: bundle identifier of `NSWorkspace.frontmostApplication`, else its
  localized name.
- Windows: file stem of the foreground window's process executable.
- `null` whenever the platform cannot tell.
- Capture is asynchronous by nature; `sourceApp` MAY be attributed up to
  250 ms after the change event.

### 2.6 Hook event `copy`

After an item is recorded (including dedupe-refresh), fire `copy` hooks (§8).

---

## 3. Text classification

Classifier (fixtures: `classify-text.json`):

```
classify(text):
  t = text.trimmed
  if t matches ^#[0-9a-fA-F]{3,8}$  -> color
  if t matches ^rgba?\(             -> color
  if t matches ^(https?:\/\/|www\.)\S+$ -> link
  score = 0
  if t matches [;{}()[\]]                                      -> score += 1
  if t matches (const |let |var |function |def |class |import |#include|<\/|\/>)  -> score += 1
  if t contains \n AND raw text matches / {2,}|\t/             -> score += 1
  return score >= 2 ? code : text
```

Notes (normative):
- The whitespace/indentation signal is tested against the **raw** (untrimmed)
  text; all other signals against the trimmed text.
- The indent regex is ` {2,}|\t` — two-or-more spaces OR one tab, anywhere.
- `html` is assigned only by §2.3, never by this classifier.

---

## 4. Preview and title derivation

All truncation counts **Unicode scalar values** (not UTF-16 units, not grapheme
clusters). Truncated strings end with the single scalar `U+2026` (`…`).

| type | title | preview |
| --- | --- | --- |
| `link` | hostname of the URL with leading `www.` removed; on parse failure: `content` truncated to 80 scalars | same as title |
| `color` | `content.trim()` | `content.trim()` |
| `image` | `Image` | `"<width>×<height> image"` (from decoded dimensions) |
| `file` | 1 file: base name; N files: `"<N> files"` | same as title |
| other | first line of `content`, trimmed, truncated to 60 scalars; empty first line yields the type name | first line of `content`, trimmed, truncated to 120 scalars |

Multi-line handling: "first line" = content up to the first `\n`.

---

## 5. Store format

Native storage is `clipdeck.sqlite3` in the profile's active storage directory. Settings,
pinboards and full clip payloads are persisted in SQLite transactions. Captures,
edits and metadata changes update the affected records; showing, searching or
scrolling the overlay MUST NOT serialize or rewrite the full history.

An existing `clipdeck-store.json` is ignored, including its settings. It is not
automatically migrated or imported. The explicit data reset applies only to
that legacy JSON history. Existing SQLite history and its images are preserved:
a root-level `clipdeck.sqlite3` is adopted into an active storage directory
without importing, reordering or discarding its records.

On the first new-store daemon boot, recognized legacy JSON and unused legacy
image files are removed only after active SQLite data has been preserved;
unrelated files and user exports remain untouched. A genuinely empty profile
starts with the defaults in `fixtures/settings-defaults.json`. Missing security
policy for an existing marked storage directory, a missing active database, or
an unreadable or invalid SQLite database is an error. None permits creation of
an empty replacement store.

JSON is an interchange format only. `schema/clipdeck-export.schema.json` and
`examples/sample-export.json` define the export envelope. The shared item,
pinboard and settings JSON definitions remain in
`schema/clipdeck-store.schema.json`; `examples/sample-store.json` illustrates
those definitions and is not a native profile seed.

Display queries return at most 64 item summaries, each containing at most
4096 content scalars, 256 title scalars and 512 preview scalars. These are raw
prefixes on Unicode scalar boundaries; full stored payloads are unchanged and
are fetched for copying, editing, hooks or export. List browsing MUST reach
items beyond the first 300 results without retaining the whole history in RAM.
Matching remains case-insensitive Unicode substring matching over title,
preview and full content, using Rust lowercase semantics.

Each database connection uses a suggested 2048 KiB page cache, no memory
mapping and memory-backed temporary storage so SQLite cannot spill plaintext
row data to a temporary database. Queries and bulk mutations operate on bounded
metadata batches without materializing all matching IDs or clip bodies. This is a database cache budget, not
a bound on total process memory or the selected clip's full payload. The
vectors in `fixtures/storage-policy.json` define display-page boundaries and
summary limits. The UI applies background query results only when they match
the current request, filter and store generation.

### 5.1 List order

`items[0]` is the most recent. Capture inserts at the front. `reorder(ids)`
reorders the whole list to match the given id order; ids not listed keep
their relative order after the listed ones.

### 5.2 Trim

```
keep     = items where pinned OR pinboardId != null OR stackOrder != null
overflow = all other items, in list order
budget   = max(0, settings.maxItems - |keep|)
kept     = filter items in original list order, retaining all keep items
           and only the first budget overflow items
```
- Protection affects retention only: pinned, board and stack entries MUST NOT
  move ahead of newer captures. Dedupe refresh still moves its entry to the front.
- `|keep|` may exceed `maxItems`; then no overflow item survives.
- An image file is deleted after no remaining clip references its key.

### 5.3 Import / export

- **Export**: JSON `{version: 1, exportedAt: <ISO-8601>, items, pinboards}`.
  Bulk export streams complete records in list order; display summaries MUST
  NOT replace original item contents. Import/export processing MUST NOT build
  an in-memory copy of the entire document or history.
- **Import**: for each incoming item, skip when the dedupe key (§2.4) is
  present locally OR its `id` already exists locally (implementations MUST
  count skips). Malformed entries (missing `id`,
  non-string `content`) are skipped and counted. Imported items keep their
  `createdAt`; `stackOrder` is reset to `null`. Pinboards merge by `id`.
  Return `{imported, skipped}`.

### 5.4 Encryption choice

The first interactive launch requires an explicit choice before clipboard
watching starts: enable database encryption or continue without encryption.
Default `watchEnabled` does not bypass this gate. Plaintext mode needs no
keyring; encrypted mode uses SQLCipher and an independently generated key
persisted only in the OS keyring through Secret Service. Keys MUST NOT appear in profile
configuration, application logs, exports or command-line arguments.

`clipdeck-security.json` contains `configured` and `encrypted` booleans, a
nullable `pending` desired-mode boolean, and a `data_dir` storage-directory
basename. It contains no key material and has owner-only permissions.
`data_dir` must be one safe basename, such as `store` or `store-<unique-id>`;
absolute paths, traversal and nested paths are invalid. The active directory
contains the database and an `images/` directory.
Its JSON shape is defined by `schema/profile-security.schema.json`; a plaintext
example is in `examples/sample-profile-security.json`. The example assumes its
active database has already been initialized; a mode file alone cannot create
or replace that database.

Enabling or disabling encryption in Settings prepares the required OS keyring
key, records the pending mode, and requires a restart. Conversion runs with
exclusive profile ownership and all old database connections closed. It builds
a new storage directory: SQLCipher exports the database in the selected mode
and image files are converted one at a time. After validation and filesystem
sync, an atomic marker update switches both mode and directory. Only then may
the old directory be removed. Failure preserves the old marker, data and the
key needed to reopen them. Enabling encryption does not produce a plaintext
intermediate. Disabling it deliberately creates a plaintext target.

Secret Service stores a 32-byte OS-random key encoded as hexadecimal, associated
with application `io.github.mhosseinab.clipdeck` and the SHA-256 of the canonical
profile path. Moving an encrypted profile to a different canonical path does
not transfer its keyring identity automatically.

Encrypted image files use XChaCha20-Poly1305 with an HKDF-SHA256 image key
derived from the profile master key using context
`io.github.mhosseinab.clipdeck/image-file/v1`. Their format is ASCII
`CLIPDECKIMAGE` followed by version byte `0x01` (14 bytes combined), a 24-byte
random nonce, ciphertext and a
16-byte authentication tag. The marker and stable image basename are
authenticated additional data. Authentication failure, the wrong key or a
renamed file is an error; only authenticated plaintext may be decoded or
copied. Filenames and file sizes remain visible.

A missing, locked or unavailable keyring/key for an encrypted profile MUST
stop opening and watching with an actionable error. It MUST NOT trigger a new
empty store, unencrypted fallback or automatic key replacement. Conversion
preserves the current SQLite history, list order, pinboards, pins, stack and
settings; the explicit legacy JSON reset does not authorize loss of new data.

Encryption covers native database contents and external image files at rest.
The system clipboard and user-requested JSON exports remain plaintext. JSONL
folder sync is disabled while encrypted mode is active. Encryption does not
retroactively protect old exports or files and does not promise forensic
erasure of an old plaintext database or deleted file. Storage policy vectors
are in `fixtures/encryption-policy.json`.

---

## 6. Paste stack

- Push: `stackOrder = (count of items with stackOrder != null) + 1`.
- Pop: FIFO (`stackDirection: "fifo"`) takes the lowest `stackOrder`;
  LIFO (`"lifo"`) takes the highest. The popped item is copied to the
  clipboard, `paste` hooks fire, then the item is
  deleted from the store.
- `unstack(id)` sets `stackOrder = null`; `clearStack` unstacks all.
- Stack membership survives trim (§5.2).

---

## 7. Paste behavior

`pasteItem(id, plainText?)`:
1. Resolve `plain` = `plainText` if given (explicit), else
   `settings.pasteAsPlainText`, else true when the paste target app matches
   any `settings.plainTextApps` entry (case-insensitive substring). The paste
   target is the app focused when the overlay was shown (identified as in
   §2.5); none when the platform cannot tell.
2. Write to the system clipboard: `image` → PNG payload; `html` → rich text
   when `!plain` and the content contains markup; everything else, or any
   case with `plain == true`, → plain text.
3. Fire `paste` hooks (§8).
4. Hide the overlay. The user pastes into the destination application. Linux
   Enter/double-click activation copies without simulated keyboard or mouse
   input; Ctrl+C copies without hiding. See the Linux override in §13.

---

## 8. Scripting hooks

- Definition: `settings.hooks` entries `{event: "copy"|"paste", command}`.
  UI encoding `event=command` splits at the **first** `=`; both sides are
  trimmed; lines with unknown events or empty commands are dropped.
- Execution: `/bin/sh -c <command>` (Linux, macOS) or `cmd /C <command>`
  (Windows) with the item's `content` written to the process's stdin (then
  closed). Timeout **5000 ms**, then kill.
- All matching hooks run concurrently. Hook failures are silent and MUST NOT
  affect the app.
- `copy` fires on capture and on explicit copy; `paste` fires on paste and
  stack-pop.

---

## 9. Sync (folder-based)

- Enabled when `settings.syncDirectory` is non-empty. File:
  `<dir>/clipdeck-sync.jsonl`, one JSON object per line:
  `{"v": 1, "item": <ClipItem>}` (schema: `schema/sync-line.schema.json`).
- **Append** every newly captured item (post-dedupe).
- **Merge** every **30 s** and at startup: parse lines added since the last
  merge (byte-offset tracked); skip malformed lines and lines whose dedupe
  key or `id` already exists locally; import the rest with `stackOrder`
  reset to `null`. After a merge that imported ≥ 1 item, the item list is
  sorted by `createdAt` descending (ties broken by `id` ascending). The
  return value is the imported count. Sync is best-effort: filesystem errors
  are silent.

---

## 10. Global shortcut

- Canonical accelerator grammar (fixtures: `accelerators.json`):

```
accelerator = modifiers? key
modifiers   = ("CommandOrControl" | "Command" | "Control")? "Alt"? "Shift"?
```
  `CommandOrControl` is recorded whenever either primary-modifier (Ctrl/Cmd)
  is pressed; remaining modifiers follow the fixed order above; `+` joins.
- Key vocabulary is derived from physical key codes:
  `KeyA..KeyZ` → `A..Z`, `Digit0..9` → `0..9`, `F1..F24` → `F1..F24`,
  `ArrowUp/Down/Left/Right` → `Up/Down/Left/Right`, and
  `Space, Enter, Escape, Tab, Backspace, Delete, Comma, Period, Slash,
  Backslash, Minus, Equal, Semicolon, Quote, Backquote, BracketLeft,
  BracketRight` map to themselves. Any other code is unsupported.
- A press of only modifier keys records nothing. `Escape` cancels recording.
- Registration: changing the accelerator unregisters the old one and
  registers the new one; on failure the old one is restored and the setting
  is NOT changed (result: `ok: false`).
- Display: `CommandOrControl→⌘/Ctrl`, `Command→⌘`, `Control→Ctrl`,
  `Shift→⇧`, `Alt→⌥`, joined with `+`.

---

## 11. Launch at login

Default: **enabled**.

- **Linux**: write `~/.config/autostart/clipdeck.desktop`, byte-exact content
  in `fixtures/autostart.json`; disable removes the file. Exec line:
  `Exec="<absolute-executable>"` (native binary needs no arguments; AppImage
  installs use the AppImage path).
- **macOS**: a per-user LaunchAgent
  `~/Library/LaunchAgents/io.github.mhosseinab.clipdeck.plist` with
  `ProgramArguments = [<absolute-executable>]` and `RunAtLoad = true`;
  disable removes the file.
- **Windows**: value `ClipDeck` under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` holding the quoted
  absolute executable path; disable deletes the value.
- The setting is applied on change and re-applied at startup of packaged
  builds.

---

## 12. Privacy and UI flags

| Setting | Behavior |
| --- | --- |
| `ignoreTransient` | §2.2 rule 2 |
| `ignoreConfidential` | §2.2 rule 4 |
| `excludedApps` | §2.2 rule 3 |
| `generateLinkPreviews` | When true, `link` cards MAY fetch `<origin>/favicon.ico` (timeout 4000 ms, ≤ 512 KiB, cache per origin, failures included). Only ICO or PNG bodies are used; the icon replaces the type dot in the card's source chip. When false, no network request is made. |
| `showInScreenShare` | When false, screen-capture exclusion is requested. Unsupported on the current Linux backend; do not rely on it to hide clipboard content. |
| `soundCopy` / `soundPaste` | Play short synthesized feedback on capture / paste. Sounds are original synthesized tones, bundled nowhere — generated at runtime. |

---

### Platform capabilities

| Capability | Linux X11 | Linux Wayland | macOS | Windows |
| --- | --- | --- | --- | --- |
| `sourceApp` (§2.5) | yes | no | yes | yes |
| Transient markers (§2.2 rule 2) | no | no | yes | yes (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`=0) |
| Confidential / excluded apps (§2.2 rules 3–4) | yes | no | yes | yes |
| Global shortcut (§10) | yes | system binding to `clipdeck toggle` | yes | yes |
| `showInScreenShare=false` exclusion | no | no | yes | yes |
| Network link previews | yes | yes | yes | yes |
| Tray icon | StatusNotifierItem (needs a watcher) | same | menu bar | notification area |

Settings MUST omit controls whose capability is "no" on the running platform
and MUST explain unavailable source-app filtering. Stored values stay
preserved.

### Linux capability visibility (legacy `apps/linux` build)

Transient-marker filtering, screen-share exclusion and network link previews
are unsupported in the current Linux capture/rendering backend. Settings MUST
omit these unavailable controls. In a Wayland
session, clipboard-source identity is unknown: confidential-app filtering is
omitted and Settings explains that app exclusions cannot protect such captures.
Stored preference values remain preserved for format compatibility. Watch/pause
remains available. No OS permissions or simulated input are used to infer origins.

## 13. UI layer

The overlay presents: search field, sidebar (History / Pinned / pinboards),
horizontal card strip with per-type previews, paste-stack panel, hints row,
settings window. Linux keyboard: `←/→` select, `Enter` or double-click copy and
close, `Shift+Enter` copy plain and close, `Ctrl+E` edit, `Ctrl+C` copy without
closing, `Ctrl+S` stack, `Del` remove with confirmation, `Esc` returns from Settings or closes the clipboard overlay. Cards drag
to sidebar boards. Text inputs (search, clip editor, board rename) have a
caret and a selection: click places the caret, drag or `Shift` extends,
double-click selects a word, triple-click the line; `Ctrl+A/C/X/V`, `Home/End`
and `Backspace/Del` edit the focused input. In search, plain `←/→` still select
cards, `Shift+←/→` extend the text selection, and `Ctrl+C`/`Del` act on the
card unless search text is selected. In the editor `Shift+Enter` inserts a
newline. Paste reads the clipboard through the clipboard worker; copying
selected text writes it like any other copy. Removing from a board preserves History unless the user
opts into deleting from History. Each card has a pin/unpin control. No synthetic
input is used. External drag-out and manual card reordering are not implemented.
The strip loads bounded pages of summaries around the visible position.

Key routing for every UI context is normative in `fixtures/keymap.json`
(`primary` = Ctrl on Linux/Windows, Cmd on macOS). Plain letters in the strip
type into the search; pin is `primary+P`, focus search is `primary+F`.

### 13.1 Card context menu

Opened by secondary click on a card, the Menu key or Shift+F10 on the
selected card. Rows and their order are normative in
`fixtures/context-menu.json`. Row behavior: copyClose/copy/copyPlain/edit/
pin/stack/delete are the same actions as their shortcuts; moveToBoard opens
a submenu of boards plus "New board…"; removeFromBoard follows the board
removal confirmation; openLink opens the URL with the system handler;
saveImage writes the original PNG to a user-chosen path (in an encrypted
profile only after an explicit confirmation that the written file is
plaintext); copyHex/copyRgb copy the normalized color strings defined by
`colorConversion`. Escape or a click outside closes the menu without closing
the overlay.

### 13.2 Type filter

The toolbar shows the chips from `fixtures/type-filter.json` in order; one
chip is active (default `all`). The filter, the sidebar view and the search
query combine by AND. The active chip resets to `all` when the overlay is
shown.

### 13.4 Text selection

All text in inputs (search, dialog fields, settings fields) and the text of
cards (body, link title and URL, color value, file path, source app) is
selectable by mouse drag, and in inputs also by Shift+Arrow and primary+A.
Key routing for selected or focused text is the `text` context of
`fixtures/keymap.json`; it is tried before the surrounding context, so
primary+C copies a selection instead of the clip, and unlisted keys fall
through. A text copy writes only the selected text and does not close the
overlay. Typing or Backspace in an input replaces the selection.
A secondary click on text opens the text menu whose rows and enabled state
are normative in `fixtures/text-menu.json`. Inside a card, the text menu
opens only when that card holds a non-empty selection; otherwise the card
menu (§13.1) opens. A single click on a card still selects it, and a
double-click still copies the card and closes the overlay.

Text entry goes through the platform text-input system (IME), not raw key
codes, so every Unicode scalar can be typed: input methods (Chinese, Japanese,
Korean, Vietnamese…), dead keys and compose sequences, emoji pickers and
RTL scripts. While an IME composition is open its text is shown underlined
in the input, every key belongs to the IME, and no overlay shortcut fires.
Committed and composed text replace the composition, else the selection.
Offsets exchanged with the platform are UTF-16 code units; the model keeps
UTF-8 and never splits a scalar. Single-line inputs turn CR and LF into
spaces; text is otherwise stored as given (no Unicode normalization), so
combining marks, ZWJ sequences and astral characters survive unchanged.
Results are normative in `fixtures/text-input.json`. Clipboard text of any
Unicode content is captured, stored, searched, previewed and copied back
byte-identical; previews and summaries truncate on scalar boundaries.

### 13.3 Other UI rules

- Sidebar rows show item counts for History, Pinned, Paste Stack and each
  board; counts come from bounded `COUNT` queries.
- The Paste Stack view lists stacked items in pop order, lets the user switch
  FIFO/LIFO, unstack one item, or clear the stack.
- Delete confirmation offers "Don't ask again this session"; the choice is
  never persisted.
- Settings edits are a draft: Save commits, Revert discards, Back keeps the
  draft. `theme: "system"` follows the OS appearance.
- With no results, the strip shows an empty state with a Clear search action.
- Tray menu: Open ClipDeck, up to 3 recent clip previews (omitted while the
  profile is locked), Paste stack submenu (Pop next, items, Clear stack),
  Pause capture (checked when `watchEnabled == false`), Settings…, Quit.
  Tray icon states: idle, paused, locked/error, stack-active.
Thumbnail pixels use an 8 MiB LRU budget with at most 256 entries, including
failed loads. Cache validity follows the image key, target size and file
revision, not unrelated store changes. Thumbnail decoding skips PNG data over
32 MiB, images over 16 MiPixels, and filenames over 255 bytes. These limits
affect previews only; the original image remains available to copy.

## 14. Platform file security

The profile directory, its database, images, policy file, lock file and
control endpoint are private to the user who runs ClipDeck. Every check
fails closed: an error aborts start-up or the operation, never weakens it.

- **Linux and macOS:** directories 0700, files 0600 from creation, owner uid
  equal to the effective uid (`geteuid`), no group/other write on the
  profile, symlinks rejected and images opened with a device+inode check.
- **Windows:** the profile directory gets an explicit, protected DACL with a
  single entry, the current user's SID with full control, inherited by every
  file and subdirectory; inherited ACEs (including SYSTEM and
  Administrators) are removed. It is re-applied at every start and before the
  control endpoint is created, which fails unless the user owns the folder.
  Files are opened with `FILE_FLAG_OPEN_REPARSE_POINT` and rejected if they
  are links. The control channel is an AF_UNIX socket (Windows 10 1803+)
  at `<profile>\.ipc\control.sock`, inside that directory.
- **Default profile:** Linux `$XDG_DATA_HOME/clipdeck` (else
  `~/.local/share/clipdeck`), macOS `~/Library/Application Support/ClipDeck`,
  Windows `%APPDATA%\ClipDeck`. `CLIPDECK_USER_DATA` overrides all three.
- **Packages need no runtime installs:** Windows links the C runtime
  statically and its release job fails if the exe imports a DLL that is
  neither part of Windows nor shipped beside it; OpenSSL and SQLCipher are
  compiled in on every platform.
