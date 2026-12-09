pub mod compress;
pub mod content;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "windows")]
pub(crate) mod windows;
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
pub mod monitor;
pub mod sync;

pub use content::ClipContent;
pub use monitor::{ClipboardChange, ClipboardMonitor};
pub use sync::ClipboardEntry;
