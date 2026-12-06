//! Launch-at-login per behavior.md §11, one implementation per OS.
use std::path::{Path, PathBuf};

/// Enables or disables launch-at-login for `exe`.
pub fn apply(enable: bool, exe: &str) -> std::io::Result<()> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    apply_for(enable, exe, &home)
}

#[cfg(target_os = "linux")]
fn apply_for(enable: bool, exe: &str, home: &Path) -> std::io::Result<()> {
    clipdeck_core::apply_login_item_linux(enable, exe, home)
}

#[cfg(target_os = "macos")]
fn apply_for(enable: bool, exe: &str, home: &Path) -> std::io::Result<()> {
    let path = launch_agent_path(home);
    if !enable {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    std::fs::create_dir_all(path.parent().expect("agent dir"))?;
    std::fs::write(&path, launch_agent_plist(exe))
}

#[cfg(target_os = "windows")]
fn apply_for(enable: bool, exe: &str, _home: &Path) -> std::io::Result<()> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut cmd = std::process::Command::new("reg");
    if enable {
        cmd.args(["add", key, "/v", "ClipDeck", "/t", "REG_SZ", "/d", &format!("\"{exe}\""), "/f"]);
    } else {
        cmd.args(["delete", key, "/v", "ClipDeck", "/f"]);
    }
    let status = cmd.status()?;
    if status.success() || !enable { Ok(()) } else { Err(std::io::Error::other("reg add failed")) }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn apply_for(_: bool, _: &str, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("launch at login is not supported on this platform"))
}

/// `~/Library/LaunchAgents/io.github.mhosseinab.clipdeck.plist`.
pub fn launch_agent_path(home: &Path) -> PathBuf {
    home.join("Library").join("LaunchAgents").join(format!("{}.plist", crate::APP_ID))
}

/// LaunchAgent plist that starts `exe run` at login.
pub fn launch_agent_plist(exe: &str) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{}</string>\n  <key>ProgramArguments</key><array><string>{}</string><string>run</string></array>\n  <key>RunAtLoad</key><true/>\n</dict>\n</plist>\n",
        crate::APP_ID,
        escape(exe)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_agent_is_escaped_and_named_after_the_app_id() {
        let plist = launch_agent_plist("/Applications/A&B.app/clipdeck");
        assert!(plist.contains("A&amp;B"));
        assert!(plist.contains("<string>io.github.mhosseinab.clipdeck</string>"));
        assert!(launch_agent_path(Path::new("/Users/u")).ends_with("Library/LaunchAgents/io.github.mhosseinab.clipdeck.plist"));
    }
}
