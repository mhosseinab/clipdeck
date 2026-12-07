//! Read-only desktop queries for capture rules (behavior.md §2.2, §2.5, §7)
//! and the screen-capture exclusion of §13 `showInScreenShare`.
//!
//! Nothing here injects input: every call only asks the OS about focus or the
//! clipboard's advertised formats.

/// Clipboard format markers that make a change transient (§2.2 rule 2).
/// Mirrors `spec/fixtures/transient-rules.json` `markers`.
pub const TRANSIENT_MARKERS: [&str; 3] =
    ["org.nspasteboard.TransientType", "de.petermaurer.TransientPasteboardType", "com.agilebits.onepassword"];

/// The focused application: macOS bundle id, Windows executable name, X11
/// `WM_CLASS` class. None when the platform cannot tell (native Wayland).
pub fn frontmost_app() -> Option<String> {
    imp::frontmost_app().filter(|name| !name.trim().is_empty())
}

/// True when the current clipboard contents carry a transient marker.
/// Always false where the platform exposes no markers (Linux).
pub fn clipboard_is_transient() -> bool {
    imp::clipboard_is_transient()
}

/// Asks the OS to exclude (or stop excluding) a window from screen capture
/// and sharing. `handle` is the platform window handle: an `NSView*` on
/// macOS, an `HWND` on Windows. Returns false where unsupported.
///
/// # Safety
/// `handle` must be a live native handle of the kind above, used on the
/// thread that owns the window.
pub unsafe fn set_capture_excluded(handle: *mut std::ffi::c_void, excluded: bool) -> bool {
    unsafe { imp::set_capture_excluded(handle, excluded) }
}

#[cfg(target_os = "linux")]
mod imp {
    pub fn frontmost_app() -> Option<String> {
        use x11_dl::xlib;
        std::env::var_os("DISPLAY")?;
        let x = xlib::Xlib::open().ok()?;
        // SAFETY: a private display connection, checked pointers, all X
        // allocations freed and the display closed before returning.
        unsafe {
            let display = (x.XOpenDisplay)(std::ptr::null());
            if display.is_null() {
                return None;
            }
            let name = std::ffi::CString::new("_NET_ACTIVE_WINDOW").unwrap();
            let active = (x.XInternAtom)(display, name.as_ptr(), xlib::True);
            let root = (x.XDefaultRootWindow)(display);
            let mut result = None;
            let (mut kind, mut format, mut count, mut rest) = (0, 0, 0, 0);
            let mut data: *mut u8 = std::ptr::null_mut();
            if active != 0
                && (x.XGetWindowProperty)(display, root, active, 0, 1, xlib::False, xlib::XA_WINDOW,
                    &mut kind, &mut format, &mut count, &mut rest, &mut data) == 0
                && !data.is_null()
            {
                let window = if count == 1 && format == 32 { *(data as *const xlib::Window) } else { 0 };
                (x.XFree)(data.cast());
                if window != 0 {
                    let mut hint: xlib::XClassHint = std::mem::zeroed();
                    if (x.XGetClassHint)(display, window, &mut hint) != 0 {
                        let take = |p: *mut std::os::raw::c_char| {
                            if p.is_null() {
                                return None;
                            }
                            let s = std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
                            (x.XFree)(p.cast());
                            Some(s)
                        };
                        let instance = take(hint.res_name);
                        result = take(hint.res_class).or(instance);
                    }
                }
            }
            (x.XCloseDisplay)(display);
            result
        }
    }

    pub fn clipboard_is_transient() -> bool {
        false
    }

    pub unsafe fn set_capture_excluded(_: *mut std::ffi::c_void, _: bool) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2_app_kit::{NSPasteboard, NSView, NSWindowSharingType, NSWorkspace};

    pub fn frontmost_app() -> Option<String> {
        #[allow(unused_unsafe)]
        // SAFETY: AppKit class methods with no preconditions.
        unsafe {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            app.bundleIdentifier().or_else(|| app.localizedName()).map(|s| s.to_string())
        }
    }

    pub fn clipboard_is_transient() -> bool {
        #[allow(unused_unsafe)]
        // SAFETY: reading the general pasteboard's type list.
        unsafe {
            let Some(types) = NSPasteboard::generalPasteboard().types() else { return false };
            types.iter().any(|t| super::TRANSIENT_MARKERS.contains(&t.to_string().as_str()))
        }
    }

    pub unsafe fn set_capture_excluded(handle: *mut std::ffi::c_void, excluded: bool) -> bool {
        if handle.is_null() {
            return false;
        }
        // SAFETY: the caller passes a live NSView* on the main thread.
        unsafe {
            let view = &*(handle as *const NSView);
            let Some(window) = view.window() else { return false };
            window.setSharingType(if excluded { NSWindowSharingType::None } else { NSWindowSharingType::ReadOnly });
        }
        true
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn frontmost_app() -> Option<String> {
        // SAFETY: plain Win32 queries; the process handle is closed below.
        unsafe {
            let window = GetForegroundWindow();
            if window.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, &mut pid);
            if pid == 0 {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buffer = [0u16; 1024];
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len) != 0;
            CloseHandle(process);
            if !ok {
                return None;
            }
            let path = String::from_utf16_lossy(&buffer[..len as usize]);
            std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned())
        }
    }

    /// `ExcludeClipboardContentFromMonitorProcessing` present, or
    /// `CanIncludeInClipboardHistory` holding a zero DWORD.
    pub fn clipboard_is_transient() -> bool {
        // SAFETY: registered-format queries; the clipboard is closed on every path.
        unsafe {
            let exclude = RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
            if exclude != 0 && IsClipboardFormatAvailable(exclude) != 0 {
                return true;
            }
            let history = RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr());
            if history == 0 || IsClipboardFormatAvailable(history) == 0 || OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            let mut transient = false;
            let data = GetClipboardData(history);
            if !data.is_null() && GlobalSize(data) >= 4 {
                let ptr = GlobalLock(data) as *const u32;
                if !ptr.is_null() {
                    transient = ptr.read_unaligned() == 0;
                    GlobalUnlock(data);
                }
            }
            CloseClipboard();
            transient
        }
    }

    pub unsafe fn set_capture_excluded(handle: *mut std::ffi::c_void, excluded: bool) -> bool {
        if handle.is_null() {
            return false;
        }
        // SAFETY: the caller passes a live HWND owned by this process.
        unsafe { SetWindowDisplayAffinity(handle as HWND, if excluded { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) != 0 }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod imp {
    pub fn frontmost_app() -> Option<String> {
        None
    }
    pub fn clipboard_is_transient() -> bool {
        false
    }
    pub unsafe fn set_capture_excluded(_: *mut std::ffi::c_void, _: bool) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn transient_markers_match_the_contract_fixture() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/fixtures/transient-rules.json");
        let fixture: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let markers: Vec<&str> = fixture["markers"].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect();
        assert_eq!(markers, super::TRANSIENT_MARKERS);
    }
}
