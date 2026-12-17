//! Floating file drop window and macOS drag monitor.
//!
//! Provides pure cross-platform positioning geometry and drag-trigger state
//! machine helpers (compiled and unit-tested on all targets), plus the desktop
//! runtime for the transparent always-on-top `"dropzone"` window.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::Serialize;

use crate::storage::DropWindowPosition;

const MAX_RECENT_RECEIVED_PATHS: usize = 32;

#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
static RECENT_RECEIVED_PATHS: LazyLock<Mutex<VecDeque<PathBuf>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
fn paths_match(a: &Path, b: &Path, b_canon: Option<&PathBuf>) -> bool {
    if a == b {
        return true;
    }
    if let Some(bc) = b_canon {
        if let Ok(ac) = std::fs::canonicalize(a) {
            return &ac == bc;
        }
    }
    false
}

/// Records a recently received file path (capped at 32 entries) so desktop
/// open/reveal commands only operate on files actually received by Clipper.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
pub fn record_received_path(path: &Path) {
    let stored = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let canon = std::fs::canonicalize(path).ok();
    let mut guard = RECENT_RECEIVED_PATHS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.retain(|existing| !paths_match(existing, path, canon.as_ref()));
    if guard.len() >= MAX_RECENT_RECEIVED_PATHS {
        guard.pop_front();
    }
    guard.push_back(stored);
}

/// Returns whether `path` matches a recently received file (canonicalizing when possible).
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
pub fn is_recent_received_path(path: &Path) -> bool {
    let canon = std::fs::canonicalize(path).ok();
    let guard = RECENT_RECEIVED_PATHS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .any(|existing| paths_match(existing, path, canon.as_ref()))
}

/// Payload emitted to the `"dropzone"` webview whenever its state updates.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropzoneStatePayload {
    pub position: DropWindowPosition,
    pub platform: &'static str,
    pub theme: String,
    pub language: String,
    pub connected_peers: Vec<String>,
    pub paired_count: usize,
    pub vault_unlocked: bool,
    pub preview: bool,
    pub manual: bool,
}

/// Payload emitted to the `"dropzone"` webview when a received file finishes saving.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropzoneReceivedFilePayload {
    pub name: String,
    pub path: String,
    pub from: String,
    pub size: u64,
    pub platform: &'static str,
    pub theme: String,
    pub language: String,
}

/// Logical/Cocoa rectangle used for drop-window placement math.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Returns the `(width, height)` in logical points for the drop window
/// (hardware-island body plus 10px concave ears along the screen edge, zero outer shadow padding).
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
pub fn window_size(position: DropWindowPosition, is_macos: bool) -> (f64, f64) {
    match position {
        DropWindowPosition::Edge => {
            if is_macos {
                (264.0, 74.0)
            } else {
                (264.0, 56.0)
            }
        }
        DropWindowPosition::Left | DropWindowPosition::Right => (66.0, 188.0),
    }
}

/// Computes the target Cocoa frame (origin at bottom-left, y increasing upward).
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn compute_macos_cocoa_frame(
    position: DropWindowPosition,
    screen_frame: RectF,
    visible_frame: RectF,
) -> RectF {
    let (w, h) = window_size(position, true);
    let (x, y) = match position {
        DropWindowPosition::Edge => (
            screen_frame.x + (screen_frame.width - w) / 2.0,
            screen_frame.y + screen_frame.height - h,
        ),
        DropWindowPosition::Left => (
            screen_frame.x,
            visible_frame.y + (visible_frame.height - h) / 2.0,
        ),
        DropWindowPosition::Right => (
            screen_frame.x + screen_frame.width - w,
            visible_frame.y + (visible_frame.height - h) / 2.0,
        ),
    };
    RectF {
        x,
        y,
        width: w,
        height: h,
    }
}

/// Computes the target top-left logical position and size (Windows/Linux).
#[cfg_attr(not(any(test, all(desktop, not(target_os = "macos")))), allow(dead_code))]
pub fn compute_top_left_position(position: DropWindowPosition, work_area: RectF) -> RectF {
    let (w, h) = window_size(position, false);
    let (x, y) = match position {
        DropWindowPosition::Edge => (
            work_area.x + (work_area.width - w) / 2.0,
            work_area.y + work_area.height - h,
        ),
        DropWindowPosition::Left => (work_area.x, work_area.y + (work_area.height - h) / 2.0),
        DropWindowPosition::Right => (
            work_area.x + work_area.width - w,
            work_area.y + (work_area.height - h) / 2.0,
        ),
    };
    RectF {
        x,
        y,
        width: w,
        height: h,
    }
}

/// Returns the `(width, height)` in logical points for the received-file completion capsule
/// (340px body + 10px ears × 2; 30px top notch clearance + 94px content on macOS).
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
pub fn received_window_size(is_macos: bool) -> (f64, f64) {
    if is_macos {
        (360.0, 124.0)
    } else {
        (360.0, 98.0)
    }
}

/// Computes the target Cocoa frame (origin at bottom-left, y increasing upward)
/// for the received-file completion capsule horizontally centered at the top edge.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn compute_received_macos_frame(screen_frame: RectF) -> RectF {
    let (w, h) = received_window_size(true);
    RectF {
        x: screen_frame.x + (screen_frame.width - w) / 2.0,
        y: screen_frame.y + screen_frame.height - h,
        width: w,
        height: h,
    }
}

/// Computes the target top-left logical position and size (Windows/Linux)
/// for the received-file completion capsule horizontally centered at the bottom edge.
#[cfg_attr(not(any(test, all(desktop, not(target_os = "macos")))), allow(dead_code))]
pub fn compute_received_top_left_frame(work_area: RectF) -> RectF {
    let (w, h) = received_window_size(false);
    RectF {
        x: work_area.x + (work_area.width - w) / 2.0,
        y: work_area.y + work_area.height - h,
        width: w,
        height: h,
    }
}

/// State transition produced by `DragTriggerState::update`.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragTransition {
    None,
    Started,
    Ended,
}

/// Pure state machine tracking macOS file-drag sessions via mouse state and
/// `NSPasteboardNameDrag` `changeCount` changes.
#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
#[derive(Debug, Clone, Default)]
pub struct DragTriggerState {
    pub idle_change_count: Option<isize>,
    pub last_change_count: Option<isize>,
    pub drag_has_files: bool,
    pub active: bool,
}

#[cfg_attr(not(any(test, desktop)), allow(dead_code))]
impl DragTriggerState {
    /// Advances the drag-trigger state machine with a new poll sample.
    pub fn update(
        &mut self,
        mouse_down: bool,
        drag_change_count: isize,
        drag_has_files_if_changed: Option<bool>,
    ) -> DragTransition {
        if self.last_change_count != Some(drag_change_count) {
            self.last_change_count = Some(drag_change_count);
            if let Some(has_files) = drag_has_files_if_changed {
                self.drag_has_files = has_files;
            }
        }

        if !mouse_down {
            self.idle_change_count = Some(drag_change_count);
            if self.active {
                self.active = false;
                return DragTransition::Ended;
            }
            return DragTransition::None;
        }

        if self.idle_change_count.is_none() {
            self.idle_change_count = Some(drag_change_count);
            return DragTransition::None;
        }

        if !self.active
            && self.drag_has_files
            && self
                .idle_change_count
                .is_some_and(|c| c != drag_change_count)
        {
            self.active = true;
            return DragTransition::Started;
        }

        DragTransition::None
    }
}

#[cfg(desktop)]
mod desktop {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use tauri::{AppHandle, Emitter, Manager, Runtime};
    use tracing::warn;

    #[cfg(not(target_os = "macos"))]
    use super::{compute_received_top_left_frame, compute_top_left_position};
    #[cfg(target_os = "macos")]
    use super::{compute_macos_cocoa_frame, compute_received_macos_frame};
    use super::{
        DragTransition, DragTriggerState, DropzoneReceivedFilePayload, DropzoneStatePayload, RectF,
    };
    use crate::storage::DropWindowPosition;
    use crate::vault::VaultStatus;

    pub const DROPZONE_WINDOW_LABEL: &str = "dropzone";

    static MANUAL_OPEN: AtomicBool = AtomicBool::new(false);
    static PREVIEW_ACTIVE: AtomicBool = AtomicBool::new(false);
    static DROP_BUSY: AtomicBool = AtomicBool::new(false);
    static DRAG_ACTIVE: AtomicBool = AtomicBool::new(false);
    static RECEIVED_TOAST_ACTIVE: AtomicBool = AtomicBool::new(false);
    static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
    static HIDE_GEN: AtomicU64 = AtomicU64::new(0);

    const fn current_platform() -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "macos"
        }
        #[cfg(target_os = "windows")]
        {
            "windows"
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            "linux"
        }
    }

    async fn build_state_payload(preview: bool, manual: bool) -> DropzoneStatePayload {
        let state = crate::sync_core::state();
        let (position, theme, language) = {
            let settings = state.settings.read().await;
            (
                settings.drop_window_position,
                settings.theme.clone(),
                settings.language.clone(),
            )
        };
        let (connected_peers, paired_count) = {
            let ready = state.ready_peers.read().await;
            let paired = state.paired_peers.read().await;
            let connected = paired
                .iter()
                .filter(|p| ready.contains(&p.peer_id))
                .map(|p| p.device_name.clone())
                .collect::<Vec<_>>();
            (connected, paired.len())
        };
        let vault_unlocked = *state.vault_status.read().await == VaultStatus::Unlocked
            && state
                .vault_manager
                .read()
                .await
                .as_ref()
                .is_some_and(|m| m.is_open());

        DropzoneStatePayload {
            position,
            platform: current_platform(),
            theme,
            language,
            connected_peers,
            paired_count,
            vault_unlocked,
            preview,
            manual,
        }
    }

    #[cfg(target_os = "macos")]
    unsafe fn configure_macos_ns_window(ns_win: &objc2_app_kit::NSWindow) {
        use objc2_app_kit::{NSColor, NSWindowCollectionBehavior};

        ns_win.setOpaque(false);
        ns_win.setBackgroundColor(Some(&NSColor::clearColor()));
        ns_win.setHasShadow(false);
        ns_win.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // NSStatusWindowLevel = 25 so the drop zone renders cleanly at notch/menu-bar level.
        ns_win.setLevel(25);
    }

    #[cfg(target_os = "macos")]
    async fn position_and_show_macos_with<F>(app: &AppHandle, compute: F)
    where
        F: FnOnce(RectF, RectF) -> RectF + Send + 'static,
    {
        let app_for_main = app.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        if app
            .run_on_main_thread(move || {
                use objc2::MainThreadMarker;
                use objc2_app_kit::{NSEvent, NSScreen, NSWindow};
                use objc2_foundation::{NSPoint, NSRect, NSSize};

                if let (Some(mtm), Some(win)) = (
                    MainThreadMarker::new(),
                    app_for_main.get_webview_window(DROPZONE_WINDOW_LABEL),
                ) {
                    if let Ok(ns_ptr) = win.ns_window() {
                        if !ns_ptr.is_null() {
                            unsafe {
                                let mouse_loc = NSEvent::mouseLocation();
                                let screens = NSScreen::screens(mtm);
                                let mut target_screen = None;
                                for screen in screens.iter() {
                                    let f = screen.frame();
                                    if mouse_loc.x >= f.origin.x
                                        && mouse_loc.x <= f.origin.x + f.size.width
                                        && mouse_loc.y >= f.origin.y
                                        && mouse_loc.y <= f.origin.y + f.size.height
                                    {
                                        target_screen = Some(screen);
                                        break;
                                    }
                                }
                                let screen = target_screen
                                    .or_else(|| NSScreen::mainScreen(mtm))
                                    .or_else(|| screens.firstObject());
                                if let Some(screen) = screen {
                                    let sf = screen.frame();
                                    let vf = screen.visibleFrame();
                                    let target = compute(
                                        RectF {
                                            x: sf.origin.x,
                                            y: sf.origin.y,
                                            width: sf.size.width,
                                            height: sf.size.height,
                                        },
                                        RectF {
                                            x: vf.origin.x,
                                            y: vf.origin.y,
                                            width: vf.size.width,
                                            height: vf.size.height,
                                        },
                                    );
                                    let ns_win = &*(ns_ptr as *const NSWindow);
                                    configure_macos_ns_window(ns_win);
                                    ns_win.setFrame_display(
                                        NSRect::new(
                                            NSPoint::new(target.x, target.y),
                                            NSSize::new(target.width, target.height),
                                        ),
                                        true,
                                    );
                                    ns_win.orderFrontRegardless();
                                }
                            }
                        }
                    }
                }
                let _ = tx.send(());
            })
            .is_ok()
        {
            let _ = rx.await;
        }
    }

    #[cfg(target_os = "macos")]
    async fn position_and_show_window(app: &AppHandle, position: DropWindowPosition) {
        position_and_show_macos_with(app, move |sf, vf| {
            compute_macos_cocoa_frame(position, sf, vf)
        })
        .await;
    }

    #[cfg(not(target_os = "macos"))]
    fn position_and_show_top_left_with<F>(app: &AppHandle, compute: F)
    where
        F: FnOnce(RectF) -> RectF,
    {
        let Some(window) = app.get_webview_window(DROPZONE_WINDOW_LABEL) else {
            return;
        };
        let target_monitor = match app.cursor_position() {
            Ok(cursor) => app
                .available_monitors()
                .ok()
                .and_then(|monitors| {
                    monitors.into_iter().find(|m| {
                        let pos = m.position();
                        let size = m.size();
                        cursor.x >= f64::from(pos.x)
                            && cursor.x <= f64::from(pos.x) + f64::from(size.width)
                            && cursor.y >= f64::from(pos.y)
                            && cursor.y <= f64::from(pos.y) + f64::from(size.height)
                    })
                })
                .or_else(|| app.primary_monitor().ok().flatten()),
            Err(_) => app.primary_monitor().ok().flatten(),
        };
        if let Some(monitor) = target_monitor {
            let scale = monitor.scale_factor();
            let wa = monitor.work_area();
            let work_area = RectF {
                x: f64::from(wa.position.x) / scale,
                y: f64::from(wa.position.y) / scale,
                width: f64::from(wa.size.width) / scale,
                height: f64::from(wa.size.height) / scale,
            };
            let rect = compute(work_area);
            let dx = (rect.x - work_area.x) * scale;
            let dy = (rect.y - work_area.y) * scale;
            let _ = window.set_size(tauri::LogicalSize::new(rect.width, rect.height));
            let _ = window.set_position(tauri::PhysicalPosition::new(
                wa.position.x + dx.round() as i32,
                wa.position.y + dy.round() as i32,
            ));
        }
        let _ = window.show();
    }

    #[cfg(not(target_os = "macos"))]
    async fn position_and_show_window(app: &AppHandle, position: DropWindowPosition) {
        position_and_show_top_left_with(app, |wa| compute_top_left_position(position, wa));
    }

    /// Creates the hidden floating `"dropzone"` webview window if it does not exist yet.
    pub fn init_drop_window(app: &AppHandle) {
        if app.get_webview_window(DROPZONE_WINDOW_LABEL).is_some() {
            return;
        }

        let builder = tauri::WebviewWindowBuilder::new(
            app,
            DROPZONE_WINDOW_LABEL,
            tauri::WebviewUrl::App("dropzone.html".into()),
        )
        .title("Clipper Drop Zone")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .visible_on_all_workspaces(true)
        .inner_size(264.0, 74.0);

        let window = match builder.build() {
            Ok(w) => w,
            Err(e) => {
                warn!("Failed to build dropzone window: {}", e);
                return;
            }
        };

        let app_for_close = app.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                hide_drop_window(&app_for_close);
            }
        });

        #[cfg(target_os = "macos")]
        {
            let app_for_macos = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(win) = app_for_macos.get_webview_window(DROPZONE_WINDOW_LABEL) {
                    if let Ok(ns_ptr) = win.ns_window() {
                        if !ns_ptr.is_null() {
                            unsafe {
                                let ns_win = &*(ns_ptr as *const objc2_app_kit::NSWindow);
                                configure_macos_ns_window(ns_win);
                            }
                        }
                    }
                }
            });
        }
    }

    /// Shows and positions the floating drop window and emits its current state payload.
    pub async fn show_drop_window(app: &AppHandle, preview: bool, manual: bool) {
        init_drop_window(app);

        RECEIVED_TOAST_ACTIVE.store(false, Ordering::SeqCst);
        MANUAL_OPEN.store(manual, Ordering::SeqCst);
        PREVIEW_ACTIVE.store(preview, Ordering::SeqCst);
        HIDE_GEN.fetch_add(1, Ordering::SeqCst);

        let payload = build_state_payload(preview, manual).await;
        position_and_show_window(app, payload.position).await;
        let _ = app.emit_to(DROPZONE_WINDOW_LABEL, "dropzone-state", &payload);

        if preview {
            let gen = PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
                if PREVIEW_GEN.load(Ordering::SeqCst) == gen
                    && !DROP_BUSY.load(Ordering::SeqCst)
                    && !MANUAL_OPEN.load(Ordering::SeqCst)
                    && !DRAG_ACTIVE.load(Ordering::SeqCst)
                    && !RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst)
                {
                    hide_drop_window(&app_clone);
                }
            });
        }
    }

    /// Shows the received-file completion capsule if no drag or send session is active.
    pub fn show_received_file(
        app: &AppHandle,
        name: String,
        path: String,
        from: String,
        size: u64,
    ) {
        super::record_received_path(Path::new(&path));
        if DRAG_ACTIVE.load(Ordering::SeqCst) || DROP_BUSY.load(Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if DRAG_ACTIVE.load(Ordering::SeqCst) || DROP_BUSY.load(Ordering::SeqCst) {
                return;
            }
            init_drop_window(&app);

            RECEIVED_TOAST_ACTIVE.store(true, Ordering::SeqCst);
            MANUAL_OPEN.store(false, Ordering::SeqCst);
            PREVIEW_ACTIVE.store(false, Ordering::SeqCst);
            PREVIEW_GEN.fetch_add(1, Ordering::SeqCst);
            HIDE_GEN.fetch_add(1, Ordering::SeqCst);

            let (theme, language) = {
                let state = crate::sync_core::state();
                let settings = state.settings.read().await;
                (settings.theme.clone(), settings.language.clone())
            };

            #[cfg(target_os = "macos")]
            position_and_show_macos_with(&app, |sf, _vf| compute_received_macos_frame(sf)).await;
            #[cfg(not(target_os = "macos"))]
            position_and_show_top_left_with(&app, compute_received_top_left_frame);

            let payload = DropzoneReceivedFilePayload {
                name,
                path,
                from,
                size,
                platform: current_platform(),
                theme,
                language,
            };
            let _ = app.emit_to(DROPZONE_WINDOW_LABEL, "dropzone-file-received", &payload);
        });
    }

    /// Opens the drop window manually (e.g. from the system tray menu).
    pub fn show_manual(app: &AppHandle) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            show_drop_window(&app, false, true).await;
        });
    }

    /// Hides the drop window and resets transient open/busy flags.
    pub fn hide_drop_window<R: Runtime>(app: &AppHandle<R>) {
        MANUAL_OPEN.store(false, Ordering::SeqCst);
        PREVIEW_ACTIVE.store(false, Ordering::SeqCst);
        DROP_BUSY.store(false, Ordering::SeqCst);
        RECEIVED_TOAST_ACTIVE.store(false, Ordering::SeqCst);
        PREVIEW_GEN.fetch_add(1, Ordering::SeqCst);
        HIDE_GEN.fetch_add(1, Ordering::SeqCst);

        #[cfg(target_os = "macos")]
        {
            let app_for_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(win) = app_for_main.get_webview_window(DROPZONE_WINDOW_LABEL) {
                    if let Ok(ns_ptr) = win.ns_window() {
                        if !ns_ptr.is_null() {
                            unsafe {
                                let ns_win = &*(ns_ptr as *const objc2_app_kit::NSWindow);
                                ns_win.orderOut(None);
                                return;
                            }
                        }
                    }
                    let _ = win.hide();
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            if let Some(win) = app.get_webview_window(DROPZONE_WINDOW_LABEL) {
                let _ = win.hide();
            }
        }
    }

    /// Marks whether the drop zone is busy processing dropped files.
    pub fn set_busy(busy: bool) {
        DROP_BUSY.store(busy, Ordering::SeqCst);
    }

    /// Refreshes the drop zone payload (and repositioning) if it is currently visible.
    pub fn notify_state_changed(app: &AppHandle) {
        if RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst) {
            return;
        }
        let is_visible = app
            .get_webview_window(DROPZONE_WINDOW_LABEL)
            .is_some_and(|w| w.is_visible().unwrap_or(false));
        if !is_visible {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst) {
                return;
            }
            let manual = MANUAL_OPEN.load(Ordering::SeqCst);
            let preview = PREVIEW_ACTIVE.load(Ordering::SeqCst);
            let payload = build_state_payload(preview, manual).await;
            position_and_show_window(&app, payload.position).await;
            let _ = app.emit_to(DROPZONE_WINDOW_LABEL, "dropzone-state", &payload);
        });
    }

    /// Starts the background drag monitor on macOS to show the drop zone when files are dragged.
    pub fn start_drag_monitor(app: AppHandle) {
        #[cfg(target_os = "macos")]
        {
            tauri::async_runtime::spawn(async move {
                let mut trigger = DragTriggerState::default();
                let mut last_polled_change_count: Option<isize> = None;

                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

                    let state = crate::sync_core::state();
                    let enabled = state.settings.read().await.drop_window_enabled;
                    let unlocked = *state.vault_status.read().await == VaultStatus::Unlocked;
                    let has_peers = !state.paired_peers.read().await.is_empty();

                    if !enabled || !unlocked || !has_peers {
                        trigger = DragTriggerState::default();
                        last_polled_change_count = None;
                        if DRAG_ACTIVE.swap(false, Ordering::SeqCst)
                            && !DROP_BUSY.load(Ordering::SeqCst)
                            && !MANUAL_OPEN.load(Ordering::SeqCst)
                            && !RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst)
                        {
                            hide_drop_window(&app);
                        }
                        continue;
                    }

                    let prev_cc = last_polled_change_count;
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    if app
                        .run_on_main_thread(move || {
                            use objc2_app_kit::{
                                NSEvent, NSPasteboard, NSPasteboardNameDrag,
                                NSPasteboardTypeFileURL,
                            };

                            let mouse_down = (NSEvent::pressedMouseButtons() & 1) != 0;
                            let pb =
                                unsafe { NSPasteboard::pasteboardWithName(NSPasteboardNameDrag) };
                            let change_count = pb.changeCount();
                            let has_files = if prev_cc != Some(change_count) {
                                let file_url_type = unsafe { NSPasteboardTypeFileURL.to_string() };
                                let types = pb.types();
                                let found = types.is_some_and(|arr| {
                                    arr.iter().any(|t| {
                                        let s = t.to_string();
                                        s == "public.file-url" || s == file_url_type
                                    })
                                });
                                Some(found)
                            } else {
                                None
                            };
                            let _ = tx.send((mouse_down, change_count, has_files));
                        })
                        .is_err()
                    {
                        continue;
                    }

                    let Ok((mouse_down, change_count, has_files)) = rx.await else {
                        continue;
                    };
                    last_polled_change_count = Some(change_count);

                    match trigger.update(mouse_down, change_count, has_files) {
                        DragTransition::Started => {
                            DRAG_ACTIVE.store(true, Ordering::SeqCst);
                            HIDE_GEN.fetch_add(1, Ordering::SeqCst);
                            if !MANUAL_OPEN.load(Ordering::SeqCst) {
                                show_drop_window(&app, false, false).await;
                            }
                        }
                        DragTransition::Ended => {
                            DRAG_ACTIVE.store(false, Ordering::SeqCst);
                            if !DROP_BUSY.load(Ordering::SeqCst)
                                && !MANUAL_OPEN.load(Ordering::SeqCst)
                                && !RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst)
                            {
                                let hide_gen = HIDE_GEN.load(Ordering::SeqCst);
                                let app_clone = app.clone();
                                tauri::async_runtime::spawn(async move {
                                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                                    if HIDE_GEN.load(Ordering::SeqCst) == hide_gen
                                        && !DROP_BUSY.load(Ordering::SeqCst)
                                        && !MANUAL_OPEN.load(Ordering::SeqCst)
                                        && !DRAG_ACTIVE.load(Ordering::SeqCst)
                                        && !RECEIVED_TOAST_ACTIVE.load(Ordering::SeqCst)
                                    {
                                        hide_drop_window(&app_clone);
                                    }
                                });
                            }
                        }
                        DragTransition::None => {}
                    }
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = app;
        }
    }
}

#[cfg(desktop)]
pub use desktop::{
    hide_drop_window, init_drop_window, notify_state_changed, set_busy, show_drop_window,
    show_manual, show_received_file, start_drag_monitor,
};

#[cfg(not(desktop))]
pub fn hide_drop_window<R: tauri::Runtime>(_app: &tauri::AppHandle<R>) {}

#[cfg(not(desktop))]
pub fn set_busy(_busy: bool) {}

#[cfg(not(desktop))]
pub fn notify_state_changed(_app: &tauri::AppHandle) {}

#[cfg(not(desktop))]
pub fn show_received_file(
    _app: &tauri::AppHandle,
    _name: String,
    path: String,
    _from: String,
    _size: u64,
) {
    record_received_path(Path::new(&path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_cocoa_frame_places_edge_left_and_right_accurately() {
        // Primary display (0,0,1512,982) with menu bar & dock offset in visible_frame.
        let screen = RectF {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
        };
        let visible = RectF {
            x: 0.0,
            y: 70.0,
            width: 1512.0,
            height: 875.0,
        };

        let edge = compute_macos_cocoa_frame(DropWindowPosition::Edge, screen, visible);
        assert_eq!(
            edge,
            RectF {
                x: (1512.0 - 264.0) / 2.0,
                y: 982.0 - 74.0,
                width: 264.0,
                height: 74.0,
            }
        );

        let left = compute_macos_cocoa_frame(DropWindowPosition::Left, screen, visible);
        assert_eq!(
            left,
            RectF {
                x: 0.0,
                y: 70.0 + (875.0 - 188.0) / 2.0,
                width: 66.0,
                height: 188.0,
            }
        );

        let right = compute_macos_cocoa_frame(DropWindowPosition::Right, screen, visible);
        assert_eq!(
            right,
            RectF {
                x: 1512.0 - 66.0,
                y: 70.0 + (875.0 - 188.0) / 2.0,
                width: 66.0,
                height: 188.0,
            }
        );
    }

    #[test]
    fn macos_cocoa_frame_handles_secondary_display_with_nonzero_origin() {
        let screen = RectF {
            x: -1920.0,
            y: 120.0,
            width: 1920.0,
            height: 1080.0,
        };
        let visible = RectF {
            x: -1920.0,
            y: 120.0,
            width: 1920.0,
            height: 1055.0,
        };

        let edge = compute_macos_cocoa_frame(DropWindowPosition::Edge, screen, visible);
        assert_eq!(
            edge,
            RectF {
                x: -1920.0 + (1920.0 - 264.0) / 2.0,
                y: 120.0 + 1080.0 - 74.0,
                width: 264.0,
                height: 74.0,
            }
        );

        let left = compute_macos_cocoa_frame(DropWindowPosition::Left, screen, visible);
        assert_eq!(left.x, -1920.0);
        assert_eq!(left.y, 120.0 + (1055.0 - 188.0) / 2.0);

        let right = compute_macos_cocoa_frame(DropWindowPosition::Right, screen, visible);
        assert_eq!(right.x, -66.0);
        assert_eq!(right.y, 120.0 + (1055.0 - 188.0) / 2.0);
    }

    #[test]
    fn top_left_position_places_edge_bottom_left_and_right() {
        let work_area = RectF {
            x: 100.0,
            y: 40.0,
            width: 1920.0,
            height: 1000.0,
        };

        let edge = compute_top_left_position(DropWindowPosition::Edge, work_area);
        assert_eq!(
            edge,
            RectF {
                x: 100.0 + (1920.0 - 264.0) / 2.0,
                y: 40.0 + 1000.0 - 56.0,
                width: 264.0,
                height: 56.0,
            }
        );

        let left = compute_top_left_position(DropWindowPosition::Left, work_area);
        assert_eq!(
            left,
            RectF {
                x: 100.0,
                y: 40.0 + (1000.0 - 188.0) / 2.0,
                width: 66.0,
                height: 188.0,
            }
        );

        let right = compute_top_left_position(DropWindowPosition::Right, work_area);
        assert_eq!(
            right,
            RectF {
                x: 100.0 + 1920.0 - 66.0,
                y: 40.0 + (1000.0 - 188.0) / 2.0,
                width: 66.0,
                height: 188.0,
            }
        );
    }

    #[test]
    fn drag_trigger_ignores_stale_file_drag_without_changecount_increment() {
        let mut state = DragTriggerState {
            idle_change_count: Some(5),
            last_change_count: Some(5),
            drag_has_files: true,
            ..Default::default()
        };

        // User clicks and holds without starting a new drag -> changeCount stays 5.
        assert_eq!(state.update(true, 5, None), DragTransition::None);
        assert_eq!(state.update(true, 5, None), DragTransition::None);
        assert_eq!(state.update(false, 5, None), DragTransition::None);
        assert!(!state.active);
    }

    #[test]
    fn drag_trigger_ignores_non_file_drag() {
        let mut state = DragTriggerState::default();
        assert_eq!(state.update(false, 10, Some(true)), DragTransition::None);

        // Press mouse at changeCount = 10, then drag text (has_files = false) at 11.
        assert_eq!(state.update(true, 10, None), DragTransition::None);
        assert_eq!(state.update(true, 11, Some(false)), DragTransition::None);
        assert!(!state.active);
        assert_eq!(state.update(false, 11, None), DragTransition::None);
    }

    #[test]
    fn drag_trigger_starts_and_ends_on_file_drag() {
        let mut state = DragTriggerState::default();
        assert_eq!(state.update(false, 10, Some(false)), DragTransition::None);

        assert_eq!(state.update(true, 10, None), DragTransition::None);
        assert_eq!(state.update(true, 11, Some(true)), DragTransition::Started);
        assert!(state.active);
        assert_eq!(state.update(true, 11, None), DragTransition::None);
        assert_eq!(state.update(false, 11, None), DragTransition::Ended);
        assert!(!state.active);
    }

    #[test]
    fn drag_trigger_detects_fast_drag_within_single_poll() {
        let mut state = DragTriggerState::default();

        // Idle poll before user clicks.
        assert_eq!(state.update(false, 10, Some(false)), DragTransition::None);
        // Fast drag: mouse is pressed and NSPasteboardNameDrag.changeCount already incremented in the same poll.
        assert_eq!(state.update(true, 11, Some(true)), DragTransition::Started);
        assert!(state.active);
        assert_eq!(state.update(false, 11, None), DragTransition::Ended);
        assert!(!state.active);
    }

    #[test]
    fn drag_trigger_handles_mouse_already_down_on_first_sample() {
        let mut state = DragTriggerState::default();

        // Monitor starts polling while mouse button is already pressed.
        assert_eq!(state.update(true, 20, Some(false)), DragTransition::None);
        assert_eq!(state.update(true, 21, Some(true)), DragTransition::Started);
        assert!(state.active);
        assert_eq!(state.update(false, 21, None), DragTransition::Ended);
    }

    #[test]
    fn received_macos_frame_centers_at_top_edge() {
        let screen = RectF {
            x: -1920.0,
            y: 120.0,
            width: 1920.0,
            height: 1080.0,
        };
        assert_eq!(
            compute_received_macos_frame(screen),
            RectF {
                x: -1920.0 + (1920.0 - 360.0) / 2.0,
                y: 120.0 + 1080.0 - 124.0,
                width: 360.0,
                height: 124.0,
            }
        );
    }

    #[test]
    fn received_top_left_frame_centers_at_bottom_edge() {
        let work_area = RectF {
            x: 100.0,
            y: 40.0,
            width: 1920.0,
            height: 1000.0,
        };
        assert_eq!(
            compute_received_top_left_frame(work_area),
            RectF {
                x: 100.0 + (1920.0 - 360.0) / 2.0,
                y: 40.0 + 1000.0 - 98.0,
                width: 360.0,
                height: 98.0,
            }
        );
    }

    #[test]
    fn recent_received_paths_matches_and_evicts_oldest() {
        let dir = std::env::temp_dir().join(format!("clipper-recent-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.txt");
        std::fs::write(&file, b"ok").unwrap();

        let alias = dir.join(".").join("sample.txt");
        record_received_path(&file);
        assert!(is_recent_received_path(&file));
        assert!(is_recent_received_path(&alias));

        let mut synthetic = Vec::new();
        for i in 0..33 {
            let p = PathBuf::from(format!("/nonexistent/clipper-evict-{i}"));
            record_received_path(&p);
            synthetic.push(p);
        }

        // Recording 33 distinct entries must evict the 32-entry older ones (including `file` and `synthetic[0]`).
        assert!(!is_recent_received_path(&file));
        assert!(!is_recent_received_path(&synthetic[0]));
        for p in &synthetic[1..] {
            assert!(is_recent_received_path(p));
        }

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }
}
