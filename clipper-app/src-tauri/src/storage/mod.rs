mod config;
mod peers;

pub use config::{load_settings, save_settings, AppSettings, DropWindowPosition, ScreenLockMode};
#[allow(unused_imports)]
pub use config::ScreenshotTarget;
pub use peers::{get_data_dir, init_data_dir, DeviceIdentity, PairedPeer};
#[cfg(target_os = "android")]
pub use peers::init_data_dir_at;
