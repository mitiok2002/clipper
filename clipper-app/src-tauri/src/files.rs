//! Sending files to paired devices and saving the ones they send: shared files,
//! files dropped on the desktop window, new phone screenshots.
//!
//! Files travel over the direct chunked protocol in `transfer`. Older versions sent
//! them as a `ClipboardMessage` with `file_name` set; those are still received.

#![cfg_attr(mobile, allow(dead_code))]

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};


/// Sends a file given as bytes to paired devices (see `transfer`).
#[cfg_attr(desktop, allow(dead_code))]
pub async fn send_file(
    name: &str,
    mime: Option<&str>,
    bytes: Vec<u8>,
    target_peer_ids: Option<Vec<String>>,
) -> Result<usize, String> {
    crate::transfer::send_bytes(name, mime, bytes, target_peer_ids).await
}

/// MIME type from the file extension, for receivers that care (Android Downloads).
pub fn guess_mime(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("apk") => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

/// The configured folder (`~` expanded), or the default (Downloads) when empty.
pub fn resolve_dir(configured: &str, default: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let configured = configured.trim();
    if configured.is_empty() {
        return default();
    }
    if configured == "~" || configured.starts_with("~/") || configured.starts_with("~\\") {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        let rel = configured
            .trim_start_matches('~')
            .trim_start_matches(['/', '\\']);
        return Some(PathBuf::from(home).join(rel));
    }
    Some(PathBuf::from(configured))
}

/// A peer-supplied name reduced to a plain file name: no folders, no hidden files.
pub fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() || c == ':' { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "file".to_string()
    } else {
        cleaned
    }
}

/// Writes the file without overwriting anything: "name.jpg", then "name (1).jpg", ...
pub fn save_unique(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = sanitize_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{}", ext)),
        _ => (name.clone(), String::new()),
    };
    for n in 0..1000 {
        let candidate = if n == 0 {
            dir.join(&name)
        } else {
            dir.join(format!("{} ({}){}", stem, n, ext))
        };
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many files with this name"))
}

/// Best-effort clears the macOS `UF_HIDDEN` flag so moved files are visible in Finder.
#[cfg(target_os = "macos")]
fn clear_hidden_flag(path: &Path) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    // SAFETY: `c_path` is NUL-terminated and `st` is valid out-memory for `libc::stat`.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::stat(c_path.as_ptr(), &mut st) == 0 && (st.st_flags & libc::UF_HIDDEN) != 0 {
            let _ = libc::chflags(c_path.as_ptr(), st.st_flags & !libc::UF_HIDDEN);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn clear_hidden_flag(_path: &Path) {}

/// Copies `from` into a newly created `candidate` without overwriting.
/// Returns `Ok(false)` if `candidate` already exists.
fn copy_new_file(from: &Path, candidate: &Path) -> io::Result<bool> {
    let mut dst = match OpenOptions::new().write(true).create_new(true).open(candidate) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    };
    let copy_res = (|| -> io::Result<()> {
        let mut src = std::fs::File::open(from)?;
        io::copy(&mut src, &mut dst)?;
        dst.flush()?;
        Ok(())
    })();
    if let Err(e) = copy_res {
        let _ = std::fs::remove_file(candidate);
        return Err(e);
    }
    std::fs::remove_file(from)?;
    Ok(true)
}

/// Moves a finished file into `dir` under `name` without overwriting anything
/// ("name.jpg", then "name (1).jpg", ...).
pub fn move_unique(from: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = sanitize_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{}", ext)),
        _ => (name.clone(), String::new()),
    };
    for n in 0..1000 {
        let candidate = if n == 0 {
            dir.join(&name)
        } else {
            dir.join(format!("{} ({}){}", stem, n, ext))
        };
        // A hard link never replaces an existing file; fall back to rename and
        // finally copy+delete across filesystems (e.g., external drives).
        match std::fs::hard_link(from, &candidate) {
            Ok(()) => {
                std::fs::remove_file(from)?;
                clear_hidden_flag(&candidate);
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                if candidate.exists() {
                    continue;
                }
                match std::fs::rename(from, &candidate) {
                    Ok(()) => {
                        clear_hidden_flag(&candidate);
                        return Ok(candidate);
                    }
                    Err(_) => {
                        if copy_new_file(from, &candidate)? {
                            clear_hidden_flag(&candidate);
                            return Ok(candidate);
                        }
                    }
                }
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many files with this name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_the_folder() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\x\\shot.png"), "shot.png");
        assert_eq!(sanitize_name(".hidden"), "hidden");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("a\u{0}b.jpg"), "a_b.jpg");
    }

    #[test]
    fn existing_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("clipper-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = save_unique(&dir, "Screenshot.jpg", b"one").unwrap();
        let b = save_unique(&dir, "Screenshot.jpg", b"two").unwrap();
        assert_eq!(a.file_name().unwrap(), "Screenshot.jpg");
        assert_eq!(b.file_name().unwrap(), "Screenshot (1).jpg");
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finished_files_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("clipper-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save_unique(&dir, "a.txt", b"old").unwrap();
        let part = dir.join(".x.clipper-part");
        std::fs::write(&part, b"new").unwrap();
        let moved = move_unique(&part, &dir, "a.txt").unwrap();
        assert_eq!(moved.file_name().unwrap(), "a (1).txt");
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"old");
        assert!(!part.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mime_is_guessed_from_extension() {
        assert_eq!(guess_mime("Report.PDF"), "application/pdf");
        assert_eq!(guess_mime("Screenshot_1.jpg"), "image/jpeg");
        assert_eq!(guess_mime("notes.txt"), "text/plain");
        assert_eq!(guess_mime("README.md"), "application/octet-stream");
        assert_eq!(guess_mime("app.log"), "application/octet-stream");
        assert_eq!(guess_mime("noext"), "application/octet-stream");
    }

    #[test]
    fn folder_setting_is_resolved() {
        let desktop = || Some(PathBuf::from("/Users/me/Desktop"));
        assert_eq!(resolve_dir("", desktop), Some(PathBuf::from("/Users/me/Desktop")));
        assert_eq!(resolve_dir("/tmp/x", desktop), Some(PathBuf::from("/tmp/x")));
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(resolve_dir("~/Pictures", desktop), Some(home.join("Pictures")));
    }

    #[test]
    fn move_unique_creates_destination_dir() {
        let base = std::env::temp_dir().join(format!("clipper-move-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("incoming.part");
        std::fs::write(&src, b"hello").unwrap();
        let dest_dir = base.join("nested").join("Downloads");
        let moved = move_unique(&src, &dest_dir, "report.txt").unwrap();
        assert_eq!(moved, dest_dir.join("report.txt"));
        assert_eq!(std::fs::read(&moved).unwrap(), b"hello");
        assert!(!src.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn move_unique_clears_macos_hidden_flag() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let dir = std::env::temp_dir().join(format!("clipper-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join(".hidden.clipper-part");
        std::fs::write(&src, b"payload").unwrap();

        let c_src = CString::new(src.as_os_str().as_bytes()).unwrap();
        unsafe {
            assert_eq!(libc::chflags(c_src.as_ptr(), libc::UF_HIDDEN), 0);
        }

        let moved = move_unique(&src, &dir, "visible.apk").unwrap();
        let c_moved = CString::new(moved.as_os_str().as_bytes()).unwrap();
        unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            assert_eq!(libc::stat(c_moved.as_ptr(), &mut st), 0);
            assert_eq!(st.st_flags & libc::UF_HIDDEN, 0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
