# Vendored arboard 3.7.0 (MIT OR Apache-2.0)

Unmodified upstream release except one change in
`src/platform/linux/x11.rs` (`handle_selection_request`): requests for
`text/plain;charset=utf-8` and `text/plain;charset=UTF-8` are answered with
the stored `UTF8_STRING` data. Upstream advertises both names in `TARGETS`
but refuses them, and GNOME's XWayland bridge forwards Wayland apps' MIME
requests verbatim, so those apps pasted nothing.

Only what a path dependency needs is kept: the manifest (its `[[example]]`
entries removed), `src/`, the licenses and the README. Upstream's examples,
tools, CI workflow and lockfile are omitted.

Drop this directory and the `[patch.crates-io]` entries once an arboard
release serves every target it advertises.
