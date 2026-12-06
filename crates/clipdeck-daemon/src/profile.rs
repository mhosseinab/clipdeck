//! Profile location, single-instance lock, private control socket and CLI
//! export/import. Unix: modes 0700/0600 and uid checks. Windows: the
//! profile gets a protected owner-only DACL (`clipdeck_core::fsec`) and the
//! control channel is an AF_UNIX socket (Windows 10 1803+) inside it.

use crate::events::{AppEvent, EventLoopProxy};
use crate::state::AppState;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use clipdeck_core::fsec;
use std::time::Duration;

const MAX_CONTROL_BYTES: u64 = 32;

pub fn user_data() -> PathBuf {
    if cfg!(windows) {
        if let Some(path) = std::env::var_os("CLIPDECK_USER_DATA") {
            return PathBuf::from(path);
        }
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return appdata.join("ClipDeck");
        }
    }
    if cfg!(target_os = "macos") && std::env::var_os("CLIPDECK_USER_DATA").is_none() {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return home.join("Library").join("Application Support").join("ClipDeck");
        }
    }
    profile_directory(std::env::var_os("CLIPDECK_USER_DATA"),
        std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
}

pub fn profile_directory(override_path: Option<std::ffi::OsString>, xdg_data: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(p) = override_path {
        return PathBuf::from(p);
    }
    if let Some(path) = xdg_data.map(PathBuf::from).filter(|path| path.is_absolute()) {
        return path.join("clipdeck");
    }
    let home = home.map(PathBuf::from).unwrap_or_default();
    home.join(".local").join("share").join("clipdeck")
}

pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn export_profile(data: &Path, path: &Path) -> Result<(), String> {
    let app = AppState::try_open(data)?;
    export_state(&app, path)
}

/// Exports an open profile (the running daemon's) to `path` atomically,
/// refusing destinations inside protected profile data.
pub fn export_state(app: &AppState, path: &Path) -> Result<(), String> {
    let destination = export_destination(app.profile_path(), path).map_err(|error| error.to_string())?;
    write_export_atomically(&destination, |output| app.store.export_to_writer(output))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn export_destination(profile: &Path, path: &Path) -> std::io::Result<PathBuf> {
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidInput,
        "export destination must not replace ClipDeck profile data or use a linked file");
    let profile = profile.canonicalize()?;
    let name = path.file_name().ok_or_else(invalid)?;
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new(".")).canonicalize()?;
    let destination = parent.join(name);
    if let Ok(relative) = destination.strip_prefix(&profile) {
        let first = relative.components().next().ok_or_else(invalid)?;
        let first = first.as_os_str().to_string_lossy();
        if matches!(first.as_ref(), "store" | ".ipc" | "images" | "instance.lock"
            | "clipdeck-security.json" | "clipdeck-store.json" | ".clipdeck-storage")
            || first.starts_with("store-") || first.starts_with("clipdeck.sqlite3")
            || first.starts_with(".security-") || first.starts_with(".export-") {
            return Err(invalid());
        }
    }
    match std::fs::symlink_metadata(&destination) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() || link_count(&metadata) > 1 => return Err(invalid()),
        Ok(_) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error),
    }
    Ok(destination)
}

fn write_export_atomically(
    destination: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = destination.parent().expect("validated export parent");
    let temporary = parent.join(format!(".export-{}.tmp", clipdeck_core::store::uuid_v4ish()));
    let file = fsec::private_options(std::fs::OpenOptions::new().write(true).create_new(true))
        .open(&temporary)?;
    let result = (|| {
        let mut output = std::io::BufWriter::new(file);
        write(&mut output)?;
        output.flush()?;
        output.get_ref().sync_all()?;
        std::fs::rename(&temporary, destination)?;
        fsec::sync_dir(parent)
    })();
    let _ = std::fs::remove_file(temporary);
    result
}

pub fn import_profile(data: &Path, path: &Path) -> Result<clipdeck_core::ImportCounts, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut app = AppState::try_open(data)?;
    let counts = app.store.import_from_reader(std::io::BufReader::new(file))
        .map_err(|error| error.to_string())?;
    app.save();
    Ok(counts)
}

/* ---------- single-instance control channel -> AppEvents ---------- */

pub fn send_command(cmd: &str) -> std::io::Result<()> {
    let path = control_socket_path(&user_data())?;
    verify_private_directory(path.parent().expect("control socket parent"))?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(Duration::from_millis(250)))?;
    stream.write_all(cmd.as_bytes())
}

/// Hard links to an export target (Unix); Windows std cannot read the count.
fn link_count(metadata: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        metadata.nlink()
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        1
    }
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

fn denied(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, message)
}

/// A real (not linked) directory owned by this user and not writable by others.
fn owned_directory(path: &Path) -> std::io::Result<std::fs::Metadata> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(denied(format!("{} must be a real directory", path.display())));
    }
    #[cfg(unix)]
    if metadata.uid() != current_uid() || metadata.mode() & 0o022 != 0 {
        return Err(denied(format!("{} must be an owned directory, not writable by other users", path.display())));
    }
    Ok(metadata)
}

/// Unix: verifies 0700. Windows: (re)applies the protected owner-only DACL,
/// which fails closed if this user cannot set it (i.e. does not own it).
fn verify_private_directory(path: &Path) -> std::io::Result<()> {
    let metadata = owned_directory(path)?;
    #[cfg(windows)]
    fsec::restrict_dir(path)?;
    if !fsec::is_owner_only(&metadata) {
        return Err(denied(format!("{} must have owner-only permissions (0700)", path.display())));
    }
    Ok(())
}

fn create_private_dir(path: &Path, recursive: bool) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path)
}

pub fn control_socket_path(data: &Path) -> std::io::Result<PathBuf> {
    let profile = data.canonicalize()?;
    owned_directory(&profile)?;
    Ok(profile.join(".ipc").join("control.sock"))
}

pub fn prepare_control_socket(data: &Path) -> std::io::Result<PathBuf> {
    let socket = control_socket_path(data)?;
    let directory = socket.parent().expect("control socket parent");
    match create_private_dir(directory, false) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
        Err(error) => return Err(error),
    }
    verify_private_directory(directory)?;
    Ok(socket)
}

pub fn lock_profile(data: &Path) -> std::io::Result<std::fs::File> {
    create_private_dir(data, true)?;
    let profile = data.canonicalize()?;
    let metadata = std::fs::symlink_metadata(&profile)?;
    #[cfg(unix)]
    let foreign = metadata.uid() != current_uid();
    #[cfg(windows)]
    let foreign = false; // restrict_dir below fails unless we own it
    if !metadata.is_dir() || foreign {
        return Err(denied("profile must be a directory owned by the current user".into()));
    }
    // Earlier versions inherited umask (commonly 0002), allowing group writes.
    // Seal only this app-owned profile before creating its private endpoint.
    fsec::restrict_dir(&profile)?;
    let path = profile.join("instance.lock");
    if let Ok(metadata) = std::fs::symlink_metadata(&path) {
        #[cfg(unix)]
        let foreign = metadata.uid() != current_uid();
        #[cfg(windows)]
        let foreign = false;
        if !metadata.is_file() || metadata.file_type().is_symlink() || foreign {
            return Err(denied("invalid profile lock file".into()));
        }
    }
    let lock = fsec::private_options(std::fs::OpenOptions::new().create(true).truncate(false)
        .read(true).write(true)).open(path)?;
    lock.try_lock().map_err(std::io::Error::from)?;
    // Keep this descriptor alive for every operation that can write the store.
    // Never unlink the lock file: that would allow locking a different inode.
    Ok(lock)
}

/// Called while holding the profile lock, so stale recovery cannot race another
/// ClipDeck process for this profile. Never unlink a non-socket path.
pub fn bind_control_listener(path: &Path) -> std::io::Result<UnixListener> {
    let bind = || -> std::io::Result<UnixListener> {
        let listener = UnixListener::bind(path)?;
        fsec::restrict_file(path)?;
        Ok(listener)
    };
    match bind() {
        Ok(listener) => Ok(listener),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            if UnixStream::connect(path).is_ok() {
                return Err(error);
            }
            let metadata = std::fs::symlink_metadata(path)?;
            #[cfg(unix)]
            let foreign = !metadata.file_type().is_socket() || metadata.uid() != current_uid();
            // Windows: the endpoint lives in the owner-only .ipc directory
            // verified above; anything there that is not a directory is ours.
            #[cfg(windows)]
            let foreign = metadata.is_dir();
            if foreign {
                return Err(denied("refusing to remove a non-socket or foreign control endpoint".into()));
            }
            std::fs::remove_file(path)?;
            bind()
        }
        Err(error) => Err(error),
    }
}

pub fn read_control_event(stream: &mut UnixStream) -> std::io::Result<Option<AppEvent>> {
    stream.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut command = String::new();
    stream.take(MAX_CONTROL_BYTES + 1).read_to_string(&mut command)?;
    if command.len() as u64 > MAX_CONTROL_BYTES {
        return Ok(None);
    }
    Ok(match command.trim() {
        "quit" => Some(AppEvent::Quit),
        "settings" => Some(AppEvent::OpenSettings),
        "open" => Some(AppEvent::Show),
        "toggle" => Some(AppEvent::Toggle),
        _ => None,
    })
}

pub fn spawn_control_server(listener: UnixListener, events: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let Ok(Some(event)) = read_control_event(&mut s) else { continue };
            let quit = matches!(event, AppEvent::Quit);
            if events.send_event(event).is_err() || quit {
                break;
            }
        }
    });
}

/* ---------- daemon ---------- */

pub fn lock_daemon_profile(data: &Path) -> std::io::Result<std::fs::File> {
    let restarting = std::env::var_os("CLIPDECK_ENCRYPTION_RESTART").is_some();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match lock_profile(data) {
            Err(error) if restarting && error.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn prefer_x11(force: Option<bool>, wayland: bool, display: bool, desktop: &str) -> bool {
    // GNOME's native Wayland protocol has no client always-on-top request.
    // Reuse the existing XWayland path, where the ABOVE hint is supported.
    force.unwrap_or_else(|| wayland && display && desktop.split(':').any(|part| part.eq_ignore_ascii_case("gnome")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn export_rejects_native_profile_paths_without_changing_them() {
        let profile = std::env::temp_dir().join(format!("clipdeck-export-{}", clipdeck_core::store::uuid_v4ish()));
        let _lock = lock_profile(&profile).unwrap();
        export_profile(&profile, &profile.join("export.json")).unwrap();
        let policy = profile.join("clipdeck-security.json");
        let before = std::fs::read(&policy).unwrap();
        assert!(export_profile(&profile, &policy).is_err());
        assert_eq!(std::fs::read(&policy).unwrap(), before);
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn export_paths_resolve_aliases_and_protect_all_reserved_locations() {
        let profile = std::env::temp_dir().join(format!("clipdeck-export-paths-{}", clipdeck_core::store::uuid_v4ish()));
        let _lock = lock_profile(&profile).unwrap();
        for directory in ["store", "store-old", ".ipc", "images", "ordinary"] {
            std::fs::create_dir(profile.join(directory)).unwrap();
        }
        for path in ["store/clipdeck.sqlite3", "store-old/export.json", ".ipc/control.sock",
            "instance.lock", "clipdeck-security.json", "clipdeck.sqlite3-wal", "images/new.png",
            "clipdeck-store.json", ".security-test.tmp", ".clipdeck-storage"] {
            assert!(export_destination(&profile, &profile.join(path)).is_err(), "{path}");
        }
        let alias = profile.join("alias");
        std::os::unix::fs::symlink(profile.join("store"), &alias).unwrap();
        assert!(export_destination(&profile, &alias.join("new.json")).is_err());
        let link = profile.join("linked.json");
        std::os::unix::fs::symlink(profile.join("instance.lock"), &link).unwrap();
        assert!(export_destination(&profile, &link).is_err());
        let hardlink = profile.join("hardlinked.json");
        std::fs::hard_link(profile.join("instance.lock"), &hardlink).unwrap();
        assert!(export_destination(&profile, &hardlink).is_err());
        assert!(export_destination(&profile, &profile).is_err());
        assert!(export_destination(&profile, &profile.join("export.json")).is_ok());
        assert!(export_destination(&profile, &profile.join("ordinary/export.json")).is_ok());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn export_atomic_write_preserves_existing_output_on_error_and_sets_private_mode() {
        let directory = std::env::temp_dir().join(format!("clipdeck-export-atomic-{}", clipdeck_core::store::uuid_v4ish()));
        std::fs::create_dir(&directory).unwrap();
        let destination = directory.join("export.json");
        std::fs::write(&destination, b"previous export").unwrap();
        let result = write_export_atomically(&destination, |output| {
            output.write_all(b"partial plaintext")?;
            Err(std::io::Error::other("serialization failed"))
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous export");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        write_export_atomically(&destination, |output| output.write_all(b"complete export")).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete export");
        assert_eq!(destination.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)] // "/sandbox/data" is not an absolute path on Windows.
    #[test]
    fn profile_directory_respects_xdg_and_explicit_override() {
        let home = Some("/home/test".into());
        let xdg = Some("/sandbox/data".into());
        assert_eq!(profile_directory(None, xdg.clone(), home.clone()), PathBuf::from("/sandbox/data/clipdeck"));
        assert_eq!(profile_directory(Some("/custom".into()), xdg, home), PathBuf::from("/custom"));
    }

    #[test]
    fn profile_directory_ignores_empty_or_relative_xdg_paths() {
        for xdg in [None, Some("".into()), Some("relative/data".into())] {
            assert_eq!(profile_directory(None, xdg, Some("/home/test".into())), PathBuf::from("/home/test/.local/share/clipdeck"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn control_socket_is_private_and_profile_scoped() {
        // macOS temp paths are long; sockets are limited to 104 bytes there.
        let root = std::path::Path::new("/tmp").join(format!("clipdeck-ipc-{}", &clipdeck_core::store::uuid_v4ish()[..8]));
        let a = root.join("a");
        let b = root.join("b");
        let _a_lock = lock_profile(&a).unwrap();
        let _b_lock = lock_profile(&b).unwrap();
        let a_socket = prepare_control_socket(&a).unwrap();
        let b_socket = prepare_control_socket(&b).unwrap();
        assert_ne!(a_socket, b_socket);
        assert_eq!(control_socket_path(&a).unwrap(), a_socket);
        assert_eq!(a_socket.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let a_listener = bind_control_listener(&a_socket).unwrap();
        let b_listener = bind_control_listener(&b_socket).unwrap();
        assert_eq!(a_socket.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(UnixStream::connect(&a_socket).is_ok());
        assert!(UnixStream::connect(&b_socket).is_ok());
        drop((a_listener, b_listener));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_ipc_rejects_symlink_and_open_permissions() {
        let root = std::env::temp_dir().join(format!("clipdeck-insecure-ipc-{}", clipdeck_core::store::uuid_v4ish()));
        let _lock = lock_profile(&root).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".ipc")).unwrap();
        assert!(prepare_control_socket(&root).is_err());
        std::fs::remove_file(root.join(".ipc")).unwrap();
        std::fs::create_dir(root.join(".ipc")).unwrap();
        std::fs::set_permissions(root.join(".ipc"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(prepare_control_socket(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn control_input_is_bounded_and_idle_clients_time_out() {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(b"open").unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(matches!(read_control_event(&mut reader).unwrap(), Some(AppEvent::Show)));
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(&[b'x'; 100]).unwrap();
        assert!(read_control_event(&mut reader).unwrap().is_none());
        let (mut reader, _idle_writer) = UnixStream::pair().unwrap();
        assert!(read_control_event(&mut reader).is_err());
    }

    #[test]
    fn profile_lock_prevents_two_store_writers_and_releases_on_drop() {
        let data = std::env::temp_dir().join(format!("clipdeck-lock-{}", clipdeck_core::store::uuid_v4ish()));
        std::fs::create_dir_all(&data).unwrap();
        let first = lock_profile(&data).unwrap();
        assert!(lock_profile(&data).is_err());
        drop(first);
        assert!(lock_profile(&data).is_ok());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn control_listener_preserves_live_socket_and_recovers_stale_socket() {
        let path = std::env::temp_dir().join(format!("clipdeck-socket-{}", clipdeck_core::store::uuid_v4ish()));
        let first = bind_control_listener(&path).unwrap();
        assert!(bind_control_listener(&path).is_err());
        assert!(UnixStream::connect(&path).is_ok());
        drop(first);
        let recovered = bind_control_listener(&path).unwrap();
        drop(recovered);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn gnome_uses_xwayland_for_supported_always_on_top() {
        assert!(prefer_x11(None, true, true, "ubuntu:GNOME"));
        assert!(!prefer_x11(None, true, false, "GNOME"));
        assert!(!prefer_x11(Some(false), true, true, "GNOME"));
        assert!(prefer_x11(Some(true), false, true, ""));
    }
}
