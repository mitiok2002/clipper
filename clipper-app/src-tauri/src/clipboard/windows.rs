use std::sync::{Mutex, OnceLock};

use tauri_plugin_clipboard_manager::ClipboardExt;
use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::content::{ClipContent, ImageData};
use super::monitor::Snapshot;

/// The last snapshot and `GetClipboardSequenceNumber()` it was read at, so large
/// images are encoded once per clipboard change rather than on every poll.
static CACHE: Mutex<Option<(u32, Snapshot)>> = Mutex::new(None);

fn fmt_exclude() -> u32 {
    static FMT: OnceLock<u32> = OnceLock::new();
    *FMT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"))
    })
}

fn fmt_ignore() -> u32 {
    static FMT: OnceLock<u32> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("Clipboard Viewer Ignore")) })
}

fn fmt_history() -> u32 {
    static FMT: OnceLock<u32> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")) })
}

fn fmt_png() -> u32 {
    static FMT: OnceLock<u32> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("PNG")) })
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn format_available(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format).is_ok() }
}

fn has_sensitive_marker() -> bool {
    if format_available(fmt_exclude()) || format_available(fmt_ignore()) {
        return true;
    }
    let history_fmt = fmt_history();
    if !format_available(history_fmt) {
        return false;
    }
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _guard = ClipboardGuard;
        let Ok(handle) = GetClipboardData(history_fmt) else {
            return false;
        };
        let hglobal = HGLOBAL(handle.0);
        if GlobalSize(hglobal) < std::mem::size_of::<u32>() {
            return false;
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return false;
        }
        let allowed = std::ptr::read_unaligned(ptr as *const u32);
        let _ = GlobalUnlock(hglobal);
        allowed == 0
    }
}

fn foreground_process_name() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_ascii_lowercase())
    }
}

pub(crate) fn read_snapshot() -> Snapshot {
    let seq = unsafe { GetClipboardSequenceNumber() };
    if let Some((cached_seq, snapshot)) = CACHE.lock().unwrap().as_ref() {
        if *cached_seq == seq {
            return snapshot.clone();
        }
    }
    let snapshot = read_uncached();
    *CACHE.lock().unwrap() = Some((seq, snapshot.clone()));
    snapshot
}

fn read_uncached() -> Snapshot {
    if unsafe { CountClipboardFormats() } == 0 {
        return Snapshot::Empty;
    }

    let sensitive = has_sensitive_marker();
    let has_text = format_available(CF_UNICODETEXT.0 as u32);
    let has_file_drop = format_available(CF_HDROP.0 as u32);
    let has_image = !has_file_drop
        && (format_available(CF_DIB.0 as u32)
            || format_available(CF_DIBV5.0 as u32)
            || format_available(fmt_png()));

    let app = crate::sync_core::app();
    // Text wins: rich-text apps add an image/metafile alongside text.
    let content = if has_text {
        app.and_then(|a| a.clipboard().read_text().ok())
            .map(ClipContent::Text)
    } else if has_image {
        app.and_then(|a| a.clipboard().read_image().ok())
            .and_then(|img| {
                super::monitor::rgba_to_png(img.rgba(), img.width(), img.height())
                    .and_then(ImageData::from_encoded)
                    .map(ClipContent::Image)
            })
    } else {
        None
    };

    if sensitive {
        return Snapshot::Marked { content };
    }
    match content {
        Some(content) if !content.is_clear() => Snapshot::Content {
            content,
            source_app: foreground_process_name(),
        },
        _ => Snapshot::Other,
    }
}

pub(crate) fn write_image(img: &ImageData) -> Result<(), String> {
    let decoded =
        image::load_from_memory(&img.bytes).map_err(|e| format!("Unreadable image data: {}", e))?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    let app = crate::sync_core::app().ok_or_else(|| "The app window is not running".to_string())?;
    let tauri_img = tauri::image::Image::new_owned(rgba.into_raw(), width, height);
    app.clipboard()
        .write_image(&tauri_img)
        .map_err(|e| e.to_string())?;

    // Windows stores RGBA as DIB/PNG which hashes differently from JPEG; record
    // the sent ImageData against the new sequence number to suppress echo.
    let seq = unsafe { GetClipboardSequenceNumber() };
    *CACHE.lock().unwrap() = Some((
        seq,
        Snapshot::Content {
            content: ClipContent::Image(img.clone()),
            source_app: None,
        },
    ));
    Ok(())
}
