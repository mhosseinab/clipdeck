use super::*;

fn luminance(color: Hsla) -> f32 {
    let rgba: Rgba = color.into();
    let channel = |c: f32| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn every_figma_token_parses_in_both_modes() {
    let theme = Theme::load(ThemeMode::Dark).unwrap();
    assert_eq!(theme.dims.space, [4.0, 8.0, 12.0, 16.0, 20.0, 24.0]);
    assert_eq!(theme.dims.radius_window, 18.0);
    assert_ne!(theme.dark.canvas, theme.light.canvas);
}

#[test]
fn body_text_meets_wcag_aa_on_every_surface() {
    let theme = Theme::load(ThemeMode::Dark).unwrap();
    for colors in [theme.dark, theme.light] {
        for surface in [colors.canvas, colors.surface, colors.raised, colors.elevated, colors.editor] {
            assert!(contrast(colors.text, surface) >= 4.5, "primary text");
            assert!(contrast(colors.text_secondary, surface) >= 4.5, "secondary text");
        }
        assert!(contrast(colors.on_accent, colors.accent) >= 4.5, "button label");
    }
}

#[test]
fn system_mode_follows_the_os_appearance() {
    assert!(ThemeMode::System.is_dark(WindowAppearance::Dark));
    assert!(!ThemeMode::System.is_dark(WindowAppearance::Light));
    assert!(ThemeMode::Dark.is_dark(WindowAppearance::Light));
    assert_eq!(ThemeMode::from_setting("bogus"), ThemeMode::Dark);
    for mode in [ThemeMode::Dark, ThemeMode::Light, ThemeMode::System] {
        assert_eq!(ThemeMode::from_setting(mode.as_setting()), mode);
    }
}

#[test]
fn malformed_hex_is_rejected() {
    assert!(hex("7C9CFF").is_err());
    assert!(hex("#7C9").is_err());
    assert!(hex("#GGGGGG").is_err());
}
