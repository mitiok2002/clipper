//! The sync core's process-wide handles, independent of the Tauri window.
//!
//! On Android the core can run inside the background service before (or without)
//! the app UI: Tauri's Android plugins need an activity, so the core must not
//! depend on the `AppHandle`. The state lives here, and events reach the window
//! only once it exists.

use std::sync::{LazyLock, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::state::AppState;

static STATE: LazyLock<AppState> = LazyLock::new(AppState::new);
static APP: OnceLock<AppHandle> = OnceLock::new();

/// The app state. Tauri manages a clone of it (same `Arc`s), so commands see the
/// same data as the core.
pub fn state() -> &'static AppState {
    &STATE
}

/// Called once the Tauri app (the window) is up.
pub fn set_app(app: AppHandle) {
    let _ = APP.set(app);
}

/// The Tauri app, if the window side is running.
pub fn app() -> Option<&'static AppHandle> {
    APP.get()
}

/// Sends an event to the window. Dropped while there is no window.
pub fn emit<S: Serialize + Clone>(event: &str, payload: S) {
    if let Some(app) = APP.get() {
        let _ = app.emit(event, payload);
    }
}

/// Held while a start path (window launch or Android background core) loads
/// settings and opens the vault, so the two never do it at the same time.
pub async fn init_lock() -> tokio::sync::MutexGuard<'static, ()> {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    LOCK.lock().await
}
