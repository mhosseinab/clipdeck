//! ClipDeck GPUI components matching the Figma "Components" page. Styling
//! reads tokens from `clipdeck_theme`; behavior stays in the caller.

pub mod controls;
pub mod keycap;
pub mod text;

pub use controls::{button, chip, menu_item, menu_separator, segmented, sidebar_item, toggle, ButtonKind};
pub use keycap::{hint, Keycap};
pub use text::TextField;
