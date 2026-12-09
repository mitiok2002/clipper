//! Starts the sync core from the Android background service, without the app UI:
//! after a reboot, after an update, or when Android restarted the process.
//!
//! Tauri's Android plugins need an activity, so the window side cannot start
//! without the UI. The core (vault, network, clipboard bridge) can: the service
//! passes the data directory and the device key it read from the Android
//! Keystore. When the UI opens later, the window attaches to the running core.

use std::ffi::{c_char, c_int, CString};
use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
use std::path::PathBuf;

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use tracing::{info, warn};
use zeroize::Zeroizing;

use crate::storage::{init_data_dir_at, load_settings};
use crate::sync_core;
use crate::vault::VaultManager;

#[no_mangle]
pub extern "system" fn Java_io_github_mitiok2002_clipper_ClipperCore_start<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    data_dir: JString<'l>,
    device_key: JByteArray<'l>,
) -> jboolean {
    let Ok(data_dir) = env.get_string(&data_dir).map(String::from) else {
        return JNI_FALSE;
    };
    let key = if device_key.is_null() {
        None
    } else {
        env.convert_byte_array(&device_key).ok().map(Zeroizing::new)
    };
    let started = std::panic::catch_unwind(move || {
        log_to_logcat();
        crate::init_logging();
        tauri::async_runtime::spawn(boot(PathBuf::from(data_dir), key));
    });
    if started.is_ok() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

async fn boot(data_dir: PathBuf, key: Option<Zeroizing<Vec<u8>>>) {
    let state = sync_core::state();
    let _init = sync_core::init_lock().await;

    if state.vault_manager.read().await.as_ref().is_some_and(|m| m.is_open()) {
        info!("Background start: the core is already running");
        return;
    }
    if let Err(e) = init_data_dir_at(data_dir) {
        warn!("Background start: no data directory: {}", e);
        return;
    }
    let settings = load_settings().unwrap_or_default();
    *state.settings.write().await = settings.clone();

    if !VaultManager::exists().unwrap_or(false) {
        info!("Background start: not set up yet");
        return;
    }
    let Some(key) = key else {
        info!("Background start: no device key, sync starts when the app is opened");
        return;
    };
    let mut manager = VaultManager::new();
    if let Err(e) = manager.open_with_key(&key) {
        warn!("Background start: the device key does not open the vault: {}", e);
        return;
    }
    crate::commands::finish_unlock(state, manager).await;
    if settings.screen_lock_mode != crate::storage::ScreenLockMode::Off && !settings.remember_unlock
    {
        *state.vault_status.write().await = crate::vault::VaultStatus::Locked;
    }
    crate::mark_initialized();
    info!("Background start: vault unlocked, sync started without the UI");
}

#[link(name = "log")]
extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Sends stdout/stderr (where tracing writes) to logcat, as the Tauri activity
/// does when it starts. Once the activity starts it takes these over.
fn log_to_logcat() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut fds = [0 as c_int; 2];
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return;
        }
        libc::dup2(fds[1], libc::STDOUT_FILENO);
        libc::dup2(fds[1], libc::STDERR_FILENO);
        libc::close(fds[1]);
        let reader = BufReader::new(std::fs::File::from_raw_fd(fds[0]));
        std::thread::spawn(move || {
            let tag = c"ClipperCore";
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(text) = CString::new(line) {
                    __android_log_write(4, tag.as_ptr(), text.as_ptr());
                }
            }
        });
    });
}

