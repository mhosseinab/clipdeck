//! Pure UI rules from behavior.md §13: key routing, context-menu rows, type
//! chips and color conversion. No GPUI types, so fixtures test them directly.

use clipdeck_core::ItemType;

/// Where a key press is routed (behavior.md §13, spec/fixtures/keymap.json).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyContext { Strip, Menu, Dialog, Editor, Settings, Recording, Text }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    SelectPrev, SelectNext, CopyClose, CopyPlainClose, Copy, Edit, ToggleStack, TogglePin,
    FocusSearch, SelectQuery, Delete, QueryPop, QueryPush, OpenMenu, Close,
    MenuNext, MenuPrev, SubmenuOpen, SubmenuClose, MenuActivate, MenuClose,
    DialogCancel, DialogConfirm, InsertNewline, EditorSave, EditorCancel,
    SettingsBack, RecordCancel,
    CopySelection, CutSelection, Paste, SelectAll, ExtendLeft, ExtendRight, OpenTextMenu,
}

/// A key in the fixture's DOM-style naming (`KeyP`, `ArrowLeft`, `F10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods { pub primary: bool, pub shift: bool }

pub fn route_key(context: KeyContext, key: &str, mods: Mods) -> Option<KeyAction> {
    use KeyAction::*;
    let printable = key.starts_with("Key") || key.starts_with("Digit");
    Some(match context {
        KeyContext::Strip => match key {
            "Escape" => Close,
            _ if mods.primary => match key {
                "KeyC" => Copy,
                "KeyE" => Edit,
                "KeyS" => ToggleStack,
                "KeyP" => TogglePin,
                "KeyF" => FocusSearch,
                "KeyA" => SelectQuery,
                _ => return None,
            },
            "ArrowLeft" => SelectPrev,
            "ArrowRight" => SelectNext,
            "Tab" if mods.shift => SelectPrev,
            "Tab" => SelectNext,
            "Enter" if mods.shift => CopyPlainClose,
            "Enter" => CopyClose,
            "Delete" => Delete,
            "Backspace" => QueryPop,
            "ContextMenu" => OpenMenu,
            "F10" if mods.shift => OpenMenu,
            _ if printable => QueryPush,
            _ => return None,
        },
        KeyContext::Menu => match key {
            "ArrowDown" => MenuNext,
            "ArrowUp" => MenuPrev,
            "ArrowRight" => SubmenuOpen,
            "ArrowLeft" => SubmenuClose,
            "Enter" => MenuActivate,
            "Escape" => MenuClose,
            _ => return None,
        },
        KeyContext::Dialog => match key {
            "Escape" => DialogCancel,
            "Enter" => DialogConfirm,
            _ => return None,
        },
        KeyContext::Editor => match key {
            "Enter" if mods.primary => EditorSave,
            "Enter" => InsertNewline,
            "Escape" => EditorCancel,
            _ => return None,
        },
        KeyContext::Text => match key {
            "KeyC" if mods.primary => CopySelection,
            "KeyX" if mods.primary => CutSelection,
            "KeyV" if mods.primary => Paste,
            "KeyA" if mods.primary => SelectAll,
            "ArrowLeft" if mods.shift && !mods.primary => ExtendLeft,
            "ArrowRight" if mods.shift && !mods.primary => ExtendRight,
            "ContextMenu" if !mods.primary => OpenTextMenu,
            _ => return None,
        },
        KeyContext::Settings => match key { "Escape" => SettingsBack, _ => return None },
        KeyContext::Recording => match key { "Escape" => RecordCancel, _ => return None },
    })
}

/// Converts a GPUI key name (`left`, `a`, `f10`) to the fixture naming.
pub fn fixture_key_name(gpui_key: &str) -> String {
    match gpui_key {
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "tab" => "Tab".into(),
        "enter" => "Enter".into(),
        "escape" => "Escape".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "menu" => "ContextMenu".into(),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => format!("Key{}", k.to_ascii_uppercase()),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => format!("Digit{k}"),
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok() => k.to_ascii_uppercase(),
        other => other.to_string(),
    }
}

/// Card context-menu row (behavior.md §13.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRow {
    CopyClose, Copy, CopyPlain, Sep, Edit, Pin, Unpin, Stack, Unstack, MoveToBoard,
    OpenLink, SaveImage, CopyHex, CopyRgb, RemoveFromBoard, Delete,
}

impl MenuRow {
    pub fn id(self) -> &'static str {
        match self {
            MenuRow::CopyClose => "copyClose",
            MenuRow::Copy => "copy",
            MenuRow::CopyPlain => "copyPlain",
            MenuRow::Sep => "sep",
            MenuRow::Edit => "edit",
            MenuRow::Pin => "pin",
            MenuRow::Unpin => "unpin",
            MenuRow::Stack => "stack",
            MenuRow::Unstack => "unstack",
            MenuRow::MoveToBoard => "moveToBoard",
            MenuRow::OpenLink => "openLink",
            MenuRow::SaveImage => "saveImage",
            MenuRow::CopyHex => "copyHex",
            MenuRow::CopyRgb => "copyRgb",
            MenuRow::RemoveFromBoard => "removeFromBoard",
            MenuRow::Delete => "delete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MenuRow::CopyClose => "Copy and close",
            MenuRow::Copy => "Copy",
            MenuRow::CopyPlain => "Copy as plain text",
            MenuRow::Sep => "",
            MenuRow::Edit => "Edit",
            MenuRow::Pin => "Pin",
            MenuRow::Unpin => "Unpin",
            MenuRow::Stack => "Add to stack",
            MenuRow::Unstack => "Remove from stack",
            MenuRow::MoveToBoard => "Move to board",
            MenuRow::OpenLink => "Open link",
            MenuRow::SaveImage => "Save image…",
            MenuRow::CopyHex => "Copy as HEX",
            MenuRow::CopyRgb => "Copy as RGB",
            MenuRow::RemoveFromBoard => "Remove from board",
            MenuRow::Delete => "Delete",
        }
    }

    pub fn shortcut(self) -> Option<&'static str> {
        match self {
            MenuRow::CopyClose => Some("Enter"),
            MenuRow::Copy => Some("primary+C"),
            MenuRow::CopyPlain => Some("Shift+Enter"),
            MenuRow::Edit => Some("primary+E"),
            MenuRow::Pin | MenuRow::Unpin => Some("primary+P"),
            MenuRow::Stack | MenuRow::Unstack => Some("primary+S"),
            MenuRow::Delete => Some("Del"),
            _ => None,
        }
    }
}

pub fn menu_rows(kind: ItemType, pinned: bool, stacked: bool, in_board: bool) -> Vec<MenuRow> {
    use MenuRow::*;
    let mut rows = vec![CopyClose, Copy, CopyPlain, Sep];
    if !matches!(kind, ItemType::Image | ItemType::File) {
        rows.push(Edit);
    }
    rows.push(if pinned { Unpin } else { Pin });
    rows.push(if stacked { Unstack } else { Stack });
    rows.extend([MoveToBoard, Sep]);
    match kind {
        ItemType::Link => rows.extend([OpenLink, Sep]),
        ItemType::Image => rows.extend([SaveImage, Sep]),
        ItemType::Color => rows.extend([CopyHex, CopyRgb, Sep]),
        _ => {}
    }
    if in_board {
        rows.push(RemoveFromBoard);
    }
    rows.push(Delete);
    rows
}

/// Overlay type chips in display order (behavior.md §13.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chip { #[default] All, Text, Link, Code, Image, Color, File }

impl Chip {
    pub const ALL: [Chip; 7] = [Chip::All, Chip::Text, Chip::Link, Chip::Code, Chip::Image, Chip::Color, Chip::File];

    pub fn id(self) -> &'static str {
        ["all", "text", "link", "code", "image", "color", "file"][self as usize]
    }

    pub fn label(self) -> &'static str {
        ["All", "Text", "Links", "Code", "Images", "Colors", "Files"][self as usize]
    }

    /// Item types shown; empty means no type restriction.
    pub fn kinds(self) -> Vec<ItemType> {
        match self {
            Chip::All => vec![],
            Chip::Text => vec![ItemType::Text, ItemType::Html],
            Chip::Link => vec![ItemType::Link],
            Chip::Code => vec![ItemType::Code],
            Chip::Image => vec![ItemType::Image],
            Chip::Color => vec![ItemType::Color],
            Chip::File => vec![ItemType::File],
        }
    }
}

/// Parsed color clip: RGB channels and an optional alpha in 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba { pub r: u8, pub g: u8, pub b: u8, pub a: Option<f64> }

pub fn parse_color(content: &str) -> Option<Rgba> {
    let text = content.trim();
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let full: String = match hex.len() {
            3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => hex.into(),
            _ => return None,
        };
        let at = |i: usize| u8::from_str_radix(&full[i..i + 2], 16).ok();
        let a = if full.len() == 8 { Some(f64::from(at(6)?) / 255.0) } else { None };
        return Some(Rgba { r: at(0)?, g: at(2)?, b: at(4)?, a });
    }
    let body = text.strip_prefix("rgba(").or_else(|| text.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = body.split(',').map(str::trim).collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let a = match parts.get(3) {
        Some(value) => Some(value.parse::<f64>().ok().filter(|a| (0.0..=1.0).contains(a))?),
        None => None,
    };
    Some(Rgba { r: parts[0].parse().ok()?, g: parts[1].parse().ok()?, b: parts[2].parse().ok()?, a })
}

pub fn color_hex(content: &str) -> Option<String> {
    let c = parse_color(content)?;
    Some(match c.a {
        None => format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        Some(a) => format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, (a * 255.0).round() as u8),
    })
}

pub fn color_rgb(content: &str) -> Option<String> {
    let c = parse_color(content)?;
    Some(match c.a {
        None => format!("rgb({}, {}, {})", c.r, c.g, c.b),
        Some(a) => {
            let a = format!("{a:.3}");
            let a = a.trim_end_matches('0').trim_end_matches('.');
            format!("rgba({}, {}, {}, {a})", c.r, c.g, c.b)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures").join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn kind(name: &str) -> ItemType {
        serde_json::from_value(Value::String(name.into())).unwrap()
    }

    #[test]
    fn keymap_fixture() {
        for case in fixture("keymap.json")["cases"].as_array().unwrap() {
            let context = match case["context"].as_str().unwrap() {
                "strip" => KeyContext::Strip,
                "menu" => KeyContext::Menu,
                "dialog" => KeyContext::Dialog,
                "editor" => KeyContext::Editor,
                "settings" => KeyContext::Settings,
                "recording" => KeyContext::Recording,
                "text" => KeyContext::Text,
                other => panic!("unknown context {other}"),
            };
            let mods: Vec<&str> = case["mods"].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect();
            let mods = Mods { primary: mods.contains(&"primary"), shift: mods.contains(&"shift") };
            let action = route_key(context, case["key"].as_str().unwrap(), mods);
            let expected = case["expected"].as_str().unwrap();
            let want = if expected == "ignore" { "None".to_string() } else { format!("Some({expected})") };
            assert_eq!(format!("{action:?}").to_lowercase(), want.to_lowercase(), "{}", case["id"]);
        }
    }

    #[test]
    fn gpui_key_names_map_to_fixture_names() {
        assert_eq!(fixture_key_name("left"), "ArrowLeft");
        assert_eq!(fixture_key_name("p"), "KeyP");
        assert_eq!(fixture_key_name("7"), "Digit7");
        assert_eq!(fixture_key_name("f10"), "F10");
    }

    #[test]
    fn context_menu_fixture() {
        let data = fixture("context-menu.json");
        for case in data["cases"].as_array().unwrap() {
            let rows = menu_rows(kind(case["type"].as_str().unwrap()), case["pinned"].as_bool().unwrap(),
                case["stacked"].as_bool().unwrap(), case["inBoard"].as_bool().unwrap());
            let ids: Vec<&str> = rows.iter().map(|r| r.id()).collect();
            let expected: Vec<&str> = case["expected"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert_eq!(ids, expected, "{}", case["id"]);
        }
        for case in data["colorConversion"].as_array().unwrap() {
            let content = case["content"].as_str().unwrap();
            assert_eq!(color_hex(content).as_deref(), case["hex"].as_str(), "{}", case["id"]);
            assert_eq!(color_rgb(content).as_deref(), case["rgb"].as_str(), "{}", case["id"]);
        }
    }

    #[test]
    fn type_filter_fixture() {
        let data = fixture("type-filter.json");
        let chips: Vec<&str> = Chip::ALL.iter().map(|c| c.id()).collect();
        let expected: Vec<&str> = data["chips"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(chips, expected);
        for case in data["cases"].as_array().unwrap() {
            let chip = Chip::ALL.into_iter().find(|c| c.id() == case["chip"]).unwrap();
            let mut shown: Vec<&str> = if chip == Chip::All {
                ["text", "html", "link", "code", "image", "color", "file"].to_vec()
            } else {
                chip.kinds().iter().map(|k| k.as_str()).collect()
            };
            let mut want: Vec<&str> = case["expected"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            shown.sort();
            want.sort();
            assert_eq!(shown, want, "{}", case["id"]);
        }
    }
}
