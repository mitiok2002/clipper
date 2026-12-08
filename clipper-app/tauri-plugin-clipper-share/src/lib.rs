use tauri::{
    plugin::{Builder, TauriPlugin},
    Manager, Runtime,
};

pub use models::*;

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;

mod commands;
mod error;
mod models;

pub use error::{Error, Result};

#[cfg(desktop)]
use desktop::ClipperShare;
#[cfg(mobile)]
use mobile::ClipperShare;

/// Extensions to [`tauri::App`], [`tauri::AppHandle`] and [`tauri::Window`] to access the clipper-share APIs.
pub trait ClipperShareExt<R: Runtime> {
    fn clipper_share(&self) -> &ClipperShare<R>;
}

impl<R: Runtime, T: Manager<R>> crate::ClipperShareExt<R> for T {
    fn clipper_share(&self) -> &ClipperShare<R> {
        self.state::<ClipperShare<R>>().inner()
    }
}

/// Initializes the clipper-share plugin.
///
/// This plugin enables Android "share with" functionality:
/// - Registers as a share target in Android's share sheet
/// - Intercepts shared text via onNewIntent()
/// - Provides commands to check for pending shared content
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("clipper-share")
        .invoke_handler(tauri::generate_handler![
            commands::get_pending_share,
            commands::clear_pending_share,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let clipper_share = mobile::init(app, api)?;
            #[cfg(desktop)]
            let clipper_share = desktop::init(app, api)?;
            app.manage(clipper_share);
            Ok(())
        })
        .build()
}
