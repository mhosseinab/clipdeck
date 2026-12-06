# gpui_wgpu patches (ClipDeck)

Source: zed-industries/zed @ 0cc1ffb6b324165ec173a016c5548520c1eeb7ec,
`crates/gpui_wgpu`, Apache-2.0 (LICENSE-APACHE kept). `Cargo.toml` resolves
the Zed workspace-inherited keys to that revision's values; benches and
dev-dependencies are dropped. Wired in with `[patch]` in the root manifest.

## 1. Emoji and non-Latin faces in user font fallback chains

Upstream `load_family` skips any face without a glyph for Latin `m` (the
editor measures `m` and would panic). That rule also ran for families
loaded into a `FontFallbacks` chain, so color emoji fonts (no Latin) were
silently dropped from the chain. cosmic-text's own fallback then shaped
each regional indicator of a flag (🇮🇷) in a font that has the single
letters (FreeSans, Unifont), drawing two boxes instead of a flag.

Patch: `load_family_as(.., as_fallback)`; the `m` check applies only when
the family is loaded as a primary font, including when a face cached for a
fallback chain is later requested as primary. Search for `CLIPDECK PATCH`.

Upstream: not on zed `main` as of 344bcda0 (2026-12-06). Open PRs for the
same bug: zed-industries/zed#67137 ("gpui_wgpu: Keep fallback fonts without a
Latin glyph in the fallback chain") and zed-industries/zed#67536 ("gpui: Load
fonts without a Latin `m` glyph"); issue zed-industries/zed#61660. When one
merges, bump the Zed pin past it and delete this vendored crate.

To update: copy the crate from the new Zed revision, re-apply this patch,
update the revision in Cargo.toml here and in the root manifest. Remove the
vendored crate once upstream accepts an equivalent change.
