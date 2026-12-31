# Vendored arboard 3.7.0 (MIT OR Apache-2.0)

Upstream release with two changes, both in `src/platform/linux/x11.rs`.

## 1. Serve every advertised text target (`handle_selection_request`)

Requests for `text/plain;charset=utf-8` and `text/plain;charset=UTF-8` are
answered with the stored `UTF8_STRING` data. Upstream advertises both names in
`TARGETS` but refuses them, and GNOME's XWayland bridge forwards Wayland apps'
MIME requests verbatim, so those apps pasted nothing.

Upstream: issue https://github.com/1Password/arboard/issues/260, fixed by the
equivalent PR https://github.com/1Password/arboard/pull/261 (open at the time
of vendoring).

## 2. Reliable reads (`Inner::read`, `Inner::read_single`)

Upstream's read path lost clipboard captures:

- An owner that answered with a property type other than the requested target
  (for example `STRING`, or `text/plain;charset=utf-8` for a `UTF8_STRING`
  request) made `read` fail with "incorrect type" instead of trying the next
  format, so that copy was never read. Replies of any type are now accepted;
  `STRING` replies keep the `STRING` format so they decode as Latin-1.
- Every read created and destroyed its own requestor window. A read that timed
  out left `ConvertSelection` requests pending against a destroyed window
  (issue https://github.com/1Password/arboard/issues/265), and one unanswered
  read tried all six text formats at 4 s each. One requestor window is now kept
  and reused; each request uses its own property from a rotating set, and late
  or unrelated `SelectionNotify` events are ignored.
- A timeout was reported as `ContentNotAvailable`, the same as an empty
  clipboard. It now ends the read with `Error::Unknown` and stops trying more
  formats, so a caller can tell "no answer" from "no text".
- `INCR` transfers waited 10 ms between segments; the wait is now 4 s from the
  last segment.

## Kept files

Only what a path dependency needs is kept: the manifest (its `[[example]]`
entries removed), `src/`, the licenses and the README. Upstream's examples,
tools, CI workflow and lockfile are omitted.

Drop this directory and the `[patch.crates-io]` entries once an arboard
release includes both fixes.
