//! ClipDeck design tokens. `tokens.json` is exported from the Figma file
//! `mwfWC04airHF4BW8pBgGfR` (collections `cd/color`, `cd/dimension`); every
//! token there is a field here, and parsing fails on a missing token.

use gpui::{App, Global, Hsla, Rgba, WindowAppearance};
use serde::Deserialize;
use std::collections::BTreeMap;

const TOKENS: &str = include_str!("../tokens.json");

/// Which palette to draw with. `System` follows the OS appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
    System,
}

impl ThemeMode {
    /// Parses the `theme` setting; unknown values fall back to dark (the default).
    pub fn from_setting(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "system" => Self::System,
            _ => Self::Dark,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    /// Resolves `System` against the window appearance.
    pub fn is_dark(self, appearance: WindowAppearance) -> bool {
        match self {
            Self::Dark => true,
            Self::Light => false,
            Self::System => matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        }
    }
}

/// Semantic colors, one field per Figma `cd/color` variable.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub canvas: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub elevated: Hsla,
    pub editor: Hsla,
    pub scrim: Hsla,
    pub border_subtle: Hsla,
    pub border_control: Hsla,
    pub border_focus: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub accent_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub type_text: Hsla,
    pub type_link: Hsla,
    pub type_code: Hsla,
    pub type_color: Hsla,
    pub type_image: Hsla,
    pub type_file: Hsla,
    pub type_html: Hsla,
    pub pin: Hsla,
    pub stack: Hsla,
}

impl Colors {
    /// The badge color for a clip type (`ItemType::as_str`).
    pub fn for_type(&self, kind: &str) -> Hsla {
        match kind {
            "link" => self.type_link,
            "code" => self.type_code,
            "color" => self.type_color,
            "image" => self.type_image,
            "file" => self.type_file,
            "html" => self.type_html,
            _ => self.type_text,
        }
    }
}

/// Spacing and radii from `cd/dimension`, in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Dimensions {
    pub space: [f32; 6],
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub radius_window: f32,
}

#[derive(Deserialize)]
struct Raw {
    color: BTreeMap<String, BTreeMap<String, String>>,
    dimension: BTreeMap<String, f32>,
}

/// The active theme, installed as a GPUI global.
#[derive(Clone, Debug)]
pub struct Theme {
    pub mode: ThemeMode,
    pub dark: Colors,
    pub light: Colors,
    pub dims: Dimensions,
    /// The palette currently drawn (mode resolved against the OS appearance).
    pub colors: Colors,
    pub is_dark: bool,
}

impl Global for Theme {}

pub fn hex(value: &str) -> Result<Hsla, String> {
    let digits = value.strip_prefix('#').ok_or_else(|| format!("{value}: missing #"))?;
    let n = u32::from_str_radix(digits, 16).map_err(|e| format!("{value}: {e}"))?;
    if digits.len() != 6 {
        return Err(format!("{value}: expected #RRGGBB"));
    }
    Ok(Rgba {
        r: ((n >> 16) & 0xff) as f32 / 255.0,
        g: ((n >> 8) & 0xff) as f32 / 255.0,
        b: (n & 0xff) as f32 / 255.0,
        a: 1.0,
    }
    .into())
}

fn palette(raw: &Raw, mode: &str) -> Result<Colors, String> {
    let get = |name: &str| -> Result<Hsla, String> {
        let entry = raw.color.get(name).ok_or_else(|| format!("missing color token {name}"))?;
        hex(entry.get(mode).ok_or_else(|| format!("{name}: missing {mode} value"))?)
    };
    Ok(Colors {
        canvas: get("bg/canvas")?,
        surface: get("bg/surface")?,
        raised: get("bg/raised")?,
        elevated: get("bg/elevated")?,
        editor: get("bg/editor")?,
        scrim: get("bg/scrim")?,
        border_subtle: get("border/subtle")?,
        border_control: get("border/control")?,
        border_focus: get("border/focus")?,
        text: get("text/primary")?,
        text_secondary: get("text/secondary")?,
        text_tertiary: get("text/tertiary")?,
        accent: get("accent/action")?,
        on_accent: get("accent/on")?,
        accent_soft: get("accent/soft")?,
        danger: get("danger")?,
        danger_soft: get("danger/soft")?,
        success: get("success")?,
        type_text: get("type/text")?,
        type_link: get("type/link")?,
        type_code: get("type/code")?,
        type_color: get("type/color")?,
        type_image: get("type/image")?,
        type_file: get("type/file")?,
        type_html: get("type/html")?,
        pin: get("pin")?,
        stack: get("stack")?,
    })
}

impl Theme {
    pub fn load(mode: ThemeMode) -> Result<Self, String> {
        let raw: Raw = serde_json::from_str(TOKENS).map_err(|e| e.to_string())?;
        if raw.color.len() != 27 {
            return Err(format!("expected 27 color tokens, found {}", raw.color.len()));
        }
        let dim = |name: &str| raw.dimension.get(name).copied().ok_or_else(|| format!("missing dimension {name}"));
        let dims = Dimensions {
            space: [dim("space/1")?, dim("space/2")?, dim("space/3")?, dim("space/4")?, dim("space/5")?, dim("space/6")?],
            radius_sm: dim("radius/sm")?,
            radius_md: dim("radius/md")?,
            radius_lg: dim("radius/lg")?,
            radius_window: dim("radius/window")?,
        };
        let dark = palette(&raw, "Dark")?;
        let light = palette(&raw, "Light")?;
        Ok(Theme { mode, dark, light, dims, colors: dark, is_dark: true })
    }

    /// Re-resolves the drawn palette for a mode and OS appearance.
    pub fn apply(&mut self, mode: ThemeMode, appearance: WindowAppearance) {
        self.mode = mode;
        self.is_dark = mode.is_dark(appearance);
        self.colors = if self.is_dark { self.dark } else { self.light };
    }
}

/// Installs the theme global. Tokens are compiled in, so failure is a build bug.
pub fn init(mode: ThemeMode, cx: &mut App) -> Result<(), String> {
    let mut theme = Theme::load(mode)?;
    theme.apply(mode, cx.window_appearance());
    cx.set_global(theme);
    Ok(())
}

/// Shorthand for the active palette.
pub fn colors(cx: &App) -> Colors {
    cx.global::<Theme>().colors
}

#[cfg(test)]
#[path = "theme_tests.rs"]
mod tests;

/// UI font: the desktop sans family, with color emoji families tried
/// before the system fallback so emoji sequences (flags, ZWJ, keycaps) are
/// shaped in one face. Needs the vendored gpui_wgpu patch on Linux
/// (vendor/gpui_wgpu/PATCHES.md); families missing on a platform are skipped.
pub fn ui_font() -> gpui::Font {
    gpui::Font {
        family: ui_family().clone(),
        features: gpui::FontFeatures::default(),
        fallbacks: Some(gpui::FontFallbacks::from_fonts(
            ["Noto Color Emoji", "Apple Color Emoji", "Segoe UI Emoji", "Twemoji"].map(String::from).to_vec(),
        )),
        weight: gpui::FontWeight::NORMAL,
        style: gpui::FontStyle::Normal,
    }
}

/// Primary UI family. GPUI maps `.SystemUIFont` to "IBM Plex Sans" on Linux,
/// which most desktops lack; when the primary family fails to load, the
/// emoji fallback chain is lost too. Ask fontconfig for the desktop's sans
/// family instead (once). macOS and Windows keep the system UI font.
fn ui_family() -> &'static gpui::SharedString {
    static FAMILY: std::sync::OnceLock<gpui::SharedString> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| {
        if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            std::process::Command::new("fc-match")
                .args(["-f", "%{family[0]}", "sans-serif"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty())
                .map(Into::into)
                .unwrap_or_else(|| ".SystemUIFont".into())
        } else {
            ".SystemUIFont".into()
        }
    })
}
