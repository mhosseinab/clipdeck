//! Small OS integrations: system URL handler, keyboard settings, shortcut
//! command text. Each spawns a child and reaps it on a thread.
use std::path::Path;
use std::process::Command;

fn spawn_detached(mut command: Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opens an http(s) URL with the system handler. Other schemes are refused
/// so a clip cannot launch arbitrary handlers.
pub fn open_url(url: &str) -> std::io::Result<()> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || url.chars().any(char::is_control) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "only http and https links open"));
    }
    #[cfg(target_os = "macos")]
    let command = { let mut c = Command::new("open"); c.arg(url); c };
    #[cfg(target_os = "windows")]
    let command = { let mut c = Command::new("rundll32"); c.args(["url.dll,FileProtocolHandler", url]); c };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let command = { let mut c = Command::new("xdg-open"); c.arg(url); c };
    spawn_detached(command)
}

/// Opens the desktop's keyboard-shortcut settings (Linux GNOME only).
pub fn open_keyboard_settings() -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let mut command = Command::new("gnome-control-center");
        command.arg("keyboard");
        spawn_detached(command)
    }
    #[cfg(not(target_os = "linux"))]
    Err(std::io::Error::other("keyboard settings shortcut is Linux-only"))
}

/// The command a desktop custom shortcut should run to toggle the overlay.
pub fn shortcut_command() -> String {
    std::env::current_exe()
        .map(|path| shortcut_command_for(&path, std::env::var_os("SNAP").is_some()))
        .unwrap_or_else(|_| "clipdeck toggle".into())
}

pub fn shortcut_command_for(path: &Path, snap: bool) -> String {
    let path = if snap { Path::new("/snap/bin/clipdeck") } else { path };
    let path = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{path}\" toggle")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_open() {
        assert!(open_url("file:///etc/passwd").is_err());
        assert!(open_url("javascript:alert(1)").is_err());
        assert!(open_url("https://a\nb").is_err());
    }

    #[test]
    fn shortcut_command_quotes_path_and_prefers_snap_wrapper() {
        assert_eq!(shortcut_command_for(Path::new("/opt/a \"b\"/clipdeck"), false), "\"/opt/a \\\"b\\\"/clipdeck\" toggle");
        assert_eq!(shortcut_command_for(Path::new("/x"), true), "\"/snap/bin/clipdeck\" toggle");
    }
}
